use std::{env, path::PathBuf, process::Command};

// Use the SDK shipped with Visual Studio even outside its developer shell.
fn msvc_rc(_target: &str) -> Command {
    if let Some(rc) = env::var_os("RC") {
        return Command::new(rc);
    }
    #[cfg(windows)]
    if let Some(tool) = find_msvc_tools::find_tool(_target, "cl.exe") {
        for (key, paths) in tool.env() {
            if key.eq_ignore_ascii_case("PATH") {
                for path in env::split_paths(paths) {
                    let rc = path.join("rc.exe");
                    if rc.is_file() {
                        return Command::new(rc);
                    }
                }
            }
        }
    }
    Command::new("rc.exe")
}
fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    if env::var("CARGO_CFG_TARGET_OS").as_deref() != Ok("windows") {
        return;
    }
    println!("cargo:rerun-if-changed=../../assets/spotilyrics.ico");
    println!("cargo:rerun-if-changed=spotilyrics.rc");
    println!("cargo:rerun-if-env-changed=RC");
    println!("cargo:rerun-if-env-changed=WINDRES");
    let target = env::var("TARGET").unwrap();
    let dir = PathBuf::from(env::var_os("OUT_DIR").unwrap());
    let (path, status) = if target.ends_with("-msvc") {
        let out = dir.join("spotilyrics.res");
        let result = msvc_rc(&target)
            .arg("/nologo")
            .arg("/fo")
            .arg(&out)
            .arg("spotilyrics.rc")
            .status();
        (out, result)
    } else {
        let out = dir.join("resources.o");
        let arch = target.split('-').next().unwrap();
        let tool = env::var_os("WINDRES").unwrap_or_else(|| {
            if cfg!(windows) {
                "windres".into()
            } else {
                format!("{arch}-w64-mingw32-windres").into()
            }
        });
        let result = Command::new(tool)
            .args(["-i", "spotilyrics.rc", "-O", "coff", "-o"])
            .arg(&out)
            .status();
        (out, result)
    };
    if !cfg!(windows)
        && status
            .as_ref()
            .is_err_and(|e| e.kind() == std::io::ErrorKind::NotFound)
    {
        println!(
            "cargo:warning=Cross-check without the Windows SDK resource compiler, no embedded icon."
        );
        return;
    }
    assert!(
        status.expect("Windows resource compiler").success(),
        "resource build failed"
    );
    println!("cargo:rustc-link-arg-bin=spotilyrics={}", path.display());
}
