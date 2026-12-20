//! End-to-end check of the UI Automation lookup on a real Win32 window.
//! Runs on Windows only (CI: windows-latest).
#![cfg(target_os = "windows")]

use std::{
    sync::mpsc,
    thread,
    time::{Duration, Instant},
};

use handsoff::desktop::{
    Rect,
    accessibility::{best_match, uia},
};
use windows::{
    Win32::{
        Foundation::HWND,
        UI::WindowsAndMessaging::{
            CreateWindowExW, DestroyWindow, DispatchMessageW, MSG, PM_REMOVE, PeekMessageW,
            TranslateMessage, WINDOW_EX_STYLE, WS_OVERLAPPEDWINDOW, WS_VISIBLE,
        },
    },
    core::w,
};
use windows_sys::Win32::{
    Foundation::RECT,
    UI::{
        HiDpi::{DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2, SetThreadDpiAwarenessContext},
        WindowsAndMessaging::GetWindowRect,
    },
};

#[test]
fn finds_a_real_window_by_its_accessible_name() {
    let hwnd = unsafe {
        CreateWindowExW(
            WINDOW_EX_STYLE(0),
            w!("BUTTON"),
            w!("HandsOff Probe"),
            WS_OVERLAPPEDWINDOW | WS_VISIBLE,
            120,
            120,
            320,
            200,
            None,
            None,
            None,
            None,
        )
    }
    .expect("CreateWindowExW");
    // UI Automation must not run on the thread that owns the window, which
    // keeps pumping messages so the provider can answer.
    let raw = hwnd.0 as isize;
    let (sender, receiver) = mpsc::channel();
    thread::spawn(move || {
        let window = HWND(raw as *mut core::ffi::c_void);
        let _ = sender.send(uia::collect(Some(window), 500));
    });
    let deadline = Instant::now() + Duration::from_secs(20);
    let elements = loop {
        if let Ok(result) = receiver.try_recv() {
            break result.expect("collect");
        }
        assert!(Instant::now() < deadline, "UI Automation timed out");
        unsafe {
            let mut message = MSG::default();
            while PeekMessageW(&mut message, None, 0, 0, PM_REMOVE).as_bool() {
                let _ = TranslateMessage(&message);
                DispatchMessageW(&message);
            }
        }
        thread::sleep(Duration::from_millis(10));
    };
    // Clicks land on these coordinates, so they must be physical pixels even
    // on a scaled display, as the screen capture and mouse input are.
    let physical = unsafe {
        let previous = SetThreadDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
        let mut rect = RECT::default();
        assert_ne!(GetWindowRect(hwnd.0 as _, &mut rect), 0);
        SetThreadDpiAwarenessContext(previous);
        rect
    };
    unsafe {
        let _ = DestroyWindow(hwnd);
    }
    let probe = elements
        .iter()
        .find(|e| e.name == "HandsOff Probe")
        .expect("probe window");
    let center = (
        probe.bounds.x + probe.bounds.width as i32 / 2,
        probe.bounds.y + probe.bounds.height as i32 / 2,
    );
    let expected = (
        (physical.left + physical.right) / 2,
        (physical.top + physical.bottom) / 2,
    );
    assert!(
        (center.0 - expected.0).abs() <= 30 && (center.1 - expected.1).abs() <= 30,
        "UI Automation says {center:?}, the window is at {expected:?}"
    );
    assert!(
        elements.iter().any(|e| e.name == "HandsOff Probe"),
        "probe window missing from {elements:?}"
    );
    let screen = Rect {
        x: -32768,
        y: -32768,
        width: 65535,
        height: 65535,
    };
    let bounds = best_match("handsoff probe", &elements, screen).expect("match");
    assert!(bounds.width > 0 && bounds.height > 0);
}
