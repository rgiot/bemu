//! `probe_ph2g <file.sna> <file.dsk> <to tick>`: entries of the blitter at &6752 (previous pc, registers)
use bemu::csl_runner::CslRunner;

fn main() {
    let mut a = std::env::args().skip(1);
    let sna = a.next().unwrap();
    let dsk = a.next().unwrap();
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
            if pc == 0x6752 && !(0x6752..0x6790).contains(&last) {
                println!(
                    "+{t} from {last:04X} af2={:04X} sp={:04X} bc={:04X} de={:04X} hl={:04X}",
                    mb.af2(),
                    mb.sp(),
                    mb.bc(),
                    mb.de(),
                    mb.hl()
                );
            }
            last = pc;
        }
    }
}
