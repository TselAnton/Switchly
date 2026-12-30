use crate::{
    diagnostics::{Cursor, End, Recorder},
    inject::Receiver,
};
use anyhow::{Result, ensure};
use std::{
    cell::RefCell,
    ptr::null_mut,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    thread,
    time::Duration,
};
use switchly_rules::{
    display::{Display, Point, Tile},
    input::{Action, Control, Held},
    pointer::{Effect, Pointer},
    wire::{Frame, Order, Packet},
};
use tokio::sync::mpsc::Sender;
use windows_sys::Win32::{Foundation::POINT, UI::WindowsAndMessaging::*};

fn cursor() -> Option<Point> {
    let mut p = POINT::default();
    // Windows fills this stack-allocated POINT synchronously.
    (unsafe { GetCursorPos(&mut p) } != 0).then_some((p.x, p.y))
}
fn warp((x, y): Point) -> bool {
    unsafe { SetCursorPos(x, y) != 0 }
}
pub fn mouse_action(msg: u32, data: u32) -> Option<Action> {
    let hi = (data >> 16) as u16;
    let i = match msg {
        WM_LBUTTONDOWN | WM_LBUTTONUP => 0,
        WM_RBUTTONDOWN | WM_RBUTTONUP => 1,
        WM_MBUTTONDOWN | WM_MBUTTONUP => 2,
        WM_XBUTTONDOWN | WM_XBUTTONUP if matches!(hi, 1 | 2) => hi as u8 + 2,
        WM_MOUSEWHEEL | WM_MOUSEHWHEEL => {
            return Some(Action::Scroll(hi as i16, msg == WM_MOUSEHWHEEL));
        }
        _ => return None,
    };
    Some(Action::Press(
        Control::Button(i),
        matches!(
            msg,
            WM_LBUTTONDOWN | WM_RBUTTONDOWN | WM_MBUTTONDOWN | WM_XBUTTONDOWN
        ),
    ))
}
pub struct Playback {
    cursor: Cursor,
    name: String,
    log: Recorder,
    order: Order,
    receiver: Receiver,
}
impl Drop for Playback {
    fn drop(&mut self) {
        self.cursor.client(false, &self.name, &self.log);
    }
}
impl Playback {
    pub fn new(name: String, log: Recorder) -> Self {
        Self {
            cursor: Default::default(),
            name,
            log,
            order: Default::default(),
            receiver: Default::default(),
        }
    }
    pub fn accept(&mut self, f: Frame, local: &[Display]) -> Result<()> {
        if !self.order.take(&f) {
            return Ok(());
        }
        if let Some((id, p)) = f.target {
            ensure!(
                local.iter().any(|d| d.id == id && d.rect.contains(p)),
                "Экран недоступен"
            );
            ensure!(warp(p), "Курсор недоступен");
            self.cursor.client(true, &self.name, &self.log);
            if let Some(a) = f.action {
                ensure!(self.receiver.send(a), "Ввод недоступен")
            }
        } else {
            self.stop()?
        }
        Ok(())
    }
    pub fn stop(&mut self) -> Result<()> {
        self.cursor.client(false, &self.name, &self.log);
        ensure!(self.receiver.clear(), "Не удалось отпустить кнопки");
        Ok(())
    }
}

