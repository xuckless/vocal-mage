//! Name the shared library by its file name alone, so it can be moved and found by the loader's search path.

fn main() {
    println!("cargo::rerun-if-changed=build.rs");
    let arg = match std::env::var("CARGO_CFG_TARGET_OS").as_deref() {
        Ok("linux" | "android") => "-Wl,-soname,libvocal_mage.so",
        Ok("macos" | "ios") => "-Wl,-install_name,@rpath/libvocal_mage.dylib",
        // Windows records a DLL by name already.
        _ => return,
    };
    println!("cargo::rustc-cdylib-link-arg={arg}");
}
