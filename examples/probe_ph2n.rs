//! `probe_ph2n <file.sna> <file.dsk> <from tick> <n>`: classes of pc over n instructions (is_aligned_with_new_instruction), ISR gaps
use bemu::csl_runner::CslRunner;
use std::collections::BTreeMap;

fn cls(p: u16) -> &'static str {
    match p {
        0x059E..=0x05A8 => "delay",
        0x6700..=0x67FF => "blit",
        0x4500..=0x45FF => "push45",
        0x1200..=0x1DFF => "push12",
        0x0600..=0x0720 => "isr",
        0x0000..=0x0037 => "vec",
        0x4000..=0x44FF => "music",
        _ => "other",
    }
}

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
    let mut counts: BTreeMap<&str, usize> = BTreeMap::new();
    let mut isr_at = vec![];
    let mut done = 0;
    let mut last_pc = 0u16;
    let start_tick = from;
    let mut t = from;
    while done < n {
        mb.tick();
        t += 1;
        if mb.is_aligned_with_new_instruction() && mb.pc() != last_pc
            || (mb.pc() == last_pc && mb.is_aligned_with_new_instruction() && false)
        {
            last_pc = mb.pc();
            done += 1;
            *counts.entry(cls(last_pc)).or_default() += 1;
            if last_pc == 0x38 {
                isr_at.push((done, t - start_tick));
            }
        }
    }
    println!("{counts:?}");
    println!(
        "ISR entries {} gaps(instr,ticks) {:?}",
        isr_at.len(),
        isr_at
            .windows(2)
            .take(12)
            .map(|w| (w[1].0 - w[0].0, w[1].1 - w[0].1))
            .collect::<Vec<_>>()
    );
}