#[derive(Clone)]
pub struct Link {
    pub end: Arc<std::sync::OnceLock<End>>,
    pub name: String,
    pub sender: Sender<Packet>,
    pub conn: quinn::Connection,
}
impl Link {
    pub fn enqueue(&self, packet: Packet) -> bool {
        use tokio::sync::mpsc::error::TrySendError;
        match self.sender.try_send(packet) {
            Ok(()) => true,
            Err(TrySendError::Closed(_)) => false,
            Err(TrySendError::Full(_)) => {
                if self.conn.close_reason().is_none() {
                    let _ = self.end.set(End::Busy);
                    self.conn.close(1u32.into(), b"busy");
                }
                false
            }
        }
    }
}
fn consume(remote: bool, send: impl FnOnce() -> bool) -> bool {
    if remote {
        let _ = send();
    }
    remote
}
type Links = std::collections::BTreeMap<String, Link>;
struct Router {
    log: Recorder,
    cursor: Cursor,
    lost: Arc<AtomicBool>,
    selected: String,
    pointer: Pointer,
    links: Links,
    held: Held,
    gate: switchly_rules::input::Gate,
    ready: bool,
    epoch: u64,
    seq: u64,
    anchor: Point,
    stop: Arc<AtomicBool>,
}
impl Router {
    fn emit(&mut self, a: Option<Action>) -> bool {
        self.seq += 1;
        let (_, id, p) = self.pointer.target();
        let target = self.pointer.remote().then(|| (id.into(), p));
        let f = Frame {
            epoch: self.epoch,
            seq: self.seq,
            target,
            action: a,
        };
        if let Some(link) = self.links.get(&self.selected) {
            if link.enqueue(Packet::Input(f)) {
                return true;
            }
            self.lost.store(true, Ordering::Release);
        }
        self.stop.store(true, Ordering::Release);
        false
    }
    fn action(&mut self, a: Action) -> bool {
        if self.gate.ignore(a) {
            return true;
        }
        self.held.track(a);
        consume(self.pointer.remote(), || self.emit(Some(a)))
    }
    fn motion(&mut self, p: Point) -> bool {
        let next = if self.pointer.remote() {
            (p.0 - self.anchor.0, p.1 - self.anchor.1)
        } else {
            p
        };
        match self.pointer.motion(next, self.held.dragging()) {
            Effect::Local => false,
            Effect::Warp(dest) => warp(dest),
            Effect::Enter => {
                self.selected = self.pointer.target().0.into();
                self.anchor = self.pointer.anchor();
                if !warp(self.anchor) {
                    self.stop.store(true, Ordering::Release);
                    return true;
                }
                self.epoch += 1;
                let modifiers = self.held.modifiers();
                let released = self.held.release();
                self.gate.transfer(&released);
                for up in released {
                    if !crate::inject::apply(up) {
                        self.stop.store(true, Ordering::Release);
                        return true;
                    }
                }
                if self.emit(None) {
                    self.cursor.host(
                        Some((&self.selected, &self.links[&self.selected].name)),
                        &self.log,
                    );
                    for m in modifiers {
                        self.held.track(m);
                        if !self.emit(Some(m)) {
                            break;
                        }
                    }
                }
                true
            }
            Effect::Remote => {
                if self.pointer.target().0 != self.selected {
                    self.leave();
                    self.selected = self.pointer.target().0.into();
                    if let Some(link) = self.links.get(&self.selected) {
                        self.cursor
                            .host(Some((&self.selected, &link.name)), &self.log)
                    }
                    let mods = self.held.modifiers();
                    self.gate.transfer(&self.held.release());
                    self.epoch += 1;
                    for m in mods {
                        self.held.track(m);
                        self.emit(Some(m));
                    }
                }
                self.emit(None);
                true
            }
            Effect::Return(dest) => {
                self.epoch += 1;
                self.emit(None);
                let mods = self.held.modifiers();
                self.gate.transfer(&self.held.release());
                for down in mods {
                    if crate::inject::apply(down) {
                        self.held.track(down)
                    }
                }
                self.cursor.host(None, &self.log);
                warp(dest)
            }
        }
    }
    fn leave(&mut self) {
        self.epoch += 1;
        if let Some(l) = self.links.get(&self.selected) {
            l.enqueue(Packet::Input(Frame {
                epoch: self.epoch,
                seq: 0,
                target: None,
                action: None,
            }));
        }
    }
    fn update(&mut self, tiles: Vec<Tile>, links: Links) {
        let was_remote = self.pointer.remote();
        if !self.pointer.reconfigure(tiles) {
            if was_remote {
                self.leave();
                self.cursor.host(None, &self.log);
                self.gate.transfer(&self.held.release());
            }
            warp(self.pointer.home());
        }
        self.links = links;
    }
    fn finish(&mut self) {
        if self.pointer.remote() {
            let p = self.pointer.home();
            self.epoch += 1;
            self.emit(None);
            self.cursor.host(None, &self.log);
            warp(p);
        }
    }
}
thread_local! {static ACTIVE: RefCell<Option<Router>>=const{RefCell::new(None)};}
fn dispatch(cb: impl FnOnce(&mut Router) -> bool) -> bool {
    ACTIVE.with(|slot| {
        slot.try_borrow_mut().is_ok_and(|mut s| {
            s.as_mut()
                .is_some_and(|r| r.ready && !r.stop.load(Ordering::Acquire) && cb(r))
        })
    })
}
fn physical(scan: u32, flags: u32) -> Option<Action> {
    (flags & LLKHF_INJECTED == 0 && (1..=127).contains(&scan)).then_some(Action::Press(
        Control::Key(scan as u16, flags & LLKHF_EXTENDED != 0),
        flags & LLKHF_UP == 0,
    ))
}
unsafe extern "system" fn keyboard(code: i32, w: usize, l: isize) -> isize {
    // Read only the scan code, direction and extension of an actual hardware event.
    unsafe {
        if code == HC_ACTION as i32 {
            let info = &*(l as *const KBDLLHOOKSTRUCT);
            if info.flags & LLKHF_INJECTED == 0
                && dispatch(|r| {
                    if info.vkCode == 0x13 {
                        r.stop.store(true, Ordering::Release);
                        return true;
                    }
                    if let Some(a) = physical(info.scanCode, info.flags) {
                        r.action(a)
                    } else {
                        r.pointer.remote()
                    }
                })
            {
                return 1;
            }
        }
        CallNextHookEx(null_mut(), code, w, l)
    }
}
unsafe extern "system" fn mouse(code: i32, w: usize, l: isize) -> isize {
    // Win32 guarantees a hook structure for HC_ACTION. Never replay injected events.
    unsafe {
        if code == HC_ACTION as i32 {
            let info = &*(l as *const MSLLHOOKSTRUCT);
            if info.flags & LLMHF_INJECTED == 0
                && dispatch(|r| {
                    if w as u32 == WM_MOUSEMOVE {
                        r.motion((info.pt.x, info.pt.y))
                    } else {
                        mouse_action(w as u32, info.mouseData).is_some_and(|a| r.action(a))
                    }
                })
            {
                return 1;
            }
        }
        CallNextHookEx(null_mut(), code, w, l)
    }
}
pub struct Capture {
    updates: crossbeam_channel::Sender<(Vec<Tile>, Links)>,
    lost: Arc<AtomicBool>,
    stop: Arc<AtomicBool>,
    thread: Option<thread::JoinHandle<()>>,
}
impl Capture {
    pub fn update(&self, tiles: Vec<Tile>, links: Links) -> Result<()> {
        self.updates
            .send((tiles, links))
            .map_err(|_| anyhow::anyhow!("Захват остановлен"))
    }
    pub fn start(tiles: Vec<Tile>, links: Links, epoch: u64, log: Recorder) -> Result<Self> {
        let (updates, changes) = crossbeam_channel::unbounded();
        let stop = Arc::new(AtomicBool::new(false));
        let cancel = stop.clone();
        let lost = Arc::new(AtomicBool::new(false));
        let broken = lost.clone();
        let (tx, rx) = std::sync::mpsc::channel();
        let thread = thread::spawn(move || {
            let Some(point) = cursor() else { return };
            let Some(mut pointer) = Pointer::new("local", tiles, point) else {
                return;
            };
            let home = pointer.home();
            let state = Router {
                log,
                cursor: Default::default(),
                pointer,
                links,
                lost: broken.clone(),
                selected: String::new(),
                held: Held::default(),
                gate: Default::default(),
                ready: false,
                epoch,
                seq: 0,
                anchor: point,
                stop: cancel.clone(),
            };
            ACTIVE.with(|slot| slot.replace(Some(state)));
            // Hooks, message queue and thread-local router share one thread and lifetime.
            unsafe {
                let hook = SetWindowsHookExW(WH_MOUSE_LL, Some(mouse), null_mut(), 0);
                if hook.is_null() {
                    return;
                }
                let keyboard_hook =
                    SetWindowsHookExW(WH_KEYBOARD_LL, Some(keyboard), null_mut(), 0);
                if keyboard_hook.is_null() {
                    UnhookWindowsHookEx(hook);
                    return;
                }
                if home != point {
                    warp(home);
                }
                let _ = tx.send(());
                let mut msg = MSG::default();
                while !cancel.load(Ordering::Acquire) {
                    while let Ok((tiles, links)) = changes.try_recv() {
                        ACTIVE.with(|slot| {
                            if let Some(r) = slot.borrow_mut().as_mut() {
                                r.update(tiles, links)
                            }
                        })
                    }
                    ACTIVE.with(|slot| {
                        if let Some(r) = slot.borrow_mut().as_mut()
                            && !r.ready
                        {
                            // Only gate activation. Do not store which keys were down before the hook.
                            r.ready = r.gate.ready((1..=254).any(|vk| {
                                windows_sys::Win32::UI::Input::KeyboardAndMouse::GetAsyncKeyState(
                                    vk,
                                ) < 0
                            }));
                        }
                    });
                    while PeekMessageW(&mut msg, null_mut(), 0, 0, PM_REMOVE) != 0 {
                        DispatchMessageW(&msg);
                    }
                    let lost = ACTIVE.with(|slot| {
                        slot.borrow()
                            .as_ref()
                            .and_then(|r| r.links.get(&r.selected))
                            .is_some_and(|l| {
                                l.sender.is_closed() || l.conn.close_reason().is_some()
                            })
                    });
                    if lost {
                        broken.store(true, Ordering::Release);
                        break;
                    }
                    MsgWaitForMultipleObjects(0, std::ptr::null(), 0, 10, QS_ALLINPUT);
                }
                UnhookWindowsHookEx(keyboard_hook);
                UnhookWindowsHookEx(hook);
            }
            if let Some(mut state) = ACTIVE.with(|slot| slot.take()) {
                state.finish();
            }
            cancel.store(true, Ordering::Release);
        });
        rx.recv_timeout(Duration::from_secs(2))
            .inspect_err(|_| stop.store(true, Ordering::Release))?;
        Ok(Self {
            lost,
            updates,
            thread: Some(thread),
            stop,
        })
    }
    pub fn emergency(&self) -> bool {
        !self.lost.load(Ordering::Acquire)
    }
    pub fn stopped(&self) -> bool {
        self.stop.load(Ordering::Acquire)
    }
}
impl Drop for Capture {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Release);
        if let Some(t) = self.thread.take() {
            let _ = t.join();
        }
    }
}
#[test]
fn suppress_failed_remote_click() {
    assert!(consume(true, || false));
    assert!(!consume(false, || panic!("no packet when local")));
}

#[test]
fn injected_and_invalid_keys_not_forwarded() {
    assert_eq!(
        physical(42, 0),
        Some(Action::Press(Control::Key(42, false), true))
    );
    assert_eq!(
        physical(29, LLKHF_EXTENDED | LLKHF_UP),
        Some(Action::Press(Control::Key(29, true), false))
    );
    assert!(physical(42, LLKHF_INJECTED).is_none());
    assert!(physical(0, 0).is_none());
}
