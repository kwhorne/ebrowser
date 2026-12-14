//! Builds Tidy Tabs' Swift adapter (swift/tidy_model.swift) into a static library and links it,
//! with the Swift runtime from the system and FoundationModels weakly, so ebrowser still opens on
//! a macOS without it.

use std::path::PathBuf;
use std::process::Command;

fn main() {
    println!("cargo:rerun-if-changed=swift/tidy_model.swift");
    println!("cargo:rerun-if-env-changed=MACOSX_DEPLOYMENT_TARGET");
    let out = PathBuf::from(std::env::var("OUT_DIR").expect("OUT_DIR"));
    let deployment = std::env::var("MACOSX_DEPLOYMENT_TARGET").unwrap_or_else(|_| "14.0".into());
    let arch = match std::env::var("CARGO_CFG_TARGET_ARCH").as_deref() {
        Ok("x86_64") => "x86_64",
        _ => "arm64",
    };
    let library = out.join("libebrowser_tidy.a");
    let status = Command::new("xcrun")
        .args(["swiftc", "-parse-as-library", "-emit-library", "-static", "-module-name", "EbrowserTidy", "-swift-version", "5", "-O"])
        .arg("-target")
        .arg(format!("{arch}-apple-macos{deployment}"))
        .arg("swift/tidy_model.swift")
        .arg("-o")
        .arg(&library)
        .status()
        .expect("xcrun swiftc");
    assert!(status.success(), "swiftc failed on swift/tidy_model.swift");

    println!("cargo:rustc-link-search=native={}", out.display());
    println!("cargo:rustc-link-lib=static=ebrowser_tidy");
    // The Swift runtime the library names: the system's, and the toolchain's back-deployment shims.
    let sdk = run(&["--show-sdk-path"]);
    println!("cargo:rustc-link-search=native={sdk}/usr/lib/swift");
    let swiftc = PathBuf::from(run(&["--find", "swiftc"]));
    if let Some(toolchain) = swiftc.parent().and_then(|bin| bin.parent()) {
        println!("cargo:rustc-link-search=native={}", toolchain.join("lib/swift/macosx").display());
    }
    println!("cargo:rustc-link-arg=-Wl,-rpath,/usr/lib/swift");
    // macOS before 26 has no FoundationModels: the adapter checks, and the app still opens.
    println!("cargo:rustc-link-arg=-Wl,-weak_framework,FoundationModels");
}

fn run(args: &[&str]) -> String {
    let out = Command::new("xcrun").args(args).output().expect("xcrun");
    String::from_utf8_lossy(&out.stdout).trim().to_string()
}
