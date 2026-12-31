//! Guest only. No test interface is linked into Switchly.exe.
use switchly::monitors as config;
mod control;
mod game;
mod picker;
mod session;
#[cfg(test)]
mod session_tests {
    #[test]
    fn require_known_session_level_and_flag() {
        use switchly::host_session::locked;
        assert_eq!(locked(1, 0), Some(true));
        assert_eq!(locked(1, 1), Some(false));
        assert_eq!(locked(1, -1), None);
        assert_eq!(locked(1, 2), None);
        assert_eq!(locked(2, 0), None);
    }
}
use anyhow::{Result, ensure};
use arboard::{Clipboard, ImageData};
use std::{fs::OpenOptions, io::BufReader, os::windows::fs::OpenOptionsExt, path::Path};
#[allow(dead_code)]
#[path = "service_fixture.rs"]
mod service;
use switchly::{
    book, clipboard, diagnostics, discovery, display_control, hooks, host_session, monitors, pair,
    security, store, transport,
};
use windows_sys::Win32::{
    Foundation::POINT,
    System::DataExchange::GetClipboardSequenceNumber,
    UI::{
        Input::KeyboardAndMouse::GetAsyncKeyState,
        WindowsAndMessaging::{GetCursorPos, GetSystemMetrics, SM_CXSCREEN, SetCursorPos},
    },
};

const PIXELS: [u8; 8] = [200, 50, 30, 255, 10, 90, 255, 255];
const MARK: &str = "Switchly 🖱\r\nПривет 世界 ";
static DESKTOP: std::sync::OnceLock<serde_json::Value> = std::sync::OnceLock::new();
static CCD: std::sync::OnceLock<&str> = std::sync::OnceLock::new();

fn run_bounded(
    command: &mut std::process::Command,
    limit: std::time::Duration,
) -> Result<Option<std::process::ExitStatus>> {
    let mut process = command.spawn()?;
    let start = std::time::Instant::now();
    loop {
        if let Some(status) = process.try_wait()? {
            return Ok(Some(status));
        }
        if start.elapsed() >= limit {
            process.kill()?;
            process.wait()?;
            return Ok(None);
        }
        std::thread::sleep(std::time::Duration::from_millis(50));
    }
}

