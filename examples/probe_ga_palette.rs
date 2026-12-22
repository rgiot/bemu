//! After a CSL script: the Gate Array's inks (pens 0-15 and the border) and the active mode.
//! `probe_ga_palette <script.csl>`
use bemu::csl_runner::CslRunner;

fn main() {
    let path = std::env::args().nth(1).expect("script");
    let mut runner = CslRunner::new("/tmp/probe_ga_palette_shots");
    let text = std::fs::read_to_string(&path).unwrap();
    let base = std::path::Path::new(&path).parent().unwrap().to_path_buf();
    runner.run_text(&text, &base).expect("csl");
    let mb = runner.motherboard_mut();
    for _ in 0..40_000 {
        mb.tick();
    }
    println!("mode {:?}", mb.ga_mode());
    println!("palette {:?}", mb.ga_palette());
}
