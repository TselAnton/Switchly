mod parking;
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

// Called only on local -> remote entry. Once remote, our own parking
// window hides the host cursor and must never prevent the trip back.
fn host_cursor_free() -> bool {
    let mut info = CURSORINFO {
        cbSize: size_of::<CURSORINFO>() as u32,
        ..Default::default()
    };
    let mut clip = Default::default();
    // Games may hide the pointer (including SetCursor(NULL)) or confine
    // a visible pointer to one window/monitor. Never undo their capture.
    unsafe {
        if GetCursorInfo(&mut info) == 0
            || info.flags & CURSOR_SHOWING == 0
            || info.hCursor.is_null()
            || GetClipCursor(&mut clip) == 0
        {
            return false;
        }
        let left = GetSystemMetrics(SM_XVIRTUALSCREEN);
        let top = GetSystemMetrics(SM_YVIRTUALSCREEN);
        clip.left <= left
            && clip.top <= top
            && clip.right >= left + GetSystemMetrics(SM_CXVIRTUALSCREEN)
            && clip.bottom >= top + GetSystemMetrics(SM_CYVIRTUALSCREEN)
    }
}

// A low-level hook receives the proposed position. Windows may already have
// relocated the stationary host cursor, even after the last display scan.
fn remote_delta(proposed: Point, anchor: Point, actual: Option<Point>) -> Option<(Point, bool)> {
    let origin = actual?;
    Some((
        (proposed.0 - origin.0, proposed.1 - origin.1),
        origin != anchor,
    ))
}

#[test]
fn displaced_host_does_not_turn_rightward_motion_into_a_leftward_jump() {
    let center = (540, 960);
    assert_eq!(
        remote_delta((12, 964), center, Some((0, 960))),
        Some(((12, 4), true))
    );
    assert_eq!(
        remote_delta((534, 959), center, Some(center)),
        Some(((-6, -1), false))
    );
    assert_eq!(remote_delta(center, center, None), None);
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
fn needs_motion(
    moved: bool,
    action: Option<Action>,
    target: Point,
    actual: impl FnOnce() -> Option<Point>,
) -> bool {
    moved
        || (matches!(
            action,
            Some(Action::Press(Control::Button(_), _) | Action::Scroll(..))
        ) && actual() != Some(target))
}

#[test]
fn stationary_typing_never_repositions_mouse() {
    let point = (15, 30);
    for scan in [42, 54, 52] {
        for down in [true, false] {
            let key = Action::Press(Control::Key(scan, false), down);
            assert!(!needs_motion(false, Some(key), point, || panic!(
                "keyboard path queried mouse"
            )));
        }
    }
    assert!(!needs_motion(false, None, point, || None));
    assert!(needs_motion(true, None, point, || None));
    let click = Some(Action::Press(Control::Button(0), true));
    assert!(needs_motion(false, click, point, || Some((5, 5))));
    assert!(!needs_motion(false, click, point, || Some(point)));
}

pub struct Playback {
    participating: bool,
    parked: Option<parking::Parked>,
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
            participating: false,
            parked: None,
            cursor: Default::default(),
            name,
            log,
            order: Default::default(),
            receiver: Default::default(),
        }
    }
    pub fn participate(&mut self, active: bool) -> Result<()> {
        if active != self.participating {
            self.participating = active;
            self.visibility(false)?;
        }
        Ok(())
    }
    pub fn displays_changed(&mut self) -> Result<()> {
        self.visibility(true)
    }
    fn visibility(&mut self, refresh: bool) -> Result<()> {
        let hide = self.participating && self.order.position().is_none();
        if (!hide || refresh)
            && let Some(parked) = self.parked.take()
        {
            ensure!(parked.reveal(), "Не удалось вернуть курсор");
        }
        if hide && self.parked.is_none() {
            self.parked = parking::Parked::start();
        }
        Ok(())
    }
    pub fn accept(&mut self, f: Frame, local: &[Display]) -> Result<()> {
        let moved = self.order.position() != f.target.as_ref();
        if !self.order.take(&f) {
            return Ok(());
        }
        if let Some((id, p)) = f.target {
            ensure!(
                local.iter().any(|d| d.id == id && d.rect.contains(p)),
                "Экран недоступен"
            );
            if self.parked.is_some() {
                self.visibility(false)?;
            }
            // Keyboard frames carry the current position for ordering, not a
            // mouse event. Replaying it interrupts Windows' hide-while-typing.
            if needs_motion(moved, f.action, p, cursor) {
                ensure!(crate::inject::move_pointer(p), "Курсор недоступен");
            }
            self.cursor.client(true, &self.name, &self.log);
            if let Some(a) = f.action {
                ensure!(self.receiver.send(a), "Ввод недоступен")
            }
        } else {
            self.release()?;
            self.visibility(false)?;
        }
        Ok(())
    }
    pub fn stop(&mut self) -> Result<()> {
        self.order.clear_position();
        let visibility = self.participate(false);
        self.release().and(visibility)
    }
    fn release(&mut self) -> Result<()> {
        self.cursor.client(false, &self.name, &self.log);
        ensure!(self.receiver.clear(), "Не удалось отпустить кнопки");
        Ok(())
    }
}

