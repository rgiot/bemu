#![cfg(feature = "ext-multiface")]
//! The Multiface II stopping a program, with a ROM of our own in place of Romantic Robot's (the
//! same NMI, the same return: &0065, then OUT &FEEA), and with Romantic Robot's, the one bemu
//! comes with. The Mirage Imager with its own. Hackit with a ROM of our own.

use bemu::expansion_port::ExpansionPort;
use bemu::keyboard::CpcKey;
use bemu::motherboard::{Motherboard, MotherboardBuilder};
use bemu::mirage::MirageImager;
use bemu::multiface::{saved, Multiface2, StopCard, SIZE};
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

fn card<T: StopCard>(motherboard: &mut Motherboard) -> &mut T {
    motherboard
        .expansion_port_mut()
        .and_then(|port: &mut ExpansionPort| port.device_mut::<T>())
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

    assert!(card::<Multiface2>(&mut motherboard).stop());
    run(&mut motherboard, 1000);
    let card_state = card::<Multiface2>(&mut motherboard);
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

/// The ROM bemu comes with, on a 6128 at BASIC's prompt: the stop button runs it (its menu waits for a
/// key), `keys` give BASIC back, and the button works again. `in_menu` is what else its menu shows (with the
/// PC), `gone` what else BASIC given back does.
fn the_bundled_rom_stops_and_gives_basic_back<T: StopCard>(
    keys: &[CpcKey],
    in_menu: fn(&T, u16) -> bool,
    gone: fn(&T) -> bool,
) {
    let mut motherboard = MotherboardBuilder::default().build();
    motherboard.plug_expansion(Box::new(T::with_bundled_rom()));
    // BASIC's prompt
    run(&mut motherboard, 3_000_000);

    assert!(card::<T>(&mut motherboard).stop());
    run(&mut motherboard, 2_000_000);
    let pc = motherboard.cpu().reg16(Reg16::Pc).value();
    let card_state = card::<T>(&mut motherboard);
    assert!(card_state.is_stopped() && in_menu(card_state, pc), "its menu runs: PC {pc:04X}");

    for &key in keys {
        motherboard.keyboard_mut().set_pressed(key, true);
        // (the Imager wants a key seen three times, some 20 ms apart)
        run(&mut motherboard, 800_000);
        motherboard.keyboard_mut().set_pressed(key, false);
        run(&mut motherboard, 1_000_000);
    }
    // (the Imager waits for some frames before it goes)
    run(&mut motherboard, 4_000_000);
    let card_state = card::<T>(&mut motherboard);
    assert!(!card_state.is_paged() && !card_state.is_stopped() && gone(card_state), "BASIC given back");

    // and again
    assert!(card::<T>(&mut motherboard).stop(), "the button works again");
    run(&mut motherboard, 2_000_000);
    let pc = motherboard.cpu().reg16(Reg16::Pc).value();
    let card_state = card::<T>(&mut motherboard);
    assert!(card_state.is_stopped() && in_menu(card_state, pc), "its menu runs again");
}

#[test]
fn romantic_robots_rom_stops_and_gives_basic_back() {
    the_bundled_rom_stops_and_gives_basic_back::<Multiface2>(
        // return
        &[CpcKey::R],
        |card, pc| card.is_paged() && pc < 0x4000,
        |card| !card.is_visible(),
    );
}

#[test]
fn the_mirage_imagers_rom_stops_and_gives_basic_back() {
    the_bundled_rom_stops_and_gives_basic_back::<MirageImager>(
        // its title goes (a key it knows: not the space bar), then "Run"
        &[CpcKey::R, CpcKey::R, CpcKey::Return],
        |_, _| true,
        |_| true,
    );
}

/// Hackit, with a ROM of our own (a foreground ROM that writes &55 at &8000 and stays there): BASIC
/// until the switch is on and the CPC reset, with the RAM of before; BASIC again with the switch off.
#[test]
fn hackit_is_what_a_reset_starts_while_its_switch_is_on() {
    use bemu::hackit::{Hackit, SIZE};
    let mut rom = vec![0; SIZE];
    let program = cpclib_macros::assemble!(
        "
        org 0xc000
        db 0, 1, 0, 0
        dw names
        jp start
names   db 'HACKI', 'T' + 0x80, 0
start   ld a,0x55 : ld (0x8000),a
stay    jr stay
        "
    );
    rom[..program.len()].copy_from_slice(program);
    let stay = 0xc000 + program.len() as u16 - 2;
    let mut motherboard = MotherboardBuilder::default().build();
    motherboard.plug_expansion(Box::new(Hackit::new(&rom).unwrap()));
    let hackit = |motherboard: &mut Motherboard| -> &mut Hackit {
        motherboard.expansion_port_mut().and_then(|port: &mut ExpansionPort| port.device_mut::<Hackit>()).unwrap()
    };
    run(&mut motherboard, 3_000_000);
    assert_ne!(motherboard.read_bank_byte(2, 0), Some(0x55), "the switch is off: BASIC");
    motherboard.write_byte(0x9000, 0x42);
    hackit(&mut motherboard).switch(true);
    run(&mut motherboard, 400_000);
    assert_ne!(motherboard.read_bank_byte(2, 0), Some(0x55), "not before a reset");
    motherboard.restart();
    run(&mut motherboard, 3_000_000);
    assert_eq!(motherboard.read_bank_byte(2, 0), Some(0x55), "Hackit runs");
    assert_eq!(motherboard.cpu().reg16(Reg16::Pc).value(), stay);
    assert_eq!(motherboard.read_bank_byte(2, 0x1000), Some(0x42), "the RAM of before");
    assert!(hackit(&mut motherboard).is_on(), "a reset leaves the switch");
    hackit(&mut motherboard).switch(false);
    motherboard.restart();
    run(&mut motherboard, 3_000_000);
    assert_ne!(motherboard.cpu().reg16(Reg16::Pc).value(), stay, "BASIC again");
}
