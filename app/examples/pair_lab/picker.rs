//! Only called by the guarded guest executable. Never resolve the returned PIDL.
use anyhow::{Result, ensure};
use std::sync::Mutex;
use windows_sys::{
    Win32::{
        Foundation::{HWND, RECT},
        System::Com::*,
        UI::{Shell::*, WindowsAndMessaging::*},
    },
    w,
};

enum State {
    Pending,
    Window(usize),
    Done(&'static str),
}
static STATE: Mutex<State> = Mutex::new(State::Done("idle"));

unsafe extern "system" fn ready(hwnd: HWND, msg: u32, _: isize, _: isize) -> i32 {
    if msg == BFFM_INITIALIZED {
        unsafe {
            SendMessageW(hwnd, BFFM_SETSELECTIONW, 1, w!("C:\\") as isize);
        }
        *STATE.lock().unwrap() = State::Window(hwnd as usize);
    }
    0
}

pub fn open() {
    *STATE.lock().unwrap() = State::Pending;
    std::thread::spawn(|| unsafe {
        if CoInitializeEx(std::ptr::null(), COINIT_APARTMENTTHREADED as u32) < 0 {
            *STATE.lock().unwrap() = State::Done("failed");
            return;
        }
        let mut name = [0u16; 260];
        let result = SHBrowseForFolderW(&BROWSEINFOW {
            pszDisplayName: name.as_mut_ptr(),
            ulFlags: BIF_NEWDIALOGSTYLE | BIF_RETURNONLYFSDIRS,
            lpfn: Some(ready),
            ..Default::default()
        });
        let outcome = if result.is_null() {
            "cancelled"
        } else {
            "accepted"
        };
        CoTaskMemFree(result.cast());
        CoUninitialize();
        *STATE.lock().unwrap() = State::Done(outcome);
    });
}

pub fn status() -> &'static str {
    match *STATE.lock().unwrap() {
        State::Pending => "pending",
        State::Done(result) => result,
        State::Window(hwnd) => unsafe {
            let mut r = RECT::default();
            if IsWindowVisible(hwnd as HWND) == 0 || GetWindowRect(hwnd as HWND, &mut r) == 0 {
                "pending"
            } else if r.left >= 0
                && r.top >= 0
                && r.right <= GetSystemMetrics(SM_CXSCREEN)
                && r.bottom <= GetSystemMetrics(SM_CYSCREEN)
            {
                "primary"
            } else {
                "offscreen"
            }
        },
    }
}

pub fn close(accept: bool) -> Result<()> {
    let mut state = STATE.lock().unwrap();
    let State::Window(hwnd) = *state else {
        anyhow::bail!("no dialog")
    };
    let id = if accept { IDOK } else { IDCANCEL };
    unsafe {
        ensure!(PostMessageW(hwnd as HWND, WM_COMMAND, id as usize, 0) != 0);
    }
    *state = State::Pending;
    Ok(())
}
