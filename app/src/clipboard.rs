use anyhow::{Result, ensure};
use arboard::{Clipboard, ImageData};
use quinn::Connection;
use std::{
    borrow::Cow,
    sync::{Arc, Mutex},
    time::Duration,
};
use switchly_rules::{
    clipboard::{Direction, LIMIT, Watch, effective, valid},
    wire::Packet,
};
use windows_sys::Win32::System::DataExchange::{
    GetClipboardSequenceNumber, IsClipboardFormatAvailable,
};

#[derive(Clone, Copy, Default, PartialEq)]
struct Permission {
    mode: u8,
    active: bool,
    revision: u32,
    activation: u32,
}
impl Permission {
    fn update(&mut self, mode: u8, active: bool, revision: u32) {
        if active && !self.active {
            self.activation = revision;
        }
        self.mode = mode;
        self.active = active;
        self.revision = revision;
    }
}
#[derive(Default, Clone)]
pub struct Channel(Arc<Mutex<(Permission, Permission, u32)>>);
impl Channel {
    pub fn set(&self, mode: u8, active: bool) -> Option<Packet> {
        let mut pair = self.0.lock().unwrap();
        let p = &mut pair.0;
        if (p.mode, p.active) == (mode, active) && p.revision > 0 {
            return None;
        }
        let revision = p.revision + 1;
        p.update(mode, active, revision);
        pair.2 = sequence();
        Some(Packet::Policy {
            mode,
            active,
            revision,
        })
    }
    pub fn receive(&self, mode: u8, active: bool, revision: u32) -> Result<()> {
        let mut pair = self.0.lock().unwrap();
        ensure!(revision > pair.1.revision && mode <= 3);
        pair.2 = sequence();
        pair.1.update(mode, active, revision);
        Ok(())
    }
    pub fn remote_activation(&self) -> Option<u32> {
        let p = self.0.lock().unwrap().1;
        p.active.then_some(p.activation)
    }
    pub fn allows_input(&self, activation: u32) -> bool {
        let pair = self.0.lock().unwrap();
        pair.0.active && pair.0.activation == activation
    }
    pub fn state(&self) -> (u64, Direction) {
        Self::snapshot(*self.0.lock().unwrap())
    }
    fn snapshot((a, b, _): (Permission, Permission, u32)) -> (u64, Direction) {
        (
            (a.revision as u64) << 32 | b.revision as u64,
            effective(a.mode, b.mode, a.active && b.active),
        )
    }
    fn can_receive(&self, expected: u64) -> bool {
        let (generation, d) = self.state();
        generation == expected && d.receive
    }
}
struct Content {
    w: u32,
    h: u32,
    body: Vec<u8>,
}
static WRITTEN: Mutex<u32> = Mutex::new(0);
fn sequence() -> u32 {
    unsafe { GetClipboardSequenceNumber() }
}
fn get(seq: u32) -> Option<Content> {
    // Do not open file drops, even when Explorer also advertises a bitmap.
    let written = WRITTEN.lock().ok()?;
    if seq == 0
        || *written == seq
        || seq != sequence()
        || unsafe { IsClipboardFormatAvailable(15) != 0 }
    {
        return None;
    }
    let mut cb = Clipboard::new().ok()?;
    let data = if let Ok(text) = cb.get_text() {
        Content {
            w: 0,
            h: 0,
            body: text.into_bytes(),
        }
    } else {
        let image = cb.get_image().ok()?;
        Content {
            w: image.width.try_into().ok()?,
            h: image.height.try_into().ok()?,
            body: image.bytes.into_owned(),
        }
    };
    (seq == sequence() && valid(data.w, data.h, &data.body)).then_some(data)
}
fn put(content: Content, channel: Channel, expected: u64, conn: Connection) -> Result<()> {
    if !channel.can_receive(expected) {
        return Ok(());
    }
    let mut written = WRITTEN.lock().unwrap();
    let mut cb = Clipboard::new()?;
    // Serialize the final check and write with revocation, after opening the clipboard.
    let grant = channel.0.lock().unwrap();
    let (generation, d) = Channel::snapshot(*grant);
    if generation != expected || !d.receive || conn.close_reason().is_some() {
        return Ok(());
    }
    if content.w == 0 {
        cb.set_text(String::from_utf8(content.body)?)?
    } else {
        cb.set_image(ImageData {
            width: content.w as usize,
            height: content.h as usize,
            bytes: Cow::Owned(content.body),
        })?
    }
    *written = sequence();
    drop(grant);
    Ok(())
}
async fn transfer(
    conn: &Connection,
    channel: &Channel,
    generation: u64,
    data: Content,
) -> Result<()> {
    let mut stream = conn.open_uni().await?;
    stream.set_priority(-10)?;
    let mut header = Vec::with_capacity(16);
    header.extend(generation.to_be_bytes());
    header.extend(data.w.to_be_bytes());
    header.extend(data.h.to_be_bytes());
    stream.write_all(&header).await?;
    for bytes in data.body.chunks(32768) {
        if channel.state().0 != generation {
            break;
        }
        stream.write_all(bytes).await?;
        tokio::time::sleep(Duration::from_millis(2)).await;
    }
    if channel.state().0 == generation {
        stream.finish()?;
    } else {
        let _ = stream.reset(0u32.into());
    }
    Ok(())
}
pub async fn run(conn: &Connection, channel: &Channel) -> Result<()> {
    let send = async {
        let mut watch = Watch::default();
        let mut tick = tokio::time::interval(Duration::from_millis(90));
        tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
        loop {
            tick.tick().await;
            let (generation, d) = channel.state();
            if !d.send {
                continue;
            }
            let baseline = channel.0.lock().unwrap().2;
            if channel.state().0 != generation {
                continue;
            }
            watch.begin(generation, baseline);
            let seq = sequence();
            if !watch.changed(generation, seq) {
                continue;
            }
            let Some(data) = tokio::task::spawn_blocking(move || {
                for _ in 0..6 {
                    if sequence() != seq {
                        return None;
                    }
                    if let Some(data) = get(seq) {
                        return Some(data);
                    }
                    std::thread::sleep(Duration::from_millis(25));
                }
                None
            })
            .await?
            else {
                continue;
            };
            if channel.state().0 != generation {
                continue;
            }
            let _ = transfer(conn, channel, generation, data).await;
        }
    };
    let receive = async {
        loop {
            let mut stream = conn.accept_uni().await?;
            let (generation, d) = channel.state();
            if !d.receive {
                let _ = stream.stop(0u32.into());
                continue;
            }
            let mut header = [0; 16];
            if stream.read_exact(&mut header).await.is_err() {
                continue;
            }
            let remote = u64::from_be_bytes(header[..8].try_into()?);
            if generation != remote.rotate_left(32) {
                let _ = stream.stop(0u32.into());
                continue;
            }
            let w = u32::from_be_bytes(header[8..12].try_into()?);
            let h = u32::from_be_bytes(header[12..].try_into()?);
            let Ok(body) = stream.read_to_end(LIMIT).await else {
                continue;
            };
            if !valid(w, h, &body) {
                continue;
            }
            let ch = channel.clone();
            let c = conn.clone();
            // A locked system clipboard must not stall input or terminate the session.
            let _ =
                tokio::task::spawn_blocking(move || put(Content { w, h, body }, ch, generation, c))
                    .await?;
        }
    };
    tokio::select! {r=send=>r,r=receive=>r}
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn pause_invalidates_transfers_and_sets_a_new_baseline_for_both_peers() {
        let host = Channel::default();
        let client = Channel::default();
        let sync = |source: &Channel, target: &Channel, active| {
            let Some(Packet::Policy {
                mode,
                active,
                revision,
            }) = source.set(0, active)
            else {
                panic!()
            };
            target.receive(mode, active, revision).unwrap();
        };
        sync(&host, &client, true);
        sync(&client, &host, true);
        let before = host.state().0;
        sync(&host, &client, false);
        assert!(host.set(0, false).is_none());
        for channel in [&host, &client] {
            assert_eq!(channel.state().1, Direction::default());
        }
        sync(&host, &client, true);
        assert!(!host.can_receive(before));
        assert!(!client.can_receive(before.rotate_left(32)));
        for channel in [&host, &client] {
            let generation = channel.state().0;
            assert!(channel.can_receive(generation));
            let mut watch = Watch::default();
            watch.begin(generation, 10);
            assert!(!watch.changed(generation, 10));
            assert!(watch.changed(generation, 11));
        }
    }

    #[test]
    fn fast_client_pause_invalidates_old_frames_even_if_host_missed_inactive_state() {
        let client = Channel::default();
        let host = Channel::default();
        let sync = |mode, active| {
            let Some(Packet::Policy { revision, .. }) = client.set(mode, active) else {
                panic!()
            };
            host.receive(mode, active, revision).unwrap();
        };
        assert!(!client.allows_input(0));
        sync(0, true);
        let old = host.remote_activation().unwrap();
        sync(3, true);
        assert_eq!(host.remote_activation(), Some(old));
        assert!(client.allows_input(old));
        sync(3, false);
        assert!(!client.allows_input(old));
        assert!(host.remote_activation().is_none());
        sync(3, true);
        assert!(!client.allows_input(old));
        assert!(client.allows_input(host.remote_activation().unwrap()));
    }

    #[test]
    fn grants_require_current_revisions() {
        let c = Channel::default();
        c.set(0, true);
        assert!(!c.state().1.receive);
        c.receive(1, true, 1).unwrap();
        assert!(c.state().1.receive && !c.state().1.send);
        let old = c.state().0;
        c.set(3, true);
        c.set(0, true);
        assert_ne!(old, c.state().0);
        assert!(c.receive(0, true, 1).is_err());
        c.set(0, false);
        assert!(!c.state().1.receive);
    }
}

