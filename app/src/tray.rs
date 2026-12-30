use anyhow::{Result, ensure};
use eframe::egui;
use std::{
    cell::RefCell,
    ptr::{null, null_mut},
};
use switchly::book::Book;
use windows_sys::{
    Win32::{
        Foundation::*,
        System::{LibraryLoader::GetModuleHandleW, Registry::*},
        UI::{Shell::*, WindowsAndMessaging::*},
    },
    w,
};

pub fn startup(on: bool) -> Result<()> {
    let path = w!("Software\\Microsoft\\Windows\\CurrentVersion\\Run");
    let name = if switchly::channel::DEVELOP {
        w!("SwitchlyDev")
    } else {
        w!("Switchly")
    };
    // Only this application's current-user value is changed on an explicit settings change.
    let result = if on {
        let value: Vec<_> = format!("\"{}\" --login\0", std::env::current_exe()?.display())
            .encode_utf16()
            .collect();
        unsafe {
            RegSetKeyValueW(
                HKEY_CURRENT_USER,
                path,
                name,
                REG_SZ,
                value.as_ptr().cast(),
                (value.len() * 2) as u32,
            )
        }
    } else {
        unsafe { RegDeleteKeyValueW(HKEY_CURRENT_USER, path, name) }
    };
    ensure!(
        result == 0 || (!on && result == ERROR_FILE_NOT_FOUND),
        "Не удалось изменить автозапуск ({result})"
    );
    Ok(())
}
pub enum Event {
    Open,
    Menu,
    Exit,
    Run,
    Select(usize),
    Power(bool),
}
thread_local! {
 static EVENTS: RefCell<Vec<Event>>=const{RefCell::new(Vec::new())};
 static CONTEXT:RefCell<Option<egui::Context>>=const{RefCell::new(None)};
}
const CALLBACK: u32 = WM_APP + 14;
unsafe extern "system" fn procedure(hwnd: HWND, msg: u32, w: usize, l: isize) -> isize {
    let event = match msg {
        m if m == WM_APP + 15 => Event::Exit,
        WM_TIMER if w == 1 => {
            // Winit skips ordinary invalidation while hidden. Pump one UI update for the tray.
            unsafe {
                let main = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as HWND;
                if !main.is_null() && IsWindowVisible(main) == 0 {
                    PostMessageW(main, WM_PAINT, 0, 0);
                }
            }
            return 0;
        }
        CALLBACK if l as u32 == WM_LBUTTONUP => Event::Open,
        CALLBACK if l as u32 == WM_RBUTTONUP => Event::Menu,
        WM_POWERBROADCAST if w as u32 == PBT_APMSUSPEND => Event::Power(true),
        WM_POWERBROADCAST if matches!(w as u32, PBT_APMRESUMEAUTOMATIC | PBT_APMRESUMESUSPEND) => {
            Event::Power(false)
        }
        WM_HOTKEY => Event::Select(w),
        _ => return unsafe { DefWindowProcW(hwnd, msg, w, l) },
    };
    EVENTS.with(|q| q.borrow_mut().push(event));
    CONTEXT.with(|ctx| {
        if let Some(c) = ctx.borrow().as_ref() {
            c.request_repaint()
        }
    });
    1
}
pub struct Tray {
    count: usize,
    icon: NOTIFYICONDATAW,
}
impl Tray {
    pub fn new(ctx: egui::Context, main: isize) -> Result<Self> {
        // A hidden top-level window receives taskbar, power and global shortcut notifications on the UI thread.
        unsafe {
            let module = GetModuleHandleW(null());
            let class = WNDCLASSW {
                lpfnWndProc: Some(procedure),
                hInstance: module,
                lpszClassName: switchly::channel::TRAY,
                ..Default::default()
            };
            ensure!(RegisterClassW(&class) != 0);
            let win = CreateWindowExW(
                WS_EX_TOOLWINDOW,
                class.lpszClassName,
                switchly::channel::TRAY,
                0,
                0,
                0,
                0,
                0,
                null_mut(),
                null_mut(),
                module,
                null(),
            );
            ensure!(!win.is_null());
            SetWindowLongPtrW(win, GWLP_USERDATA, main);
            ensure!(SetTimer(win, 1, 120, None) != 0);
            let mut icon = NOTIFYICONDATAW {
                cbSize: size_of::<NOTIFYICONDATAW>() as u32,
                hWnd: win,
                uID: 1,
                uCallbackMessage: CALLBACK,
                uFlags: NIF_MESSAGE | NIF_ICON | NIF_TIP,
                // Shared icon resource 1 from assets/Switchly.rc, sized for the tray.
                hIcon: LoadImageW(
                    module,
                    std::ptr::without_provenance(1),
                    IMAGE_ICON,
                    GetSystemMetrics(SM_CXSMICON),
                    GetSystemMetrics(SM_CYSMICON),
                    LR_SHARED,
                ),
                ..Default::default()
            };
            ensure!(
                !icon.hIcon.is_null(),
                "Не удалось загрузить значок Switchly"
            );
            for (u, c) in icon.szTip.iter_mut().zip(
                format!("{} · Pause — вернуть управление", switchly::channel::ID).encode_utf16(),
            ) {
                *u = c
            }
            ensure!(
                Shell_NotifyIconW(NIM_ADD, &icon) != 0,
                "Системный трей недоступен"
            );
            CONTEXT.with(|c| c.replace(Some(ctx)));
            Ok(Self { icon, count: 0 })
        }
    }
    pub fn events(&self) -> Vec<Event> {
        EVENTS.with(|q| q.take())
    }
    pub fn menu(&self, book: &Book, client: bool, running: bool) -> Option<Event> {
        // TrackPopupMenu blocks only the UI. No input hook waits for it.
        unsafe {
            let menu = CreatePopupMenu();
            let add = |n: usize, text: &str, checked: bool| {
                let label: Vec<_> = text.replace('&', "&&").encode_utf16().chain([0]).collect();
                AppendMenuW(
                    menu,
                    MF_STRING | if checked { MF_CHECKED } else { 0 },
                    n,
                    label.as_ptr(),
                );
            };
            add(1, &format!("Открыть {}", switchly::channel::ID), false);
            add(
                2,
                if running {
                    "Остановить"
                } else {
                    "Запустить"
                },
                false,
            );
            if !client {
                for (i, p) in book.presets.iter().enumerate() {
                    add(
                        100 + i,
                        &format!("{}\t{}", p.name, p.keys.join("+")),
                        Some(&p.id) == book.active.as_ref(),
                    );
                }
            }
            add(3, "Выход", false);
            let mut pt = POINT::default();
            GetCursorPos(&mut pt);
            SetForegroundWindow(self.icon.hWnd);
            let choice = TrackPopupMenu(
                menu,
                TPM_RETURNCMD | TPM_RIGHTBUTTON,
                pt.x,
                pt.y,
                0,
                self.icon.hWnd,
                null(),
            );
            DestroyMenu(menu);
            match choice {
                1 => Some(Event::Open),
                2 => Some(Event::Run),
                3 => Some(Event::Exit),
                n if n >= 100 => Some(Event::Select(n as usize - 100)),
                _ => None,
            }
        }
    }
}
impl Drop for Tray {
    fn drop(&mut self) {
        CONTEXT.with(|c| c.take());
        unsafe {
            Shell_NotifyIconW(NIM_DELETE, &self.icon);
            DestroyWindow(self.icon.hWnd);
        }
    }
}
impl Tray {
    pub fn shortcuts(&mut self, book: &Book, client: bool) -> Result<()> {
        use windows_sys::Win32::UI::Input::KeyboardAndMouse::*;
        let hwnd = self.icon.hWnd;
        // These registrations are owned by the tray HWND; destruction releases them as well.
        for id in 0..self.count {
            unsafe {
                UnregisterHotKey(hwnd, id as i32);
            }
        }
        self.count = 0;
        if client {
            return Ok(());
        }
        let mut conflicts = vec![];
        for (i, p) in book.presets.iter().enumerate() {
            if let Some((mods, key)) = switchly::book::hotkey(&p.keys)? {
                if unsafe { RegisterHotKey(hwnd, i as i32, mods | MOD_NOREPEAT, key) } == 0 {
                    conflicts.push(p.keys.join("+"));
                    continue;
                }
                self.count = i + 1;
            }
        }
        ensure!(
            conflicts.is_empty(),
            "Занято в Windows: {}",
            conflicts.join(", ")
        );
        Ok(())
    }
}
