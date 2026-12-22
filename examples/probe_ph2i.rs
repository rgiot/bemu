//! `probe_ph2i <file.sna> <file.dsk> <from> <to>`: changes of AF' (and AF) with the pc
use bemu::csl_runner::CslRunner;

fn main() {
    let mut a = std::env::args().skip(1);
    let sna = a.next().unwrap();
    let dsk = a.next().unwrap();
    let from: usize = a.next().unwrap().parse().unwrap();
    let to: usize = a.next().unwrap().parse().unwrap();
    let mut runner = CslRunner::new("/tmp/probe_ph2_shots");
    runner
        .run_text(
            &format!("csl_version 1.1\ncpc_model 4\nreset\nwait 1000000\ndisk_insert '{dsk}'\n"),
            ".",
        )
        .unwrap();
    bemu::snapshot::load_sna(runner.motherboard_mut(), &sna).expect("load sna");
    let mb = runner.motherboard_mut();
    let mut last2 = 0u16;
    let mut lastiff = false;
    let mut lastpc = 0u16;
    for t in 0..to {
        mb.tick();
        if t < from {
            continue;
        }
        if mb.iff1() != lastiff {
            println!(
                "+{t} IFF1 {lastiff}->{} pc={:04X} prev_pc={lastpc:04X} sp={:04X}",
                mb.iff1(),
                mb.pc(),
                mb.sp()
            );
            lastiff = mb.iff1();
        }
        if false && mb.af2() != last2 {
            println!(
                "+{t} af2 {last2:04X}->{:04X} af={:04X} pc={:04X} prev_pc={lastpc:04X} sp={:04X}",
                mb.af2(),
                mb.af(),
                mb.pc(),
                mb.sp()
            );
            last2 = mb.af2();
        }
        lastpc = mb.pc();
    }
}
