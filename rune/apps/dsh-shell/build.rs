//! Windows resource embedding (application icon, version metadata, and 8 MiB main thread stack).

fn main() {
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() != Ok("windows") {
        return;
    }

    let manifest_dir = std::path::PathBuf::from(
        std::env::var("CARGO_MANIFEST_DIR").expect("CARGO_MANIFEST_DIR must be set"),
    );
    let icon_path = manifest_dir.join("../../../build/icon.ico");
    println!("cargo:rerun-if-changed={}", icon_path.display());

    if !icon_path.is_file() {
        panic!("Missing Windows icon at {}", icon_path.display());
    }

    if std::env::var("CARGO_CFG_TARGET_ENV").as_deref() == Ok("msvc") {
        println!("cargo:rustc-link-arg=/STACK:8388608");
    }

    let mut res = winresource::WindowsResource::new();
    if let Some(rc_dir) = find_windows_sdk_rc_dir() {
        res.set_toolkit_path(&rc_dir.to_string_lossy());
    }
    res.set_icon_with_id(&icon_path.to_string_lossy(), "1");
    res.set("ProductName", "DeepSeek Harness");
    res.set("FileDescription", "DeepSeek Harness Desktop (Rune)");
    res.set("InternalName", "dsh-shell");
    res.set("OriginalFilename", "dsh-shell.exe");

    if let Err(e) = res.compile() {
        panic!("winresource compile failed: {e}");
    }
}

fn find_windows_sdk_rc_dir() -> Option<std::path::PathBuf> {
    if let Ok(path_var) = std::env::var("PATH") {
        for dir in std::env::split_paths(&path_var) {
            if dir.join("rc.exe").is_file() {
                return Some(dir);
            }
        }
    }
    let arch = match std::env::var("CARGO_CFG_TARGET_ARCH").as_deref() {
        Ok("aarch64") => "arm64",
        Ok("x86") => "x86",
        _ => "x64",
    };
    let mut candidates = Vec::new();
    for root in [
        r"C:\Program Files (x86)\Windows Kits\10\bin",
        r"C:\Program Files\Windows Kits\10\bin",
    ] {
        let Ok(entries) = std::fs::read_dir(root) else { continue };
        for entry in entries.flatten() {
            let bin_dir = entry.path().join(arch);
            if bin_dir.join("rc.exe").is_file() {
                candidates.push(bin_dir);
            }
        }
    }
    candidates.sort();
    candidates.pop()
}
