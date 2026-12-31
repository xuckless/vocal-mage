//! The C programs in `tests/c`, compiled with clang and linked to the shared library. They run under the address and
//! undefined behaviour sanitizers, or those named in `VM_C_SANITIZER`.
#![cfg(unix)]

use std::ffi::OsStr;
use std::path::{Path, PathBuf};
use std::process::Command;

/// The library to link. Cargo does not build a `cdylib` for integration tests, so ask for it.
fn library() -> PathBuf {
    let output = Command::new(env!("CARGO"))
        .args(["build", "-p", env!("CARGO_PKG_NAME"), "--message-format=json-render-diagnostics"])
        .args((!cfg!(debug_assertions)).then_some("--release"))
        .current_dir(env!("CARGO_MANIFEST_DIR"))
        .stderr(std::process::Stdio::inherit())
        .output()
        .expect("cargo did not start");
    assert!(output.status.success(), "the library did not build");
    String::from_utf8(output.stdout)
        .unwrap()
        .lines()
        .filter_map(|line| serde_json::from_str::<serde_json::Value>(line).ok())
        .filter(|message| message["target"]["name"] == "vocal_mage")
        .flat_map(|message| message["filenames"].as_array().cloned().unwrap_or_default())
        .filter_map(|file| file.as_str().map(PathBuf::from))
        .find(|file| file.extension() == Some(OsStr::new(std::env::consts::DLL_EXTENSION)))
        .expect("cargo built no shared library")
}

fn run(name: &str, args: &[&OsStr]) {
    let crate_dir = Path::new(env!("CARGO_MANIFEST_DIR"));
    let library = library();
    let library_dir = library.parent().unwrap();
    let program = Path::new(env!("CARGO_TARGET_TMPDIR")).join(name);
    let compiled = Command::new("clang")
        .args(["-std=gnu11", "-g", "-Wall", "-Wextra", "-Werror"])
        .arg(format!("-fsanitize={}", std::env::var("VM_C_SANITIZER").as_deref().unwrap_or("address,undefined")))
        .arg("-fno-sanitize-recover=all")
        .arg("-I")
        .arg(crate_dir.join("include"))
        .arg(crate_dir.join("tests/c").join(format!("{name}.c")))
        .arg("-o")
        .arg(&program)
        .arg("-L")
        .arg(library_dir)
        .arg(format!("-Wl,-rpath,{}", library_dir.display()))
        .args(["-lvocal_mage", "-lm"])
        .status()
        .expect("clang did not start");
    assert!(compiled.success(), "{name}.c did not compile");
    let ran = Command::new(&program).args(args).status().expect("the program did not start");
    assert!(ran.success(), "{name}: {ran}");
}

#[test]
fn errors() {
    run("errors", &[]);
}

#[test]
fn catalogue() {
    run("catalogue", &[]);
}

#[test]
fn session() {
    run("session", &[Path::new(env!("CARGO_TARGET_TMPDIR")).join("session-cache").as_os_str()]);
}

#[cfg(feature = "model-tests")]
#[test]
fn voice_loop() {
    let models = std::env::var_os("VOCAL_MAGE_MODELS")
        .map_or_else(|| Path::new(env!("CARGO_MANIFEST_DIR")).join("../../models"), PathBuf::from);
    run("voice_loop", &[models.as_os_str()]);
}