fn desktop() -> Result<serde_json::Value> {
    use std::{fs, process::Command, time::Duration};
    let setup = ('D'..='J')
        .map(|c| std::path::PathBuf::from(format!(r"{c}:\SWSETUP.EXE")))
        .find(|path| path.is_file())
        .ok_or_else(|| anyhow::anyhow!("setup missing"))?;
    let root = std::path::PathBuf::from(std::env::var("LOCALAPPDATA")?).join("Switchly");
    ensure!(!root.exists());
    let package = switchly::discovery::fingerprint(&fs::read(&setup)?);
    let status = run_bounded(
        Command::new(&setup).arg("--silent"),
        Duration::from_secs(100),
    )?;
    let exe = root.join("current/switchly.exe");
    let installed =
        status.is_some_and(|s| s.success()) && exe.is_file() && root.join("Update.exe").is_file();
    let mut result = serde_json::json!({"setup":package,"installed":installed,
        "restored":false,"setup_timeout":status.is_none(),"clean":false,"hash":""});
    if !installed {
        return Ok(result);
    }
    result["hash"] = switchly::discovery::fingerprint(&fs::read(&exe)?).into();
    let smoke = || -> Result<serde_json::Value> {
        let file = exe.with_extension("smoke");
        let before = fs::read_to_string(&file).unwrap_or_default().len();
        let status = run_bounded(Command::new(&exe).arg("--smoke"), Duration::from_secs(70))?;
        let trace = fs::read_to_string(&file).unwrap_or_default();
        let steps = trace
            .get(before..)
            .unwrap_or("")
            .split_whitespace()
            .collect::<Vec<_>>();
        let restored = status.is_some_and(|s| s.success())
            && steps
                == [
                    "opening", "web", "ready", "sync", "painted", "show", "shown", "restored",
                ];
        Ok(
            serde_json::json!({"restored":restored,"steps":steps.len(),"exit":status.and_then(|s|s.code()),"timed_out":status.is_none()}),
        )
    };
    result["baseline"] = smoke()?;
    result["clean"] = result["baseline"]["restored"].clone();
    result["restored"] = result["clean"].clone();
    let cd = setup.parent().unwrap();
    if result["clean"] == false && cd.join("MESA.DLL").is_file() {
        // App-local deployment on the throwaway guest only, after the unmodified smoke run.
        for (src, dst) in [
            ("MESA.DLL", "opengl32.dll"),
            ("GALLIUM.DLL", "libgallium_wgl.dll"),
        ] {
            let target = exe.with_file_name(dst);
            ensure!(!target.exists());
            fs::copy(cd.join(src), target)?;
        }
        result["mesa"] = smoke()?;
        result["restored"] = result["mesa"]["restored"].clone();
        if result["restored"] == false {
            let runtime = run_bounded(
                Command::new(cd.join("WEBVIEW.EXE")).args(["/silent", "/install"]),
                Duration::from_secs(210),
            )?;
            result["webview_exit"] = runtime.and_then(|s| s.code()).into();
            result["webview_timeout"] = runtime.is_none().into();
            result["mesa_webview"] = smoke()?;
            result["restored"] = result["mesa_webview"]["restored"].clone();
        }
    }
    if result["restored"] == true {
        // Only the disposable guest runs this trusted fixture against its own new installation.
        let script = include_str!("../../../scripts/installation-test.ps1");
        let mut test = Command::new("powershell.exe");
        test.args(["-NoLogo", "-NonInteractive", "-NoProfile", "-Command"])
            .arg(format!("& {{\n{script}\n}} -Guest"))
            .env("SW_TEST_SETUP", &setup)
            .env("SW_TEST_HASH", result["hash"].as_str().unwrap())
            .env(
                "SW_TEST_MESA",
                if result["clean"] == false {
                    "yes"
                } else {
                    "no"
                },
            );
        let outcome = run_bounded(&mut test, Duration::from_secs(420))?;
        result["lifecycle"] = outcome.is_some_and(|status| status.success()).into();
    }
    Ok(result)
}
static WINDOW_PID: std::sync::OnceLock<u32> = std::sync::OnceLock::new();

fn app_window() -> Option<(
    windows_sys::Win32::Foundation::HWND,
    windows_sys::Win32::Foundation::RECT,
)> {
    use windows_sys::{Win32::UI::WindowsAndMessaging::*, w};
    let expected = *WINDOW_PID.get()?;
    let mut pid = 0;
    let mut rect = Default::default();
    // Only observe the top-level window of the installed process launched by this guest.
    unsafe {
        let hwnd = FindWindowW(std::ptr::null(), w!("Switchly"));
        GetWindowThreadProcessId(hwnd, &mut pid);
        (pid == expected && IsWindowVisible(hwnd) != 0 && GetWindowRect(hwnd, &mut rect) != 0)
            .then_some((hwnd, rect))
    }
}

