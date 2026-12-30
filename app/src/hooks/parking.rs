//! Hide only the stationary cursor. ShowCursor applies to the window's input
//! queue, so use our own non-activating, one-pixel hit target on a private thread.
use super::cursor;
use std::{
    os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle},
    ptr::{null, null_mut},
    sync::{Arc, mpsc},
    time::Duration,
};
use switchly_rules::display::Point;
use windows_sys::{
    Win32::{
        Foundation::{HWND, WAIT_OBJECT_0, WAIT_TIMEOUT},
        System::Threading::{CreateEventW, SetEvent, WaitForSingleObject},
        UI::{HiDpi::*, WindowsAndMessaging::*},
    },
    w,
};

// Only constructed on the hook thread or the dedicated client thread.
pub(super) struct Window(HWND);
impl Window {
    pub fn new() -> Self {
        unsafe {
            SetThreadDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
            // SS_NOTIFY makes a static control participate in hit testing.
            const SS_NOTIFY: u32 = 0x100;
            let hwnd = CreateWindowExW(
                WS_EX_TOOLWINDOW | WS_EX_TOPMOST | WS_EX_NOACTIVATE | WS_EX_LAYERED,
                w!("STATIC"),
                null(),
                WS_POPUP | SS_NOTIFY,
                0,
                0,
                1,
                1,
                null_mut(),
                null_mut(),
                null_mut(),
                null(),
            );
            // Alpha zero would pass hit testing (and cursor choice) to the app below.
            if !hwnd.is_null() && SetLayeredWindowAttributes(hwnd, 0, 1, LWA_ALPHA) == 0 {
                DestroyWindow(hwnd);
                return Self(null_mut());
            }
            if !hwnd.is_null() {
                ShowCursor(0);
            }
            Self(hwnd)
        }
    }
    pub fn park(&self, (x, y): Point) {
        if !self.0.is_null() {
            unsafe {
                SetWindowPos(
                    self.0,
                    HWND_TOPMOST,
                    x,
                    y,
                    1,
                    1,
                    SWP_NOACTIVATE | SWP_SHOWWINDOW,
                );
            }
        }
    }
    pub fn reveal(&self) {
        if !self.0.is_null() {
            unsafe {
                ShowWindow(self.0, SW_HIDE);
            }
        }
    }
}
impl Drop for Window {
    fn drop(&mut self) {
        if !self.0.is_null() {
            unsafe {
                DestroyWindow(self.0);
                ShowCursor(1);
            }
        }
    }
}

// Playback can migrate between async workers. Keep all HWND operations on
// one thread and never attach its input queue to the user's applications.
pub(super) struct Parked {
    cancel: Arc<OwnedHandle>,
    done: mpsc::Receiver<()>,
}
impl Parked {
    pub fn start() -> Option<Self> {
        let event = unsafe { CreateEventW(null(), 1, 0, null()) };
        if event.is_null() {
            return None;
        }
        let cancel = Arc::new(unsafe { OwnedHandle::from_raw_handle(event) });
        let signal = cancel.clone();
        let (tx, done) = mpsc::channel();
        std::thread::Builder::new()
            .spawn(move || {
                let window = Window::new();
                let event = signal.as_raw_handle();
                let Some(point) = cursor() else { return };
                if unsafe { WaitForSingleObject(event, 0) } != WAIT_TIMEOUT {
                    return;
                }
                window.park(point);
                let mut msg = MSG::default();
                loop {
                    match unsafe { MsgWaitForMultipleObjects(1, &event, 0, 100, QS_ALLINPUT) } {
                        WAIT_OBJECT_0 => break,
                        WAIT_TIMEOUT => (),
                        code if code == WAIT_OBJECT_0 + 1 => unsafe {
                            while PeekMessageW(&mut msg, null_mut(), 0, 0, PM_REMOVE) != 0 {
                                DispatchMessageW(&msg);
                            }
                        },
                        _ => break,
                    }
                    // Never follow or constrain an independently moved client mouse.
                    if cursor() != Some(point) {
                        break;
                    }
                }
                drop(window);
                let _ = tx.send(());
            })
            .ok()?;
        Some(Self { cancel, done })
    }
    fn cancel(&self) {
        unsafe {
            SetEvent(self.cancel.as_raw_handle());
        }
    }
    pub fn reveal(self) -> bool {
        self.cancel();
        removed(&self.done, Duration::from_millis(100))
    }
}

// Disconnection also means the thread finished (e.g. a local mouse moved).
// A timeout is not an acknowledgement. Never click through a pending window.
fn removed(done: &mpsc::Receiver<()>, timeout: Duration) -> bool {
    !matches!(
        done.recv_timeout(timeout),
        Err(mpsc::RecvTimeoutError::Timeout)
    )
}

#[test]
fn delayed_teardown_is_not_permission_to_inject() {
    let (tx, rx) = mpsc::channel();
    assert!(!removed(&rx, Duration::ZERO));
    tx.send(()).unwrap();
    assert!(removed(&rx, Duration::ZERO));
    drop(tx);
    assert!(removed(&rx, Duration::ZERO));
}
impl Drop for Parked {
    fn drop(&mut self) {
        self.cancel();
    }
}
