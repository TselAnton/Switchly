use crate::{
    diagnostics::{Area, Diagnostics, End, Recorder, Technical},
    discovery::{self, Discovery, Host},
    display_control::{Change, Worker},
    hooks::{Capture, Link, Playback},
    monitors,
    pair::{self, Side},
    security::Identity,
    store::{Store, Trust},
    transport,
};
use anyhow::{Result, ensure};
use quinn::{Connection, Endpoint};
use serde::{Deserialize, Serialize};
use std::{
    collections::{BTreeMap, VecDeque},
    net::SocketAddr,
    sync::{
        Arc, Mutex,
        atomic::{AtomicU64, Ordering},
    },
    time::{Duration, Instant},
};
use switchly_rules::{
    Role, Startup,
    display::{Display, Tile},
    wire::{
        Catalog, DisplayFailure, DisplayResult, DisplaySession, Packet, RequestState, Selection,
    },
};
use tokio::{
    runtime::Runtime,
    sync::{mpsc, oneshot},
    time::timeout,
};
#[derive(Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    pub name: String,
    pub client: bool,
    pub target: String,
    pub pin: Option<String>,
    pub startup: bool,
    pub auto: bool,
    pub mode: u8,
}

#[tokio::test]
async fn quic_close_reasons_survive_cleanup() -> Result<()> {
    let addr = "127.0.0.1:0".parse()?;
    let identity = Identity::generate()?;
    let server = transport::server(addr, &identity.cert, &identity.key)?;
    let client = transport::client(addr, &identity.cert)?;
    for (why, expected) in [
        (b"stop".as_slice(), End::Manual),
        (b"timeout", End::Timeout),
        (b"backpressure", End::Busy),
    ] {
        let (a, b) = tokio::join!(
            client.connect(server.local_addr()?, transport::NAME)?,
            async { server.accept().await.unwrap().await }
        );
        let (a, b) = (a?, b?);
        a.close(
            (if expected == End::Manual { 0u32 } else { 1u32 }).into(),
            why,
        );
        timeout(Duration::from_secs(3), b.closed()).await?;
        // A final release packet races shutdown. Closed channels are not full queues.
        let (sender, rx) = mpsc::channel(1);
        drop(rx);
        let link = Link {
            activation: 0,
            name: "Remote".into(),
            end: Default::default(),
            sender,
            conn: b.clone(),
        };
        assert!(!link.enqueue(Packet::Input(
            1,
            switchly_rules::wire::Frame {
                epoch: 2,
                seq: 1,
                target: None,
                action: None
            }
        )));
        assert!(link.end.get().is_none());
        finish_session(&b, false);
        assert!(session_end(b.close_reason()) == expected);
    }
    Ok(())
}
impl Default for Settings {
    fn default() -> Self {
        Self {
            name: std::env::var("COMPUTERNAME").unwrap_or_else(|_| "Switchly".into()),
            client: false,
            target: String::new(),
            pin: None,
            startup: false,
            auto: false,
            mode: 0,
        }
    }
}
#[derive(Clone, Default)]
pub struct LiveTrust(Arc<std::sync::RwLock<Trust>>);
impl LiveTrust {
    pub fn publish(&self, t: &Trust) {
        *self.0.write().unwrap() = t.clone()
    }
    pub fn known(&self, id: &str) -> bool {
        self.0.read().is_ok_and(|v| v.peers.contains_key(id))
    }
}
impl Settings {
    pub fn can_change(&self, next: &Self, running: bool) -> bool {
        !running
            || (self.client == next.client
                && self.name == next.name
                && self.target == next.target
                && self.pin == next.pin)
    }
    pub fn role(&self) -> Result<Role> {
        ensure!(discovery::valid_name(&self.name), "Введите имя компьютера");
        if self.client {
            ensure!(discovery::valid_name(&self.target), "Укажите хост");
            Ok(Role::Client)
        } else {
            Ok(Role::Host)
        }
    }
}
pub struct Request {
    pub name: String,
    pub code: String,
    answer: Option<oneshot::Sender<bool>>,
    finished: oneshot::Receiver<()>,
    connection: Connection,
}
impl Request {
    pub fn answer(&mut self, yes: bool) {
        if let Some(tx) = self.answer.take() {
            let _ = tx.send(yes);
        } else if !yes {
            self.connection.close(1u32.into(), b"declined");
        }
    }
    pub fn waiting(&self) -> bool {
        self.answer.is_none()
    }
}
pub struct Peer {
    pub clip: crate::clipboard::Channel,
    pub name: String,
    pub screens: Vec<Display>,
    pub available: Vec<Display>,
    pub displays: DisplaySession,
    pub display_result: Option<DisplayResult>,
    requested: Option<(Option<String>, Vec<String>)>,
    link: Link,
}
const DISPLAY_GRACE: Duration = Duration::from_millis(300);

#[derive(Default)]
struct RestoreTimer(Option<Instant>);
impl RestoreTimer {
    fn arm(&mut self, now: Instant) {
        self.0 = Some(now + DISPLAY_GRACE);
    }
    fn cancel(&mut self) {
        self.0 = None;
    }
    fn pending(&self) -> bool {
        self.0.is_some()
    }
    fn due(&self, now: Instant) -> bool {
        self.0.is_some_and(|deadline| deadline <= now)
    }
}

#[test]
fn reconnect_cancels_the_old_display_deadline() {
    let mut timer = RestoreTimer::default();
    let start = Instant::now();
    timer.arm(start);
    assert!(!timer.due(start));
    assert!(timer.due(start + Duration::from_millis(500)));
    timer.cancel();
    assert!(!timer.due(start + DISPLAY_GRACE));
    let second = start + Duration::from_millis(150);
    timer.arm(second);
    assert!(!timer.due(start + DISPLAY_GRACE));
    assert!(timer.due(second + DISPLAY_GRACE));
}

