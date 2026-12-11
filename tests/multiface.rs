#![cfg(feature = "ext-multiface")]
//! The Multiface II stopping a program, with a ROM of our own in place of Romantic Robot's (the
//! same NMI, the same return: &0065, then OUT &FEEA). `BEMU_MF2_ROM` names Romantic Robot's ROM
//! for the test that runs it (skipped without it).

use bemu::expansion_port::ExpansionPort;
use bemu::motherboard::{Motherboard, MotherboardBuilder};
use bemu::multiface::{saved, Multiface2, SIZE};
use bemu::z80::{HasValue, Reg16};

/// The ROM: a RET at &0065; at &0066 (the NMI), what Romantic Robot's does in short: it keeps a
/// byte of its RAM (the CRTC register the program selected) at &8000, writes &42 at &2000 (its
/// RAM), then gives the program back: CALL &0065, OUT &FEEA (paged out, hidden). The next opcode
/// is the CPC's memory's: the program's RETN.
fn rom() -> Vec<u8> {
    let mut rom = vec![0; SIZE];
    rom[0x65] = 0xc9;
    let handler = cpclib_macros::assemble!(
        "
        org 0x66
        ld a,(0x3cff) : ld (0x8000),a
        ld a,0x42 : ld (0x2000),a
        ld bc,0xfeea : call 0x65 : out (c),c
        "
    );
    rom[0x66..0x66 + handler.len()].copy_from_slice(handler);
    rom
}

fn card(motherboard: &mut Motherboard) -> &mut Multiface2 {
    motherboard
        .expansion_port_mut()
        .and_then(|port: &mut ExpansionPort| port.device_mut::<Multiface2>())
        .unwrap()
}

fn run(motherboard: &mut Motherboard, t_states: usize) {
    let end = motherboard.t_state_counter().value() + t_states;
    while motherboard.t_state_counter().value() < end {
        motherboard.execute_next_opcode_no_video();
    }
}

#[test]
fn the_stop_button_runs_the_multiface_and_gives_the_program_back() {
    // the program, at &4000: selects CRTC register 7, then counts in &9000 forever
    let program = cpclib_macros::assemble!(
        "
        org 0x4000
        di
        ld bc,0xbc07 : out (c),c
loop
        ld hl,0x9000 : inc (hl)
        jr loop
        "
    );
    let mut builder = MotherboardBuilder::default();
    builder.disable_lower_rom().disable_upper_rom();
    let mut motherboard = builder.build();
    motherboard.plug_expansion(Box::new(Multiface2::new(&rom()).unwrap()));
    motherboard.write_buffer(0x4000, program);
    // after the Multiface's OUT, in the CPC's RAM: the program's way back
    let back = 0x66 + 3 + 3 + 2 + 3 + 3 + 3 + 2;
    motherboard.write_buffer(back, &[0xed, 0x45]); // RETN
    motherboard.write_byte(0x2000, 0x99);
    motherboard.cpu_mut().reg16_mut(Reg16::Pc).set(0x4000);
    run(&mut motherboard, 1000);
    let counted = motherboard.read_byte(0x9000);
    assert!(counted > 0, "the program runs");

    assert!(card(&mut motherboard).stop());
    run(&mut motherboard, 1000);
    let card_state = card(&mut motherboard);
    assert!(!card_state.is_paged() && !card_state.is_visible() && !card_state.is_stopped());
    assert_eq!(card_state.ram()[saved::CRTC_SELECT], 7);
    assert_eq!(card_state.ram()[0], 0x42, "the Multiface's RAM took the write");
    assert_eq!(motherboard.read_byte(0x8000), 7, "what the Multiface kept, read by its program");
    assert_eq!(motherboard.read_byte(0x2000), 0x99, "the CPC's RAM kept its byte");
    let pc = motherboard.cpu().reg16(Reg16::Pc).value();
    assert!((0x4000..0x4100).contains(&pc), "the program given back: PC {pc:04X}");
    let counted_after = motherboard.read_byte(0x9000);
    run(&mut motherboard, 1000);
    assert_ne!(motherboard.read_byte(0x9000), counted_after, "and it runs on");
}

/// Romantic Robot's ROM (`BEMU_MF2_ROM`) on a 6128 at BASIC's prompt: the stop button runs it
/// (its menu waits for a key), R gives BASIC back with the card hidden, and the button works
/// again.
#[test]
fn romantic_robots_rom_stops_and_gives_basic_back() {
    use bemu::keyboard::CpcKey;
    let Ok(rom) = std::fs::read(std::env::var("BEMU_MF2_ROM").unwrap_or_default()) else {
        eprintln!("BEMU_MF2_ROM names no ROM: not checked");
        return;
    };
    let mut motherboard = MotherboardBuilder::default().build();
    motherboard.plug_expansion(Box::new(Multiface2::new(&rom).unwrap()));
    // BASIC's prompt
    run(&mut motherboard, 3_000_000);

    assert!(card(&mut motherboard).stop());
    run(&mut motherboard, 2_000_000);
    let pc = motherboard.cpu().reg16(Reg16::Pc).value();
    let card_state = card(&mut motherboard);
    assert!(card_state.is_paged() && card_state.is_stopped(), "its menu runs");
    assert!(pc < 0x4000, "in the card's ROM or RAM: PC {pc:04X}");

    // R: return
    motherboard.keyboard_mut().set_pressed(CpcKey::R, true);
    run(&mut motherboard, 400_000);
    motherboard.keyboard_mut().set_pressed(CpcKey::R, false);
    run(&mut motherboard, 1_000_000);
    let card_state = card(&mut motherboard);
    assert!(
        !card_state.is_paged() && !card_state.is_visible() && !card_state.is_stopped(),
        "BASIC given back, the card hidden"
    );

    // and again
    assert!(card(&mut motherboard).stop(), "the button works again");
    run(&mut motherboard, 2_000_000);
    assert!(card(&mut motherboard).is_paged(), "its menu runs again");
}
