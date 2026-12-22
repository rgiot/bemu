//! `probe_ph2j <file.sna> <file.dsk> <from> <to>`: control-flow jumps (pc discontinuities), with tick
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
    let mut last = 0u16;
    for t in 0..to {
        mb.tick();
        let pc = mb.pc();
        if pc != last {
            if t >= from && pc.wrapping_sub(last) > 4 {
                println!(
                    "+{t} {last:04X}->{pc:04X} sp={:04X} hl={:04X}",
                    mb.sp(),
                    mb.hl()
                );
            }
            last = pc;
        }
    }
}
