use std::ptr::{null, null_mut};
use switchly_rules::display::{Display, Rect};
use windows_sys::Win32::{Foundation::RECT, Graphics::Gdi::*, UI::HiDpi::*};

mod inventory;
pub mod owner;
mod scheme;
pub use inventory::{Active, Inventory, Presence, inventory};
pub use scheme::guest_probe;

pub fn enumerate() -> Vec<Display> {
    let mut out = Vec::<Display>::new();
    // The callback runs synchronously on this thread. Restore its previous DPI context.
    unsafe {
        let old = SetThreadDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
        let ok = EnumDisplayMonitors(
            null_mut(),
            null(),
            Some(collect),
            (&mut out as *mut Vec<Display>) as isize,
        );
        if !old.is_null() {
            SetThreadDpiAwarenessContext(old);
        }
        if ok == 0 {
            out.clear()
        }
    }
    out.sort_by_key(|d| d.number);
    out
}
fn wide(s: &[u16]) -> String {
    String::from_utf16_lossy(s.split(|c| *c == 0).next().unwrap_or_default())
}

unsafe extern "system" fn collect(m: HMONITOR, _: HDC, _: *mut RECT, arg: isize) -> i32 {
    // The caller owns the Vec until EnumDisplayMonitors returns. All buffers are sized for the W variants.
    unsafe {
        let out = &mut *(arg as *mut Vec<Display>);
        let mut info = MONITORINFOEXW::default();
        info.monitorInfo.cbSize = size_of::<MONITORINFOEXW>() as u32;
        if GetMonitorInfoW(m, &mut info.monitorInfo) == 0 {
            return 1;
        }
        let name = info.szDevice.as_ptr();
        let mut mode = DEVMODEW {
            dmSize: size_of::<DEVMODEW>() as u16,
            ..Default::default()
        };
        if EnumDisplaySettingsW(name, ENUM_CURRENT_SETTINGS, &mut mode) == 0 {
            return 1;
        }
        let mut device = DISPLAY_DEVICEW {
            cb: size_of::<DISPLAY_DEVICEW>() as u32,
            ..Default::default()
        };
        let display = wide(&info.szDevice);
        let path = if EnumDisplayDevicesW(name, 0, &mut device, 1) != 0 {
            wide(&device.DeviceID)
        } else {
            String::new()
        };
        let Some(id) = stable_id(&path) else { return 1 };
        let mut dpi = 96;
        let mut y = 96;
        if GetDpiForMonitor(m, MDT_EFFECTIVE_DPI, &mut dpi, &mut y) != 0 {
            dpi = 96
        }
        let r = info.monitorInfo.rcMonitor;
        out.push(Display {
            id,
            number: display
                .trim_start_matches(|c: char| !c.is_ascii_digit())
                .parse()
                .unwrap_or(out.len() as u32 + 1),
            rect: Rect {
                x: r.left,
                y: r.top,
                w: r.right - r.left,
                h: r.bottom - r.top,
            },
            rotation: mode.Anonymous1.Anonymous2.dmDisplayOrientation,
            dpi,
        });
    }
    1
}
fn stable_id(path: &str) -> Option<String> {
    if path.is_empty() {
        return None;
    }
    let hash = ring::digest::digest(&ring::digest::SHA256, path.as_bytes());
    Some(hash.as_ref().iter().map(|b| format!("{b:02x}")).collect())
}
#[test]
fn windows_slot_is_not_an_identity() {
    assert_eq!(stable_id(""), None);
    assert_ne!(stable_id("hardware-a"), stable_id("hardware-b"));
}

pub fn identify(codes: Vec<(String, String)>) {
    use std::sync::atomic::{AtomicU64, Ordering};
    use std::time::{Duration, Instant};
    use windows_sys::{Win32::UI::WindowsAndMessaging::*, w};
    static GENERATION: AtomicU64 = AtomicU64::new(0);
    let generation = GENERATION.fetch_add(1, Ordering::SeqCst) + 1;
    // Each window lives on this message-pump thread. Never activate it or intercept clicks.
    std::thread::spawn(move || unsafe {
        SetThreadDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
        let mut labels = vec![];
        for d in enumerate() {
            let Some((_, code)) = codes
                .iter()
                .find(|(id, c)| *id == d.id && switchly_rules::wire::label(c))
            else {
                continue;
            };
            let title: Vec<_> = code.encode_utf16().chain([0]).collect();
            let h = (d.dpi as i32).clamp(72, 320);
            let r = d.rect;
            let win = CreateWindowExW(
                WS_EX_TOPMOST
                    | WS_EX_TOOLWINDOW
                    | WS_EX_NOACTIVATE
                    | WS_EX_TRANSPARENT
                    | WS_EX_LAYERED,
                w!("STATIC"),
                title.as_ptr(),
                WS_POPUP | 1 | 0x200,
                r.x + (r.w - h * 2) / 2,
                r.y + (r.h - h) / 2,
                h * 2,
                h,
                null_mut(),
                null_mut(),
                null_mut(),
                null(),
            );
            if win.is_null() {
                continue;
            }
            let font = CreateFontW(
                h * 2 / 3,
                0,
                0,
                0,
                700,
                0,
                0,
                0,
                1,
                0,
                0,
                5,
                0,
                w!("Segoe UI"),
            );
            SendMessageW(win, WM_SETFONT, font as usize, 1);
            SetLayeredWindowAttributes(win, 0, 235, LWA_ALPHA);
            ShowWindow(win, SW_SHOWNOACTIVATE);
            labels.push((win, font));
        }
        let start = Instant::now();
        while start.elapsed() < Duration::from_secs(6)
            && generation == GENERATION.load(Ordering::SeqCst)
        {
            let mut msg = MSG::default();
            while PeekMessageW(&mut msg, null_mut(), 0, 0, PM_REMOVE) != 0 {
                DispatchMessageW(&msg);
            }
            std::thread::sleep(Duration::from_millis(25));
        }
        for (win, font) in labels {
            DestroyWindow(win);
            DeleteObject(font);
        }
    });
}
