//! Physical-pixel Win32 desktop. No window handles cross thread boundaries.

pub(crate) mod gdi;
mod input;

use std::{
    io,
    ptr::{null, null_mut},
};
use windows_sys::{
    Win32::{
        Foundation::{HWND, LPARAM, POINT, RECT},
        Graphics::Dwm::{DWMWA_CLOAKED, DwmGetWindowAttribute},
        Graphics::Gdi::{EnumDisplayMonitors, GetMonitorInfoW, HDC, HMONITOR, MONITORINFOEXW},
        UI::{
            HiDpi::{GetDpiForMonitor, MDT_EFFECTIVE_DPI},
            Input::KeyboardAndMouse::{GetAsyncKeyState, VK_LBUTTON, VK_RBUTTON},
            WindowsAndMessaging::*,
        },
    },
    core::{PCWSTR, w},
};

use super::*;
use gdi::{Dib, PhysicalPixels};
pub(crate) use input::is_own_input;

pub(crate) const PILL_PROPERTY: PCWSTR = w!("HandsOff.Pill");
// Back-to-back VK_PACKET bursts drop or repeat characters in Win11 Notepad; 5 ms still fails, 10 ms holds, 15 ms adds margin.
const TEXT_CHAR_GAP: std::time::Duration = std::time::Duration::from_millis(15);

#[derive(Clone)]
pub struct Win32Desktop {
    core: Arc<DesktopCore>,
}

fn backend(error: io::Error) -> DesktopError {
    DesktopError::Backend(error.to_string())
}

impl Win32Desktop {
    pub fn new() -> Result<Self, DesktopError> {
        let desktop = Self {
            core: Arc::default(),
        };
        desktop.monitors()?;
        // Probe the actual input desktop. A service may have display metrics
        // but no permission to read pixels from the interactive session.
        Dib::capture(Rect {
            x: 0,
            y: 0,
            width: 1,
            height: 1,
        })
        .map_err(|error| DesktopError::Unavailable(error.to_string()))?;
        Ok(desktop)
    }
}

/// The title as one reads it. Edge writes its own name with an invisible space
/// inside, and nothing that looks for "Microsoft Edge" would find it.
fn title(window: HWND) -> String {
    // SAFETY: read-only queries on a window handle (a stale one fails), writing into a buffer passed with its true length.
    let title = unsafe {
        let mut title = vec![0; GetWindowTextLengthW(window) as usize + 1];
        let length = GetWindowTextW(window, title.as_mut_ptr(), title.len() as i32);
        String::from_utf16_lossy(&title[..length as usize])
    };
    title.replace('\u{200b}', "")
}

/// Bring forward the open window with `name` in its title, as whole words. Those
/// that end with it come first: there a program writes its own name.
pub(crate) fn focus_window(name: &str) -> bool {
    unsafe extern "system" fn collect(window: HWND, windows: LPARAM) -> i32 {
        // SAFETY: `windows` is the Vec below, still borrowed during this synchronous call.
        unsafe { (*(windows as *mut Vec<HWND>)).push(window) };
        1
    }
    /// Suspended apps and other desktops have windows that are "visible" too.
    fn shown(window: HWND) -> bool {
        let mut cloaked = 0_u32;
        // SAFETY: read-only queries on a window handle, one into a live u32 passed with its size.
        unsafe {
            DwmGetWindowAttribute(
                window,
                DWMWA_CLOAKED as u32,
                (&raw mut cloaked).cast(),
                size_of::<u32>() as u32,
            );
            IsWindowVisible(window) != 0 && cloaked == 0
        }
    }
    let mut windows: Vec<HWND> = Vec::new();
    // The window used last is the first of the list.
    // SAFETY: the callback only touches `windows`, which outlives this synchronous call.
    unsafe { EnumWindows(Some(collect), (&raw mut windows) as LPARAM) };
    windows.retain(|&window| shown(window));
    let titles: Vec<_> = windows.iter().map(|&w| title(w).to_lowercase()).collect();
    let name = name.trim().to_lowercase();
    let whole = |title: &str, at: usize| {
        !title[..at].ends_with(char::is_alphanumeric)
            && !title[at + name.len()..].starts_with(char::is_alphanumeric)
    };
    let last = |title: &String| title.ends_with(&name) && whole(title, title.len() - name.len());
    let anywhere = |title: &String| title.match_indices(&name).any(|(at, _)| whole(title, at));
    let Some(found) = titles
        .iter()
        .position(last)
        .or_else(|| titles.iter().position(anywhere))
    else {
        return false;
    };
    // SAFETY: plain calls on a window handle; a stale one fails.
    unsafe {
        if IsIconic(windows[found]) != 0 {
            ShowWindowAsync(windows[found], SW_RESTORE);
        }
        let _ = input::stay();
        SetForegroundWindow(windows[found]) != 0
    }
}

