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
    unsafe {
        let _ = DestroyWindow(hwnd);
    }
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
