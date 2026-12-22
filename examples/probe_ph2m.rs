//! `probe_ph2m <file.sna> <file.dsk> <tick> <addr hex> <len>`: memory bytes at a tick
use bemu::csl_runner::CslRunner;

fn main() {
    let mut a = std::env::args().skip(1);
    let sna = a.next().unwrap();
    let dsk = a.next().unwrap();
    let tick: usize = a.next().unwrap().parse().unwrap();
    let addr = u16::from_str_radix(&a.next().unwrap(), 16).unwrap();
    let len: u16 = a.next().unwrap().parse().unwrap();
    let mut runner = CslRunner::new("/tmp/probe_ph2_shots");
    runner
        .run_text(
            &format!("csl_version 1.1\ncpc_model 4\nreset\nwait 1000000\ndisk_insert '{dsk}'\n"),
            ".",
        )
        .unwrap();
    bemu::snapshot::load_sna(runner.motherboard_mut(), &sna).expect("load sna");
    let mb = runner.motherboard_mut();
    for _ in 0..tick {
        mb.tick();
    }
    let b: Vec<String> = (0..len)
        .map(|i| format!("{:02X}", mb.read_byte(addr.wrapping_add(i))))
        .collect();
    println!("{addr:04X}: {}", b.join(" "));
}
