//! Two sandboxed processes. Bind only to loopback. Never install hooks or transfer OS data.
#![cfg(not(test))]
#[path = "../pair_lab/control.rs"]
mod control;
#[allow(dead_code)]
#[path = "../pair_lab/service_fixture.rs"]
mod service;
use anyhow::{Result, ensure};
use switchly::{book, diagnostics, pair, security, store};

mod host_session {
    pub struct Watch;
    impl Watch {
        pub fn start(mut notify: impl FnMut(bool)) -> Self {
            notify(false);
            Self
        }
    }
}

mod clipboard {
    pub use switchly::clipboard::Channel;
    pub async fn run(_: &quinn::Connection, _: &Channel) -> anyhow::Result<()> {
        std::future::pending().await
    }
}
mod monitors {
    use switchly_rules::display::{Display, Rect};
    pub fn enumerate() -> Vec<Display> {
        vec![Display {
            id: "synthetic".into(),
            number: 1,
            dpi: 96,
            rotation: 0,
            rect: Rect {
                x: 0,
                y: 0,
                w: 1280,
                h: 720,
            },
        }]
    }
    pub fn identify(_: Vec<(String, String)>) {}
}
mod hooks {
    use anyhow::Result;
    use switchly::diagnostics::Recorder;
    pub use switchly::hooks::Link;
    use switchly_rules::{
        display::{Display, Tile},
        wire::Frame,
    };
    type Links = std::collections::BTreeMap<String, Link>;
    pub static UNAVAILABLE: std::sync::atomic::AtomicBool =
        std::sync::atomic::AtomicBool::new(false);
    pub struct Capture;
    impl Capture {
        pub fn start(_: Vec<Tile>, _: Links, _: u64, _: Recorder) -> Result<Option<Self>> {
            Ok((!UNAVAILABLE.load(std::sync::atomic::Ordering::Relaxed)).then_some(Self))
        }
        pub fn update(&self, _: Vec<Tile>, _: Links) -> Result<()> {
            Ok(())
        }
        pub fn stopped(&self) -> bool {
            false
        }
        pub fn emergency(&self) -> bool {
            false
        }
    }
    pub struct Playback;
    impl Playback {
        pub fn new(_: String, _: Recorder) -> Self {
            Self
        }
        pub fn accept(&mut self, _: Frame, _: &[Display]) -> Result<()> {
            anyhow::bail!("unexpected input")
        }
        pub fn stop(&mut self) -> Result<()> {
            Ok(())
        }
    }
}
mod transport {
    use std::net::SocketAddr;
    pub use switchly::transport::NAME;
    pub fn server(_: SocketAddr, cert: &[u8], key: &[u8]) -> anyhow::Result<quinn::Endpoint> {
        switchly::transport::server("127.0.0.1:0".parse()?, cert, key)
    }
    pub fn client(_: SocketAddr, cert: &[u8]) -> anyhow::Result<quinn::Endpoint> {
        switchly::transport::client("127.0.0.1:0".parse()?, cert)
    }
}
mod discovery {
    use std::fs;
    pub use switchly::discovery::{Host, choose, valid_name};
    const FILE: &str = "../announcement.json";
    pub struct Discovery(bool);
    impl Discovery {
        pub fn new() -> anyhow::Result<Self> {
            Ok(Self(false))
        }
        pub fn publish(&mut self, name: &str, cert: &[u8], port: u16) -> anyhow::Result<()> {
            fs::write(FILE, serde_json::to_vec(&(name, cert, port))?)?;
            self.0 = true;
            Ok(())
        }
        pub fn withdraw(&mut self) {
            if self.0 {
                let _ = fs::remove_file(FILE);
                self.0 = false;
            }
        }
        pub fn poll(&mut self) -> Vec<Host> {
            let Ok(bytes) = fs::read(FILE) else {
                return vec![];
            };
            let Ok((name, cert, port)) = serde_json::from_slice::<(String, Vec<u8>, u16)>(&bytes)
            else {
                return vec![];
            };
            vec![Host {
                name,
                id: switchly::discovery::fingerprint(&cert),
                cert,
                addresses: vec![([127, 0, 0, 1], port).into()],
            }]
        }
    }
}
fn fixture(cmd: &str, _: &str) -> Result<()> {
    ensure!(
        matches!(cmd, "desktop_ready" | "desktop_unavailable"),
        "guest-only command"
    );
    hooks::UNAVAILABLE.store(
        cmd == "desktop_unavailable",
        std::sync::atomic::Ordering::Relaxed,
    );
    Ok(())
}
fn observe(_: &mut serde_json::Value) {}
fn main() -> Result<()> {
    let node = std::env::args().nth(1).unwrap_or_default();
    ensure!(
        matches!(node.as_str(), "10" | "11") && std::path::Path::new("../.switchly-local").exists()
    );
    control::run(
        std::io::BufReader::new(std::io::stdin()),
        std::io::stdout(),
        &node,
    )
}
