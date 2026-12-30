use anyhow::{Result, ensure};
use std::{
    fs, io,
    path::{Path, PathBuf},
    ptr::null_mut,
};
use windows_sys::{
    Win32::{System::Registry::*, UI::WindowsAndMessaging::*},
    w,
};
#[derive(PartialEq, Clone, Copy)]
pub enum Choice {
    Cancel,
    Keep,
    All,
}
fn delete_known(dir: &Path, names: &[&str]) -> io::Result<()> {
    if !dir.try_exists()? {
        return Ok(());
    }
    use std::os::windows::fs::MetadataExt;
    if dir.symlink_metadata()?.file_attributes() & 0x400 != 0 {
        return Err(io::Error::other("Ссылка вместо каталога"));
    }
    for name in names {
        let p = dir.join(name);
        if p.try_exists()? {
            fs::remove_file(p)?
        }
    }
    if fs::read_dir(dir)?.next().is_none() {
        fs::remove_dir(dir)?
    }
    Ok(())
}
pub fn cleanup(public: &Path, private: &Path, choice: Choice) -> io::Result<()> {
    if choice == Choice::Cancel {
        return Ok(());
    }
    delete_known(
        private,
        &["identity.dat", "trust.dat", "identity.tmp", "trust.tmp"],
    )?;
    if choice == Choice::All {
        delete_known(
            public,
            &[
                "settings.json",
                "settings.tmp",
                "presets.json",
                "presets.tmp",
            ],
        )?;
    }
    Ok(())
}
pub fn installed() -> Option<PathBuf> {
    let base = PathBuf::from(std::env::var_os("LOCALAPPDATA")?).join(crate::channel::ID);
    (base.join("Update.exe").is_file()
        && std::env::current_exe().ok()?.parent()? == base.join("current"))
    .then_some(base)
}
pub fn register() -> Result<()> {
    if installed().is_none() {
        return Ok(());
    }
    let sub: Vec<_> = format!(
        "Software\\Microsoft\\Windows\\CurrentVersion\\Uninstall\\{}\0",
        crate::channel::ID
    )
    .encode_utf16()
    .collect();
    let cmd: Vec<_> = format!("\"{}\" --remove\0", std::env::current_exe()?.display())
        .encode_utf16()
        .collect();
    // Keep the noninteractive command managed by Velopack.
    let rc = unsafe {
        RegSetKeyValueW(
            HKEY_CURRENT_USER,
            sub.as_ptr(),
            w!("UninstallString"),
            REG_SZ,
            cmd.as_ptr().cast(),
            (cmd.len() * 2) as u32,
        )
    };
    ensure!(rc == 0, "Не удалось добавить диалог удаления");
    Ok(())
}
pub fn interactive() -> Result<()> {
    let root = installed().ok_or_else(|| anyhow::anyhow!("Установка не найдена"))?;
    let answer = unsafe {
        MessageBoxW(
            null_mut(),
            w!(
                "Сохранить настройки и пресеты?\n\nДа — сохранить настройки и пресеты.\nНет — удалить все данные Switchly.\nОтмена — оставить приложение.\n\nПри удалении ключи и доверие будут удалены в обоих случаях."
            ),
            if crate::channel::DEVELOP {
                w!("Удалить SwitchlyDev")
            } else {
                w!("Удалить Switchly")
            },
            MB_YESNOCANCEL | MB_DEFBUTTON3 | MB_ICONQUESTION,
        )
    };
    if !matches!(answer, IDYES | IDNO) {
        return Ok(());
    }
    let tray = unsafe { FindWindowW(crate::channel::TRAY, crate::channel::TRAY) };
    if !tray.is_null() {
        unsafe {
            PostMessageW(tray, WM_APP + 15, 0, 0);
        }
        for _ in 0..100 {
            if unsafe { IsWindow(tray) } == 0 {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(50));
        }
        ensure!(
            unsafe { IsWindow(tray) } == 0,
            "Закройте Switchly перед удалением"
        );
    }
    // Report file errors while the user can still see this process.
    let choice = if answer == IDNO {
        Choice::All
    } else {
        Choice::Keep
    };
    cleanup(&root.parent().unwrap().join(crate::channel::data_dir()),&root.join("data"),choice)
 .map_err(|e|anyhow::anyhow!("Не удалось очистить данные, удаление остановлено. Закройте файлы и повторите попытку. {e}"))?;
    std::process::Command::new(root.join("Update.exe"))
        .args(["uninstall", "--silent"])
        .spawn()?;
    Ok(())
}
