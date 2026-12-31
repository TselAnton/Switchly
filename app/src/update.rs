use crate::discovery::fingerprint;
use anyhow::{Context, Result, ensure};
use base64::{Engine, engine::general_purpose::STANDARD};
use ring::signature;
use semver::Version;
use std::{fs, time::Duration};
use velopack::{UpdateCheck, UpdateInfo, UpdateManager, sources::FileSource};
const REPO: &str = "TselAnton/Switchly";
const MAX: u64 = 128 * 1024 * 1024;
#[derive(Clone)]
pub struct Offer {
    pub version: String,
    hash: String,
    tag: String,
}
fn get(url: &str, limit: u64) -> Result<Vec<u8>> {
    let agent: ureq::Agent = ureq::Agent::config_builder()
        .timeout_global(Some(Duration::from_secs(120)))
        .https_only(true)
        .build()
        .into();
    Ok(agent
        .get(url)
        .header("User-Agent", "Switchly-Windows")
        .call()?
        .body_mut()
        .with_config()
        .limit(limit)
        .read_to_vec()?)
}
/// Verify the release with the same parser and download checks as an installed client.
pub fn verify_release(body: &str, bytes: Vec<u8>) -> Result<()> {
    let version = env!("CARGO_PKG_VERSION");
    let public = publisher()?;
    let offer = Offer::parse(&format!("v{version}"), body, &public)?;
    offer
        .fetch(true, || Ok(bytes))?
        .context("Missing package")?;
    Ok(())
}

fn publisher() -> Result<Vec<u8>> {
    let key = STANDARD.decode(include_str!("../assets/publisher.pub").trim())?;
    ensure!(key.len() == 32, "Invalid publisher key");
    Ok(key)
}

impl Offer {
    pub fn verify(tag: &str, body: &str, public: &[u8]) -> Result<Self> {
        let offer = Self::parse(tag, body, public)?;
        ensure!(Version::parse(&offer.version)? > Version::parse(env!("CARGO_PKG_VERSION"))?);
        Ok(offer)
    }
    fn parse(tag: &str, body: &str, public: &[u8]) -> Result<Self> {
        let version = tag.strip_prefix('v').context("Неверный тег")?;
        let v = Version::parse(version)?;
        ensure!(v.pre.is_empty() && v.build.is_empty());
        let line = body
            .lines()
            .find(|l| l.starts_with("Switchly-win-x64 "))
            .context("Нет подписи издателя")?;
        let fields: Vec<_> = line.split_whitespace().collect();
        ensure!(
            fields.len() == 4
                && fields[1] == version
                && fields[2].len() == 64
                && fields[2].bytes().all(|b| b.is_ascii_hexdigit())
        );
        signature::UnparsedPublicKey::new(&signature::ED25519, public)
            .verify(
                fields[..3].join(" ").as_bytes(),
                &STANDARD.decode(fields[3])?,
            )
            .map_err(|_| anyhow::anyhow!("Подпись обновления неверна"))?;
        Ok(Self {
            version: version.into(),
            hash: fields[2].to_lowercase(),
            tag: tag.into(),
        })
    }
    pub fn check() -> Result<Option<Self>> {
        let doc: serde_json::Value = serde_json::from_slice(&get(
            &format!("https://api.github.com/repos/{REPO}/releases/latest"),
            1024 * 1024,
        )?)?;
        if doc["draft"] == true || doc["prerelease"] == true {
            return Ok(None);
        }
        let tag = doc["tag_name"].as_str().context("Нет версии")?;
        if Version::parse(tag.strip_prefix('v').context("Неверный тег")?)?
            <= Version::parse(env!("CARGO_PKG_VERSION"))?
        {
            return Ok(None);
        }
        let public = publisher()?;
        Ok(Some(Self::verify(
            tag,
            doc["body"].as_str().unwrap_or_default(),
            &public,
        )?))
    }
    pub fn fetch(
        &self,
        consent: bool,
        download: impl FnOnce() -> Result<Vec<u8>>,
    ) -> Result<Option<Vec<u8>>> {
        if !consent {
            return Ok(None);
        }
        let bytes = download()?;
        ensure!(
            bytes.len() as u64 <= MAX && fingerprint(&bytes) == self.hash,
            "Подлинность пакета не подтверждена"
        );
        Ok(Some(bytes))
    }
    pub fn prepare(&self, consent: bool) -> Result<Prepared> {
        let root = crate::remove::installed().context("Нужна установленная копия")?;
        let file = format!("Switchly-{}-full.nupkg", self.version);
        let bytes = self
            .fetch(consent, || {
                get(
                    &format!(
                        "https://github.com/{REPO}/releases/download/{}/{file}",
                        self.tag
                    ),
                    MAX,
                )
            })?
            .context("Загрузка отменена")?;
        self.stage(&root, bytes, None)
    }
    fn stage(
        &self,
        root: &std::path::Path,
        bytes: Vec<u8>,
        locator: Option<velopack::locator::VelopackLocatorConfig>,
    ) -> Result<Prepared> {
        let file = format!("Switchly-{}-full.nupkg", self.version);
        let path = root.join("verified");
        fs::create_dir_all(&path)?;
        fs::write(path.join(&file), &bytes)?;
        let feed = serde_json::json!({"Assets":[{"PackageId":"Switchly","Version":self.version,"Type":"Full","FileName":file,"Size":bytes.len(),"SHA256":self.hash,"SHA1":""}]});
        fs::write(path.join("releases.win.json"), serde_json::to_vec(&feed)?)?;
        let manager = UpdateManager::new(FileSource::new(&path), None, locator)?;
        let UpdateCheck::UpdateAvailable(info) = manager.check_for_updates()? else {
            anyhow::bail!("Нет доступной версии")
        };
        ensure!(
            info.TargetFullRelease.SHA256 == self.hash && info.TargetFullRelease.FileName == file
        );
        manager.download_updates(&info, None)?;
        ensure!(
            fingerprint(&fs::read(root.join("packages").join(&file))?) == self.hash,
            "Повреждён локальный пакет"
        );
        let _ = fs::remove_file(path.join(file));
        Ok(Prepared(manager, info))
    }
}
pub struct Prepared(UpdateManager, Box<UpdateInfo>);
impl Prepared {
    pub fn restart(self) -> Result<()> {
        self.0.wait_exit_then_apply_updates(
            self.1.TargetFullRelease,
            false,
            true,
            Vec::<String>::new(),
        )?;
        Ok(())
    }
}

