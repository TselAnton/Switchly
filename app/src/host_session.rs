//! Host only. Keep session notifications independent of rendering and modal menus.
use std::{
    cell::Cell,
    ptr::null_mut,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    thread,
};
use windows_sys::{
    Win32::{
        Foundation::{HWND, POINT},
        System::{LibraryLoader::GetModuleHandleW, RemoteDesktop::*},
        UI::WindowsAndMessaging::*,
    },
    w,
};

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
    // A successful WTS query owns one buffer. Never export the identity fields.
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
            if info.Level == 1 && info.Data.WTSInfoExLevel1.SessionState == WTSActive {
                locked(info.Level, info.Data.WTSInfoExLevel1.SessionFlags)
            } else {
                None
            }
        } else {
            None
        };
        WTSFreeMemory(data.cast());
        status
    }
}

thread_local! {
    // Remember even a lock immediately followed by unlock in the same batch.
    static INTERRUPTED: Cell<bool> = const { Cell::new(false) };
}
unsafe extern "system" fn procedure(hwnd: HWND, msg: u32, w: usize, l: isize) -> isize {
    if msg == WM_WTSSESSION_CHANGE {
        if matches!(
            w as u32,
            WTS_SESSION_LOCK | WTS_SESSION_LOGOFF | WTS_CONSOLE_DISCONNECT | WTS_REMOTE_DISCONNECT
        ) {
            INTERRUPTED.set(true);
        }
        return 0;
    }
    unsafe { DefWindowProcW(hwnd, msg, w, l) }
}

pub struct Watch {
    stop: Arc<AtomicBool>,
    worker: Option<thread::JoinHandle<()>>,
}
impl Watch {
    pub fn start(mut notify: impl FnMut(bool) + Send + 'static) -> Self {
        let stop = Arc::new(AtomicBool::new(false));
        let cancel = stop.clone();
        let worker = thread::spawn(move || unsafe {
            let class = WNDCLASSW {
                lpfnWndProc: Some(procedure),
                hInstance: GetModuleHandleW(std::ptr::null()),
                lpszClassName: w!("Switchly.HostSession"),
                ..Default::default()
            };
            RegisterClassW(&class);
            let hwnd = CreateWindowExW(
                0,
                class.lpszClassName,
                std::ptr::null(),
                0,
                0,
                0,
                0,
                0,
                HWND_MESSAGE,
                null_mut(),
                class.hInstance,
                std::ptr::null(),
            );
            let registered = !hwnd.is_null()
                && WTSRegisterSessionNotification(hwnd, NOTIFY_FOR_THIS_SESSION) != 0;
            let mut previous = None;
            while !cancel.load(Ordering::Acquire) {
                let mut msg = MSG::default();
                while PeekMessageW(&mut msg, null_mut(), 0, 0, PM_REMOVE) != 0 {
                    DispatchMessageW(&msg);
                }
                // The snapshot covers startup, a missed event and unavailable registration.
                // On unlock wait for the user's desktop before recreating the hooks.
                let pause = INTERRUPTED.replace(false)
                    || current() != Some(false)
                    || (previous != Some(false) && GetCursorPos(&mut POINT::default()) == 0);
                if previous != Some(pause) {
                    notify(pause);
                    previous = Some(pause);
                }
                MsgWaitForMultipleObjects(0, std::ptr::null(), 0, 200, QS_ALLINPUT);
            }
            if registered {
                WTSUnRegisterSessionNotification(hwnd);
            }
            if !hwnd.is_null() {
                DestroyWindow(hwnd);
            }
        });
        Self {
            stop,
            worker: Some(worker),
        }
    }
}
impl Drop for Watch {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Release);
        if let Some(worker) = self.worker.take() {
            let _ = worker.join();
        }
    }
}
