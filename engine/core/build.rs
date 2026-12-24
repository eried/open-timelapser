//! Builds the part for macOS that talks to its media frameworks. Nothing to do elsewhere.

use std::process::Command;

fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() != Ok("macos") {
        return;
    }
    let from = "src/mac/media.m";
    println!("cargo:rerun-if-changed={from}");
    let out = std::env::var("OUT_DIR").unwrap();
    let arch = if std::env::var("CARGO_CFG_TARGET_ARCH").as_deref() == Ok("aarch64") { "arm64" } else { "x86_64" };
    let (object, library) = (format!("{out}/media.o"), format!("{out}/libotlmac.a"));
    let run = |c: &mut Command| assert!(c.status().expect("Xcode's command line tools are needed").success(), "{c:?} failed");
    run(Command::new("xcrun").args(["clang", "-c", "-O2", "-fobjc-arc", "-Wall", "-Wextra", "-Wno-unused-parameter", "-arch", arch, "-mmacosx-version-min=12.0", from, "-o", &object]));
    run(Command::new("xcrun").args(["ar", "crs", &library, &object]));
    println!("cargo:rustc-link-search=native={out}");
    println!("cargo:rustc-link-lib=static=otlmac");
    for f in ["AVFoundation", "AudioToolbox", "CoreAudio", "CoreMedia", "CoreVideo", "CoreFoundation", "Foundation"] {
        println!("cargo:rustc-link-lib=framework={f}");
    }
}
