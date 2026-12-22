//! The I/O reads of a CPC+ cartridge from its reset, by PC and port, with the values read:
//! `probe_io_reads <file.cpr> <seconds>`.
use bemu::csl_runner::CslRunner;
use bemu_core::motherboard::BusAccessKind;
use std::collections::BTreeMap;

fn main() {
    let mut a = std::env::args().skip(1);
    let cpr = a.next().expect("cartridge");
    let seconds: u64 = a.next().map_or(4, |s| s.parse().unwrap());
    let mut runner = CslRunner::new(std::env::temp_dir().join("probe_io_reads"));
    runner
        .run_text(
            &format!("csl_version 1.4\ncpc_model 4\nrom_config C 0 '{cpr}'\nreset\n"),
            ".",
        )
        .expect("csl");
    let mb = runner.motherboard_mut();
    mb.watch_bus(true);
    let end = mb.t_state_counter().value() + seconds as usize * 4_000_000;
    // (pc, port) -> values read
    let mut reads: BTreeMap<(u16, u16), BTreeMap<u8, u32>> = BTreeMap::new();
    // pc -> (first time (us), writes) of the non-zero writes to &C000-&FFFF
    let mut screen: BTreeMap<u16, (usize, u32)> = BTreeMap::new();
    let start = mb.t_state_counter().value();
    while mb.t_state_counter().value() < end {
        let pc = mb.cpu().pc();
        mb.execute_next_opcode_no_video();
        for access in mb.take_bus_accesses() {
            if access.kind == BusAccessKind::MemoryWrite && access.address >= 0xc000 && access.value != 0 {
                let at = (mb.t_state_counter().value() - start) / 4;
                screen.entry(pc).or_insert((at, 0)).1 += 1;
            }
            if access.kind == BusAccessKind::IoRead {
                *reads.entry((pc, access.address)).or_default().entry(access.value).or_default() += 1;
            }
        }
    }
    let mut by_time: Vec<_> = screen.into_iter().collect();
    by_time.sort_by_key(|(_, (at, _))| *at);
    for (pc, (at, n)) in by_time.iter().take(30) {
        println!("screen write pc {pc:04x} first at {at} us, {n} writes");
    }
    for ((pc, port), values) in reads {
        let values: Vec<String> = values.iter().take(8).map(|(v, n)| format!("{v:02x}x{n}")).collect();
        println!("pc {pc:04x} port {port:04x}: {}", values.join(" "));
    }
}
