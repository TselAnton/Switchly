fn trace(step: &str) {
    if crate::smoke() {
        use std::io::Write;
        let path = std::env::current_exe().unwrap().with_extension("smoke");
        if let Ok(mut f) = std::fs::OpenOptions::new()
            .append(true)
            .create(true)
            .open(path)
        {
            let _ = writeln!(f, "{step}");
        }
    }
}
use crate::tray::{Event, Tray, startup};
use anyhow::{Result, ensure};
use eframe::egui::{self, ViewportCommand as Window};
use serde::Deserialize;
use serde_json::{Value, json};
use std::time::{Duration, Instant};
use switchly::{book::Book, service::Service, store::Store};
use wry::{Rect, WebView, WebViewBuilder, dpi::*};

#[derive(Deserialize)]
struct Command {
    #[serde(rename = "type")]
    kind: String,
    data: Value,
}

fn primary_button(swapped: bool) -> u16 {
    use windows_sys::Win32::UI::Input::KeyboardAndMouse::{VK_LBUTTON, VK_RBUTTON};
    if swapped { VK_RBUTTON } else { VK_LBUTTON }
}

// WebView2 may deliver the press to the page instead of the parent caption.
// Resume a native move only while the user is still holding the primary button.
fn drag_caption(window: isize) {
    use windows_sys::Win32::{
        Foundation::{HWND, POINT},
        UI::{
            Input::KeyboardAndMouse::{GetAsyncKeyState, ReleaseCapture},
            WindowsAndMessaging::{
                GetCursorPos, GetSystemMetrics, HTCAPTION, PostMessageW, SM_SWAPBUTTON,
                WM_NCLBUTTONDOWN,
            },
        },
    };
    let mut p = POINT::default();
    // Window belongs to the eframe UI thread. Use the OS cursor, never coordinates from IPC.
    unsafe {
        let button = primary_button(GetSystemMetrics(SM_SWAPBUTTON) != 0);
        if GetAsyncKeyState(button as i32) < 0 && GetCursorPos(&mut p) != 0 {
            let point = (p.x as u16 as u32) | ((p.y as u16 as u32) << 16);
            ReleaseCapture();
            PostMessageW(
                window as HWND,
                WM_NCLBUTTONDOWN,
                HTCAPTION as usize,
                point as isize,
            );
        }
    }
}

