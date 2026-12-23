//! Drives the real settings window of the real executable, with a private
//! profile folder so nothing of the user's is read or written.
//! Runs on Windows only (CI: windows-latest).
#![cfg(target_os = "windows")]

use std::{
    path::{Path, PathBuf},
    process::{Child, Command, Stdio},
    thread,
    time::{Duration, Instant},
};

use windows_sys::Win32::{
    Foundation::{HWND, LPARAM},
    UI::{
        Input::KeyboardAndMouse::IsWindowEnabled,
        WindowsAndMessaging::{
            EnumWindows, GetClassNameW, GetDlgItem, GetWindowThreadProcessId, IsWindowVisible,
            SendMessageW, WM_CLOSE, WM_GETTEXT, WM_GETTEXTLENGTH, WM_SETTEXT,
        },
    },
};

const BIN: &str = env!("CARGO_BIN_EXE_handsoff");
const BM_CLICK: u32 = 0x00f5;

// Control ids of src/gui.rs. Keep the two in step.
const DEEPSEEK: i32 = 101;
const VOICE: i32 = 107;
const DRY_RUN: i32 = 108;
const LOG: i32 = 113;
const START: i32 = 114;
const STOP: i32 = 115;
const VOICE_GEMINI: i32 = 116;

struct Window {
    child: Child,
    hwnd: HWND,
    profile: PathBuf,
}

