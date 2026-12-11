#![cfg(feature = "ext-multiface")]
//! The Multiface II stopping a program, with a ROM of our own in place of Romantic Robot's (the
//! same calls to &0065, the same NMI).

use bemu::expansion_port::ExpansionPort;
use bemu::motherboard::{Motherboard, MotherboardBuilder};
use bemu::multiface::{saved, Multiface2, SIZE};
use bemu::z80::{HasValue, Reg16};

/// The ROM: a RET at &0065; at &0066 (the NMI), what Romantic Robot's does in short: it calls
/// &0065 (visible), keeps a byte of its RAM (the CRTC register the program selected) at &8000,
/// writes &42 at &2000 (its RAM), then calls &0065 again (hidden, paged out). The RET there
/// returns to &0077 of the CPC's memory: the program's RETN.
fn rom() -> Vec<u8> {
    let mut rom = vec![0; SIZE];
    rom[0x65] = 0xc9;
    let handler = cpclib_macros::assemble!(
        "
        org 0x66
        call 0x65
        ld a,(0x3cff) : ld (0x8000),a
        ld a,0x42 : ld (0x2000),a
        call 0x65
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
    // where the Multiface's last RET lands, in the CPC's RAM: the program's way back
    let back = 0x66 + 3 + 3 + 3 + 2 + 3 + 3;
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
