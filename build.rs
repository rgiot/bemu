//! The stack of the program's main thread on Windows: 8 MB, as on Linux and macOS, not 1 MB. A
//! machine being built goes through the stack, and needs more than that.

fn main() {
    println!("cargo::rerun-if-changed=build.rs");
    if std::env::var("CARGO_CFG_WINDOWS").is_ok() {
        let option = match std::env::var("CARGO_CFG_TARGET_ENV").as_deref() {
            Ok("msvc") => "/STACK:8388608",
            _ => "-Wl,--stack,8388608",
        };
        println!("cargo::rustc-link-arg-bins={option}");
    }
}
