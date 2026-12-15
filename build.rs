use std::{env, fs, path::PathBuf, process::Command};

fn resource_compiler() -> PathBuf {
    if let Some(rc) = env::var_os("RC") {
        return rc.into();
    }
    // Cargo can run outside a Visual Studio developer shell.
    let root = env::var_os("WindowsSdkDir")
        .map(PathBuf::from)
        .unwrap_or_else(|| {
            PathBuf::from(env::var_os("ProgramFiles(x86)").unwrap_or_default())
                .join(r"Windows Kits\10")
        });
    let arch = match env::consts::ARCH {
        "aarch64" => "arm64",
        "x86" => "x86",
        _ => "x64",
    };
    fs::read_dir(root.join("bin"))
        .into_iter()
        .flatten()
        .filter_map(Result::ok)
        .filter_map(|entry| {
            let version = entry
                .file_name()
                .to_str()?
                .split('.')
                .map(str::parse::<u32>)
                .collect::<Result<Vec<_>, _>>()
                .ok()?;
            let rc = entry.path().join(arch).join("rc.exe");
            rc.is_file().then_some((version, rc))
        })
        .max()
        .map_or_else(|| "rc.exe".into(), |(_, rc)| rc)
}

fn main() {
    if env::var("CARGO_CFG_TARGET_OS").as_deref() != Ok("windows") {
        return;
    }
    for file in ["app.rc", "app.manifest", "folder.ico"] {
        println!("cargo:rerun-if-changed={file}");
    }
    println!("cargo:rerun-if-env-changed=RC");
    println!("cargo:rerun-if-env-changed=WindowsSdkDir");
    let res = PathBuf::from(env::var_os("OUT_DIR").unwrap()).join("app.res");
    let version = env!("CARGO_PKG_VERSION");
    let status = Command::new(resource_compiler())
        .args([
            "/nologo",
            "/d",
            &format!("VERSION_NUM={},0", version.replace('.', ",")),
        ])
        .args(["/d", &format!("VERSION_STR=\"{version}\""), "/fo"])
        .arg(&res)
        .arg("app.rc")
        .status()
        .expect("Install Windows SDK or set RC to the path of rc.exe");
    assert!(status.success(), "rc.exe failed with {status}");
    println!("cargo:rustc-link-arg-bin=RustExplorer={}", res.display());
}
