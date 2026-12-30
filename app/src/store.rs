use crate::security::{Identity, protect, unprotect};
use anyhow::Result;
use serde::{Deserialize, Serialize, de::DeserializeOwned};
use std::{
    collections::BTreeMap,
    fs,
    io::{self, Write},
    path::{Path, PathBuf},
};

pub fn replace(
    path: &Path,
    bytes: &[u8],
    before: impl FnOnce() -> io::Result<()>,
) -> io::Result<()> {
    let tmp = path.with_extension("tmp");
    let mut file = fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&tmp)?;
    let outcome = (|| {
        file.write_all(bytes)?;
        file.sync_all()?;
        drop(file);
        before()?;
        fs::rename(&tmp, path)
    })();
    if outcome.is_err() {
        let _ = fs::remove_file(tmp);
    }
    outcome
}

#[derive(Clone)]
pub struct Store {
    pub data: PathBuf,
    pub private: PathBuf,
}
#[derive(Default, Serialize, Deserialize, Clone)]
pub struct Trust {
    pub owner: String,
    pub peers: BTreeMap<String, String>,
}
impl Store {
    pub fn local() -> Result<Self> {
        let base = PathBuf::from(std::env::var("LOCALAPPDATA")?);
        Self::open(
            base.join(crate::channel::data_dir()),
            base.join(crate::channel::ID).join("data"),
        )
    }
    pub fn open(data: PathBuf, private: PathBuf) -> Result<Self> {
        fs::create_dir_all(&data)?;
        fs::create_dir_all(&private)?;
        // The app takes its single-instance mutex before recovering interrupted temporary files.
        for tmp in [
            data.join("settings.tmp"),
            data.join("presets.tmp"),
            private.join("identity.tmp"),
            private.join("trust.tmp"),
        ] {
            if tmp.try_exists()? {
                fs::remove_file(tmp)?;
            }
        }
        Ok(Self { data, private })
    }
    pub fn load<T: DeserializeOwned + Default>(&self, key: &str) -> Result<T> {
        let file = self.data.join(key);
        if !file.try_exists()? {
            return Ok(T::default());
        }
        Ok(serde_json::from_slice(&fs::read(file)?)?)
    }
    pub fn save(&self, key: &str, value: &impl Serialize) -> Result<()> {
        Ok(replace(
            &self.data.join(key),
            &serde_json::to_vec_pretty(value)?,
            || Ok(()),
        )?)
    }
    pub fn credentials(&self) -> Result<(Identity, Trust)> {
        let path = self.private.join("identity.dat");
        let me: Identity = if path.try_exists()? {
            unprotect(&fs::read(&path)?)?
        } else {
            let me = Identity::generate()?;
            replace(&path, &protect(&me)?, || Ok(()))?;
            me
        };
        let path = self.private.join("trust.dat");
        let mut trust: Trust = if path.try_exists()? {
            unprotect(&fs::read(path)?)?
        } else {
            Trust::default()
        };
        if trust.owner != me.id() {
            trust = Trust {
                owner: me.id(),
                ..Default::default()
            }
        }
        Ok((me, trust))
    }
    pub fn save_trust(&self, trust: &Trust) -> Result<()> {
        Ok(replace(
            &self.private.join("trust.dat"),
            &protect(trust)?,
            || Ok(()),
        )?)
    }
}
