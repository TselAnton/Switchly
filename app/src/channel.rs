//! The two installations must never share credentials or modify each other's registry entries.
use windows_sys::{core::PCWSTR, w};

pub const DEVELOP: bool = cfg!(feature = "develop");
pub const ID: &str = if DEVELOP { "SwitchlyDev" } else { "Switchly" };
pub const TRAY: PCWSTR = if DEVELOP {
    w!("SwitchlyDevTray")
} else {
    w!("SwitchlyTray")
};

pub fn data_dir() -> String {
    format!("{ID}Data")
}

pub fn version() -> &'static str {
    if DEVELOP {
        option_env!("SWITCHLY_DEV_VERSION").unwrap_or(concat!(env!("CARGO_PKG_VERSION"), "-dev"))
    } else {
        env!("CARGO_PKG_VERSION")
    }
}

#[test]
fn profile_matches_package() {
    let version = semver::Version::parse(version()).unwrap();
    if cfg!(feature = "develop") {
        assert_eq!(ID, "SwitchlyDev");
        assert_eq!(data_dir(), "SwitchlyDevData");
        assert!(version.pre.starts_with("dev"));
    } else {
        assert_eq!(ID, "Switchly");
        assert_eq!(data_dir(), "SwitchlyData");
        assert!(version.pre.is_empty());
    }
}
