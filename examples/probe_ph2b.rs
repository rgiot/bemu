//! `probe_ph2b <file.sna> <file.dsk> <from us> <to us>`: the jumps of the PC (and the GA/CRTC-select writes) of a .sna run
use bemu::csl_runner::CslRunner;
use bemu::motherboard::BusAccessKind;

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
    mb.watch_bus(true);
    let mut last = mb.pc();
    let _ring: Vec<String> = Vec::new();
    for t in 0..to {
        mb.tick();
        for x in mb.take_bus_accesses() {
            if t >= from
                && x.kind == BusAccessKind::IoWrite
                && (x.address & 0xC000 == 0x4000 || x.address >> 8 == 0xBC)
            {
                println!(
                    "+{t} OUT ({:04X}),{:02X} pc={:04X}",
                    x.address,
                    x.value,
                    mb.pc()
                );
            }
        }
        let pc = mb.pc();
        if t >= from && t < from + 190000 && pc.wrapping_sub(last) > 8 {
            println!("+{t} jump {last:04X}->{pc:04X} sp={:04X} af={:04X} bc={:04X} de={:04X} hl={:04X} ix={:04X}", mb.sp(), mb.af(), mb.bc(), mb.de(), mb.hl(), mb.ix());
        }
        last = pc;
    }
}