impl Peer {
    fn participates(&self) -> bool {
        self.requested
            .as_ref()
            .is_some_and(|(_, ids)| !ids.is_empty())
    }
}
impl Drop for Peer {
    fn drop(&mut self) {
        self.link.conn.close(0u32.into(), b"stop")
    }
}
enum Notice {
    Select(String, usize, Selection),
    DisplayResult(String, usize, DisplayResult),
    Ask(Request),
    Ready(String, Box<Peer>, oneshot::Sender<()>),
    Screens(String, usize, Catalog),
    Failed(String),
}
struct Run {
    endpoint: Endpoint,
    task: tokio::task::JoinHandle<()>,
    rx: mpsc::Receiver<Notice>,
}
impl Drop for Run {
    fn drop(&mut self) {
        self.endpoint.close(0u32.into(), b"stop");
        self.task.abort();
    }
}

// Capture epochs occupy disjoint ranges. A pause cancels queued events from the
// old range, including after a fast unlock. Always deliver the release frame.
#[derive(Clone, Default)]
struct Barrier(Arc<AtomicU64>, tokio::sync::watch::Sender<bool>);
impl Barrier {
    fn allows(&self, packet: &Packet) -> bool {
        !matches!(packet, Packet::Input(_, f) if f.target.is_some()
            && f.epoch < self.0.load(Ordering::Acquire))
    }
}

#[derive(Default)]
struct HostRouting {
    paused: bool,
    capture: Option<Capture>,
    routed_sessions: BTreeMap<String, (usize, u32)>,
    tiles: Vec<Tile>,
    epoch: u64,
    barrier: Barrier,
    grants: Vec<(crate::clipboard::Channel, Link, u8)>,
}
impl HostRouting {
    fn session(&mut self, paused: bool) {
        self.paused = paused;
        self.barrier.1.send_replace(paused);
        if paused {
            self.barrier
                .0
                .store(self.epoch + (1 << 32), Ordering::Release);
            for (clip, link, mode) in self.grants.drain(..) {
                if let Some(packet) = clip.set(mode, false) {
                    link.enqueue(packet);
                }
            }
            // Dropping capture joins its worker and sends the final release.
            self.capture = None;
            self.tiles.clear();
            self.routed_sessions.clear();
        }
    }
}