#[tokio::test]
async fn cancel_image_then_ping() -> Result<()> {
    use crate::{security::Identity, transport};
    let id = Identity::generate()?;
    let addr = "127.0.0.1:0".parse()?;
    let s = transport::server(addr, &id.cert, &id.key)?;
    let c = transport::client(addr, &id.cert)?;
    let (a, b) = tokio::join!(c.connect(s.local_addr()?, transport::NAME)?, async {
        s.accept().await.unwrap().await
    });
    let (a, b) = (a?, b?);
    let channel = Channel::default();
    channel.set(0, true);
    channel.receive(0, true, 1)?;
    let data = Content {
        w: 1024,
        h: 1024,
        body: vec![0; 4194304],
    };
    let (_, result) = tokio::join!(transfer(&a, &channel, channel.state().0, data), async {
        let mut stream = b.accept_uni().await?;
        stream.stop(0u32.into())?;
        channel.set(3, false);
        Ok::<_, anyhow::Error>(())
    });
    result?;
    let mut tx = a.open_uni().await?;
    tx.write_all(b"Ping").await?;
    tx.finish()?;
    assert_eq!(b.accept_uni().await?.read_to_end(4).await?, b"Ping");
    Ok(())
}
#[test]
fn grant_captures_sequence_before_first_poll() {
    let mut watch = Watch::default();
    watch.begin(5, 100);
    assert!(watch.changed(5, 101));
    watch.applied(100);
    assert!(watch.changed(5, 101));
}
