//! Disposable SWPAIR guests only. Never read authentication input or unlock a session.
use anyhow::{Result, ensure};
use std::ptr::null_mut;
use std::sync::atomic::{AtomicBool, Ordering};
use windows_sys::{
    Win32::{
        System::{
            Registry::*, RemoteDesktop::*, Shutdown::LockWorkStation,
            SystemInformation::GetTickCount,
        },
        UI::{
            Input::KeyboardAndMouse::{GetLastInputInfo, LASTINPUTINFO},
            WindowsAndMessaging::*,
        },
    },
    w,
};

static OBSERVE: AtomicBool = AtomicBool::new(false);

pub fn start() {
    OBSERVE.store(true, Ordering::Relaxed);
}

pub fn observing() -> bool {
    OBSERVE.load(Ordering::Relaxed)
}

pub fn locked(level: u32, flag: i32) -> Option<bool> {
    match (level, flag as u32) {
        (1, WTS_SESSIONSTATE_LOCK) => Some(true),
        (1, WTS_SESSIONSTATE_UNLOCK) => Some(false),
        _ => None,
    }
}

pub fn current() -> Option<bool> {
    let mut data = null_mut();
    let mut size = 0;
    unsafe {
        if WTSQuerySessionInformationW(
            null_mut(),
            WTS_CURRENT_SESSION,
            WTSSessionInfoEx,
            &mut data,
            &mut size,
        ) == 0
            || data.is_null()
        {
            return None;
        }
        let status = if size as usize >= size_of::<WTSINFOEXW>() {
            let info = &*data.cast::<WTSINFOEXW>();
            locked(info.Level, info.Data.WTSInfoExLevel1.SessionFlags)
        } else {
            None
        };
        WTSFreeMemory(data.cast());
        status
    }
}

pub fn manual() -> Result<()> {
    ensure!(observing() && current() == Some(false));
    ensure!(unsafe { LockWorkStation() } != 0);
    Ok(())
}

fn setting(action: u32) -> Option<u32> {
    let mut value = 0u32;
    let ptr = std::ptr::from_mut(&mut value).cast();
    (unsafe { SystemParametersInfoW(action, 0, ptr, 0) } != 0).then_some(value)
}

pub fn timer(state: &mut serde_json::Value) {
    state["timer"] = serde_json::json!([
        setting(SPI_GETSCREENSAVEACTIVE),
        setting(SPI_GETSCREENSAVESECURE),
        setting(SPI_GETSCREENSAVETIMEOUT),
    ]);
    state["saver_running"] = setting(SPI_GETSCREENSAVERRUNNING).into();
    let mut last = LASTINPUTINFO {
        cbSize: size_of::<LASTINPUTINFO>() as u32,
        dwTime: 0,
    };
    if unsafe { GetLastInputInfo(&mut last) } != 0 {
        let elapsed = unsafe { GetTickCount() }.wrapping_sub(last.dwTime);
        state["idle_seconds"] = (elapsed / 1000).into();
    }
}

// Configure only the disposable guest's profile. A positive idle control is mandatory.
pub fn idle() -> Result<()> {
    ensure!(observing() && current() == Some(false));
    let saver = r"C:\Windows\System32\scrnsave.scr";
    ensure!(std::path::Path::new(saver).is_file());
    let value: Vec<_> = saver.encode_utf16().chain([0]).collect();
    unsafe {
        ensure!(
            RegSetKeyValueW(
                HKEY_CURRENT_USER,
                w!(r"Control Panel\Desktop"),
                w!("SCRNSAVE.EXE"),
                REG_SZ,
                value.as_ptr().cast(),
                size_of_val(value.as_slice()) as u32,
            ) == 0
        );
        for (action, arg) in [
            (SPI_SETSCREENSAVESECURE, 1),
            (SPI_SETSCREENSAVETIMEOUT, 15),
            (SPI_SETSCREENSAVEACTIVE, 1),
        ] {
            ensure!(
                SystemParametersInfoW(
                    action,
                    arg,
                    null_mut(),
                    SPIF_UPDATEINIFILE | SPIF_SENDCHANGE,
                ) != 0
            );
        }
    }
    Ok(())
}
