//! Local, typed events only. Never accept raw input packets or arbitrary error text.
use crossbeam_channel::{Receiver, RecvTimeoutError, Sender, bounded, unbounded};
use serde::Serialize;
use std::{
    collections::BTreeSet,
    fs,
    io::{self, Write},
    path::{Path, PathBuf},
    sync::{
        Arc,
        atomic::{AtomicU64, Ordering},
    },
    time::{Duration, SystemTime, UNIX_EPOCH},
};
pub const AGE: u64 = 5 * 86400;
pub const LIMIT: u64 = 20_000_000;
fn now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs()
}
#[derive(Clone, Serialize)]
pub struct Row {
    pub time: String,
    pub message: String,
    pub issue: bool,
}
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum End {
    Manual,
    Timeout,
    Lost,
    Busy,
}
pub enum Area {
    Settings,
    Presets,
    Trust,
}
#[derive(Default)]
pub struct Feed {
    rows: Vec<Row>,
    sent: usize,
}
impl Feed {
    pub fn ready(&mut self) {
        self.sent = 0
    }
    pub fn sync(&mut self, d: &Diagnostics, deliver: impl FnOnce(usize, &[Row]) -> bool) {
        self.rows.extend(d.drain());
        let end = self.rows.len().min(self.sent + 256);
        if end > self.sent && deliver(self.sent, &self.rows[self.sent..end]) {
            self.sent = end
        }
    }
}
pub enum Technical {
    Started,
    RoleStarted,
    RoleStopped,
    SessionFailed,
    OpenFailed,
}
impl Technical {
    fn text(self) -> &'static str {
        match self {
            Self::Started => "Запуск Switchly.",
            Self::RoleStarted => "Роль запущена.",
            Self::RoleStopped => "Роль остановлена.",
            Self::SessionFailed => "Ошибка установления или обработки сеанса.",
            Self::OpenFailed => "Не удалось открыть технические логи.",
        }
    }
}
enum WriteEvent {
    Line(u64, String),
    Finish,
}
#[derive(Clone)]
pub struct Recorder {
    ui: Sender<Row>,
    disk: Sender<WriteEvent>,
    missed: Arc<AtomicU64>,
}
impl Recorder {
    fn record(&self, message: String, issue: bool, visible: bool) {
        let mut t = windows_sys::Win32::Foundation::SYSTEMTIME::default();
        // GetLocalTime writes only to this stack value.
        unsafe { windows_sys::Win32::System::SystemInformation::GetLocalTime(&mut t) }
        let time = format!("{:02}:{:02}:{:02}", t.wHour, t.wMinute, t.wSecond);
        let line = format!(
            "{:04}-{:02}-{:02} {time} {message}\n",
            t.wYear, t.wMonth, t.wDay
        );
        if visible {
            let _ = self.ui.send(Row {
                time,
                message,
                issue,
            });
        }
        if self.disk.try_send(WriteEvent::Line(now(), line)).is_err() {
            self.missed.fetch_add(1, Ordering::Relaxed);
        }
    }
    pub fn technical(&self, kind: Technical) {
        self.record(kind.text().into(), false, false)
    }
    fn message(&self, s: String) {
        self.record(s, false, true)
    }
    pub fn failed(&self, timeout: bool) {
        self.message(
            if timeout {
                "Превышено время ожидания соединения."
            } else {
                "Не удалось установить соединение."
            }
            .into(),
        )
    }
}
pub struct Diagnostics {
    pub folder: PathBuf,
    rx: Receiver<Row>,
    writer: Recorder,
    done: Receiver<()>,
    lost: BTreeSet<String>,
}
impl Diagnostics {
    pub fn new(folder: PathBuf) -> Self {
        let (ui, rx) = unbounded();
        let (disk, events) = bounded(4096);
        let (end, done) = bounded(1);
        let writer = Recorder {
            ui,
            disk,
            missed: Default::default(),
        };
        let dir = folder.clone();
        let missed = writer.missed.clone();
        let _ = std::thread::Builder::new()
            .name("switchly-log".into())
            .spawn(move || {
                write_loop(&dir, events, &missed);
                let _ = end.send(());
            });
        writer.technical(Technical::Started);
        Self {
            folder,
            rx,
            writer,
            done,
            lost: Default::default(),
        }
    }
    pub fn recorder(&self) -> Recorder {
        self.writer.clone()
    }
    pub fn display_warning(&self, message: &str) {
        self.writer.record(message.to_owned(), true, true);
    }
    pub fn drain(&self) -> Vec<Row> {
        self.rx.try_iter().collect()
    }
    pub fn technical(&self, kind: Technical) {
        self.writer.technical(kind)
    }
    pub fn save_failed(&self, area: Area, e: &anyhow::Error) {
        let what = match area {
            Area::Settings => "настроек",
            Area::Presets => "пресетов",
            Area::Trust => "доверия",
        };
        let why = match e.downcast_ref::<io::Error>().map(io::Error::kind) {
            Some(io::ErrorKind::PermissionDenied) => "нет доступа",
            Some(io::ErrorKind::AlreadyExists) => "временный файл занят",
            Some(io::ErrorKind::StorageFull) => "недостаточно места",
            Some(io::ErrorKind::NotFound) => "каталог не найден",
            Some(_) => "ошибка ввода-вывода",
            None => "операция отклонена",
        };
        self.writer
            .record(format!("Ошибка сохранения {what} — {why}."), false, false)
    }
    pub fn connected(&mut self, id: &str, name: &str) {
        self.writer.message(if self.lost.remove(id) {
            format!("Связь с компьютером «{name}» восстановлена.")
        } else {
            format!("Установлено соединение с компьютером «{name}».")
        })
    }
    pub fn attempt(&self, name: &str, retry: bool) {
        let action = if retry {
            "Повторная попытка подключения"
        } else {
            "Подключение"
        };
        self.writer
            .message(format!("{action} к компьютеру «{name}»."))
    }
    pub fn ended(&mut self, id: &str, name: &str, end: End) {
        if end == End::Manual {
            self.lost.remove(id);
            self.writer
                .message(format!("Соединение с компьютером «{name}» закрыто."));
        } else {
            self.lost.insert(id.to_owned());
            let reason = match end {
                End::Timeout => " Превышено время ожидания ответа.",
                End::Busy => " Переполнена очередь передачи.",
                _ => "",
            };
            self.writer.record(
                format!("Потеряна связь с компьютером «{name}».{reason}"),
                true,
                true,
            );
        }
    }
    pub fn reset(&mut self) {
        self.lost.clear()
    }
}
impl Drop for Diagnostics {
    fn drop(&mut self) {
        // Never wait for disk in an input handler. Bound shutdown even if a drive stalls.
        let _ = self
            .writer
            .disk
            .send_timeout(WriteEvent::Finish, Duration::from_millis(50));
        let _ = self.done.recv_timeout(Duration::from_millis(300));
    }
}
#[derive(Default)]
pub struct Cursor {
    remote: Option<(String, String)>,
    inside: bool,
}
impl Cursor {
    pub fn host(&mut self, peer: Option<(&str, &str)>, log: &Recorder) {
        if self.remote.as_ref().map(|t| t.0.as_str()) == peer.map(|t| t.0) {
            return;
        }
        if let Some((_, name)) = peer {
            log.message(format!("Курсор направлен на компьютер «{name}»."))
        } else if let Some((_, prev)) = &self.remote {
            log.message(format!("Курсор вернулся с компьютера «{prev}»."))
        }
        self.remote = peer.map(|(id, name)| (id.to_owned(), name.to_owned()));
    }
    pub fn client(&mut self, inside: bool, name: &str, log: &Recorder) {
        if self.inside == inside {
            return;
        }
        self.inside = inside;
        log.message(if inside {
            format!("Курсор вошёл с компьютера «{name}».")
        } else {
            format!("Курсор вышел на компьютер «{name}».")
        })
    }
}
pub fn reveal_with(dir: &Path, open: impl FnOnce(&Path) -> io::Result<()>) -> io::Result<()> {
    directory(dir)?;
    fs::read_dir(dir)?;
    open(dir)
}
pub fn reveal(dir: &Path) -> io::Result<()> {
    reveal_with(dir, |folder| {
        use std::os::windows::ffi::OsStrExt;
        use windows_sys::{
            Win32::UI::{Shell::ShellExecuteW, WindowsAndMessaging::SW_SHOWNORMAL},
            w,
        };
        let path: Vec<_> = folder.as_os_str().encode_wide().chain([0]).collect();
        // The target is the local app's own directory, never a path received over IPC.
        let rc = unsafe {
            ShellExecuteW(
                std::ptr::null_mut(),
                w!("open"),
                path.as_ptr(),
                std::ptr::null(),
                std::ptr::null(),
                SW_SHOWNORMAL,
            )
        };
        if rc as isize <= 32 {
            return Err(io::Error::other("Не удалось открыть Проводник"));
        }
        Ok(())
    })
}
pub fn directory(dir: &Path) -> io::Result<()> {
    use std::os::windows::fs::MetadataExt;
    fs::create_dir_all(dir)?;
    let m = dir.symlink_metadata()?;
    if !m.is_dir() || m.file_attributes() & 0x400 != 0 {
        return Err(io::Error::other("Недоступный каталог"));
    }
    Ok(())
}
// Only files created by this writer participate. Never follow a reparse point.
pub fn prune(dir: &Path, at: u64, budget: u64) -> io::Result<()> {
    directory(dir)?;
    let mut files = vec![];
    let mut size = 0u64;
    for entry in fs::read_dir(dir)? {
        let e = entry?;
        if !e.file_type()?.is_file() {
            continue;
        }
        let file = e.file_name();
        let Some(stamp) = file
            .to_str()
            .and_then(|s| s.strip_prefix("switchly-"))
            .and_then(|s| s.strip_suffix(".log"))
            .and_then(|s| s.parse::<u64>().ok())
        else {
            continue;
        };
        let len = e.metadata()?.len();
        files.push((stamp, len, e.path()));
        size = size.saturating_add(len);
    }
    files.sort_unstable();
    for (stamp, len, path) in files {
        if at.saturating_sub(stamp) <= AGE && size <= budget {
            break;
        }
        fs::remove_file(path)?;
        size = size.saturating_sub(len);
    }
    Ok(())
}
fn write_loop(dir: &Path, events: Receiver<WriteEvent>, missed: &AtomicU64) {
    let mut file: Option<(u64, fs::File, u64)> = None;
    let mut sweep = 0;
    loop {
        let item = events.recv_timeout(Duration::from_secs(60));
        let at = now();
        if at >= sweep {
            file = None;
            let _ = prune(dir, at, LIMIT);
            sweep = at + 3600;
        }
        let (stamp, line) = match item {
            Ok(WriteEvent::Line(stamp, line)) => (stamp, line),
            Err(RecvTimeoutError::Timeout) => {
                let _ = prune(dir, at, LIMIT);
                continue;
            }
            _ => break,
        };
        if at.saturating_sub(stamp) > AGE {
            continue;
        }
        let skipped = missed.swap(0, Ordering::Relaxed);
        let line = if skipped > 0 {
            format!("Пропущено записей: {skipped}\n{line}")
        } else {
            line
        };
        let length = line.len() as u64;
        let result = (|| -> io::Result<()> {
            if file
                .as_ref()
                .is_none_or(|(_, _, n)| n + length > 256 * 1024)
            {
                file = None;
                directory(dir)?;
                let mut n = stamp;
                loop {
                    let path = dir.join(format!("switchly-{n}.log"));
                    match fs::OpenOptions::new()
                        .create_new(true)
                        .write(true)
                        .open(path)
                    {
                        Ok(f) => {
                            file = Some((n, f, 0));
                            break;
                        }
                        Err(e) if e.kind() == io::ErrorKind::AlreadyExists => n += 1,
                        Err(e) => return Err(e),
                    }
                }
            }
            prune(dir, at, LIMIT.saturating_sub(length))?;
            let (_, f, used) = file.as_mut().unwrap();
            f.write_all(line.as_bytes())?;
            *used += length;
            Ok(())
        })();
        if result.is_err() {
            file = None;
            missed.fetch_add(skipped + 1, Ordering::Relaxed);
        }
    }
}
