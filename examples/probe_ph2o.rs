//! `probe_ph2o <file.sna> <file.dsk> <from> <to>`: writes to the ASIC registers &6800-&680F and &6C0F (with the pc), and interrupt entries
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
    let mut last = 0u16;
    for t in 0..to {
        mb.tick();
        for x in mb.take_bus_accesses() {
            if t >= from
                && x.kind == BusAccessKind::MemoryWrite
                && ((0x6800..0x6808).contains(&x.address))
            {
                println!(
                    "+{t} W {:04X}={:02X} pc={:04X}",
                    x.address,
                    x.value,
                    mb.pc()
                );
            }
        }
        if t >= from && mb.pc() == 0x38 && last != 0x38 {
            println!("+{t} ISR");
        }
        last = mb.pc();
    }
}