fn profile(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("handsoff-window-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

fn wait_for<T>(what: &str, ready: impl FnMut() -> Option<T>) -> T {
    wait_for_secs(what, 20, ready)
}

fn wait_for_secs<T>(what: &str, seconds: u64, mut ready: impl FnMut() -> Option<T>) -> T {
    let deadline = Instant::now() + Duration::from_secs(seconds);
    loop {
        if let Some(found) = ready() {
            return found;
        }
        assert!(Instant::now() < deadline, "timed out waiting for {what}");
        thread::sleep(Duration::from_millis(50));
    }
}

fn window_of(pid: u32) -> Option<HWND> {
    struct Search {
        pid: u32,
        found: HWND,
    }
    unsafe extern "system" fn visit(hwnd: HWND, lparam: LPARAM) -> i32 {
        // SAFETY: `lparam` is the address of the Search passed to EnumWindows below.
        let search = unsafe { &mut *(lparam as *mut Search) };
        let mut owner = 0u32;
        let mut class = [0u16; 64];
        // SAFETY: `owner` and `class` are live for the calls, the latter passed with its length.
        let (named, visible) = unsafe {
            GetWindowThreadProcessId(hwnd, &mut owner);
            let n = GetClassNameW(hwnd, class.as_mut_ptr(), class.len() as i32);
            (
                String::from_utf16_lossy(&class[..n.max(0) as usize]),
                IsWindowVisible(hwnd),
            )
        };
        // Our window, and only once it is shown: its controls exist by then.
        // The process has other windows (input method helpers) that are not it.
        if owner == search.pid && named == "HandsOff.Settings" && visible != 0 {
            search.found = hwnd;
            return 0;
        }
        1
    }
    let mut search = Search {
        pid,
        found: std::ptr::null_mut(),
    };
    // SAFETY: `search` outlives the call, and the callback only writes to it.
    unsafe { EnumWindows(Some(visit), &mut search as *mut Search as LPARAM) };
    (!search.found.is_null()).then_some(search.found)
}

impl Window {
    fn open(name: &str, env: &[(&str, &str)]) -> Self {
        let profile = profile(name);
        let mut command = Command::new(BIN);
        command
            .env("USERPROFILE", &profile)
            .env_remove("DEEPSEEK_API_KEY")
            .env_remove("GEMINI_API_KEY")
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null());
        for (key, value) in env {
            command.env(key, value);
        }
        let child = command.spawn().unwrap();
        let pid = child.id();
        let hwnd = wait_for("the settings window", || window_of(pid));
        Self {
            child,
            hwnd,
            profile,
        }
    }

    fn control(&self, id: i32) -> HWND {
        // SAFETY: a window handle of the child, and a control id.
        let h = unsafe { GetDlgItem(self.hwnd, id) };
        assert!(!h.is_null(), "no control {id}");
        h
    }

    fn click(&self, id: i32) {
        // SAFETY: BM_CLICK carries no pointers; the window is the child's own.
        unsafe { SendMessageW(self.control(id), BM_CLICK, 0, 0) };
    }

    fn set(&self, id: i32, text: &str) {
        let wide: Vec<u16> = text.encode_utf16().chain([0]).collect();
        // SAFETY: WM_SETTEXT is marshalled between processes, and `wide` is NUL-terminated.
        unsafe { SendMessageW(self.control(id), WM_SETTEXT, 0, wide.as_ptr() as LPARAM) };
    }

    fn text(&self, id: i32) -> String {
        let h = self.control(id);
        // SAFETY: WM_GETTEXT is marshalled between processes, and the buffer is
        // one unit longer than the length the control reported.
        unsafe {
            let length = SendMessageW(h, WM_GETTEXTLENGTH, 0, 0) as usize;
            let mut buffer = vec![0u16; length + 1];
            let copied = SendMessageW(h, WM_GETTEXT, buffer.len(), buffer.as_mut_ptr() as LPARAM);
            String::from_utf16_lossy(&buffer[..copied as usize])
        }
    }

    fn enabled(&self, id: i32) -> bool {
        // SAFETY: a control of the child's window.
        unsafe { IsWindowEnabled(self.control(id)) != 0 }
    }

    fn close(mut self) -> PathBuf {
        // SAFETY: WM_CLOSE carries no pointers.
        unsafe { SendMessageW(self.hwnd, WM_CLOSE, 0, 0) };
        wait_for("the window to exit", || self.child.try_wait().unwrap());
        self.profile.clone()
    }
}

impl Drop for Window {
    fn drop(&mut self) {
        let _ = self.child.kill();
    }
}

fn config(profile: &Path) -> PathBuf {
    profile.join(".config/handsoff")
}

#[test]
fn a_key_typed_in_the_window_is_saved_when_it_closes() {
    let window = Window::open("save", &[]);
    assert!(!window.text(LOG).is_empty(), "a first run says what to do");
    window.set(DEEPSEEK, "  sk-from-the-window ");
    window.click(DRY_RUN);
    let profile = window.close();
    let env = std::fs::read_to_string(config(&profile).join("env")).unwrap();
    assert_eq!(env, "DEEPSEEK_API_KEY=sk-from-the-window\n");
    let settings = std::fs::read_to_string(config(&profile).join("settings.toml")).unwrap();
    assert!(settings.contains("dry_run = true"), "{settings}");
    assert!(settings.contains("voice = false"), "{settings}");
    let _ = std::fs::remove_dir_all(profile);
}

#[test]
fn nothing_starts_until_the_needed_key_is_there() {
    let window = Window::open("nokey", &[]);
    window.click(START);
    assert!(
        window.text(LOG).contains("DeepSeek"),
        "said which key is missing: {}",
        window.text(LOG)
    );
    assert!(window.enabled(START), "no session was started");
    let profile = window.close();
    let _ = std::fs::remove_dir_all(profile);
}

#[test]
fn the_free_voice_waits_for_deepseek_and_the_paid_one_for_gemini() {
    // Only Gemini is there: the free voice is understood by DeepSeek.
    let window = Window::open("freevoice", &[("GEMINI_API_KEY", "g-test")]);
    window.click(VOICE);
    window.click(START);
    assert!(
        window.text(LOG).contains("DeepSeek"),
        "{}",
        window.text(LOG)
    );
    assert!(window.enabled(START), "no session was started");
    let profile = window.close();
    let settings = std::fs::read_to_string(config(&profile).join("settings.toml")).unwrap();
    assert!(settings.contains("voice = true"), "{settings}");
    assert!(settings.contains("engine = \"local\""), "{settings}");
    let _ = std::fs::remove_dir_all(profile);

    // Only DeepSeek is there: Gemini Live is the engine that needs Gemini.
    let window = Window::open("paidvoice", &[("DEEPSEEK_API_KEY", "sk-test")]);
    window.click(VOICE_GEMINI);
    window.click(START);
    assert!(window.text(LOG).contains("Gemini"), "{}", window.text(LOG));
    assert!(window.enabled(START));
    let profile = window.close();
    let settings = std::fs::read_to_string(config(&profile).join("settings.toml")).unwrap();
    assert!(settings.contains("engine = \"gemini\""), "{settings}");
    let _ = std::fs::remove_dir_all(profile);
}

fn voice_engines() -> usize {
    let listing = std::process::Command::new("tasklist")
        .args(["/FI", "IMAGENAME eq parakeet-cli.exe", "/NH"])
        .output()
        .unwrap();
    String::from_utf8_lossy(&listing.stdout)
        .matches("parakeet-cli.exe")
        .count()
}

/// Fetches the real engine and model, about 420 MB, into the throwaway profile:
/// `cargo test --test settings_window_windows free_voice -- --ignored`
#[test]
#[ignore = "downloads about 420 MB"]
fn the_free_voice_is_fetched_waits_with_the_session_and_never_outlives_it() {
    assert_eq!(voice_engines(), 0, "another voice engine is running");
    let window = Window::open("voice-e2e", &[("DEEPSEEK_API_KEY", "sk-test")]);
    window.click(DRY_RUN);
    window.click(VOICE);
    window.click(START);
    assert!(!window.enabled(START), "preparing counts as running");
    assert!(window.enabled(STOP));
    wait_for_secs("the session to start", 900, || {
        window.text(LOG).contains("Dry run").then_some(())
    });
    println!("{}", window.text(LOG));
    // One engine is ready before the first sentence, with its model loaded.
    wait_for("the voice engine", || (voice_engines() == 1).then_some(()));
    // Stop ends the engine with the session.
    window.click(STOP);
    wait_for("the voice engine to end", || {
        (voice_engines() == 0).then_some(())
    });
    wait_for("the window to be ready again", || {
        (window.enabled(START) && !window.enabled(STOP)).then_some(())
    });
    // Started again it is already there: no second download, and it starts.
    window.click(START);
    wait_for_secs("the second session", 60, || {
        (voice_engines() == 1 && window.text(LOG).matches("Dry run").count() >= 2).then_some(())
    });
    // A window that dies without a word takes the engine with it.
    let profile = window.profile.clone();
    drop(window);
    wait_for("the voice engine to follow its window", || {
        (voice_engines() == 0).then_some(())
    });
    let _ = std::fs::remove_dir_all(profile);
}

#[test]
fn start_runs_a_session_that_stop_ends() {
    // The key only has to exist: a rehearsal sends nothing to any model.
    let window = Window::open("session", &[("DEEPSEEK_API_KEY", "sk-test")]);
    window.click(DRY_RUN);
    window.click(START);
    assert!(!window.enabled(START), "a session is running");
    assert!(window.enabled(STOP));
    wait_for("the session to report itself", || {
        window.text(LOG).contains("Dry run").then_some(())
    });
    window.click(STOP);
    // Both buttons change, one after the other: wait for the whole state.
    wait_for("the window to be ready again", || {
        (window.enabled(START) && !window.enabled(STOP)).then_some(())
    });
    let profile = window.close();
    let _ = std::fs::remove_dir_all(profile);
}
