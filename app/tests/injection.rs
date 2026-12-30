use switchly::inject::*;
use switchly_rules::input::*;
use windows_sys::Win32::UI::Input::KeyboardAndMouse::*;
#[test]
fn physical_scan_codes_and_buttons() {
    let k = encode(Action::Press(Control::Key(29, true), false)).unwrap();
    unsafe {
        assert_eq!(
            k.Anonymous.ki.dwFlags,
            KEYEVENTF_EXTENDEDKEY | KEYEVENTF_KEYUP | KEYEVENTF_SCANCODE
        );
        assert_eq!(k.Anonymous.ki.wVk, 0)
    }
    assert!(encode(Action::Press(Control::Button(5), true)).is_none());
    for i in 0..5 {
        for down in [false, true] {
            assert!(encode(Action::Press(Control::Button(i), down)).is_some())
        }
    }
    let wheel = encode(Action::Scroll(-120, true)).unwrap();
    unsafe {
        assert_eq!(wheel.Anonymous.mi.dwFlags, MOUSEEVENTF_HWHEEL);
        assert_eq!(wheel.Anonymous.mi.mouseData as i32, -120);
    }
}

#[test]
fn right_shift_from_old_host_is_not_e0_prefixed() {
    for down in [true, false] {
        let key = encode(Action::Press(Control::Key(0x36, true), down)).unwrap();
        let k = unsafe { key.Anonymous.ki };
        assert_eq!(k.wScan, 0x36);
        assert_eq!(
            k.dwFlags,
            KEYEVENTF_SCANCODE | if down { 0 } else { KEYEVENTF_KEYUP }
        );
    }
}

#[test]
fn windows_mouse_decode() {
    use switchly::hooks::mouse_action;
    use windows_sys::Win32::UI::WindowsAndMessaging::*;
    assert_eq!(
        mouse_action(WM_MOUSEWHEEL, 0xff880000),
        Some(Action::Scroll(-120, false))
    );
    assert_eq!(
        mouse_action(WM_XBUTTONDOWN, 0x20000),
        Some(Action::Press(Control::Button(4), true))
    );
    assert!(mouse_action(WM_MOUSEMOVE, 0).is_none());
}
