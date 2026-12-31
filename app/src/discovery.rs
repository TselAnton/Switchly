use base64::{Engine, engine::general_purpose::STANDARD};
use mdns_sd::{ServiceDaemon, ServiceEvent, ServiceInfo};
use std::{collections::HashMap, net::SocketAddr};
const KIND: &str = "_switchly._udp.local.";

pub fn fingerprint(bytes: &[u8]) -> String {
    ring::digest::digest(&ring::digest::SHA256, bytes)
        .as_ref()
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}
#[derive(Clone, PartialEq, Eq)]
pub struct Host {
    pub id: String,
    pub name: String,
    pub cert: Vec<u8>,
    pub addresses: Vec<SocketAddr>,
}
pub fn choose<'a>(list: &'a [Host], name: &str, pinned: Option<&str>) -> Option<&'a Host> {
    if name.trim().is_empty() {
        return None;
    }
    let mut matches = list.iter().filter(|h| {
        pinned.map_or_else(
            || h.name.trim().to_lowercase() == name.trim().to_lowercase(),
            |id| h.id == id,
        )
    });
    let first = matches.next()?;
    matches.next().is_none().then_some(first)
}
pub fn valid_name(name: &str) -> bool {
    !name.trim().is_empty() && name.len() <= 160 && !name.chars().any(char::is_control)
}
pub fn properties(name: &str, cert: &[u8]) -> HashMap<String, String> {
    let mut props = HashMap::from([("name".into(), name.into())]);
    for (i, part) in cert.chunks(180).enumerate() {
        props.insert(format!("c{i}"), STANDARD.encode(part));
    }
    props
}
pub fn certificate(get: impl Fn(&str) -> Option<String>) -> Option<Vec<u8>> {
    let mut result = vec![];
    for i in 0..8 {
        let Some(chunk) = get(&format!("c{i}")) else {
            break;
        };
        result.extend(STANDARD.decode(chunk).ok()?);
    }
    (!result.is_empty()).then_some(result)
}

// A goodbye for the old UDP endpoint can arrive after the next registration.
// Keep a distinct DNS-SD key while retaining the certificate as peer identity.
fn instance_name(cert: &[u8], port: u16) -> String {
    format!("switchly-{}-{port}", &fingerprint(cert)[..20])
}

fn remember(records: &mut HashMap<String, Host>, key: String, host: Host) {
    records.retain(|_, known| known.id != host.id);
    records.insert(key, host);
}

#[test]
fn late_goodbye_does_not_remove_a_renamed_host() {
    let cert = b"identity";
    let mut records = HashMap::new();
    for (name, port) in [("old", 1), ("new", 2)] {
        remember(
            &mut records,
            instance_name(cert, port),
            Host {
                name: name.into(),
                id: fingerprint(cert),
                cert: cert.to_vec(),
                addresses: vec![],
            },
        );
    }
    records.remove(&instance_name(cert, 1));
    let hosts: Vec<_> = records.into_values().collect();
    assert_eq!(
        choose(&hosts, "old", Some(&fingerprint(cert)))
            .unwrap()
            .name,
        "new"
    );
}

pub struct Discovery {
    daemon: ServiceDaemon,
    events: mdns_sd::Receiver<ServiceEvent>,
    published: Option<String>,
    records: HashMap<String, Host>,
}
impl Discovery {
    pub fn new() -> anyhow::Result<Self> {
        let daemon = ServiceDaemon::new()?;
        let events = daemon.browse(KIND)?;
        Ok(Self {
            daemon,
            events,
            published: None,
            records: HashMap::new(),
        })
    }
    pub fn publish(&mut self, name: &str, cert: &[u8], port: u16) -> anyhow::Result<()> {
        let name = name.trim();
        anyhow::ensure!(valid_name(name), "Проверьте имя компьютера");
        self.withdraw();
        let instance = instance_name(cert, port);
        let service = ServiceInfo::new(
            KIND,
            &instance,
            &format!("{instance}.local."),
            "",
            port,
            properties(name, cert),
        )?
        .enable_addr_auto();
        let key = service.get_fullname().to_owned();
        self.daemon.register(service)?;
        self.published = Some(key);
        Ok(())
    }
    pub fn withdraw(&mut self) {
        if let Some(key) = self.published.take() {
            let _ = self.daemon.unregister(&key);
        }
    }
    pub fn poll(&mut self) -> Vec<Host> {
        while let Ok(e) = self.events.try_recv() {
            match e {
                ServiceEvent::ServiceResolved(s) => {
                    let Some(name) = s.get_property_val_str("name") else {
                        continue;
                    };
                    if !valid_name(name) {
                        continue;
                    }
                    let Some(cert) = certificate(|k| s.get_property_val_str(k).map(String::from))
                    else {
                        continue;
                    };
                    let mut addresses: Vec<_> = s
                        .get_addresses_v4()
                        .into_iter()
                        .filter(|ip| {
                            !ip.is_loopback() && !ip.is_multicast() && !ip.is_unspecified()
                        })
                        .map(|ip| SocketAddr::new(ip.into(), s.get_port()))
                        .collect();
                    addresses.sort();
                    if !addresses.is_empty() {
                        remember(
                            &mut self.records,
                            s.get_fullname().into(),
                            Host {
                                id: fingerprint(&cert),
                                name: name.into(),
                                cert,
                                addresses,
                            },
                        );
                    }
                }
                ServiceEvent::ServiceRemoved(_, key) => {
                    self.records.remove(&key);
                }
                _ => {}
            }
        }
        let mut list: Vec<_> = self.records.values().cloned().collect();
        list.sort_by(|a, b| a.id.cmp(&b.id));
        list
    }
}
impl Drop for Discovery {
    fn drop(&mut self) {
        self.withdraw();
        let _ = self.daemon.shutdown();
    }
}