pub struct Service {
    pub diagnostics: Diagnostics,
    attempted: bool,
    retry_lost: bool,
    runtime: Runtime,
    me: Arc<Identity>,
    store: Store,
    pub settings: Settings,
    pub trust: Trust,
    live: LiveTrust,
    blocked: std::collections::BTreeSet<String>,
    discovery: Option<Discovery>,
    pub hosts: Vec<Host>,
    pub peers: BTreeMap<String, Peer>,
    pub requests: VecDeque<Request>,
    pub status: String,
    pub state: Startup,
    run: Option<Run>,
    pub local: Vec<Display>,
    worker: Option<Worker>,
    excluded: Vec<Display>,
    selected: Vec<String>,
    revision: u64,
    new_peer: bool,
    restore: RestoreTimer,
    next: Instant,
    refresh: Instant,
    display_scan: Option<oneshot::Receiver<Vec<Display>>>,
    routing: Arc<Mutex<HostRouting>>,
    session_watch: Option<crate::host_session::Watch>,
    suspended: bool,
}
impl Service {
    pub fn new(store: Store) -> Result<Self> {
        let diagnostics = Diagnostics::new(store.private.join("logs"));
        let (identity, trust) = store.credentials()?;
        let settings = store.load("settings.json")?;
        let discovery = Discovery::new().ok();
        Ok(Self {
            diagnostics,
            attempted: false,
            retry_lost: false,
            runtime: Runtime::new()?,
            me: Arc::new(identity),
            store,
            settings,
            blocked: Default::default(),
            live: LiveTrust(Arc::new(std::sync::RwLock::new(trust.clone()))),
            trust,
            discovery,
            hosts: vec![],
            peers: BTreeMap::new(),
            requests: VecDeque::new(),
            status: String::new(),
            state: Startup::default(),
            run: None,
            local: monitors::enumerate(),
            worker: None,
            excluded: vec![],
            selected: vec![],
            revision: 0,
            new_peer: false,
            restore: RestoreTimer::default(),
            next: Instant::now(),
            refresh: Instant::now() + Duration::from_secs(2),
            display_scan: None,
            routing: Default::default(),
            session_watch: None,
            suspended: false,
        })
    }
    pub fn enable_displays(&mut self, worker: Worker) {
        self.worker = Some(worker);
    }
    pub fn available(&self) -> Vec<Display> {
        self.local.iter().chain(&self.excluded).cloned().collect()
    }
    fn catalog(&self) -> Catalog {
        Catalog {
            active: self.local.clone(),
            excluded: self.excluded.clone(),
        }
    }
    fn warn_display(&mut self, name: &str, failure: DisplayFailure, restoring: bool) {
        let reason = match failure {
            DisplayFailure::Unavailable => "дисплей недоступен",
            DisplayFailure::Rejected => "Windows отклонила схему",
            DisplayFailure::Mismatch => "конфигурация экранов изменилась",
            DisplayFailure::RecoveryUnavailable => "нет связи с процессом восстановления",
        };
        let action = if restoring {
            "Проверьте экраны в Windows."
        } else {
            "Ввод доступен на активных экранах пресета."
        };
        self.status = format!("{name} · {reason}. {action}");
        self.diagnostics.display_warning(&self.status);
    }
    fn receive_selection(&mut self, id: String, serial: usize, request: Selection) {
        let current = self.available();
        let Some(peer) = self
            .peers
            .get_mut(&id)
            .filter(|p| p.link.conn.stable_id() == serial)
        else {
            return;
        };
        match peer.displays.receive(&request, &current) {
            RequestState::New => {
                peer.display_result = None;
                self.restore.cancel();
                self.selected = request.ids.clone();
                if let Some(worker) = &mut self.worker {
                    worker.request(Change {
                        ids: Some(request.ids.clone()),
                        reply: Some((id, serial, request)),
                    });
                }
            }
            RequestState::Repeat => {
                if let Some(result) = &peer.display_result {
                    peer.link.enqueue(Packet::DisplayResult(result.clone()));
                }
            }
            RequestState::Unavailable | RequestState::Invalid => {
                peer.link.enqueue(Packet::DisplayResult(DisplayResult {
                    session: request.session,
                    revision: request.revision,
                    actual: self.local.clone(),
                    failure: Some(DisplayFailure::Unavailable),
                }));
            }
            RequestState::Stale => {}
        }
    }
    fn choose_displays(&mut self, book: &crate::book::Book) {
        if self.worker.is_none() || self.state.role != Some(Role::Host) || self.suspended {
            return;
        }
        let tiles = book.current().map_or(&[][..], |p| p.tiles.as_slice());
        let wanted = |peer: &str, list: &[Display]| {
            let mut ids: Vec<_> = tiles
                .iter()
                .filter(|t| t.peer == peer && list.iter().any(|d| d.id == t.id))
                .map(|t| t.id.clone())
                .collect();
            ids.sort();
            ids
        };
        let mut local = wanted("local", &self.available());
        let mut any = false;
        for (id, p) in &mut self.peers {
            if p.available.is_empty() {
                continue;
            }
            let ids = if local.is_empty() {
                vec![]
            } else {
                wanted(id, &p.available)
            };
            any |= !ids.is_empty();
            let key = (book.active.clone(), ids.clone());
            if p.requested.as_ref() == Some(&key) {
                continue;
            }
            self.revision += 1;
            if let Some(request) = p.displays.issue(self.revision, ids, &p.available) {
                p.requested = Some(key);
                p.display_result = None;
                p.link.enqueue(Packet::Select(request));
            }
        }
        if !any {
            local.clear();
        }
        if local.is_empty() && self.restore.pending() && self.state.selected == book.active {
            return;
        }
        let retry = !local.is_empty() && (self.new_peer || self.state.selected != book.active);
        if any {
            self.new_peer = false;
        }
        if local != self.selected || retry {
            self.restore.cancel();
            self.selected = local.clone();
            self.worker.as_mut().unwrap().request(Change {
                ids: Some(local),
                reply: None,
            });
        } else if !local.is_empty() {
            self.restore.cancel();
        }
    }
    fn release_displays(&mut self) {
        self.restore.cancel();
        if !self.selected.is_empty() || !self.excluded.is_empty() {
            self.selected.clear();
            if let Some(worker) = &mut self.worker {
                worker.request(Change {
                    ids: Some(vec![]),
                    reply: None,
                });
            }
        }
    }
    fn driver_tick(&mut self) {
        if self.restore.due(Instant::now()) {
            self.release_displays();
        }
        let Some(worker) = &mut self.worker else {
            return;
        };
        if self.refresh <= Instant::now() {
            worker.request(Change {
                ids: None,
                reply: None,
            });
            self.refresh = Instant::now() + Duration::from_secs(2);
        }
        let Some(out) = worker.poll() else { return };
        let changed = out.catalog.active != self.local || out.catalog.excluded != self.excluded;
        self.local = out.catalog.active;
        self.excluded = out.catalog.excluded;
        if changed {
            for p in self.peers.values() {
                p.link.enqueue(Packet::Screens(self.catalog()));
            }
        }
        if let Some(failure) = out.failure {
            self.warn_display(
                &self.settings.name.clone(),
                failure,
                out.change.ids.as_ref().is_some_and(Vec::is_empty),
            );
        }
        if let Some((id, serial, r)) = out.change.reply
            && let Some(peer) = self.peers.get_mut(&id)
            && peer.link.conn.stable_id() == serial
        {
            let result = DisplayResult {
                session: r.session,
                revision: r.revision,
                actual: self.local.clone(),
                failure: out.failure,
            };
            peer.display_result = Some(result.clone());
            peer.link.enqueue(Packet::DisplayResult(result));
        }
    }
    pub fn configure(&mut self, mut next: Settings) -> Result<()> {
        next.name = next.name.trim().into();
        next.target = next.target.trim().into();
        ensure!(
            discovery::valid_name(&next.name) && next.mode < 4,
            "Проверьте настройки"
        );
        ensure!(
            self.settings.can_change(&next, self.state.role.is_some()),
            "Сначала остановите роль"
        );
        self.store
            .save("settings.json", &next)
            .inspect_err(|e| self.diagnostics.save_failed(Area::Settings, e))?;
        self.settings = next;
        Ok(())
    }
    pub fn start(&mut self) -> Result<()> {
        let role = self.settings.role()?;
        ensure!(
            self.state.start(role, &self.settings.target),
            "Роль уже запущена"
        );
        self.next = Instant::now();
        self.status.clear();
        self.diagnostics.technical(Technical::RoleStarted);
        if let Err(e) = self.launch() {
            self.stop();
            return Err(e);
        }
        Ok(())
    }
    fn launch(&mut self) -> Result<()> {
        if self.session_watch.is_none() {
            let routing = self.routing.clone();
            routing.lock().unwrap().session(true);
            self.session_watch = Some(crate::host_session::Watch::start(move |paused| {
                routing.lock().unwrap().session(paused);
            }));
        }
        let _guard = self.runtime.enter();
        let (tx, rx) = mpsc::channel(32);
        let ctx = Arc::new(Context {
            managed: self.worker.is_some(),
            barrier: self.routing.lock().unwrap().barrier.clone(),
            log: self.diagnostics.recorder(),
            me: self.me.clone(),
            settings: self.settings.clone(),
            trust: self.live.clone(),
            tx,
        });
        let addr: SocketAddr = "0.0.0.0:0".parse()?;
        let dns = self
            .discovery
            .as_mut()
            .ok_or_else(|| anyhow::anyhow!("mDNS недоступен"))?;
        let (endpoint, task) = if self.settings.client {
            self.diagnostics
                .attempt(&self.settings.target, self.attempted);
            self.attempted = true;
            let Some(h) = discovery::choose(
                &self.hosts,
                &self.settings.target,
                self.settings.pin.as_deref(),
            ) else {
                return Ok(());
            };
            let endpoint = transport::client(addr, &h.cert)?;
            let ep = endpoint.clone();
            let host = h.clone();
            let task = self.runtime.spawn(async move {
                let mut expired = false;
                for addr in host.addresses {
                    let Ok(connect) = ep.connect(addr, transport::NAME) else {
                        continue;
                    };
                    match timeout(Duration::from_secs(4), connect).await {
                        Ok(Ok(conn)) => {
                            ctx.serve(conn, Some(&host.id)).await;
                            return;
                        }
                        Err(_) | Ok(Err(quinn::ConnectionError::TimedOut)) => expired = true,
                        _ => {}
                    }
                }
                ctx.log.failed(expired);
            });
            (endpoint, task)
        } else {
            let endpoint = transport::server(addr, &self.me.cert, &self.me.key)?;
            dns.publish(
                &self.settings.name,
                &self.me.cert,
                endpoint.local_addr()?.port(),
            )?;
            let ep = endpoint.clone();
            let task = self.runtime.spawn(async move {
                let mut tasks = tokio::task::JoinSet::new();
                while let Some(incoming) = ep.accept().await {
                    while tasks.try_join_next().is_some() {}
                    if tasks.len() >= 12 {
                        incoming.refuse();
                        continue;
                    }
                    let ctx = ctx.clone();
                    tasks.spawn(async move {
                        if let Ok(Ok(conn)) = timeout(Duration::from_secs(5), incoming).await {
                            ctx.serve(conn, None).await
                        }
                    });
                }
            });
            (endpoint, task)
        };
        self.run = Some(Run { endpoint, task, rx });
        Ok(())
    }
    pub fn stop_before_update(&mut self) {
        self.stop();
        // Join the local driver so the watchdog can restore before Velopack replaces files.
        self.worker.take();
    }
    pub fn stop(&mut self) {
        self.session_watch = None;
        self.routing.lock().unwrap().session(true);
        for (id, peer) in &self.peers {
            self.diagnostics.ended(id, &peer.name, End::Manual)
        }
        if self.state.role.is_some() {
            self.diagnostics.technical(Technical::RoleStopped)
        }
        self.diagnostics.reset();
        self.attempted = false;
        self.retry_lost = false;
        self.peers.clear();
        self.release_displays();
        self.requests.clear();
        self.run = None;
        if let Some(d) = self.discovery.as_mut() {
            d.withdraw()
        }
        self.blocked.clear();
        self.state.stop();
    }
    pub fn revoke(&mut self, id: &str) -> Result<()> {
        let mut next = self.trust.clone();
        next.peers.remove(id);
        if !self.settings.client
            || self.settings.pin.as_deref() == Some(id)
            || self.peers.contains_key(id)
        {
            self.disconnect(id);
        }
        self.store
            .save_trust(&next)
            .inspect_err(|e| self.diagnostics.save_failed(Area::Trust, e))?;
        self.live.publish(&next);
        self.trust = next;
        Ok(())
    }
    pub fn identify(&self, items: Vec<(String, String, String)>) -> Result<()> {
        ensure!(!self.settings.client);
        let codes = |id: &str| {
            items
                .iter()
                .filter(|(peer, _, _)| peer == id)
                .map(|(_, d, c)| (d.clone(), c.clone()))
                .collect()
        };
        monitors::identify(codes("local"));
        for (id, p) in &self.peers {
            let _ = p.link.sender.try_send(Packet::Identify(codes(id)));
        }
        Ok(())
    }
    pub fn disconnect(&mut self, id: &str) {
        if self.settings.client {
            self.stop()
        } else {
            self.blocked.insert(id.into());
            if let Some(p) = self.peers.remove(id) {
                self.diagnostics.ended(id, &p.name, End::Manual)
            }
        }
    }
    fn handle(&mut self, notice: Notice) -> Result<()> {
        match notice {
            Notice::Select(id, serial, request) => self.receive_selection(id, serial, request),
            Notice::DisplayResult(id, serial, result) => {
                if let Some(peer) = self.peers.get_mut(&id)
                    && peer.link.conn.stable_id() == serial
                    && peer.displays.accept(&result)
                {
                    let warning = result.failure.map(|failure| {
                        (
                            peer.name.clone(),
                            failure,
                            peer.requested
                                .as_ref()
                                .is_some_and(|(_, ids)| ids.is_empty()),
                        )
                    });
                    peer.screens = result.actual.clone();
                    peer.display_result = Some(result);
                    if let Some((name, failure, restoring)) = warning {
                        self.warn_display(&name, failure, restoring);
                    }
                }
            }
            Notice::Ask(r) => self.requests.push_back(r),
            Notice::Failed(e) => self.status = e,
            Notice::Ready(id, peer, ack) => {
                ensure!(
                    !self.blocked.contains(&id)
                        && !ack.is_closed()
                        && !self.peers.contains_key(&id)
                );
                let mut trust = self.trust.clone();
                trust.peers.insert(id.clone(), peer.name.clone());
                self.store
                    .save_trust(&trust)
                    .inspect_err(|e| self.diagnostics.save_failed(Area::Trust, e))?;
                self.live.publish(&trust);
                self.trust = trust;
                if self.settings.client {
                    let mut s = self.settings.clone();
                    s.pin = Some(id.clone());
                    s.target = peer.name.clone();
                    self.store
                        .save("settings.json", &s)
                        .inspect_err(|e| self.diagnostics.save_failed(Area::Settings, e))?;
                    self.settings = s;
                }
                ensure!(ack.send(()).is_ok());
                self.diagnostics.connected(&id, &peer.name);
                if self.worker.is_some() {
                    peer.link.enqueue(Packet::Screens(self.catalog()));
                }
                self.peers.insert(id, *peer);
                self.status.clear()
            }
            Notice::Screens(id, serial, list) => {
                if let Some(peer) = self.peers.get_mut(&id)
                    && peer.link.conn.stable_id() == serial
                {
                    if peer.available.is_empty() && !list.active.is_empty() {
                        self.new_peer = true;
                    }
                    peer.available = list
                        .available()
                        .ok_or_else(|| anyhow::anyhow!("Неверный список экранов"))?;
                    peer.screens = list.active
                }
            }
        }
        Ok(())
    }
    pub fn apply(&mut self, book: &crate::book::Book) -> Result<()> {
        self.choose_displays(book);
        self.state.selected = book.active.clone();
        let mut route = self.routing.lock().unwrap();
        if self.state.role == Some(Role::Host) && !self.suspended && !route.paused {
            self.route(book, &mut route)?;
        }
        self.state.route = if route.capture.is_some() {
            switchly_rules::Route::Managed
        } else {
            switchly_rules::Route::Windows
        };
        route.grants.clear();
        for (id, peer) in &self.peers {
            let active = !route.paused
                && (self.settings.client || route.tiles.iter().any(|t| &t.peer == id));
            if active {
                route
                    .grants
                    .push((peer.clip.clone(), peer.link.clone(), self.settings.mode));
            }
            if let Some(policy) = peer.clip.set(self.settings.mode, active) {
                peer.link.enqueue(policy);
            }
        }
        Ok(())
    }
    fn route(&self, book: &crate::book::Book, route: &mut HostRouting) -> Result<()> {
        // Snapshot each activation once. Frames already queued on an older
        // route must never acquire the new revision at send time.
        let links: BTreeMap<_, _> = self
            .peers
            .iter()
            .filter_map(|(id, p)| {
                let mut link = p.link.clone();
                link.activation = p.clip.remote_activation()?;
                Some((id.clone(), link))
            })
            .collect();
        let next = book
            .current()
            .map(|p| {
                switchly_rules::layout::effective(&p.tiles, |t| {
                    let list = if t.peer == "local" {
                        &self.local
                    } else {
                        &self
                            .peers
                            .get(&t.peer)
                            .filter(|_| links.contains_key(&t.peer))?
                            .screens
                    };
                    list.iter().find(|d| d.id == t.id).map(|d| d.rect)
                })
            })
            .unwrap_or_default();
        // A reconnect can replace a QUIC stream between UI polls without
        // changing a single tile. Never keep sending to the previous session.
        let sessions: BTreeMap<_, _> = links
            .iter()
            .filter(|(id, _)| next.iter().any(|t| &t.peer == *id))
            .map(|(id, p)| (id.clone(), (p.conn.stable_id(), p.activation)))
            .collect();
        if next == route.tiles && sessions == route.routed_sessions {
            return Ok(());
        }
        let replaced = sessions.iter().any(|(id, serial)| {
            route
                .routed_sessions
                .get(id)
                .is_some_and(|old| old != serial)
        });
        if !next.is_empty()
            && !replaced
            && let Some(c) = &route.capture
        {
            c.update(next.clone(), links)?;
            route.tiles = next;
            route.routed_sessions = sessions;
            return Ok(());
        }
        route.capture = None;
        route.tiles.clear();
        if !next.is_empty() {
            route.epoch += 1 << 32;
            route.capture = Capture::start(
                next.clone(),
                links,
                route.epoch,
                self.diagnostics.recorder(),
            )?;
            if route.capture.is_none() {
                // Keep permissions off and retry with this preset when the desktop returns.
                route.routed_sessions.clear();
                return Ok(());
            }
            route.tiles = next;
        }
        route.routed_sessions = sessions;
        Ok(())
    }
    pub fn power(&mut self, suspended: bool) {
        self.suspended = suspended;
        if suspended {
            let role = self.state.role;
            self.stop();
            self.state.role = role;
        } else {
            self.next = Instant::now();
        }
    }
    pub fn poll(&mut self) {
        if let Some(d) = &mut self.discovery {
            self.hosts = d.poll();
            self.hosts.retain(|h| h.id != self.me.id())
        }
        while let Some(n) = self.run.as_mut().and_then(|r| r.rx.try_recv().ok()) {
            if let Err(e) = self.handle(n) {
                self.status = e.to_string()
            }
        }
        self.requests.retain_mut(|r| {
            matches!(
                r.finished.try_recv(),
                Err(oneshot::error::TryRecvError::Empty)
            )
        });
        let mut lost = false;
        let mut lost_participant = false;
        let mut left_participant = false;
        self.peers.retain(|id, p| {
            let reason = p.link.conn.close_reason();
            if reason.is_none() && !p.link.sender.is_closed() {
                return true;
            }
            let end = p
                .link
                .end
                .get()
                .copied()
                .unwrap_or_else(|| session_end(reason));
            lost |= end != End::Manual;
            if self.settings.client || p.participates() {
                left_participant = true;
                lost_participant |= end != End::Manual;
            }
            self.diagnostics.ended(id, &p.name, end);
            false
        });
        if left_participant && !self.peers.values().any(Peer::participates) {
            // Do not wait for the next UI refresh or the display grace period.
            let mut route = self.routing.lock().unwrap();
            route.capture = None;
            route.routed_sessions.clear();
            route.tiles.clear();
            self.state.route = switchly_rules::Route::Windows;
            drop(route);
            if lost_participant && !self.selected.is_empty() {
                self.restore.arm(Instant::now());
            } else {
                self.release_displays();
            }
        }
        // The client task can finish one poll after its peer disappears.
        self.retry_lost |= lost && self.settings.client;
        if self.run.as_ref().is_some_and(|r| r.task.is_finished()) {
            self.run = None;
            self.next = Instant::now()
                + if std::mem::take(&mut self.retry_lost) {
                    Duration::ZERO
                } else {
                    Duration::from_secs(3)
                };
        }
        if self.state.retry(self.run.is_some(), self.suspended) && Instant::now() >= self.next {
            self.next = Instant::now() + Duration::from_secs(2);
            if let Err(e) = self.launch() {
                self.status = e.to_string()
            }
        }
        self.driver_tick();
        // Display driver queries can stall a window move across monitors.
        // Consume only completed scans and keep at most one in flight.
        if let Some(scan) = &mut self.display_scan {
            match scan.try_recv() {
                Ok(displays) => {
                    self.local = displays;
                    self.display_scan = None;
                }
                Err(oneshot::error::TryRecvError::Closed) => self.display_scan = None,
                Err(oneshot::error::TryRecvError::Empty) => {}
            }
        }
        if self.worker.is_none() && self.display_scan.is_none() && self.refresh <= Instant::now() {
            let (tx, rx) = oneshot::channel();
            self.runtime.spawn_blocking(move || {
                let _ = tx.send(monitors::enumerate());
            });
            self.display_scan = Some(rx);
            self.refresh = Instant::now() + Duration::from_secs(2);
        }
        let mut route = self.routing.lock().unwrap();
        if route.paused {
            self.state.route = switchly_rules::Route::Windows;
        }
        if route.capture.as_ref().is_some_and(Capture::stopped) {
            let emergency = route.capture.take().is_some_and(|c| c.emergency());
            route.tiles.clear();
            drop(route);
            self.state.capture_ended(emergency);
            if emergency {
                self.stop()
            }
            self.status = "Управление возвращено на хост".into()
        }
    }
}
impl Drop for Service {
    fn drop(&mut self) {
        self.stop()
    }
}
fn finish_session(conn: &Connection, timed_out: bool) {
    if conn.close_reason().is_none() {
        conn.close(1u32.into(), if timed_out { b"timeout" } else { b"error" });
    }
}
fn session_end(reason: Option<quinn::ConnectionError>) -> End {
    use quinn::ConnectionError::*;
    match reason {
        Some(ApplicationClosed(c))
            if c.error_code == 0u32.into() && c.reason.as_ref() == b"stop" =>
        {
            End::Manual
        }
        Some(TimedOut) => End::Timeout,
        Some(ApplicationClosed(c)) if c.reason.as_ref() == b"timeout" => End::Timeout,
        Some(ApplicationClosed(c)) if matches!(c.reason.as_ref(), b"busy" | b"backpressure") => {
            End::Busy
        }
        _ => End::Lost,
    }
}
struct Context {
    managed: bool,
    barrier: Barrier,
    log: Recorder,
    me: Arc<Identity>,
    settings: Settings,
    trust: LiveTrust,
    tx: mpsc::Sender<Notice>,
}
impl Context {
    async fn serve(&self, conn: Connection, pin: Option<&str>) {
        if let Err(e) = self.exchange(&conn, pin).await {
            self.log.technical(Technical::SessionFailed);
            finish_session(&conn, e.is::<tokio::time::error::Elapsed>());
            let _ = self
                .tx
                .try_send(Notice::Failed(format!("Сеанс завершён · {e}")));
        }
        finish_session(&conn, false);
    }
    async fn exchange(&self, conn: &Connection, pin: Option<&str>) -> Result<()> {
        let side = Side {
            me: &self.me,
            name: &self.settings.name,
            expected: pin,
            trusted: &|id| self.trust.known(id),
        };
        let (finished_tx, finished) = oneshot::channel();
        let session = pair::authenticate_for(
            Duration::from_secs(90),
            conn,
            side,
            |name, code| async move {
                let (answer, rx) = oneshot::channel();
                let r = Request {
                    name,
                    code,
                    answer: Some(answer),
                    finished,
                    connection: conn.clone(),
                };
                self.tx.send(Notice::Ask(r)).await.is_ok() && rx.await.unwrap_or(false)
            },
        )
        .await
        .inspect_err(|e| self.log.failed(e.is::<tokio::time::error::Elapsed>()))?;
        drop(finished_tx);
        let (sender, mut outgoing) = mpsc::channel(512);
        let (ack, accepted) = oneshot::channel();
        let clip = crate::clipboard::Channel::default();
        let end = Arc::new(std::sync::OnceLock::new());
        let responses = sender.clone();
        let mut requests = DisplaySession::new(Role::Client, session.display_session);
        let peer = Peer {
            displays: DisplaySession::new(
                if pin.is_some() {
                    Role::Client
                } else {
                    Role::Host
                },
                session.display_session,
            ),
            display_result: None,
            requested: None,
            clip: clip.clone(),
            name: session.name.clone(),
            screens: vec![],
            available: vec![],
            link: Link {
                activation: 0,
                end: end.clone(),
                name: session.name.clone(),
                sender,
                conn: conn.clone(),
            },
        };
        self.tx
            .send(Notice::Ready(session.id.clone(), Box::new(peer), ack))
            .await
            .map_err(|_| anyhow::anyhow!("Остановлено"))?;
        timeout(Duration::from_secs(3), accepted).await??;
        let mut recv = session.recv;
        let mut send = session.send;
        let mut playback = Playback::new(session.name, self.log.clone());
        let local = Catalog {
            active: monitors::enumerate(),
            excluded: vec![],
        };
        pair::write(&mut send, &Packet::Screens(local.clone())).await?;
        let (screens_tx, mut screens_rx) = tokio::sync::watch::channel(local.clone());
        let sender = async {
            let mut tick = tokio::time::interval(Duration::from_millis(300));
            let mut previous = local.clone();
            let mut n = 0;
            loop {
                let packet = tokio::select! {
                p=outgoing.recv()=>p.ok_or_else(||anyhow::anyhow!("Остановлено"))?,
                _=tick.tick()=>{
                n+=1;
                if !self.managed && n%5==0 && let Ok(screens)=tokio::task::spawn_blocking(monitors::enumerate).await && screens!=previous.active{
                previous.active=screens;
                screens_tx.send_replace(previous.clone());Packet::Screens(previous.clone())
                }else{Packet::Ping}
                }
                };
                if let Packet::Screens(list) = &packet
                    && (list.active != previous.active || list.excluded != previous.excluded)
                {
                    previous = list.clone();
                    screens_tx.send_replace(previous.clone());
                }
                if self.barrier.allows(&packet) {
                    timeout(Duration::from_millis(900), pair::write(&mut send, &packet)).await??;
                }
            }
        };
        let labels = std::sync::Mutex::new(Labels::default());
        let show = async {
            loop {
                tokio::time::sleep(Duration::from_millis(150)).await;
                if let Some(batch) = labels.lock().unwrap().take() {
                    monitors::identify(batch)
                }
            }
        };
        let receiver = async {
            let mut desktop = self.barrier.1.subscribe();
            let mut paused = *desktop.borrow_and_update();
            loop {
                // Keep a partial length-prefixed read and its deadline intact across
                // desktop transitions. Even a coalesced lock/unlock revokes holds.
                let read = timeout(Duration::from_millis(1800), pair::read(&mut recv));
                tokio::pin!(read);
                let packet: Packet = loop {
                    tokio::select! {
                        biased;
                        change = desktop.changed(), if self.settings.client => {
                            change?;
                            paused = *desktop.borrow_and_update();
                            let stopped = playback.stop();
                            if !paused {
                                stopped?;
                                playback.participate(clip.remote_activation().is_some())?;
                            }
                        }
                        packet = &mut read => break packet??,
                    }
                };
                if self.settings.client && !paused && screens_rx.has_changed()? {
                    screens_rx.mark_unchanged();
                    playback.displays_changed()?;
                }
                match packet {
                    Packet::Select(request) => {
                        ensure!(self.settings.client);
                        if self.managed {
                            if request.session == session.display_session {
                                self.tx
                                    .try_send(Notice::Select(
                                        session.id.clone(),
                                        conn.stable_id(),
                                        request,
                                    ))
                                    .map_err(|_| anyhow::anyhow!("Очередь заполнена"))?;
                            }
                            continue;
                        }
                        let current = screens_rx.borrow().clone();
                        let available = current
                            .available()
                            .ok_or_else(|| anyhow::anyhow!("Неверный список экранов"))?;
                        let state = requests.receive(&request, &available);
                        if state == RequestState::Stale
                            || request.session != session.display_session
                        {
                            continue;
                        }
                        // Headless clients without an owner cannot change the desktop.
                        let failure =
                            if matches!(state, RequestState::Invalid | RequestState::Unavailable) {
                                DisplayFailure::Unavailable
                            } else {
                                DisplayFailure::RecoveryUnavailable
                            };
                        responses
                            .try_send(Packet::DisplayResult(DisplayResult {
                                session: request.session,
                                revision: request.revision,
                                actual: current.active,
                                failure: Some(failure),
                            }))
                            .map_err(|_| anyhow::anyhow!("Очередь заполнена"))?;
                    }
                    Packet::DisplayResult(result) => {
                        ensure!(!self.settings.client);
                        self.tx
                            .try_send(Notice::DisplayResult(
                                session.id.clone(),
                                conn.stable_id(),
                                result,
                            ))
                            .map_err(|_| anyhow::anyhow!("Очередь заполнена"))?;
                    }
                    Packet::Ping => {}
                    Packet::Policy {
                        mode,
                        active,
                        revision,
                    } => {
                        clip.receive(mode, active, revision)?;
                        // Only the host's active flag describes preset membership.
                        if self.settings.client && !paused {
                            if active {
                                playback.participate(true)?;
                            } else {
                                playback.stop()?;
                            }
                        }
                    }
                    Packet::Identify(codes) => {
                        ensure!(self.settings.client && codes.len() <= 64);
                        labels.lock().unwrap().publish(codes);
                    }
                    Packet::Screens(list) => {
                        ensure!(list.available().is_some());
                        self.tx
                            .try_send(Notice::Screens(session.id.clone(), conn.stable_id(), list))
                            .map_err(|_| anyhow::anyhow!("Очередь заполнена"))?;
                    }
                    Packet::Input(activation, f) => {
                        ensure!(self.settings.client);
                        if paused || *desktop.borrow() || !clip.allows_input(activation) {
                            continue;
                        }
                        // Frames queued before a mode change can refer to vanished coordinates.
                        if f.target.as_ref().is_some_and(|(id, point)| {
                            !screens_rx
                                .borrow()
                                .active
                                .iter()
                                .any(|d| d.id == *id && d.rect.contains(*point))
                        }) {
                            playback.stop()?;
                            continue;
                        }
                        if let Err(error) = playback.accept(f, &screens_rx.borrow().active) {
                            if *desktop.borrow() || crate::host_session::current() != Some(false) {
                                let _ = playback.stop();
                            } else {
                                return Err(error);
                            }
                        }
                    }
                }
            }
        };
        let result: Result<()> = tokio::select! {a=sender=>a,b=receiver=>b,r=crate::clipboard::run(conn,&clip)=>r,_=show=>Ok(()),_=conn.closed()=>Ok(())};
        if result
            .as_ref()
            .is_err_and(|e| e.is::<tokio::time::error::Elapsed>())
        {
            let _ = end.set(End::Timeout);
        }
        playback.stop()?;
        result
    }
}
impl Service {
    pub fn configure_start(&mut self, next: Settings) -> Result<()> {
        next.role()?;
        self.configure(next)?;
        self.start()
    }
}
impl Settings {
    pub fn launch(&self, login: bool) -> Option<bool> {
        (!login || self.startup).then_some(self.auto)
    }
}

