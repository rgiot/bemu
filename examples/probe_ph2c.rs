//! `probe_ph2c <file.sna> <addr hex> <count>`: disassembles a .sna from an address
fn main() {
    let mut a = std::env::args().skip(1);
    let sna = a.next().unwrap();
    let addr = u16::from_str_radix(&a.next().unwrap(), 16).unwrap();
    let n: usize = a.next().unwrap().parse().unwrap();
    let mut runner = bemu::csl_runner::CslRunner::new("/tmp/probe_ph2_shots");
    runner
        .run_text("csl_version 1.1\ncpc_model 4\nreset\nwait 1000\n", ".")
        .unwrap();
    bemu::snapshot::load_sna(runner.motherboard_mut(), &sna).unwrap();
    let mb = runner.motherboard_mut();
    for i in mb.disassemble_instructions_from(addr, n) {
        println!("{i:?}");
    }
}
