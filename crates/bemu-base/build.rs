//! Packs the ROMs of `roms/` (lz4) into `$OUT_DIR/NAME.lz4`, for `src/roms.rs` to embed: the
//! executable carries them packed and unpacks one when it is first used.

use std::path::PathBuf;

fn main() {
    let roms = PathBuf::from("../../roms");
    let out = PathBuf::from(std::env::var_os("OUT_DIR").expect("OUT_DIR"));
    println!("cargo:rerun-if-changed={}", roms.display());
    for entry in std::fs::read_dir(&roms).expect("roms/") {
        let path = entry.expect("roms/").path();
        let packed = matches!(path.extension().and_then(|e| e.to_str()), Some("rom" | "cpr"));
        if !packed {
            continue;
        }
        println!("cargo:rerun-if-changed={}", path.display());
        let mut bytes = std::fs::read(&path).unwrap_or_else(|e| panic!("{}: {e}", path.display()));
        // a ROM is 16K: a file a little short (RulezCharge's 16383 bytes) is filled with zeros
        if path.extension().is_some_and(|e| e == "rom") && bytes.len() > 0x2000 && bytes.len() < 0x4000 {
            bytes.resize(0x4000, 0);
        }
        let name = format!("{}.lz4", path.file_name().expect("a file").to_string_lossy());
        std::fs::write(out.join(name), lz4_flex::compress_prepend_size(&bytes)).expect("OUT_DIR");
    }
}
