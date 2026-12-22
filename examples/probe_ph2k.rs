//! `probe_ph2k <file.sna> <file.dsk> <from> <to>`: share of the ticks per pc class
use bemu::csl_runner::CslRunner;

fn class(pc: u16) -> &'static str {
    match pc {
        0x059E..=0x05A8 => "delay",
        0x6700..=0x67FF => "blit",
        0x4500..=0x45FF => "push45",
        0x1200..=0x1DFF => "push12",
        0x0600..=0x0720 => "isr",
        0x4000..=0x44FF => "music",
        _ => "other",
    }
}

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
    let mut counts = std::collections::BTreeMap::new();
    let mut iff = 0usize;
    for t in 0..to {
        mb.tick();
        if t >= from {
            *counts.entry(class(mb.pc())).or_insert(0usize) += 1;
            iff += usize::from(mb.iff1());
        }
    }
    let total: usize = counts.values().sum();
    println!("IFF1=1 {:5.1}%", 100.0 * iff as f64 / total as f64);
    for (k, v) in counts {
        println!("{k:8} {:5.1}%", 100.0 * v as f64 / total as f64);
    }
}
