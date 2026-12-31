use std::{env, path::PathBuf, process::Command};

/// Locate rc.exe: explicit RC env var, then PATH, then the newest Windows SDK under Program Files.
fn find_rc() -> Option<PathBuf> {
    if let Some(p) = env::var_os("RC").map(PathBuf::from).filter(|p| p.is_file()) {
        return Some(p);
    }
    if let Some(paths) = env::var_os("PATH") {
        for dir in env::split_paths(&paths) {
            let c = dir.join("rc.exe");
            if c.is_file() {
                return Some(c);
            }
        }
    }
    let pf = env::var_os("ProgramFiles(x86)").or_else(|| env::var_os("ProgramFiles"))?;
    let bin = PathBuf::from(pf).join("Windows Kits").join("10").join("bin");
    let mut versions: Vec<PathBuf> = std::fs::read_dir(&bin)
        .ok()?
        .filter_map(|e| e.ok().map(|e| e.path()))
        .filter(|p| p.join("x64").join("rc.exe").is_file())
        .collect();
    versions.sort();
    versions.pop().map(|v| v.join("x64").join("rc.exe"))
}

fn main() {
    println!("cargo:rerun-if-changed=resources.rc");
    println!("cargo:rerun-if-changed=icon.ico");
    println!("cargo:rerun-if-changed=build.rs");

    if env::var("CARGO_CFG_TARGET_OS").as_deref() != Ok("windows") {
        return;
    }
    if env::var("CARGO_CFG_TARGET_ENV").as_deref() != Ok("msvc") {
        return;
    }

    let manifest = PathBuf::from(env::var("CARGO_MANIFEST_DIR").unwrap());
    let out = PathBuf::from(env::var("OUT_DIR").unwrap());
    let res = out.join("lumina.res");

    let Some(rc) = find_rc() else {
        println!("cargo:warning=rc.exe not found; exe icon and version info will not be embedded");
        return;
    };

    let status = Command::new(&rc)
        .arg("/nologo")
        .arg("/fo")
        .arg(&res)
        .arg("resources.rc")
        .current_dir(&manifest)
        .status();

    match status {
        Ok(s) if s.success() => println!("cargo:rustc-link-arg-bins={}", res.display()),
        Ok(s) => println!("cargo:warning=rc.exe exited with status {s}; exe icon not embedded"),
        Err(e) => println!("cargo:warning=failed to run rc.exe: {e}"),
    }
}