fn rect(raw: RECT) -> Rect {
    Rect {
        x: raw.left,
        y: raw.top,
        width: raw.right.abs_diff(raw.left),
        height: raw.bottom.abs_diff(raw.top),
    }
}

unsafe extern "system" fn collect_monitor(
    monitor: HMONITOR,
    _: HDC,
    _: *mut RECT,
    data: LPARAM,
) -> i32 {
    // EnumDisplayMonitors invokes the callback synchronously.
    // SAFETY: `data` is the Vec that `monitors` passed to EnumDisplayMonitors, which calls back synchronously while it is still borrowed.
    unsafe { &mut *(data as *mut Vec<HMONITOR>) }.push(monitor);
    1
}

fn monitor_info(monitor: HMONITOR) -> Result<MonitorInfo, DesktopError> {
    let mut info = MONITORINFOEXW::default();
    info.monitorInfo.cbSize = size_of::<MONITORINFOEXW>() as u32;
    // SAFETY: `info` is a live MONITORINFOEXW whose cbSize says how much Windows may write.
    if unsafe { GetMonitorInfoW(monitor, (&raw mut info).cast()) } == 0 {
        return Err(backend(io::Error::last_os_error()));
    }
    let (mut dpi, mut vertical) = (0, 0);
    // SAFETY: both out-pointers are live u32 values for the duration of the call.
    let result = unsafe { GetDpiForMonitor(monitor, MDT_EFFECTIVE_DPI, &mut dpi, &mut vertical) };
    if result < 0 || dpi == 0 {
        return Err(DesktopError::Backend(format!(
            "GetDpiForMonitor: {result:#x}"
        )));
    }
    let device = info
        .szDevice
        .split(|&ch| ch == 0)
        .next()
        .unwrap_or_default();
    Ok(MonitorInfo {
        id: String::from_utf16_lossy(device),
        bounds: rect(info.monitorInfo.rcMonitor),
        scale_factor: f64::from(dpi) / 96.0,
        primary: info.monitorInfo.dwFlags & MONITORINFOF_PRIMARY != 0,
    })
}

pub(crate) fn exclude_from_capture(hwnd: HWND) -> bool {
    let mut actual = WDA_NONE;
    // SAFETY: the handle is passed by value and a stale one is rejected; `actual` outlives the call.
    unsafe {
        SetWindowDisplayAffinity(hwnd, WDA_EXCLUDEFROMCAPTURE) != 0
            && GetWindowDisplayAffinity(hwnd, &mut actual) != 0
            && actual == WDA_EXCLUDEFROMCAPTURE
    }
}

fn probe_exclusion() -> bool {
    // SAFETY: a throwaway window of a built-in class, created and destroyed on this thread; every pointer argument is static or null.
    unsafe {
        let hwnd = CreateWindowExW(
            WS_EX_LAYERED | WS_EX_NOACTIVATE | WS_EX_TOOLWINDOW,
            w!("STATIC"),
            null(),
            WS_POPUP,
            0,
            0,
            1,
            1,
            null_mut(),
            null_mut(),
            null_mut(),
            null(),
        );
        if hwnd.is_null() {
            return false;
        }
        let excluded = exclude_from_capture(hwnd);
        DestroyWindow(hwnd);
        excluded
    }
}

impl Driver for Win32Desktop {
    fn accessible(&self) -> bool {
        true
    }

    fn core(&self) -> &DesktopCore {
        &self.core
    }

