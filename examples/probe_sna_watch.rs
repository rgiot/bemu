//! Runs a .sna and lists the CPU's writes to a low address range, with the PC and the paging (Gate Array) writes:
//! `probe_sna_watch <file.sna> <from us> <to us> <lo hex> <hi hex> [crtc]`
use bemu::csl_runner::CslRunner;
use bemu::motherboard::BusAccessKind;

fn main() {
    let mut a = std::env::args().skip(1);
    let usage = "usage: <file.sna> <from us> <to us> <lo hex> <hi hex> [crtc]";
    let sna = a.next().expect(usage);
    let from: usize = a.next().expect(usage).parse().unwrap();
    let to: usize = a.next().expect(usage).parse().unwrap();
    let lo = u16::from_str_radix(&a.next().expect(usage), 16).unwrap();
    let hi = u16::from_str_radix(&a.next().expect(usage), 16).unwrap();
    let crtc: u8 = a.next().and_then(|s| s.parse().ok()).unwrap_or(0);
    let mut runner = CslRunner::new("/tmp/probe_sna_watch_shots");
    runner
        .run_text(
            &format!("csl_version 1.0\ncrtc_select {crtc}\nreset\nwait 1000000\n"),
            ".",
        )
        .unwrap();
    bemu::snapshot::load_sna(runner.motherboard_mut(), &sna).expect("load sna");
    runner
        .run_text(&format!("csl_version 1.0\nwait {from}\n"), ".")
        .unwrap();
    let mb = runner.motherboard_mut();
    let dump = |mb: &bemu::motherboard::Motherboard| {
        println!(
            "pc={:04X} sp={:04X} af={:04X} bc={:04X} de={:04X} hl={:04X} ix={:04X} iy={:04X}",
            mb.pc(),
            mb.sp(),
            mb.af(),
            mb.bc(),
            mb.de(),
            mb.hl(),
            mb.ix(),
            mb.iy()
        );
    };
    dump(mb);
    let bytes: Vec<String> = (0xFE80u16..0xFEC0)
        .map(|i| format!("{:02X}", mb.read_byte(i)))
        .collect();
    println!("FE80: {}", bytes.join(" "));
    for inst in mb.disassemble_instructions_from(0xFE90, 12) {
        println!("{inst:?}");
    }
    mb.watch_bus(true);
    let mut shown = 0;
    let mut total = 0;
    for t in 0..to - from {
        mb.tick();
        for access in mb.take_bus_accesses() {
            total += 1;
            let interesting = match access.kind {
                BusAccessKind::MemoryWrite => (lo..=hi).contains(&access.address),
                BusAccessKind::IoWrite => {
                    access.address & 0xC000 == 0x4000 || access.address & 0x8000 == 0
                }
                _ => false,
            };
            if interesting && shown < 400 {
                shown += 1;
                println!(
                    "{:?} {:04X}={:02X} pc={:04X} +{}us",
                    access.kind,
                    access.address,
                    access.value,
                    mb.pc(),
                    t
                );
            }
        }
    }
    println!("total accesses {total}");
    dump(mb);
}
