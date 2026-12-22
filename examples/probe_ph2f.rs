//! `probe_ph2f <file.sna> <file.dsk>`: until the bad write to &0753, counts the I/O accesses by (kind, port, pc)
use bemu::csl_runner::CslRunner;
use bemu::motherboard::BusAccessKind;
use std::collections::BTreeMap;

fn main() {
    let mut a = std::env::args().skip(1);
    let sna = a.next().unwrap();
    let dsk = a.next().unwrap();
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
    let mut counts: BTreeMap<(u8, u16, u16), usize> = BTreeMap::new();
    for t in 0..200_000_000usize {
        mb.tick();
        for x in mb.take_bus_accesses() {
            match x.kind {
                BusAccessKind::IoRead => *counts.entry((0, x.address, mb.pc())).or_default() += 1,
                BusAccessKind::IoWrite => *counts.entry((1, x.address, mb.pc())).or_default() += 1,
                BusAccessKind::MemoryWrite if x.address == 0x0753 && x.value == 0x2b => {
                    println!("bad write at tick {t}");
                    for ((k, p, pc), n) in &counts {
                        println!(
                            "{} port={p:04X} pc={pc:04X} x{n}",
                            if *k == 0 { "IN " } else { "OUT" }
                        );
                    }
                    return;
                }
                _ => {}
            }
        }
    }
    println!("no bad write");
}