#[derive(Clone)]
pub struct Link {
    pub activation: u32,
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
    parking: parking::Window,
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
            if link.enqueue(Packet::Input(link.activation, f)) {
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
        if !self.pointer.remote() && self.held.dragging() {
            use windows_sys::Win32::UI::Input::KeyboardAndMouse::*;
            let mut buttons = [VK_LBUTTON, VK_RBUTTON, VK_MBUTTON, VK_XBUTTON1, VK_XBUTTON2];
            // Async state refers to physical buttons. Hook messages use logical ones.
            if unsafe { GetSystemMetrics(SM_SWAPBUTTON) } != 0 {
                buttons.swap(0, 1)
            }
            self.held
                .reconcile_buttons(|i| unsafe { GetAsyncKeyState(buttons[i as usize] as i32) < 0 });
        }
        let (next, displaced) = if self.pointer.remote() {
            let Some(movement) = remote_delta(p, self.anchor, cursor()) else {
                self.stop.store(true, Ordering::Release);
                return false;
            };
            movement
        } else {
            (p, false)
        };
        match self
            .pointer
            .motion_if_free(next, self.held.dragging(), host_cursor_free)
        {
            Effect::Local => false,
            Effect::Warp(dest) => warp(dest),
            Effect::Enter => {
                self.with_deferred_input(Self::enter);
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
                // A nested click during SetCursorPos belongs at the new target.
                if self.emit(None) && displaced {
                    self.recenter();
                }
                true
            }
            Effect::Return(dest) => {
                self.parking.reveal();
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
    // SetCursorPos and SendInput can pump hooks while ACTIVE is borrowed.
    // Deliver nested actions after the warp, including releases on an existing route.
    fn with_deferred_input(&mut self, operation: impl FnOnce(&mut Self)) {
        let pending = during_remote_warp(|| operation(self));
        if pending.pause {
            self.stop.store(true, Ordering::Release);
            return;
        }
        for action in pending.actions {
            if self.stop.load(Ordering::Acquire) {
                break;
            }
            self.action(action);
        }
    }
    fn recenter(&mut self) {
        self.with_deferred_input(|router| {
            router.parking.park(router.anchor);
            if !warp(router.anchor) {
                router.stop.store(true, Ordering::Release);
            }
        });
    }
    fn enter(&mut self) {
        self.selected = self.pointer.target().0.into();
        self.anchor = self.pointer.anchor();
        self.parking.park(self.anchor);
        if !warp(self.anchor) {
            self.stop.store(true, Ordering::Release);
            return;
        }
        self.epoch += 1;
        let modifiers = self.held.modifiers();
        let released = self.held.release();
        self.gate.transfer(&released);
        for up in released {
            if !crate::inject::apply(up) {
                self.stop.store(true, Ordering::Release);
                return;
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
    }
    fn leave(&mut self) {
        self.epoch += 1;
        if let Some(l) = self.links.get(&self.selected) {
            l.enqueue(Packet::Input(
                l.activation,
                Frame {
                    epoch: self.epoch,
                    seq: 0,
                    target: None,
                    action: None,
                },
            ));
        }
    }
    fn update(&mut self, tiles: Vec<Tile>, links: Links) {
        let was_remote = self.pointer.remote();
        let previous = self.pointer.target().2;
        if !self.pointer.reconfigure(tiles) {
            if was_remote {
                self.parking.reveal();
                self.leave();
                self.cursor.host(None, &self.log);
                self.gate.transfer(&self.held.release());
            }
            warp(self.pointer.home());
        } else if was_remote {
            self.anchor = self.pointer.anchor();
            if cursor() != Some(self.anchor) {
                self.recenter();
            } else {
                self.parking.park(self.anchor);
            }
        } else if self.pointer.target().2 != previous {
            warp(self.pointer.home());
        }
        self.links = links;
    }
    fn finish(&mut self) {
        if self.pointer.remote() {
            self.parking.reveal();
            let p = self.pointer.home();
            self.epoch += 1;
            self.emit(None);
            self.cursor.host(None, &self.log);
            warp(p);
        }
    }
}
#[derive(Default)]
struct PendingInput {
    actions: Vec<Action>,
    pause: bool,
}
thread_local! {
    static ACTIVE: RefCell<Option<Router>>=const{RefCell::new(None)};
    static DEFERRED: RefCell<Option<PendingInput>>=const{RefCell::new(None)};
}
fn during_remote_warp(operation: impl FnOnce()) -> PendingInput {
    DEFERRED.with(|slot| {
        slot.replace(Some(PendingInput::default()));
        operation();
        slot.take().unwrap_or_default()
    })
}
fn defer_input(action: Option<Action>, pause: bool) -> bool {
    DEFERRED.with(|slot| {
        let mut pending = slot.borrow_mut();
        if let Some(input) = pending.as_mut() {
            if pause {
                input.pause = true;
            } else if let Some(a) = action {
                input.actions.push(a)
            }
            true
        } else {
            false
        }
    })
}

#[test]
fn nested_chord_is_suppressed_on_host_and_keeps_order() {
    let keys = [(42, true), (52, true), (52, false), (42, false)]
        .map(|(scan, down)| Action::Press(Control::Key(scan, false), down));
    assert!(!defer_input(Some(keys[0]), false));
    let pending = during_remote_warp(|| {
        for k in keys {
            assert!(defer_input(Some(k), false));
        }
    });
    assert_eq!(pending.actions, keys);
    assert!(!defer_input(Some(keys[0]), false));
}
#[test]
fn recenter_defers_mouse_and_shift_releases_in_order() {
    let release = Action::Press(Control::Key(42, false), false);
    let pending = during_remote_warp(|| {
        assert!(mouse_button_or_wheel(WM_LBUTTONUP, 0));
        assert!(defer_input(Some(release), false));
        assert!(mouse_button_or_wheel(WM_MOUSEWHEEL, 120 << 16));
    });
    assert_eq!(
        pending.actions,
        [
            Action::Press(Control::Button(0), false),
            release,
            Action::Scroll(120, false),
        ]
    );
    assert!(!pending.pause);
    assert!(!defer_input(Some(release), false));
    assert!(during_remote_warp(|| assert!(defer_input(None, true))).pause);
}
fn dispatch(cb: impl FnOnce(&mut Router) -> bool) -> bool {
    ACTIVE.with(|slot| {
        slot.try_borrow_mut().is_ok_and(|mut s| {
            s.as_mut()
                .is_some_and(|r| r.ready && !r.stop.load(Ordering::Acquire) && cb(r))
        })
    })
}
fn key_action(vk: u32, scan: u32, flags: u32) -> Option<Action> {
    use windows_sys::Win32::UI::Input::KeyboardAndMouse::{VK_LSHIFT, VK_RSHIFT, VK_SHIFT};
    // Right Shift is not E0-prefixed. Some drivers set EXTENDED or omit
    // the scan entirely. The VK side must be identical on make and break.
    let side = match vk as u16 {
        VK_LSHIFT => 42,
        VK_RSHIFT => 54,
        VK_SHIFT if scan & 0xff == 54 => 54,
        VK_SHIFT => 42,
        _ => return physical(scan, flags),
    };
    physical(side, flags & !LLKHF_EXTENDED)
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
            if info.flags & LLKHF_INJECTED == 0 {
                let action = key_action(info.vkCode, info.scanCode, info.flags);
                if defer_input(action, info.vkCode == 0x13) {
                    return 1;
                }
                if dispatch(|r| {
                    if info.vkCode == 0x13 {
                        r.stop.store(true, Ordering::Release);
                        return true;
                    }
                    if let Some(a) = action {
                        r.action(a)
                    } else {
                        r.pointer.remote()
                    }
                }) {
                    return 1;
                }
            }
        }
        CallNextHookEx(null_mut(), code, w, l)
    }
}
fn mouse_button_or_wheel(msg: u32, data: u32) -> bool {
    mouse_action(msg, data)
        .is_some_and(|a| defer_input(Some(a), false) || dispatch(|r| r.action(a)))
}
unsafe extern "system" fn mouse(code: i32, w: usize, l: isize) -> isize {
    // Win32 guarantees a hook structure for HC_ACTION. Never replay injected events.
    unsafe {
        if code == HC_ACTION as i32 {
            let info = &*(l as *const MSLLHOOKSTRUCT);
            if info.flags & LLMHF_INJECTED == 0 {
                let handled = if w as u32 == WM_MOUSEMOVE {
                    dispatch(|r| r.motion((info.pt.x, info.pt.y)))
                } else {
                    mouse_button_or_wheel(w as u32, info.mouseData)
                };
                if handled {
                    return 1;
                }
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
    pub fn start(
        tiles: Vec<Tile>,
        links: Links,
        epoch: u64,
        log: Recorder,
    ) -> Result<Option<Self>> {
        let (updates, changes) = crossbeam_channel::unbounded();
        let stop = Arc::new(AtomicBool::new(false));
        let cancel = stop.clone();
        let lost = Arc::new(AtomicBool::new(false));
        let broken = lost.clone();
        let (tx, rx) = std::sync::mpsc::channel();
        let thread = thread::spawn(move || {
            let parking = parking::Window::new();
            // Windows may switch desktops between the WTS notice and hook startup.
            let Some(point) = cursor() else {
                let _ = tx.send(false);
                return;
            };
            let Some(mut pointer) = Pointer::new("local", tiles, point) else {
                return;
            };
            let home = pointer.home();
            let state = Router {
                parking,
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
                let _ = tx.send(true);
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
        if !rx
            .recv_timeout(Duration::from_secs(2))
            .inspect_err(|_| stop.store(true, Ordering::Release))?
        {
            let _ = thread.join();
            return Ok(None);
        }
        Ok(Some(Self {
            lost,
            updates,
            thread: Some(thread),
            stop,
        }))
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
fn shift_side_survives_missing_or_extended_scan() {
    for (vk, scan) in [(0xa0, 42), (0xa1, 54)] {
        assert_eq!(
            key_action(vk, 0, LLKHF_EXTENDED),
            Some(Action::Press(Control::Key(scan, false), true))
        );
        assert_eq!(
            key_action(vk, scan.into(), LLKHF_UP),
            Some(Action::Press(Control::Key(scan, false), false))
        );
        assert_eq!(key_action(vk, scan.into(), LLKHF_INJECTED), None);
    }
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
