//! Gives the app's main thread an 8 MB stack on Windows, as on Linux and
//! macOS. Windows' default is 1 MB, and a debug build applying a large
//! document (deep persistent-map inserts of big modules, such as the demo
//! song's) can outgrow it.

fn main() {
    let windows = std::env::var("CARGO_CFG_TARGET_OS").is_ok_and(|os| os == "windows");
    match std::env::var("CARGO_CFG_TARGET_ENV").as_deref() {
        Ok("msvc") if windows => println!("cargo:rustc-link-arg-bins=/STACK:8388608"),
        Ok("gnu") if windows => println!("cargo:rustc-link-arg-bins=-Wl,--stack,8388608"),
        _ => {}
    }
}
