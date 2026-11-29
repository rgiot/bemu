//! The Android library carries a build ID, so that the symbols CI saves (`android-symbols`) can be
//! matched to the library packaged in the APK: `build-android.sh` strips that copy, and the ID
//! survives the stripping. (Not a link argument on the host: Apple's linker does not know it.)

fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("android") {
        println!("cargo:rustc-link-arg-cdylib=-Wl,--build-id=sha1");
    }
}
