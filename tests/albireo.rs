#![cfg(feature = "ext-albireo")]
//! The Albireo's CH376 driven by Z80 code through &FE80/&FE81.

mod common;

use bemu::ch376::Albireo;
use bemu::motherboard::MotherboardBuilder;
use bemu::z80::{HasValue, Reg16};

#[test]
fn the_cpu_talks_to_the_ch376() {
    let mut builder = MotherboardBuilder::default();
    builder.disable_lower_rom().disable_upper_rom();
    let mut motherboard = builder.build();
    motherboard.plug_expansion(Box::new(Albireo::new(None)));
    // CHECK_EXIST &57 -> &A8; GET_IC_VER; the status (no key: no interrupt, bit 7 high);
    // two INs of the data port read two bytes, not more
    let program = cpclib_macros::assemble!(
        "
        di
        ld bc,0xfe81 : ld a,0x06 : out (c),a
        ld bc,0xfe80 : ld a,0x57 : out (c),a
        in a,(c) : ld (0x8000),a
        ld bc,0xfe81 : ld a,0x01 : out (c),a
        ld bc,0xfe80 : in a,(c) : ld (0x8001),a
        ld bc,0xfe81 : in a,(c) : ld (0x8002),a
        loop: jr loop
        "
    );
    motherboard.write_buffer(0x100, program);
    motherboard.cpu_mut().reg16_mut(Reg16::Pc).set(0x100);
    for _ in 0..200 {
        motherboard.execute_next_opcode_no_video();
    }
    assert_eq!(
        motherboard.read_byte(0x8000),
        0xa8,
        "CHECK_EXIST: the complement"
    );
    assert_eq!(
        motherboard.read_byte(0x8001) & 0xc0,
        0x40,
        "a CH376's version"
    );
    assert_eq!(
        motherboard.read_byte(0x8002) & 0x80,
        0x80,
        "no interrupt pending"
    );
}

/// SymbOS 4.0 (its ROMs alone, no disc) finds the mouse in the Albireo's USB port: its pointer goes
/// to the Start button, whose menu a click opens.
#[cfg(feature = "os-symbos")]
#[test]
fn symbos_follows_the_usb_mouse() {
    use bemu_input::joystick_port::{Pointer, PICTURE_LINES, PICTURE_MODE1_PIXELS};
    use bemu::keyboard::CpcKey::{self, *};
    use bemu::motherboard::{Motherboard, Precision};
    let mut mb = MotherboardBuilder::default().build();
    mb.set_total_ram_kb(Some(576)).unwrap();
    mb.set_precision(Precision::Nop);
    for (slot, rom) in bemu_commands::symbos::ROMS {
        mb.set_upper_rom(slot, Some(&bemu::roms::load_rom(rom).unwrap())).unwrap();
    }
    let mut board = Albireo::new(None);
    board.plug_mouse(true);
    mb.plug_expansion(Box::new(board));
    mb.restart();
    let run = |mb: &mut Motherboard, ms: usize| {
        let end = mb.t_state_counter().value() + ms * 4_000;
        while mb.t_state_counter().value() < end {
            mb.execute_next_opcode_no_video();
        }
    };
    run(&mut mb, 2_000);
    let keys: [&[CpcKey]; 5] = [&[Shift, At], &[S], &[Y], &[M], &[Return]];
    for keys in keys {
        keys.iter().for_each(|&key| mb.keyboard_mut().set_pressed(key, true));
        run(&mut mb, 80);
        keys.iter().for_each(|&key| mb.keyboard_mut().set_pressed(key, false));
        run(&mut mb, 80);
    }
    run(&mut mb, 14_000);
    let screen = |mb: &Motherboard| (0xc000..=0xffffu16).map(|address| mb.read_byte(address)).collect::<Vec<_>>();
    let differ = |a: &[u8], b: &[u8]| a.iter().zip(b).filter(|(a, b)| a != b).count();
    let desktop = screen(&mb);
    run(&mut mb, 1_000);
    assert!(differ(&desktop, &screen(&mb)) < 20, "it rests, or its clock turns");
    // to the bottom left corner, a little at a time, then on the button
    let step = |dx: f32, dy: f32, left| Pointer {
        dx: dx / PICTURE_MODE1_PIXELS,
        dy: dy / PICTURE_LINES,
        buttons: [left, false, false],
        ..Default::default()
    };
    let moved = |mb: &mut Motherboard, count, pointer: Pointer| {
        for _ in 0..count {
            mb.pointer(&pointer);
            run(mb, 40);
        }
    };
    moved(&mut mb, 50, step(-10.0, 8.0, false));
    moved(&mut mb, 5, step(2.0, -1.0, false));
    let there = screen(&mb);
    assert!(differ(&desktop, &there) > 10, "the pointer moved");
    moved(&mut mb, 5, step(0.0, 0.0, true));
    moved(&mut mb, 20, step(0.0, 0.0, false));
    let opened = differ(&there, &screen(&mb));
    if let Ok(picture) = std::env::var("BEMU_PICTURE") {
        common::render_screen(&mut mb, &picture);
    }
    assert!(opened > 1_000, "the menu is open: {opened} bytes changed");
}