    fn monitors(&self) -> Result<Vec<MonitorInfo>, DesktopError> {
        let _pixels = PhysicalPixels::enter().map_err(backend)?;
        let mut handles: Vec<HMONITOR> = Vec::new();
        // SAFETY: the callback only touches `handles`, which outlives this synchronous call.
        let ok = unsafe {
            EnumDisplayMonitors(
                null_mut(),
                null(),
                Some(collect_monitor),
                (&raw mut handles) as LPARAM,
            )
        };
        if ok == 0 || handles.is_empty() {
            return Err(DesktopError::Unavailable(format!(
                "EnumDisplayMonitors: {}",
                io::Error::last_os_error()
            )));
        }
        let mut monitors = handles
            .into_iter()
            .map(monitor_info)
            .collect::<Result<Vec<_>, _>>()?;
        // A change in enumeration order alone does not invalidate a frame.
        monitors.sort_by(|a, b| a.id.cmp(&b.id));
        Ok(monitors)
    }

    fn capture(&self, bounds: Rect) -> Result<RgbaImage, DesktopError> {
        Dib::capture(bounds).map_err(backend)
    }

    fn active_window(&self) -> Result<Option<WindowInfo>, DesktopError> {
        let _pixels = PhysicalPixels::enter().map_err(backend)?;
        // SAFETY: read-only queries on a window handle (a stale one fails), writing into buffers passed with their true length.
        unsafe {
            let hwnd = GetForegroundWindow();
            if hwnd.is_null() {
                return Ok(None);
            }
            let mut class = [0; 256];
            let class_len = GetClassNameW(hwnd, class.as_mut_ptr(), class.len() as i32);
            let mut bounds = RECT::default();
            Ok(Some(WindowInfo {
                id: format!("{hwnd:p}"),
                title: title(hwnd),
                app: (class_len > 0)
                    .then(|| String::from_utf16_lossy(&class[..class_len as usize])),
                bounds: (GetWindowRect(hwnd, &mut bounds) != 0).then(|| rect(bounds)),
            }))
        }
    }

    fn pointer(&self) -> Result<Option<(i32, i32, bool, bool)>, DesktopError> {
        let _pixels = PhysicalPixels::enter().map_err(backend)?;
        let mut point = POINT::default();
        // SAFETY: `point` is a live POINT; the key state queries take no pointers.
        unsafe {
            if GetPhysicalCursorPos(&mut point) == 0 {
                return Err(backend(io::Error::last_os_error()));
            }
            Ok(Some((
                point.x,
                point.y,
                GetAsyncKeyState(VK_LBUTTON.into()) < 0,
                GetAsyncKeyState(VK_RBUTTON.into()) < 0,
            )))
        }
    }

    fn move_to(&self, x: i32, y: i32) -> Result<(), DesktopError> {
        input::move_to(x, y)
    }

    fn button(&self, button: MouseButton, pressed: bool) -> Result<(), DesktopError> {
        input::button(button, pressed)
    }

    fn wheel(&self, delta: i32) -> Result<(), DesktopError> {
        input::wheel(delta)
    }

    fn key(&self, key: &str, pressed: bool) -> Result<(), DesktopError> {
        input::key(key, pressed)
    }

    async fn type_text(&self, text: &str) -> Result<(), DesktopError> {
        for (index, ch) in text.chars().enumerate() {
            if index > 0 {
                tokio::time::sleep(TEXT_CHAR_GAP).await;
            }
            input::type_char(ch)?;
        }
        Ok(())
    }

    fn input_events(&self) -> BoxStream<'static, Result<InputEvent, DesktopError>> {
        input::events()
    }

    fn caps(&self) -> Capabilities {
        Capabilities {
            capture: true,
            capture_exclusion: probe_exclusion(),
            input_injection: true,
            physical_input_monitoring: input::Hooks::install().is_ok(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pointer_is_reported_in_physical_pixels() {
        let Ok(desktop) = Win32Desktop::new() else {
            return; // No interactive desktop to ask.
        };
        let expected = {
            let _pixels = PhysicalPixels::enter().unwrap();
            let mut point = POINT::default();
            // SAFETY: `point` is a live POINT.
            assert_ne!(unsafe { GetCursorPos(&mut point) }, 0);
            (point.x, point.y)
        };
        let (x, y, ..) = desktop.pointer().unwrap().unwrap();
        assert!(
            (x - expected.0).abs() <= 2 && (y - expected.1).abs() <= 2,
            "pointer() says {:?}, the cursor is at {expected:?}",
            (x, y)
        );
    }
}