// Isolated English Windows guests only. Report booleans, never the contents of the edit box.
static HOVER: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
static CLICKED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
static SHIFTED: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
fn input_probe(anchor: bool) {
    use std::{ptr::null_mut, sync::atomic::Ordering};
    use windows_sys::{
        Win32::UI::{Input::KeyboardAndMouse::*, WindowsAndMessaging::*},
        w,
    };
    unsafe {
        let hwnd = CreateWindowExW(
            WS_EX_TOPMOST,
            w!("EDIT"),
            w!(""),
            WS_POPUP | WS_VISIBLE | ES_MULTILINE as u32,
            if anchor {
                GetSystemMetrics(SM_CXSCREEN) / 2 - 100
            } else {
                0
            },
            if anchor {
                GetSystemMetrics(SM_CYSCREEN) / 2 - 100
            } else {
                100
            },
            350,
            250,
            null_mut(),
            null_mut(),
            null_mut(),
            std::ptr::null(),
        );
        assert!(!hwnd.is_null());
        let mut msg = MSG::default();
        while GetMessageW(&mut msg, null_mut(), 0, 0) > 0 {
            if msg.hwnd == hwnd {
                match msg.message {
                    WM_LBUTTONDOWN => CLICKED.store(true, Ordering::Relaxed),
                    WM_MOUSEMOVE => {
                        TrackMouseEvent(&mut TRACKMOUSEEVENT {
                            cbSize: size_of::<TRACKMOUSEEVENT>() as u32,
                            dwFlags: TME_HOVER,
                            hwndTrack: hwnd,
                            dwHoverTime: 120,
                        });
                    }
                    0x02A1 => HOVER.store(true, Ordering::Relaxed), // WM_MOUSEHOVER
                    WM_CHAR if msg.wParam == b'>' as usize => {
                        SHIFTED.fetch_add(1, Ordering::Relaxed);
                    }
                    _ => {}
                }
            }
            TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
    }
}
fn lab_driver() -> std::io::Result<display_control::Worker> {
    display_control::Worker::native()
}
fn fixture(cmd: &str, param: &str) -> Result<()> {
    match cmd {
        "session" => session::start(),
        "manual_lock" => session::manual()?,
        "idle_lock" => session::idle()?,
        "game" => game::start(param)?,
        "menu" => game::stop()?,
        "reset_click" => CLICKED.store(false, std::sync::atomic::Ordering::Relaxed),
        "config" => {
            let status = config::guest_probe().err().unwrap_or("verified");
            ensure!(CCD.set(status).is_ok());
        }
        "pick" => picker::open(),
        "pick_ok" | "pick_cancel" => picker::close(cmd == "pick_ok")?,
        "probe" | "anchor_probe" => {
            let anchor = cmd == "anchor_probe";
            std::thread::spawn(move || input_probe(anchor));
        }
        "window" => {
            ensure!(DESKTOP.get().is_some_and(|r| r["restored"] == true));
            let exe = std::path::PathBuf::from(std::env::var("LOCALAPPDATA")?)
                .join("Switchly/current/switchly.exe");
            let app = std::process::Command::new(exe).spawn()?;
            ensure!(WINDOW_PID.set(app.id()).is_ok());
        }
        "position" => {
            use windows_sys::Win32::UI::WindowsAndMessaging::*;
            let (handle, _) = app_window().ok_or_else(|| anyhow::anyhow!("window missing"))?;
            unsafe {
                ensure!(
                    SetWindowPos(handle, HWND_TOP, 12, 16, 0, 0, SWP_NOSIZE | SWP_SHOWWINDOW) != 0
                );
                SetForegroundWindow(handle);
            }
        }
        "point" => {
            use windows_sys::Win32::UI::WindowsAndMessaging::*;
            let (handle, r) = app_window().ok_or_else(|| anyhow::anyhow!("window missing"))?;
            let (x, y) = match param {
                "header" => (135, 12),
                "logo" => (37, 41),
                "role" => (437, 41),
                _ => anyhow::bail!("unknown point"),
            };
            let point = POINT {
                x: r.left + x,
                y: r.top + y,
            };
            unsafe {
                ensure!(SetCursorPos(point.x, point.y) != 0);
                ensure!(GetAncestor(WindowFromPoint(point), GA_ROOT) == handle);
            }
        }
        "desktop" => {
            ensure!(DESKTOP.set(desktop()?).is_ok());
        }
        "text" => Clipboard::new()?.set_text(format!("{MARK}{}", param.parse::<u8>()?))?,
        "image" => {
            let mut pixels = PIXELS;
            pixels[0] = if param.is_empty() { 1 } else { param.parse()? };
            Clipboard::new()?.set_image(ImageData {
                width: 2,
                height: 1,
                bytes: pixels.as_slice().into(),
            })?
        }
        "folder" => Clipboard::new()?
            .set()
            .file_list(&[std::env::current_dir()?])?,
        "file" => Clipboard::new()?
            .set()
            .file_list(&[Path::new("probe.exe").canonicalize()?.as_path()])?,
        "edge" => unsafe { ensure!(SetCursorPos(GetSystemMetrics(SM_CXSCREEN) - 1, 220) != 0) },
        "displace" => unsafe {
            let mut point = POINT::default();
            ensure!(GetCursorPos(&mut point) != 0 && SetCursorPos(0, point.y) != 0);
        },
        "center" => unsafe { ensure!(SetCursorPos(400, 300) != 0) },
        _ => anyhow::bail!("unknown fixture"),
    }
    Ok(())
}
fn observe(state: &mut serde_json::Value) {
    state["game"] = game::status();
    state["picker"] = picker::status().into();
    if let Some(status) = CCD.get() {
        state["ccd"] = (*status).into();
    }
    if session::observing() {
        state["locked"] = session::current().into();
        if state["locked"] == false {
            session::timer(state);
        }
        let mut point = POINT::default();
        if state["locked"] == false && unsafe { GetCursorPos(&mut point) } != 0 {
            state["x"] = point.x.into();
            state["y"] = point.y.into();
        }
        return;
    }
    if let Some(desktop) = DESKTOP.get() {
        state["desktop"] = desktop.clone();
    }
    let content = Clipboard::new().ok().and_then(|mut cb| {
        if let Ok(s) = cb.get_text() {
            return s.strip_prefix(MARK)?.parse::<i32>().ok();
        }
        let img = cb.get_image().ok()?;
        (img.width == 2 && img.height == 1 && img.bytes.get(1..) == Some(&PIXELS[1..]))
            .then(|| -i32::from(img.bytes[0]))
    });
    state["content"] = content.into();
    // The lab runs only on an isolated test guest with synthetic data.
    unsafe {
        use windows_sys::{
            Win32::UI::WindowsAndMessaging::{
                CURSOR_SHOWING, CURSORINFO, FindWindowW, GetCursorInfo, IsWindowVisible,
            },
            w,
        };
        let label = FindWindowW(w!("STATIC"), w!("B1"));
        state["label"] = (!label.is_null() && IsWindowVisible(label) != 0).into();
        let mut p = POINT::default();
        GetCursorPos(&mut p);
        let mut info = CURSORINFO {
            cbSize: size_of::<CURSORINFO>() as u32,
            ..Default::default()
        };
        assert_ne!(GetCursorInfo(&mut info), 0);
        state["shown"] = (info.flags & CURSOR_SHOWING != 0 && !info.hCursor.is_null()).into();
        state["x"] = p.x.into();
        state["y"] = p.y.into();
        if let Some((_, r)) = app_window() {
            state["window"] = serde_json::json!([r.left, r.top]);
        }
        state["sequence"] = GetClipboardSequenceNumber().into();
        state["hover"] = HOVER.load(std::sync::atomic::Ordering::Relaxed).into();
        state["clicked"] = CLICKED.load(std::sync::atomic::Ordering::Relaxed).into();
        state["shifted"] = SHIFTED.load(std::sync::atomic::Ordering::Relaxed).into();
        for (key, vk) in [("dot", 0xbe), ("f8", 0x77), ("shift", 16), ("button", 1)] {
            state[key] = (GetAsyncKeyState(vk) < 0).into();
        }
    }
}
fn main() -> Result<()> {
    if std::env::args().nth(1).as_deref() == Some(config::owner::FLAG) {
        return config::owner::run();
    }
    ensure!(std::env::args().nth(1).as_deref() == Some("--guest"));
    let name = std::env::var("COMPUTERNAME")?;
    ensure!(matches!(name.as_str(), "SWPAIR10" | "SWPAIR11") && Path::new(r"C:\pair.cmd").exists());
    let port = OpenOptions::new()
        .share_mode(0)
        .read(true)
        .write(true)
        .open(r"\\.\COM1")?;
    control::run(
        BufReader::with_capacity(1, port.try_clone()?),
        port,
        &name[6..],
    )
}

#[test]
fn stalled_smoke_is_reaped() -> Result<()> {
    use std::{process::Command, time::Duration};
    // Only the isolated child runs the artificial delay.
    if std::env::var_os("SWITCHLY_TEST_DELAY").is_some() {
        std::thread::sleep(Duration::from_secs(20));
        return Ok(());
    }
    let mut child = Command::new(std::env::current_exe()?);
    child
        .args(["--exact", "stalled_smoke_is_reaped"])
        .env("SWITCHLY_TEST_DELAY", "1");
    ensure!(run_bounded(&mut child, Duration::from_millis(150))?.is_none());
    Ok(())
}
