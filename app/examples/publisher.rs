//! Offline release tool. Only switchly.exe and its loader enter the package.
use anyhow::{Context, Result, ensure};
use base64::{Engine, engine::general_purpose::STANDARD};
use ring::{
    rand::SystemRandom,
    signature::{Ed25519KeyPair, KeyPair},
};
use std::{env, fs, io::Write, path::PathBuf};
use switchly::{discovery::fingerprint, security};

fn main() -> Result<()> {
    let mut args = env::args_os().skip(1);
    let command = args
        .next()
        .context("Expected init, public, sign or verify")?;
    let version = env!("CARGO_PKG_VERSION");
    let dir = PathBuf::from(env::var_os("LOCALAPPDATA").context("LOCALAPPDATA")?)
        .join("SwitchlyPublisher");
    let secret = dir.join("release-key.dpapi");
    if command == "init" {
        ensure!(args.next().is_none());
        ensure!(
            !std::path::Path::new("app/assets/publisher.pub").try_exists()?,
            "A public key is already pinned"
        );
        let doc = Ed25519KeyPair::generate_pkcs8(&SystemRandom::new())
            .map_err(|_| anyhow::anyhow!("Key generation failed"))?;
        let protected = security::protect(&doc.as_ref())?;
        fs::create_dir_all(&dir)?;
        let mut file = fs::File::create_new(&secret)?;
        file.write_all(&protected)?;
        file.sync_all()?;
    }
    if command == "verify" {
        let path = PathBuf::from(args.next().context("Release directory")?);
        let body = fs::read_to_string(path.join("release.md"))?;
        let package = fs::read(path.join(format!("Switchly-{version}-full.nupkg")))?;
        return switchly::update::verify_release(&body, package);
    }
    let der: Vec<u8> = security::unprotect(&fs::read(secret)?)?;
    let key =
        Ed25519KeyPair::from_pkcs8(&der).map_err(|_| anyhow::anyhow!("Invalid publisher key"))?;
    let public = STANDARD.encode(key.public_key().as_ref());
    if command == "init" || command == "public" {
        println!("{public}");
        return Ok(());
    }
    ensure!(command == "sign");
    ensure!(
        fs::read_to_string("app/assets/publisher.pub")?.trim() == public,
        "Wrong signing key"
    );
    let path = PathBuf::from(args.next().context("Release directory")?);
    let bytes = fs::read(path.join(format!("Switchly-{version}-full.nupkg")))?;
    let line = format!("Switchly-win-x64 {version} {}", fingerprint(&bytes));
    println!("{line} {}", STANDARD.encode(key.sign(line.as_bytes())));
    Ok(())
}
