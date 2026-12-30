use anyhow::{Context, Result, ensure};
use std::{fs, path::Path, time::Duration};
use switchly::{discovery::fingerprint, update};

/// Explicit post-publish test. Downloads official binaries but never executes them.
#[test]
#[ignore = "requires a published GitHub release matching this checkout"]
fn check_public_channel() -> Result<()> {
    let v = env!("CARGO_PKG_VERSION");
    let tag = format!("v{v}");
    let agent: ureq::Agent = ureq::Agent::config_builder()
        .timeout_global(Some(Duration::from_secs(120)))
        .https_only(true)
        .build()
        .into();
    let download = |url: &str, limit| -> Result<Vec<u8>> {
        Ok(agent
            .get(url)
            .header("User-Agent", "Switchly-Windows")
            .call()?
            .body_mut()
            .with_config()
            .limit(limit)
            .read_to_vec()?)
    };
    let latest: serde_json::Value = serde_json::from_slice(&download(
        "https://api.github.com/repos/TselAnton/Switchly/releases/latest",
        1024 * 1024,
    )?)?;
    ensure!(latest["tag_name"] == tag && latest["draft"] == false && latest["prerelease"] == false);
    ensure!(
        update::Offer::check()?.is_none(),
        "same release offered twice"
    );
    let body = latest["body"].as_str().context("Missing release body")?;
    let dir = std::env::var_os("SWITCHLY_VERIFY_DIRECTORY")
        .context("Set SWITCHLY_VERIFY_DIRECTORY to the signed release folder")?;
    let base = format!("https://github.com/TselAnton/Switchly/releases/download/{tag}");
    let package = format!("Switchly-{v}-full.nupkg");
    for name in ["SHA256SUMS.txt", "Switchly-win-Setup.exe", &package] {
        let bytes = download(&format!("{base}/{name}"), 128 * 1024 * 1024)?;
        let hash = fingerprint(&bytes);
        ensure!(
            hash == fingerprint(&fs::read(Path::new(&dir).join(name))?),
            "Different file: {name}"
        );
        if name == package {
            update::verify_release(body, bytes)?;
        }
        println!("{name} {hash}");
    }
    Ok(())
}