#[derive(Default)]
struct Labels(Option<Vec<(String, String)>>);
impl Labels {
    fn publish(&mut self, v: Vec<(String, String)>) {
        self.0 = Some(v)
    }
    fn take(&mut self) -> Option<Vec<(String, String)>> {
        self.0.take()
    }
}
#[test]
fn lock_rejects_queued_input_but_allows_release_and_new_capture() {
    use switchly_rules::wire::Frame;
    let mut host = HostRouting::default();
    host.session(false);
    host.epoch = 1 << 32;
    let frame = |epoch, target| {
        Packet::Input(
            1,
            Frame {
                epoch,
                target,
                seq: 1,
                action: None,
            },
        )
    };
    let target = || Some(("screen".to_owned(), (0, 0)));
    let old = frame(host.epoch + 7, target());
    assert!(host.barrier.allows(&old));
    host.session(true);
    assert!(!host.barrier.allows(&old));
    assert!(host.barrier.allows(&frame(host.epoch + 8, None)));
    assert!(host.barrier.allows(&Packet::Ping));
    host.session(false);
    assert!(!host.barrier.allows(&old));
    assert!(
        host.barrier
            .allows(&frame(host.epoch + (1 << 32), target()))
    );
}

#[test]
fn last_identify_survives_ping() {
    let mut q = Labels::default();
    for s in ["A1", "B2"] {
        q.publish(vec![("screen".into(), s.into())])
    }
    assert!(matches!(Packet::Ping, Packet::Ping));
    assert_eq!(q.take().unwrap()[0].1, "B2");
    assert!(q.take().is_none());
}

