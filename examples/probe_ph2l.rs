//! `probe_ph2l <file.sna> <file.dsk> <step> <n>`: pc/hl/de/bc every <step> ticks
use bemu::csl_runner::CslRunner;

fn main() {
    let mut a = std::env::args().skip(1);
    let sna = a.next().unwrap();
    let dsk = a.next().unwrap();
    let step: usize = a.next().unwrap().parse().unwrap();
    let n: usize = a.next().unwrap().parse().unwrap();
    let mut runner = CslRunner::new("/tmp/probe_ph2_shots");
    runner
        .run_text(
            &format!("csl_version 1.1\ncpc_model 4\nreset\nwait 1000000\ndisk_insert '{dsk}'\n"),
            ".",
        )
        .unwrap();
    bemu::snapshot::load_sna(runner.motherboard_mut(), &sna).expect("load sna");
    let mb = runner.motherboard_mut();
    for i in 0..n {
        for _ in 0..step {
            mb.tick();
        }
        println!(
            "+{} pc={:04X} sp={:04X} hl={:04X} de={:04X} bc={:04X} af={:04X}",
            (i + 1) * step,
            mb.pc(),
            mb.sp(),
            mb.hl(),
            mb.de(),
            mb.bc(),
            mb.af()
        );
    }
}
