// Compiles the Swift transcription helper so main.rs can embed it.

use std::{env, path::PathBuf, process::Command};

fn main() {
    let src = "swift/apple-transcribe.swift";
    println!("cargo:rerun-if-changed={src}");

    let out = PathBuf::from(env::var("OUT_DIR").unwrap()).join("apple-transcribe");
    let status = Command::new("swiftc")
        .args(["-O", "-parse-as-library", "-swift-version", "5", src, "-o"])
        .arg(&out)
        .status()
        .expect("failed to run swiftc; install the Xcode command line tools");
    assert!(status.success(), "swiftc failed to compile {src}");
}