#[tokio::test]
async fn two_endpoints_pair_exchange_and_reconnect() -> Result<()> {
    // Isolated loopback connections only. No capture, playback or clipboard permissions.
    let addr = "127.0.0.1:0".parse()?;
    let h = Arc::new(Identity::generate()?);
    let c = Arc::new(Identity::generate()?);
    let s = transport::server(addr, &h.cert, &h.key)?;
    let client = transport::client(addr, &h.cert)?;
    let (htx, mut hr) = mpsc::channel(16);
    let (ctx, mut cr) = mpsc::channel(16);
    let dir = std::env::temp_dir().join(format!("sw-loop-log-{}", std::process::id()));
    let d = Diagnostics::new(dir.clone());
    let host = Context {
        managed: false,
        barrier: Barrier::default(),
        log: d.recorder(),
        me: h.clone(),
        settings: Settings {
            name: "Host".into(),
            mode: 3,
            ..Default::default()
        },
        tx: htx,
        trust: Default::default(),
    };
    let remote = Context {
        managed: false,
        barrier: Barrier::default(),
        log: d.recorder(),
        me: c.clone(),
        settings: Settings {
            name: "Client".into(),
            client: true,
            mode: 3,
            ..Default::default()
        },
        tx: ctx,
        trust: Default::default(),
    };
    for known in [false, true] {
        let (a, b) = tokio::join!(client.connect(s.local_addr()?, transport::NAME)?, async {
            s.accept().await.unwrap().await
        });
        let (a, b) = (a?, b?);
        let check = async {
            if !known {
                let Some(Notice::Ask(mut left)) = hr.recv().await else {
                    anyhow::bail!("no host request")
                };
                let Some(Notice::Ask(mut right)) = cr.recv().await else {
                    anyhow::bail!("no client request")
                };
                assert_eq!(left.code, right.code);
                left.answer(true);
                assert!(timeout(Duration::from_millis(50), hr.recv()).await.is_err());
                right.answer(true);
            }
            let Some(Notice::Ready(hid, mut hp, ha)) = hr.recv().await else {
                anyhow::bail!("no host session")
            };
            let Some(Notice::Ready(cid, cp, ca)) = cr.recv().await else {
                anyhow::bail!("no client session")
            };
            assert_eq!(hid, c.id());
            assert_eq!(cid, h.id());
            host.trust.publish(&Trust {
                owner: cid.clone(),
                peers: BTreeMap::from([(hid.clone(), "Client".into())]),
            });
            remote.trust.publish(&Trust {
                owner: hid,
                peers: BTreeMap::from([(cid, "Host".into())]),
            });
            ha.send(()).unwrap();
            ca.send(()).unwrap();
            for (index, events) in [&mut hr, &mut cr].into_iter().enumerate() {
                let Some(Notice::Screens(_, _, screens)) = events.recv().await else {
                    anyhow::bail!("no inventory")
                };
                assert!(!screens.active.is_empty());
                if index == 0 {
                    let request = hp
                        .displays
                        .issue(
                            1,
                            vec![screens.active[0].id.clone()],
                            &screens.available().unwrap(),
                        )
                        .unwrap();
                    assert!(hp.link.enqueue(Packet::Select(request)));
                }
            }
            let Some(Notice::DisplayResult(_, serial, result)) = hr.recv().await else {
                anyhow::bail!("no display response")
            };
            assert_eq!(serial, hp.link.conn.stable_id());
            assert!(hp.displays.accept(&result));
            assert!(matches!(
                result.failure,
                Some(DisplayFailure::RecoveryUnavailable)
            ));
            assert!(!hp.clip.state().1.receive && !cp.clip.state().1.send);
            Ok::<_, anyhow::Error>(())
        };
        let pin = h.id();
        tokio::select! {
        r=timeout(Duration::from_secs(6),check)=>r??,
        a=host.exchange(&b,None)=>anyhow::bail!("Host stopped: {a:?}"),
        b=remote.exchange(&a,Some(&pin))=>anyhow::bail!("Client stopped: {b:?}")
        }
    }
    drop(d);
    std::fs::remove_dir_all(dir)?;
    Ok(())
}
