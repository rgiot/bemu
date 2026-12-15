//! The machine's whole state (`Motherboard::save_state`, the RAM by banks) while a demo loads
//! from its disc: restored, the machine goes on exactly as it did.
use bemu::csl_runner::CslRunner;

#[test]
fn a_state_saved_while_the_disc_loads_runs_on_alike() {
    let mut r = CslRunner::new(std::env::temp_dir().join("bemu_lossless_state"));
    let csl = "csl_version 1.4\ncrtc_select 0\nreset\nwait 3000000\ndisk_insert 'dtc.dsk'\n\
               key_delay 70000 70000 400000\nkey_output 'RUN\"-DTC\"\\(RET)'\nwait 2500000\n";
    r.run_text(csl, concat!(env!("CARGO_MANIFEST_DIR"), "/validation/demos/dtc"))
        .unwrap();
    let mb = r.motherboard_mut();
    assert!(mb.fdc().motor(), "the disc turns when saved");
    let state = mb.save_state();
    let ram: Vec<[u8; 0x4000]> = mb.ram_banks().into_iter().copied().collect();
    for _ in 0..8_000_000 {
        mb.tick();
    }
    let expected = mb.state_hash();
    let first = mb.state_parts();
    let first_ram: Vec<[u8; 0x4000]> = mb.ram_banks().into_iter().copied().collect();

    mb.restore_state(&state).unwrap();
    for (bank, saved) in mb.ram_banks_mut().into_iter().zip(&ram) {
        *bank = *saved;
    }
    for _ in 0..8_000_000 {
        mb.tick();
    }
    let second = mb.state_parts();
    let second_ram: Vec<[u8; 0x4000]> = mb.ram_banks().into_iter().copied().collect();
    let mut out = Vec::new();
    for ((name, a), (_, b)) in first.iter().zip(&second) {
        if a != b {
            out.push(format!("{name} differs"));
        }
    }
    for (i, (a, b)) in first_ram.iter().zip(&second_ram).enumerate() {
        if a != b {
            out.push(format!("RAM bank {i} differs"));
        }
    }
    assert!(out.is_empty(), "{}", out.join(", "));
    assert_eq!(mb.state_hash(), expected);
}
