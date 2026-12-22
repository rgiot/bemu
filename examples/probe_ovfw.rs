//! `probe_ovfw <dsk> <wait us> <preview> <ticks> <lo hex> <hi hex>`: memory writes to a range (pc, value)
use bemu::csl_runner::CslRunner;
use bemu::motherboard::BusAccessKind;

fn main() {
    let mut a = std::env::args().skip(1);
    let dsk = a.next().unwrap();
    let wait: usize = a.next().unwrap().parse().unwrap();
    let prev = a.next().unwrap();
    let ticks: usize = a.next().unwrap().parse().unwrap();
    let lo = u16::from_str_radix(&a.next().unwrap(), 16).unwrap();
    let hi = u16::from_str_radix(&a.next().unwrap(), 16).unwrap();
    let mut runner = CslRunner::new("/tmp/probe_ovf_shots");
    runner
        .run_text(
            &format!("csl_version 1.0\ncrtc_select 0\nkey_delay 70000 70000 400000\nreset\nwait 6000000\ndisk_insert '{dsk}'\nkey_output 'RUN\"-PREVIEW\"\\(RET)'\nwait 12000000\nkey_output '{prev}'\nwait 4000000\nkey_output ' '\nwait {wait}\n"),
            ".",
        )
        .unwrap();
    let mb = runner.motherboard_mut();
    mb.watch_bus(true);
    let mut n = 0;
    let mut offs: std::collections::BTreeMap<u16, usize> = Default::default();
    let mut pcs: std::collections::BTreeMap<u16, usize> = Default::default();
    for t in 0..ticks {
        mb.tick();
        for x in mb.take_bus_accesses() {
            if x.kind == BusAccessKind::MemoryWrite && (lo..=hi).contains(&x.address) {
                n += 1;
                *pcs.entry(mb.pc()).or_default() += 1;
                *offs.entry(x.address & 0x7ff).or_default() += 1;
                if n <= 5 {
                    println!("{t} W {:04X}={:02X} pc={:04X}", x.address, x.value, mb.pc());
                }
            }
        }
    }
    println!("total writes {n}");
    for (pc, c) in pcs {
        println!("pc {pc:04X} x{c}");
    }
    let v: Vec<String> = offs.iter().map(|(o, c)| format!("{o:03X}:{c}")).collect();
    println!("offsets {}", v.join(" "));
}
