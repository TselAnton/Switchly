use std::{env, path::PathBuf, process::Command};

fn main() {
    if env::var("CARGO_CFG_TARGET_OS").as_deref() != Ok("windows") {
        return;
    }
    println!("cargo:rerun-if-changed=assets/Switchly.ico");
    println!("cargo:rerun-if-changed=assets/Switchly.rc");
    let out = PathBuf::from(env::var_os("OUT_DIR").unwrap());
    let rc = "assets/Switchly.rc";
    let msvc = env::var("CARGO_CFG_TARGET_ENV").as_deref() == Ok("msvc");
    let file = out.join(if msvc { "Switchly.res" } else { "Switchly.o" });
    let mut compiler = if msvc {
        let mut cmd = Command::new("rc.exe");
        cmd.args(["/nologo", "/fo"]).arg(&file).arg(rc);
        cmd
    } else {
        let mut cmd = Command::new("windres");
        cmd.args(["-i", rc, "-O", "coff", "-o"]).arg(&file);
        cmd
    };
    let result = compiler
        .status()
        .expect("Windows resource compiler missing");
    assert!(result.success(), "Failed to compile {rc}");
    println!("cargo:rustc-link-arg-bin=switchly={}", file.display());
}
