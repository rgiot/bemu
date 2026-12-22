//! `probe_ph2d <file.sna> <file.dsk> <from tick> <n instructions>`: the instructions executed from a tick
use bemu::csl_runner::CslRunner;

fn main() {
    let mut a = std::env::args().skip(1);
    let sna = a.next().unwrap();
    let dsk = a.next().unwrap();
    let from: usize = a.next().unwrap().parse().unwrap();
    let n: usize = a.next().unwrap().parse().unwrap();
    let mut runner = CslRunner::new("/tmp/probe_ph2_shots");
    runner
        .run_text(
            &format!("csl_version 1.1\ncpc_model 4\nreset\nwait 1000000\ndisk_insert '{dsk}'\n"),
            ".",
        )
        .unwrap();
    bemu::snapshot::load_sna(runner.motherboard_mut(), &sna).expect("load sna");
    let mb = runner.motherboard_mut();
    for _ in 0..from {
        mb.tick();
    }
    let b: Vec<String> = (0x6240u16..0x6290)
        .map(|a| format!("{:02X}", mb.read_byte(a)))
        .collect();
    println!("BYTES 6240: {}", b.join(" "));
    if n == 0 {
        for i in mb.disassemble_instructions_from(0x6777, 60) {
            println!("D {:04X} {:02X?} {:?}", i.address, i.memory, i.token);
        }
        return;
    }
    let mut last = 0xFFFFu16;
    let mut shown = 0;
    while shown < n {
        mb.tick();
        let pc = mb.pc();
        if pc != last {
            last = pc;
            shown += 1;
            let i = mb.disassemble_instructions_from(pc, 1);
            let text = i
                .first()
                .map(|i| format!("{:?} {:02X?}", i.token, i.memory))
                .unwrap_or_default();
            println!(
                "{pc:04X} sp={:04X} af={:04X} bc={:04X} de={:04X} hl={:04X}  {text}",
                mb.sp(),
                mb.af(),
                mb.bc(),
                mb.de(),
                mb.hl()
            );
        }
    }
}
