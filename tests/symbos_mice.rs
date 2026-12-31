//! SymbOS and the mice of the expansion port, each found and followed by its own drivers.
#![cfg(feature = "os-symbos")]

use crate::common;

use bemu::keyboard::CpcKey::{self, *};
use bemu::mice::MultiPlay;
use bemu::motherboard::{Motherboard, MotherboardBuilder, Precision};
use bemu_chips::expansion_port::ExpansionDevice;
use bemu_input::joystick_port::{Pointer, PICTURE_LINES, PICTURE_MODE1_PIXELS};

/// SymbOS (its ROMs alone, no disc) finds the mouse of `card`: its pointer goes to the Start button,
/// whose menu a click opens.
fn symbos_follows(card: Box<dyn ExpansionDevice>, picture: &str) {
    let mut mb = MotherboardBuilder::default().build();
    mb.set_total_ram_kb(Some(576)).unwrap();
    mb.set_precision(Precision::Nop);
    for (slot, rom) in bemu_commands::symbos::roms() {
        mb.set_upper_rom(slot, Some(&bemu::roms::load_rom(&rom).unwrap())).unwrap();
    }
    mb.plug_expansion(card);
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
    if let Ok(pictures) = std::env::var("BEMU_PICTURES") {
        common::render_screen(&mut mb, &format!("{pictures}/{picture}.png"));
    }
    assert!(opened > 1_000, "the menu is open: {opened} bytes changed");
}

#[cfg(feature = "ext-albireo")]
#[test]
fn the_usb_mouse_of_an_albireo() {
    let mut board = bemu::ch376::Albireo::new(None);
    board.plug_mouse(true);
    symbos_follows(Box::new(board), "albireo");
}

/// It takes the mouse of the port B.
#[test]
fn a_mouse_in_a_multiplay() {
    symbos_follows(Box::new(MultiPlay::new([false, true])), "multiplay");
}