pub struct Desktop {
    window: isize,
    tray: Tray,
    hidden: bool,
    compact: Option<egui::Rect>,
    web: WebView,
    events: crossbeam_channel::Receiver<String>,
    service: Service,
    book: Book,
    store: Store,
    ready: bool,
    last: String,
    size: [u32; 2],
    refresh: Instant,
    exit: bool,
    smoke: u8,
    log_failure: u64,
    opening: Option<std::thread::JoinHandle<std::io::Result<()>>>,
    feed: switchly::diagnostics::Feed,
    updates: switchly::update::Updates,
}
impl Desktop {
    pub fn open(cc: &eframe::CreationContext<'_>, store: Store) -> Result<Self> {
        use raw_window_handle::{HasWindowHandle, RawWindowHandle};
        let RawWindowHandle::Win32(handle) = cc.window_handle()?.as_raw() else {
            anyhow::bail!("Требуется Windows")
        };
        let (tx, events) = crossbeam_channel::bounded(128);
        let ctx = cc.egui_ctx.clone();
        let mut service = Service::new(store.clone())?;
        trace("opening");
        let book: Book = store.load("presets.json")?;
        book.validate()?;
        let web = WebViewBuilder::new()
            .with_incognito(true)
            .with_devtools(false)
            .with_background_color((30, 31, 37, 255))
            .with_navigation_handler(|url| {
                url == "about:blank" || url.starts_with("data:text/html")
            })
            .with_new_window_req_handler(|_, _| wry::NewWindowResponse::Deny)
            .with_ipc_handler(move |request| {
                if request.body().len() <= 1_000_000 {
                    let _ = tx.try_send(request.body().clone());
                    ctx.request_repaint();
                }
            })
            .with_html(include_str!("../ui/index.html"))
            .build_as_child(cc)?;
        trace("web");
        if service.settings.launch(false) == Some(true)
            && let Err(e) = service.start()
        {
            service.status = e.to_string()
        }
        let mut tray = Tray::new(cc.egui_ctx.clone(), handle.hwnd.get())?;
        if let Err(e) = tray.shortcuts(&book, service.settings.client) {
            service.status = e.to_string()
        }
        Ok(Self {
            window: handle.hwnd.get(),
            tray,
            compact: None,
            hidden: false,
            web,
            events,
            service,
            book,
            store,
            ready: false,
            last: String::new(),
            size: [0, 0],
            refresh: Instant::now(),
            exit: false,
            smoke: 0,
            log_failure: 0,
            opening: None,
            feed: Default::default(),
            updates: Default::default(),
        })
    }
    fn snapshot(&self) -> Value {
        let s = &self.service;
        let hosts = s
            .hosts
            .iter()
            .map(|h| json!({"id":h.id,"name":h.name}))
            .collect::<Vec<_>>();
        let peers = s
            .peers
            .iter()
            .map(|(id, p)| {let (epoch,d)=p.clip.state();json!({"id":id,"name":p.name,"screens":p.screens,"mode":match (d.send,d.receive){(true,true)=>0,(true,false)=>1,(false,true)=>2,_=>3},"granted":epoch!=0 && (d.send||d.receive)})})
            .collect::<Vec<_>>();
        let request = s
            .requests
            .front()
            .map(|r| json!({"name":r.name,"code":r.code,"waiting":r.waiting()}));
        json!({"logFailure":self.log_failure,"offer":self.updates.offer.as_ref().map(|v|&v.version),"version":switchly::channel::version(),"develop":switchly::channel::DEVELOP,"settings":s.settings,"book":self.book,"hosts":hosts,"local":s.local,"running":s.state.role.is_some(),"peers":peers,"trust":s.trust.peers,"request":request,"status":s.status})
    }
    fn command(&mut self, ctx: &egui::Context, cmd: Command) -> Result<()> {
        if crate::smoke() {
            trace(match cmd.kind.as_str() {
                "ready" => "ready",
                "painted" => "painted",
                "restored" => "restored",
                "fault" => "js-error",
                _ => "command",
            })
        }
        let d = cmd.data;
        match cmd.kind.as_str() {
            "painted" if crate::smoke() => {
                self.smoke = 1;
                self.visible(ctx, false)
            }
            "restored" if crate::smoke() => {
                self.exit = true;
                ctx.send_viewport_cmd(Window::Close);
            }
            "ready" => {
                self.feed.ready();
                self.ready = true;
                self.last.clear()
            }
            "book" => {
                ensure!(!self.service.settings.client);
                let next: Book = serde_json::from_value(d)?;
                next.validate()?;
                let result = self.tray.shortcuts(&next, false).and_then(|_| {
                    self.book
                        .commit(next, |b| self.store.save("presets.json", b))
                });
                if let Err(ref e) = result {
                    self.service
                        .diagnostics
                        .save_failed(switchly::diagnostics::Area::Presets, e);
                    let _ = self.tray.shortcuts(&self.book, false);
                }
                result?;
            }
            "install" => {
                self.updates.consent(d.as_str().unwrap_or_default())?;
                self.service.status = "Загрузка и проверка обновления…".into();
            }
            "logs" if self.opening.is_none() => {
                let dir = self.service.diagnostics.folder.clone();
                self.opening = Some(
                    std::thread::Builder::new()
                        .name("open-logs".into())
                        .spawn(move || switchly::diagnostics::reveal(&dir))?,
                );
            }
            "update" => self.updates.check(true),
            "later" => self.updates.offer = None,
            "identify" => self.service.identify(serde_json::from_value(d)?)?,
            "settings" => {
                let next: switchly::service::Settings = serde_json::from_value(d)?;
                let old_client = self.service.settings.client;
                let old = self.service.settings.startup;
                let changed = old != next.startup;
                if changed {
                    startup(next.startup)?;
                }
                if let Err(e) = self.service.configure(next) {
                    if changed {
                        startup(old)?
                    }
                    return Err(e);
                }
                if old_client != self.service.settings.client {
                    self.tray
                        .shortcuts(&self.book, self.service.settings.client)?
                }
            }
            "start" => self.service.configure_start(serde_json::from_value(d)?)?,
            "stop" => self.service.stop(),
            "revoke" => self.service.revoke(d.as_str().unwrap_or_default())?,
            "disconnect" => self.service.disconnect(d.as_str().unwrap_or_default()),
            "pair" => {
                if let Some(r) = self.service.requests.front_mut() {
                    ensure!(d["code"] == r.code);
                    r.answer(d["yes"] == true)
                }
            }
            "caption" => drag_caption(self.window),
            "hide" => self.visible(ctx, false),
            "min" => ctx.send_viewport_cmd(Window::Minimized(true)),
            "max" => ctx.send_viewport_cmd(Window::Maximized(
                !ctx.input(|i| i.viewport().maximized.unwrap_or(false)),
            )),
            _ => {}
        }
        Ok(())
    }
    fn visible(&mut self, ctx: &egui::Context, show: bool) {
        if let Some(r) = self.compact.take() {
            ctx.send_viewport_cmd(Window::MinInnerSize(egui::vec2(1030., 555.)));
            ctx.send_viewport_cmd(Window::InnerSize(r.size()));
            ctx.send_viewport_cmd(Window::OuterPosition(r.min));
        }
        self.hidden = !show;
        ctx.send_viewport_cmd(Window::Visible(show));
        if show {
            ctx.send_viewport_cmd(Window::Minimized(false));
            ctx.send_viewport_cmd(Window::Focus)
        }
    }
    fn tray_event(&mut self, ctx: &egui::Context, event: Event) -> Result<()> {
        match event {
            Event::Menu => {
                if let Some(e) = self.tray.menu(
                    &self.book,
                    self.service.settings.client,
                    self.service.state.role.is_some(),
                ) {
                    self.tray_event(ctx, e)?
                }
            }
            Event::Open => self.visible(ctx, true),
            Event::Run => {
                if self.service.state.role.is_some() {
                    self.service.stop()
                } else {
                    self.service.start()?
                }
            }
            Event::Exit => {
                self.service.stop();
                self.exit = true;
                ctx.send_viewport_cmd(Window::Close)
            }
            Event::Select(i) => {
                if !self.service.settings.client
                    && let Some(p) = self.book.presets.get(i)
                {
                    let mut next = self.book.clone();
                    next.select(&p.id)?;
                    self.book
                        .commit(next, |b| self.store.save("presets.json", b))
                        .inspect_err(|e| {
                            self.service
                                .diagnostics
                                .save_failed(switchly::diagnostics::Area::Presets, e)
                        })?
                }
            }
            Event::Power(sleep) => self.service.power(sleep),
        }
        Ok(())
    }
    fn tick(&mut self, ctx: &egui::Context) -> Result<()> {
        if ctx.input(|i| i.viewport().close_requested()) {
            ctx.send_viewport_cmd(Window::CancelClose);
            self.visible(ctx, false);
        }
        for event in self.tray.events() {
            if let Err(e) = self.tray_event(ctx, event) {
                self.service.status = e.to_string()
            }
        }
        if self.exit {
            return Ok(());
        }
        let size = ctx.screen_rect().size() * ctx.pixels_per_point();
        let size = [size.x as u32, size.y as u32];
        if size != self.size && !size.contains(&0) {
            self.web.set_bounds(Rect {
                position: PhysicalPosition::new(0, 0).into(),
                size: PhysicalSize::new(size[0], size[1]).into(),
            })?;
            self.size = size;
        }
        if self.smoke == 1 {
            trace("show");
            self.smoke = 2;
            self.visible(ctx, true)
        } else if self.smoke == 2 {
            self.smoke = 3;
            trace("shown");
            self.web
                .evaluate_script("if(document.querySelector('#run'))send('restored')")?
        }
        if !crate::smoke() {
            self.updates.check(false)
        }
        if let Some(result) = self.updates.poll() {
            use switchly::update::Outcome;
            match result {
                Ok(Outcome::Checked(offer)) => {
                    if offer.is_none() {
                        self.service.status = "Обновлений нет".into()
                    }
                    self.updates.offer = offer;
                }
                Ok(Outcome::Ready(update)) => {
                    self.service.stop();
                    update.restart()?;
                    self.exit = true;
                    ctx.send_viewport_cmd(Window::Close);
                    return Ok(());
                }
                Err(e) => self.service.status = format!("Обновление недоступно · {e}"),
            }
        }
        if self.opening.as_ref().is_some_and(|t| t.is_finished())
            && let Some(t) = self.opening.take()
            && !matches!(t.join(), Ok(Ok(())))
        {
            self.service
                .diagnostics
                .technical(switchly::diagnostics::Technical::OpenFailed);
            self.log_failure += 1;
            self.service.status =
                "Не удалось открыть технические логи. Проверьте доступ к папке.".into();
        }
        self.service.poll();
        if self.hidden && self.compact.is_none() && !self.service.requests.is_empty() {
            let (r, m) = ctx.input(|i| {
                (
                    i.viewport().outer_rect.unwrap_or(i.screen_rect()),
                    i.viewport().monitor_size.unwrap_or(egui::vec2(1200., 720.)),
                )
            });
            self.compact = Some(r);
            ctx.send_viewport_cmd(Window::MinInnerSize(egui::vec2(480., 360.)));
            ctx.send_viewport_cmd(Window::InnerSize(egui::vec2(490., 390.)));
            ctx.send_viewport_cmd(Window::OuterPosition(egui::pos2(m.x - 510., m.y - 460.)));
            ctx.send_viewport_cmd(Window::Visible(true))
        } else if self.compact.is_some() && self.service.requests.is_empty() {
            self.visible(ctx, false)
        }

        while let Ok(raw) = self.events.try_recv() {
            let Ok(cmd) = serde_json::from_str::<Command>(&raw) else {
                continue;
            };
            let book = cmd.kind == "book";
            let result = self.command(ctx, cmd);
            if book {
                let message = result
                    .as_ref()
                    .err()
                    .map(ToString::to_string)
                    .unwrap_or_default();
                self.web
                    .evaluate_script(&format!("window.done({})", json!(message)))?;
            }
            if let Err(e) = result {
                self.service.status = e.to_string();
                self.last.clear()
            }
            self.refresh = Instant::now()
        }
        if self.ready && Instant::now() >= self.refresh {
            self.refresh = Instant::now() + Duration::from_millis(150);
            self.service.apply(&self.book)?;
            self.feed.sync(&self.service.diagnostics, |offset, rows| {
                serde_json::to_string(rows).is_ok_and(|json| {
                    self.web
                        .evaluate_script(&format!("window.appendJournal({json},{offset})"))
                        .is_ok()
                })
            });
            let state = self.snapshot().to_string();
            if self.last != state {
                self.web
                    .evaluate_script(&format!("window.syncState({state})"))?;
                if crate::smoke() && self.smoke == 0 {
                    trace("sync");
                    self.web.evaluate_script(
                        "if(document.querySelector(\x27#stage\x27)&&!running)send(\x27painted\x27)",
                    )?;
                }
                self.last = state;
            }
        }
        Ok(())
    }
}
impl eframe::App for Desktop {
    fn update(&mut self, ctx: &egui::Context, _: &mut eframe::Frame) {
        if self.exit {
            return;
        }
        if let Err(e) = self.tick(ctx) {
            self.service.stop();
            self.service.status = e.to_string();
        }
        ctx.request_repaint_after(Duration::from_millis(60));
    }
}

#[test]
fn caption_tracks_the_configured_primary_button() {
    use windows_sys::Win32::UI::Input::KeyboardAndMouse::{VK_LBUTTON, VK_RBUTTON};
    assert_eq!(primary_button(false), VK_LBUTTON);
    assert_eq!(primary_button(true), VK_RBUTTON);
}
