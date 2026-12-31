#![windows_subsystem = "windows"]
mod desktop;
mod tray;
use eframe::egui;
use std::ptr::{null, null_mut};
use switchly::store::Store;
use windows_sys::Win32::{
    Foundation::*, System::Threading::CreateMutexW, UI::WindowsAndMessaging::*,
};
fn run() -> anyhow::Result<()> {
    if std::env::args().any(|a| a == "--remove") {
        return switchly::remove::interactive();
    }
    switchly::remove::register()?;
    let mutex: Vec<u16> = "Local\\Switchly.Desktop\0".encode_utf16().collect();
    // Keep the process handle open for the lifetime of this single instance.
    unsafe {
        let lock = CreateMutexW(null(), 0, mutex.as_ptr());
        anyhow::ensure!(!lock.is_null(), "Не удалось открыть Switchly");
        if GetLastError() == ERROR_ALREADY_EXISTS {
            return Ok(());
        }
    }
    let store = if smoke() {
        let temp = std::env::current_exe()?
            .parent()
            .unwrap()
            .join(format!("smoke-{}", std::process::id()));
        Store::open(temp.join("settings"), temp.join("credentials"))?
    } else {
        Store::local()?
    };
    if std::env::args().any(|a| a == "--login")
        && store
            .load::<switchly::service::Settings>("settings.json")?
            .launch(true)
            .is_none()
    {
        return Ok(());
    }
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_icon(eframe::icon_data::from_png_bytes(include_bytes!(
                "../assets/Switchly.png"
            ))?)
            .with_decorations(false)
            .with_inner_size([1148., 676.])
            .with_min_inner_size([1030., 555.]),
        ..Default::default()
    };
    eframe::run_native(
        switchly::channel::ID,
        options,
        Box::new(move |cc| Ok(Box::new(desktop::Desktop::open(cc, store)?))),
    )
    .map_err(|e| anyhow::anyhow!("{e}"))
}
fn smoke() -> bool {
    std::env::args().any(|a| a == "--smoke")
}
fn main() {
    if std::env::args_os().nth(1).as_deref()
        == Some(std::ffi::OsStr::new(switchly::monitors::owner::FLAG))
    {
        if switchly::monitors::owner::run().is_err() {
            std::process::exit(1);
        }
        return;
    }
    velopack::VelopackApp::build()
        .on_before_uninstall_fast_callback(|_| {
            if switchly::remove::installed().is_some() {
                let _ = tray::startup(false);
            }
        })
        .set_auto_apply_on_startup(false)
        .run();
    if let Err(error) = run() {
        if smoke() {
            std::process::exit(2)
        }
        let message: Vec<_> = format!("{error}\0").encode_utf16().collect();
        unsafe {
            MessageBoxW(
                null_mut(),
                message.as_ptr(),
                windows_sys::w!("Switchly"),
                MB_ICONERROR,
            );
        }
    }
}
