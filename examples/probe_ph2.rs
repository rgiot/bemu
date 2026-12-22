//! `probe_ph2 <file.sna> <file.dsk> <step us> <steps>`: runs a .sna with a disc, one line of CPU state per step
use bemu::csl_runner::CslRunner;

fn main() {
    let mut a = std::env::args().skip(1);
    let sna = a.next().unwrap();
    let dsk = a.next().unwrap();
    let step: usize = a.next().unwrap().parse().unwrap();
    let steps: usize = a.next().unwrap().parse().unwrap();
    let mut runner = CslRunner::new("/tmp/probe_ph2_shots");
    runner
        .run_text(
            &format!("csl_version 1.1\ncpc_model 4\nreset\nwait 1000000\ndisk_insert '{dsk}'\n"),
            ".",
        )
        .unwrap();
    bemu::snapshot::load_sna(runner.motherboard_mut(), &sna).expect("load sna");
    for i in 0..steps {
        runner
            .run_text(&format!("csl_version 1.0\nwait {step}\n"), ".")
            .unwrap();
        let mb = runner.motherboard_mut();
        println!(
            "{i:3} pc={:04X} sp={:04X} af={:04X} bc={:04X} de={:04X} hl={:04X} ix={:04X} iy={:04X}",
            mb.pc(),
            mb.sp(),
            mb.af(),
            mb.bc(),
            mb.de(),
            mb.hl(),
            mb.ix(),
            mb.iy()
        );
    }
}
