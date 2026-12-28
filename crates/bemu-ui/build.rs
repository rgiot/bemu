//! Gzips `crates/bemu-ui/licenses.json` for Help > Third-party licences.

/// `crates/bemu-ui/licenses.json` (1.6 MB of licence texts) gzipped into `$OUT_DIR/licenses.json.gz`:
/// what the executable embeds for Help > Third-party licences (`src/ui/licences.rs`), a tenth of
/// the size, decompressed when the program starts.
fn compress_licences() {
    use std::io::Write;
    println!("cargo:rerun-if-changed=licenses.json");
    let json = std::fs::read("licenses.json").expect("crates/bemu-ui/licenses.json");
    let out = std::path::Path::new(&std::env::var("OUT_DIR").unwrap()).join("licenses.json.gz");
    let mut encoder = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::best());
    encoder.write_all(&json).unwrap();
    std::fs::write(out, encoder.finish().unwrap()).unwrap();
}

fn main() {
    compress_licences();
    println!("cargo:rerun-if-changed=build.rs");
}
