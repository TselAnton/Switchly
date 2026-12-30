use switchly_rules::input::{Action, Control, Held};
use windows_sys::Win32::UI::Input::KeyboardAndMouse::*;

pub fn encode(action: Action) -> Option<INPUT> {
    let (dw_flags, data) = match action {
        Action::Press(Control::Key(scan, extended), down) => {
            if !(1..=127).contains(&scan) {
                return None;
            }
            // A 0.1.2 host can mark Right Shift as extended. E0 36
            // is not a standalone Right Shift scan code for SendInput.
            let extended = extended && scan != 0x36;
            return Some(INPUT {
                r#type: INPUT_KEYBOARD,
                Anonymous: INPUT_0 {
                    ki: KEYBDINPUT {
                        wScan: scan,
                        dwFlags: KEYEVENTF_SCANCODE
                            | if extended { KEYEVENTF_EXTENDEDKEY } else { 0 }
                            | if down { 0 } else { KEYEVENTF_KEYUP },
                        ..Default::default()
                    },
                },
            });
        }
        Action::Press(Control::Button(i), down) => {
            let pair = [
                (MOUSEEVENTF_LEFTDOWN, MOUSEEVENTF_LEFTUP),
                (MOUSEEVENTF_RIGHTDOWN, MOUSEEVENTF_RIGHTUP),
                (MOUSEEVENTF_MIDDLEDOWN, MOUSEEVENTF_MIDDLEUP),
                (MOUSEEVENTF_XDOWN, MOUSEEVENTF_XUP),
                (MOUSEEVENTF_XDOWN, MOUSEEVENTF_XUP),
            ]
            .get(i as usize)
            .copied()?;
            (
                if down { pair.0 } else { pair.1 },
                i.saturating_sub(2) as u32,
            )
        }
        Action::Scroll(delta, horizontal) => (
            if horizontal {
                MOUSEEVENTF_HWHEEL
            } else {
                MOUSEEVENTF_WHEEL
            },
            delta as u32,
        ),
    };
    Some(INPUT {
        r#type: INPUT_MOUSE,
        Anonymous: INPUT_0 {
            mi: MOUSEINPUT {
                dwFlags: dw_flags,
                mouseData: data,
                ..Default::default()
            },
        },
    })
}
// Address the centre of the destination pixel on the whole virtual desktop.
// Win32 absolute motion uses 16-bit coordinates, including on monitors left of primary.
fn absolute_move((x, y): (i32, i32), (left, top, w, h): (i32, i32, i32, i32)) -> Option<INPUT> {
    fn axis(pos: i32, origin: i32, span: i32) -> Option<i32> {
        let offset = i64::from(pos) - i64::from(origin);
        (0..i64::from(span))
            .contains(&offset)
            .then(|| ((offset * 65536 + 32768) / i64::from(span)) as i32)
    }
    Some(INPUT {
        r#type: INPUT_MOUSE,
        Anonymous: INPUT_0 {
            mi: MOUSEINPUT {
                dx: axis(x, left, w)?,
                dy: axis(y, top, h)?,
                dwFlags: MOUSEEVENTF_MOVE | MOUSEEVENTF_ABSOLUTE | MOUSEEVENTF_VIRTUALDESK,
                ..Default::default()
            },
        },
    })
}

pub(crate) fn move_pointer(p: (i32, i32)) -> bool {
    use windows_sys::Win32::UI::WindowsAndMessaging::*;
    let desktop = unsafe {
        (
            GetSystemMetrics(SM_XVIRTUALSCREEN),
            GetSystemMetrics(SM_YVIRTUALSCREEN),
            GetSystemMetrics(SM_CXVIRTUALSCREEN),
            GetSystemMetrics(SM_CYVIRTUALSCREEN),
        )
    };
    let Some(input) = absolute_move(p, desktop) else {
        return false;
    };
    unsafe { SendInput(1, &input, size_of::<INPUT>() as i32) == 1 }
}

#[test]
fn virtual_desktop_motion_reaches_each_pixel() {
    let desktop = (-1920, -240, 4480, 1680);
    for x in -1920..2560 {
        let input = absolute_move((x, -240), desktop).unwrap();
        let m = unsafe { input.Anonymous.mi };
        assert_eq!(
            m.dwFlags,
            MOUSEEVENTF_MOVE | MOUSEEVENTF_ABSOLUTE | MOUSEEVENTF_VIRTUALDESK
        );
        assert_eq!(m.dx * 4480 / 65536 - 1920, x);
        assert_eq!(m.dy * 1680 / 65536, 0);
    }
    assert!(absolute_move((2560, 1439), desktop).is_none());
    assert!(absolute_move((1, 1), (0, 0, 0, 0)).is_none());
}

pub fn apply(action: Action) -> bool {
    let Some(input) = encode(action) else {
        return false;
    };
    // INPUT contains just one initialized tagged union, borrowed only for the call.
    unsafe { SendInput(1, &input, size_of::<INPUT>() as i32) == 1 }
}
#[derive(Default)]
pub struct Receiver(Held);
impl Receiver {
    pub fn send(&mut self, a: Action) -> bool {
        if !apply(a) {
            return false;
        }
        self.0.track(a);
        true
    }
    pub fn clear(&mut self) -> bool {
        self.clear_with(apply)
    }
    fn clear_with(&mut self, mut send: impl FnMut(Action) -> bool) -> bool {
        for _ in 0..3 {
            let mut failed = false;
            for up in self.0.release() {
                if !send(up) {
                    failed = true;
                    self.0.track(match up {
                        Action::Press(c, _) => Action::Press(c, true),
                        other => other,
                    })
                }
            }
            if !failed {
                return true;
            }
        }
        false
    }
}
impl Drop for Receiver {
    fn drop(&mut self) {
        let _ = self.clear();
    }
}

#[test]
fn retry_only_failed_releases() {
    let mut receiver = Receiver::default();
    for i in 0..2 {
        receiver.0.track(Action::Press(Control::Button(i), true));
    }
    let mut log = vec![];
    assert!(receiver.clear_with(|action| {
        log.push(action);
        log.len() != 1
    }));
    assert_eq!(
        log,
        [1, 0, 1].map(|i| Action::Press(Control::Button(i), false))
    );
}
