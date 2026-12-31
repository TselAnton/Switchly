//! Guest-only foreground window. Camera motion uses Raw Input, buttons use
//! ordinary window messages. Report only whether each action occurred.
use anyhow::{Result, ensure};
use std::{
    ptr::{null, null_mut},
    sync::atomic::{AtomicBool, AtomicU32, Ordering::Relaxed},
};
use windows_sys::{
    Win32::{
        Foundation::RECT,
        UI::{Input::*, WindowsAndMessaging::*},
    },
    w,
};

static THREAD: AtomicU32 = AtomicU32::new(0);
static TURN: AtomicBool = AtomicBool::new(false);
static CLICK: AtomicBool = AtomicBool::new(false);
static KEY: AtomicBool = AtomicBool::new(false);

pub fn status() -> serde_json::Value {
    serde_json::json!({"active": THREAD.load(Relaxed) != 0,
        "turn": TURN.load(Relaxed), "click": CLICK.load(Relaxed), "key": KEY.load(Relaxed)})
}

pub fn stop() -> Result<()> {
    ensure!(unsafe { PostThreadMessageW(THREAD.load(Relaxed), WM_QUIT, 0, 0) } != 0);
    Ok(())
}

pub fn start(mode: &str) -> Result<()> {
    ensure!(THREAD.load(Relaxed) == 0 && matches!(mode, "hidden" | "clip"));
    let hidden = mode == "hidden";
    for flag in [&TURN, &CLICK, &KEY] {
        flag.store(false, Relaxed);
    }
    std::thread::spawn(move || unsafe {
        let width = GetSystemMetrics(SM_CXSCREEN);
        let height = GetSystemMetrics(SM_CYSCREEN);
        let hwnd = CreateWindowExW(
            WS_EX_TOPMOST,
            w!("STATIC"),
            w!(""),
            WS_POPUP | WS_VISIBLE | 0x100,
            0,
            0,
            width,
            height,
            null_mut(),
            null_mut(),
            null_mut(),
            null(),
        );
        assert!(!hwnd.is_null());
        SetForegroundWindow(hwnd);
        KeyboardAndMouse::SetFocus(hwnd);
        let mut mouse = RAWINPUTDEVICE {
            usUsagePage: 1,
            usUsage: 2,
            dwFlags: 0,
            hwndTarget: hwnd,
        };
        let size = size_of::<RAWINPUTDEVICE>() as u32;
        assert_ne!(RegisterRawInputDevices(&mouse, 1, size), 0);
        if hidden {
            ShowCursor(0);
        } else {
            assert_ne!(
                ClipCursor(&RECT {
                    left: width / 4,
                    top: 0,
                    right: width,
                    bottom: height
                }),
                0
            );
        }
        assert_ne!(SetCursorPos(width - 1, 220), 0);
        THREAD.store(
            windows_sys::Win32::System::Threading::GetCurrentThreadId(),
            Relaxed,
        );
        let mut msg = MSG::default();
        while GetMessageW(&mut msg, null_mut(), 0, 0) > 0 {
            if msg.hwnd == hwnd {
                match msg.message {
                    WM_INPUT => {
                        let mut input = RAWINPUT::default();
                        let mut bytes = size_of::<RAWINPUT>() as u32;
                        let n = GetRawInputData(
                            msg.lParam as _,
                            RID_INPUT,
                            (&raw mut input).cast(),
                            &mut bytes,
                            size_of::<RAWINPUTHEADER>() as u32,
                        );
                        if n != u32::MAX
                            && input.header.dwType == RIM_TYPEMOUSE
                            && input.data.mouse.lLastX > 0
                        {
                            TURN.store(true, Relaxed);
                        }
                    }
                    WM_LBUTTONDOWN => CLICK.store(true, Relaxed),
                    WM_KEYDOWN if msg.wParam == 0x77 => KEY.store(true, Relaxed),
                    _ => {}
                }
            }
            DispatchMessageW(&msg);
        }
        if hidden {
            ShowCursor(1);
        } else {
            assert_ne!(ClipCursor(null()), 0);
        }
        mouse.dwFlags = RIDEV_REMOVE;
        mouse.hwndTarget = null_mut();
        assert_ne!(RegisterRawInputDevices(&mouse, 1, size), 0);
        DestroyWindow(hwnd);
        THREAD.store(0, Relaxed);
    });
    Ok(())
}
