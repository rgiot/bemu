//! `probe_ph2h <file.sna> <file.dsk> <to tick>`: reads of the ASIC register page ranges (addr, pc, values seen)
use bemu::csl_runner::CslRunner;
use bemu::motherboard::BusAccessKind;
use std::collections::BTreeMap;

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
    mb.watch_bus(true);
    let mut seen: BTreeMap<(u16, u16), (usize, u8)> = BTreeMap::new();
    for _ in 0..to {
        mb.tick();
        for x in mb.take_bus_accesses() {
            if x.kind == BusAccessKind::MemoryRead
                && (0x6000..0x7000).contains(&x.address)
                && mb.pc() < 0x1000
            {
                let e = seen.entry((x.address, mb.pc())).or_insert((0, x.value));
                e.0 += 1;
                e.1 = x.value;
            }
        }
    }
    for ((addr, pc), (n, v)) in seen {
        println!("read {addr:04X} pc={pc:04X} x{n} last={v:02X}");
    }
}
