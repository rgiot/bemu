//! `probe_ph2e <file.sna> <file.dsk> <from tick> <to tick> <lo hex> <hi hex>`: the memory writes to a range, with the PC
use bemu::csl_runner::CslRunner;
use bemu::motherboard::BusAccessKind;

fn main() {
    let mut a = std::env::args().skip(1);
    let sna = a.next().unwrap();
    let dsk = a.next().unwrap();
    let from: usize = a.next().unwrap().parse().unwrap();
    let to: usize = a.next().unwrap().parse().unwrap();
    let lo = u16::from_str_radix(&a.next().unwrap(), 16).unwrap();
    let hi = u16::from_str_radix(&a.next().unwrap(), 16).unwrap();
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
    for t in 0..to {
        mb.tick();
        for x in mb.take_bus_accesses() {
            if t >= from && x.kind == BusAccessKind::MemoryWrite && (lo..=hi).contains(&x.address) {
                println!(
                    "+{t} W {:04X}={:02X} pc={:04X} sp={:04X} hl={:04X} de={:04X} bc={:04X}",
                    x.address,
                    x.value,
                    mb.pc(),
                    mb.sp(),
                    mb.hl(),
                    mb.de(),
                    mb.bc()
                );
            }
        }
    }
}
