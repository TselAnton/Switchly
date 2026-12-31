use crate::service::{Service, Settings};
use anyhow::{Context, Result, ensure};
use serde_json::json;
use std::{
    io::{BufRead, Write},
    sync::mpsc,
    thread,
    time::Duration,
};
use switchly::{
    book::{Book, Preset},
    discovery::fingerprint,
    store::Store,
};
use switchly_rules::display::Tile;

fn node_service(store: Store) -> Result<Service> {
    let mut s = Service::new(store)?;
    s.enable_displays(crate::lab_driver()?);
    Ok(s)
}
pub fn run(input: impl BufRead + Send + 'static, mut output: impl Write, node: &str) -> Result<()> {
    let store = Store::open("data".into(), "private".into())?;
    let mut service = node_service(store.clone())?;
    let mut book = Book::default();
    let (tx, rx) = mpsc::sync_channel(1);
    let (resume, gate) = mpsc::sync_channel(1);
    let mut extra: Option<Service> = None;
    let mut events = [false; 4];
    let mut last_connection: Option<quinn::Connection> = None;
    let mut connections = 0u64;
    let mut loss = None;
    let mut input_ms = None;
    let mut restore_ms = None;
    writeln!(output, "SWNODE {node}")?;
    output.flush()?;
    thread::spawn(move || {
        for line in input.lines().map_while(Result::ok) {
            if tx.send(line).is_err() || gate.recv().is_err() {
                break;
            }
        }
    });
    loop {
        if let Some(client) = &mut extra {
            client.poll();
            client.apply(&Book::default())?;
        }
        let before_poll = std::time::Instant::now();
        let was_pending = service.restoring();
        service.poll();
        if !was_pending && service.restoring() {
            loss = Some(before_poll);
            input_ms = None;
            restore_ms = None;
        }
        if let Some(start) = loss {
            if service.state.route == switchly_rules::Route::Windows {
                input_ms.get_or_insert_with(|| start.elapsed().as_millis());
            }
            if !service.restoring() {
                if service.peers.is_empty() {
                    restore_ms = Some(start.elapsed().as_millis());
                }
                loss = None;
            }
        }
        service.apply(&book)?;
        let line = match rx.recv_timeout(Duration::from_millis(16)) {
            Ok(line) => line,
            Err(mpsc::RecvTimeoutError::Timeout) => continue,
            Err(_) => break,
        };
        let (cmd, param) = line.trim().split_once(' ').unwrap_or((line.trim(), ""));
        let s = &mut service;
        let remote = || s.peers.keys().next().cloned().context("no peer");
        match cmd {
            "exit" => break,
            "empty" => ensure!(
                s.configure_start(Settings {
                    client: true,
                    target: " ".into(),
                    ..Default::default()
                })
                .is_err()
            ),
            "rename" => s.configure_start(Settings {
                name: "Дом".into(),
                ..Default::default()
            })?,
            "replacement" => {
                let name = s.settings.name.clone();
                service = Service::new(Store::open("new-data".into(), "new-private".into())?)?;
                service.configure_start(Settings {
                    name,
                    ..Default::default()
                })?;
            }
            "extra" => {
                let mut client =
                    Service::new(Store::open("extra-data".into(), "extra-private".into())?)?;
                client.configure_start(Settings {
                    name: "Secondary".into(),
                    client: true,
                    target: s.settings.target.clone(),
                    ..Default::default()
                })?;
                extra = Some(client);
            }
            "extra_yes" => extra
                .as_mut()
                .context("extra client")?
                .requests
                .front_mut()
                .context("extra request")?
                .answer(true),
            "extra_stop" => extra = None,
            "forget_extra" => {
                let key = s
                    .trust
                    .peers
                    .iter()
                    .find(|(_, v)| v.as_str() == "Secondary")
                    .context("extra trust")?
                    .0
                    .clone();
                s.revoke(&key)?;
            }
            "host" | "client" => {
                let client = cmd == "client";
                let other = if node == "10" { "11" } else { "10" };
                s.configure_start(Settings {
                    name: format!("SWPAIR{node}"),
                    client,
                    target: if client {
                        format!("SWPAIR{other}")
                    } else {
                        String::new()
                    },
                    ..Default::default()
                })?;
            }
            "start" => s.start()?,
            "stop" => {
                book = Book::default();
                s.stop()
            }
            "invalid" => {
                ensure!(s.start().is_err());
                ensure!(
                    s.configure(Settings {
                        client: !s.settings.client,
                        ..s.settings.clone()
                    })
                    .is_err()
                );
            }
            "yes" | "no" => s
                .requests
                .front_mut()
                .context("request")?
                .answer(cmd == "yes"),
            "disconnect" => s.disconnect(&remote()?),
            "revoke" => s.revoke(&remote()?)?,
            "mode" => s.configure(Settings {
                mode: param.parse()?,
                ..s.settings.clone()
            })?,
            "sleep" | "wake" => s.power(cmd == "sleep"),
            "cycle_session" => {
                s.test_lock(true);
                s.test_lock(false);
            }
            "pause_session" | "resume_session" => s.test_lock(cmd == "pause_session"),
            "clear" => book = Book::default(),
            "reload" => {
                service.stop();
                book = Book::default();
                service = node_service(store.clone())?;
            }
            "layout" | "identify" => {
                let id = s
                    .peers
                    .iter()
                    .find(|(_, p)| p.name != "Secondary")
                    .map(|(id, _)| id.clone())
                    .context("main peer")?;
                let local = s.available();
                let pick = |d: &&switchly_rules::display::Display| {
                    if param == "second" {
                        u32::MAX - d.number
                    } else {
                        d.number
                    }
                };
                let a = local.iter().min_by_key(pick).context("local screen")?;
                let b = s.peers[&id]
                    .available
                    .iter()
                    .min_by_key(pick)
                    .context("remote screen")?;
                if cmd == "identify" {
                    s.identify(vec![(id, b.id.clone(), "B1".to_owned())])?;
                } else {
                    let mut tiles = vec![
                        Tile {
                            peer: "local".into(),
                            id: a.id.clone(),
                            area: a.rect,
                            native: a.rect,
                        },
                        Tile {
                            peer: id,
                            id: b.id.clone(),
                            area: switchly_rules::display::Rect {
                                x: if param == "left" {
                                    a.rect.x - b.rect.w
                                } else {
                                    a.rect.right()
                                },
                                y: a.rect.y,
                                ..b.rect
                            },
                            native: b.rect,
                        },
                    ];
                    if param == "both" {
                        let (id, peer) = s
                            .peers
                            .iter()
                            .find(|(_, p)| p.name == "Secondary")
                            .context("second peer")?;
                        let other = peer.available.first().context("secondary screen")?;
                        tiles.push(Tile {
                            peer: id.clone(),
                            id: other.id.clone(),
                            native: other.rect,
                            area: switchly_rules::display::Rect {
                                x: a.rect.x - other.rect.w,
                                y: a.rect.y,
                                ..other.rect
                            },
                        });
                    }
                    book = Book {
                        active: Some("lab".into()),
                        presets: vec![Preset {
                            id: "lab".into(),
                            name: "lab".into(),
                            tiles,
                            ..Default::default()
                        }],
                    };
                    book.validate()?;
                }
            }
            "state" => (),
            _ => crate::fixture(cmd, param)?,
        }
        service.apply(&book)?;
        let s = &service;
        let peer = s.peers.values().next();
        let (generation, d) = peer.map(|p| p.clip.state()).unwrap_or_default();
        for row in s.diagnostics.drain() {
            ensure!(!row.message.contains("Привет 世界"));
            for (flag, text) in events.iter_mut().zip([
                "Потеряна связь",
                "восстановлена.",
                "Курсор вернулся",
                "Курсор вышел",
            ]) {
                *flag |= row.message.contains(text);
            }
        }
        // Compare only live handles. Never expose Quinn's process-local identifier.
        let connection = s.test_connection();
        if connection.map(quinn::Connection::stable_id)
            != last_connection.as_ref().map(quinn::Connection::stable_id)
        {
            last_connection = connection.cloned();
            connections += u64::from(connection.is_some());
        }
        let mut state = json!({
            "lost":events[0],"restored":events[1],"returned":events[2],"left":events[3],
            "extra_code":extra.as_ref().and_then(|s|s.requests.front()).map(|r|fingerprint(r.code.as_bytes())),
            "extra_linked":extra.as_ref().is_some_and(|s|s.peers.len()==1),
            "renamed":s.settings.target=="Дом",
            "input_ms":input_ms, "restore_ms":restore_ms,
            "pending_restore":s.restoring(),
            "extra_screens":s.peers.values().any(|p| p.name=="Secondary" && !p.available.is_empty()),
            "extra_refused":s.peers.values().any(|p| p.name=="Secondary" && p.display_result.as_ref().is_some_and(|r|r.failure.is_some())),
            "main_ok":s.peers.values().any(|p| p.name!="Secondary" && p.display_result.as_ref().is_some_and(|r|r.failure.is_none())),
            "code":s.requests.front().map(|r|fingerprint(r.code.as_bytes())),
            "trusted":s.trust.peers.len(), "pinned":s.settings.pin.is_some(),
            "running":s.state.role.is_some(), "hosts":s.hosts.len(),
            "local_active":s.local.len(),"available":s.available().len(),
            "primary":s.local.iter().find(|d| d.rect.x==0 && d.rect.y==0).map(|d| d.number),
            "display_ok":peer.and_then(|p|p.display_result.as_ref()).map(|r|r.failure.is_none()),
            "managed":s.state.route==switchly_rules::Route::Managed,
            "selected":s.state.selected.as_deref()==Some("lab"),
            "connection":connections,
            "peers":s.peers.len(),"screens":peer.map_or(0, |p|p.screens.len()),
            "generation":generation, "mirror":generation.rotate_left(32),
            "send":d.send,"receive":d.receive
        });
        crate::observe(&mut state);
        writeln!(output, "{state}")?;
        output.flush()?;
        resume.send(())?;
    }
    Ok(())
}