pub enum Outcome {
    Checked(Option<Offer>),
    Ready(Prepared),
}
pub struct Updates {
    pub offer: Option<Offer>,
    pending: Option<crossbeam_channel::Receiver<Result<Outcome>>>,
    next: std::time::Instant,
}
impl Default for Updates {
    fn default() -> Self {
        Self {
            offer: None,
            pending: None,
            next: std::time::Instant::now(),
        }
    }
}
#[cfg(all(test, feature = "develop"))]
#[test]
fn develop_skips_stable_updates() {
    let mut updates = Updates::default();
    for manual in [false, true] {
        updates.check(manual);
        assert!(updates.pending.is_none());
    }
    assert!(updates.consent("1.0.0").is_err());
}

impl Updates {
    pub fn check(&mut self, manual: bool) {
        if crate::channel::DEVELOP
            || self.pending.is_some()
            || (!manual
                && (self.offer.is_some()
                    || self.next > std::time::Instant::now()
                    || crate::remove::installed().is_none()))
        {
            return;
        }
        self.next = std::time::Instant::now() + Duration::from_secs(86400);
        let (tx, rx) = crossbeam_channel::bounded(1);
        self.pending = Some(rx);
        std::thread::spawn(move || {
            let _ = tx.send(Offer::check().map(Outcome::Checked));
        });
    }
    pub fn consent(&mut self, version: &str) -> Result<()> {
        ensure!(
            !crate::channel::DEVELOP
                && self.pending.is_none()
                && self.offer.as_ref().is_some_and(|v| v.version == version),
            "Предложение уже недоступно"
        );
        let offer = self.offer.take().unwrap();
        let (tx, rx) = crossbeam_channel::bounded(1);
        self.pending = Some(rx);
        std::thread::spawn(move || {
            let _ = tx.send(offer.prepare(true).map(Outcome::Ready));
        });
        Ok(())
    }
    pub fn poll(&mut self) -> Option<Result<Outcome>> {
        let outcome = self.pending.as_ref()?.try_recv().ok()?;
        self.pending = None;
        Some(outcome)
    }
}

#[test]
fn publisher_is_pinned_and_downgrades_are_rejected() -> Result<()> {
    use ring::signature::{Ed25519KeyPair, KeyPair};
    let key = Ed25519KeyPair::from_seed_unchecked(&[1; 32]).unwrap();
    for version in ["0.0.1", env!("CARGO_PKG_VERSION")] {
        let msg = format!("Switchly-win-x64 {version} {}", fingerprint(b"package"));
        let body = format!("{msg} {}", STANDARD.encode(key.sign(msg.as_bytes())));
        let tag = format!("v{version}");
        let public = key.public_key().as_ref();
        assert!(Offer::parse(&tag, &body, public).is_ok());
        assert!(Offer::verify(&tag, &body, public).is_err());
        assert!(Offer::parse(&tag, &body, &publisher()?).is_err());
    }
    Ok(())
}

#[test]
fn signed_local_source_prepares_but_does_not_install() -> Result<()> {
    use ring::signature::{Ed25519KeyPair, KeyPair};
    let root = std::env::temp_dir().join(format!("switchly-source-{}", std::process::id()));
    let current = root.join("current");
    fs::create_dir_all(&current)?;
    fs::create_dir_all(root.join("packages"))?;
    let manifest = current.join("sq.version");
    let xml=b"<package><metadata><id>Switchly</id><version>0.1.0</version><mainExe>switchly.exe</mainExe><channel>win</channel><title>Switchly</title></metadata></package>";
    fs::write(&manifest, xml)?;
    fs::write(root.join("Update.exe"), b"never launched")?;
    let config = velopack::locator::VelopackLocatorConfig {
        RootAppDir: root.clone(),
        UpdateExePath: root.join("Update.exe"),
        PackagesDir: root.join("packages"),
        ManifestPath: manifest.clone(),
        CurrentBinaryDir: current,
        IsPortable: false,
    };
    let key = Ed25519KeyPair::from_seed_unchecked(&[8; 32]).unwrap();
    let bytes = b"synthetic package".to_vec();
    let next = format!(
        "{}.0.0",
        env!("CARGO_PKG_VERSION_MAJOR").parse::<u64>().unwrap() + 1
    );
    let msg = format!("Switchly-win-x64 {next} {}", fingerprint(&bytes));
    let signed = format!("{msg} {}", STANDARD.encode(key.sign(msg.as_bytes())));
    let offer = Offer::verify(&format!("v{next}"), &signed, key.public_key().as_ref())?;
    let payload = offer.fetch(true, || Ok(bytes.clone()))?.unwrap();
    drop(offer.stage(&root, payload, Some(config))?);
    assert_eq!(
        fs::read(root.join(format!("packages/Switchly-{next}-full.nupkg")))?,
        bytes
    );
    assert_eq!(fs::read(manifest)?, xml);
    fs::remove_dir_all(root)?;
    Ok(())
}
