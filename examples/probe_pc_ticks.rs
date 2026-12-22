//! After a CSL script: the time (us, from the script's end) of each of the next `<hits>` times the
//! PC reaches `<pc>`, and the distance from the previous one: the period of a once-per-frame
//! instruction, to compare with AMSpiriT's `ticks` at a breakpoint.
//! `probe_pc_ticks <script.csl> <pc_hex> <hits>`
use bemu::csl_runner::CslRunner;

fn main() {
    let mut a = std::env::args().skip(1);
    let path = a.next().expect("script");
    let pc = u16::from_str_radix(&a.next().expect("pc"), 16).unwrap();
    let hits: usize = a.next().unwrap().parse().unwrap();
    let mut runner = CslRunner::new("/tmp/probe_pc_ticks_shots");
    let text = std::fs::read_to_string(&path).unwrap();
    let base = std::path::Path::new(&path).parent().unwrap().to_path_buf();
    runner.run_text(&text, &base).expect("csl");
    let mb = runner.motherboard_mut();
    let start = mb.t_state_counter().value() as u64;
    let mut n = 0;
    let mut previous = mb.pc();
    let mut last = None;
    while n < hits {
        mb.execute_next_opcode_no_video();
        let now = mb.pc();
        if now == pc && previous != pc {
            let us = (mb.t_state_counter().value() as u64 - start) / 4;
            println!("{n} {us} {}", last.map_or(0, |l| us - l));
            last = Some(us);
            n += 1;
        }
        previous = now;
    }
}
