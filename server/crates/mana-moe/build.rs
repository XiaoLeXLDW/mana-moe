use std::{env, path::PathBuf, process::Command};

fn main() {
    println!("cargo:rerun-if-changed=mana-moe.ico");
    println!("cargo:rerun-if-changed=mana-moe.rc");
    if env::var_os("CARGO_CFG_WINDOWS").is_none() {
        return;
    }

    let object = PathBuf::from(env::var_os("OUT_DIR").unwrap()).join("mana-moe.o");
    if env::var("CARGO_CFG_TARGET_ENV").as_deref() == Ok("gnu") {
        // webview2-com-sys links the Microsoft loader dynamically on gnullvm.
        // Select the locked SDK, even with several versions in Cargo's cache.
        println!("cargo:rerun-if-changed=../../Cargo.lock");
        let output = Command::new(env::var_os("CARGO").unwrap())
            .args([
                "metadata",
                "--offline",
                "--locked",
                "--format-version",
                "1",
                "--filter-platform",
            ])
            .arg(env::var_os("TARGET").unwrap())
            .output()
            .unwrap();
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
        let metadata: serde_json::Value = serde_json::from_slice(&output.stdout).unwrap();
        let sdk = metadata["packages"]
            .as_array()
            .unwrap()
            .iter()
            .find(|p| p["name"] == "webview2-com-sys")
            .unwrap();
        let manifest = PathBuf::from(sdk["manifest_path"].as_str().unwrap());
        let loader = manifest.with_file_name("x64").join("WebView2Loader.dll");
        let profile = object
            .ancestors()
            .find(|p| p.ends_with("build"))
            .unwrap()
            .parent()
            .unwrap();
        let destination = profile.join("WebView2Loader.dll");
        if std::fs::read(&destination).ok() != Some(std::fs::read(&loader).unwrap()) {
            std::fs::copy(loader, &destination).expect("Cannot deploy WebView2 loader");
        }
        println!("cargo:rerun-if-changed={}", destination.display());
    }
    let status = Command::new("x86_64-w64-mingw32-windres")
        .args(["-O", "coff", "mana-moe.rc"])
        .arg(&object)
        .status()
        .expect("Cannot run llvm-mingw windres. Load scripts/env-rust.ps1 first");
    assert!(status.success(), "Failed to compile the Mana Moe icon");
    println!("cargo:rustc-link-arg-bin=mana-moe={}", object.display());
}
