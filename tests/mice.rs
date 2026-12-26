//! The pointing devices read by Z80 code, as a program does, the host's mouse moving them.

use bemu::mice::Pointer;
use bemu::motherboard::{Motherboard, MotherboardBuilder};
use bemu::z80::{HasValue, Reg16};

fn machine(program: &[u8]) -> Motherboard {
    let mut builder = MotherboardBuilder::default();
    builder
        .disable_lower_rom()
        .disable_upper_rom()
        .plug::<bemu::mice::KempstonMouse>();
    let mut motherboard = builder.build();
    motherboard.write_buffer(0x100, program);
    motherboard.cpu_mut().reg16_mut(Reg16::Pc).set(0x100);
    motherboard
}

fn read(motherboard: &Motherboard) -> [u8; 3] {
    std::array::from_fn(|i| motherboard.read_byte(0x4000 + i as u16))
}

fn run(motherboard: &mut Motherboard, t_states: usize) {
    let end = motherboard.t_state_counter().value() + t_states;
    while motherboard.t_state_counter().value() < end {
        motherboard.execute_next_opcode_no_video();
    }
}

#[test]
fn a_program_reads_the_kempston_mouse() {
    // X, Y and the buttons to &4000-&4002, again and again
    let program = cpclib_macros::assemble!(
        "
        di
loop
        ld bc,0xfbee : in a,(c) : ld (0x4000),a
        inc c : in a,(c) : ld (0x4001),a
        ld b,0xfa : in a,(c) : ld (0x4002),a
        jr loop
        "
    );
    let mut motherboard = machine(program);
    run(&mut motherboard, 1000);
    assert_eq!(read(&motherboard), [0, 0, 0xff]);
    // right 10 pixels, up 4 lines, the left button held
    motherboard.pointer(&Pointer {
        dx: 10.0 / 384.0,
        dy: -4.0 / 272.0,
        buttons: [true, false, false],
        at: None,
    });
    run(&mut motherboard, 1000);
    assert_eq!(read(&motherboard), [10, 4, 0xfe]);
}

#[test]
fn a_program_reads_the_amx_mouse_on_line_9() {
    let program = cpclib_macros::assemble!(
        "
        di
        ld bc,0xf782 : out (c),c
        ld bc,0xf40e : out (c),c
        ld bc,0xf6c0 : out (c),c
        ld bc,0xf600 : out (c),c
        ld bc,0xf792 : out (c),c
loop
        ld bc,0xf649 : out (c),c
        ld b,0xf4 : in a,(c) : ld (0x4000),a
        jr loop
        "
    );
    let mut builder = MotherboardBuilder::default();
    builder.disable_lower_rom().disable_upper_rom().plug_amx_mouse();
    let mut motherboard = builder.build();
    motherboard.write_buffer(0x100, program);
    motherboard.cpu_mut().reg16_mut(Reg16::Pc).set(0x100);
    let line = |mb: &Motherboard| mb.read_byte(0x4000);
    run(&mut motherboard, 1000);
    assert_eq!(line(&motherboard), 0xff);
    // 2 pixels left, the right button held: 2/300 s of "left"
    motherboard.pointer(&Pointer { dx: -2.0 / 384.0, buttons: [false, true, false], ..Default::default() });
    run(&mut motherboard, 1000);
    assert_eq!(line(&motherboard), 0xff & !0x04 & !0x20);
    run(&mut motherboard, 2 * 4_000_000 / 300);
    assert_eq!(line(&motherboard), 0xff & !0x20, "the steps sent");
}

/// A Gunstick aimed at the middle of a screen of `ink` (a hardware colour: the border and
/// every pen), its trigger pulled: what a program reading line 9 over a few frames saw, its
/// reads ANDed (the sensor lights only as the beam passes under it).
fn gunstick_sees(ink: u8) -> u8 {
    let mut program = cpclib_macros::assemble!(
        "
        org 0x100
        di
        ; the firmware's CRTC: 40x25 characters of 8 lines, 50 Hz
        ld hl,crtc : ld c,0
crtc_loop
        ld b,0xbc : out (c),c : ld a,(hl) : inc hl : inc b : out (c),a
        inc c : ld a,c : cp 14 : jr nz,crtc_loop
        ; the border and the 16 pens: the ink (patched below)
        ld bc,0x7f10 : out (c),c : ld a,(ink) : out (c),a
        ld c,0 : ld e,16
pens
        out (c),c : out (c),a : inc c : dec e : jr nz,pens
        ; line 9 through the PSG's register 14
        ld bc,0xf782 : out (c),c
        ld bc,0xf40e : out (c),c
        ld bc,0xf6c0 : out (c),c
        ld bc,0xf600 : out (c),c
        ld bc,0xf792 : out (c),c
        ld hl,0x4000 : ld (hl),0xff
loop
        ld bc,0xf649 : out (c),c
        ld b,0xf4 : in a,(c) : and (hl) : ld (hl),a
        jr loop
crtc
        db 63,40,46,0x8e,38,0,25,30,0,7,0,0,0x30,0
ink
        db 0
        "
    )
    .to_vec();
    let at = program.len() - 1;
    program[at] = 0x40 | ink;
    let mut builder = MotherboardBuilder::default();
    builder.disable_lower_rom().disable_upper_rom().plug_gunstick();
    let mut motherboard = builder.build();
    motherboard.write_buffer(0x100, &program);
    motherboard.cpu_mut().reg16_mut(Reg16::Pc).set(0x100);
    motherboard.pointer(&Pointer { buttons: [true, false, false], at: Some((0.5, 0.5)), ..Default::default() });
    let mut monitor = bemu::monitor::Monitor::default();
    for _ in 0..4 {
        bemu::frame::run_frame(&mut motherboard, &mut monitor, None, None, 2 * bemu::frame::FRAME_T_STATES);
    }
    motherboard.read_byte(0x4000)
}

#[test]
fn the_gunstick_sees_a_white_screen_not_a_black_one() {
    // bright white: the trigger and the light
    assert_eq!(gunstick_sees(0x0b), 0xff & !0x10 & !0x02);
    // black: the trigger only
    assert_eq!(gunstick_sees(0x14), 0xff & !0x10);
}

#[test]
fn the_mice_ask_for_the_hosts_pointer_the_gun_does_not() {
    let wants = |plug: fn(&mut MotherboardBuilder) -> &mut MotherboardBuilder| {
        let mut builder = MotherboardBuilder::default();
        plug(&mut builder);
        builder.build().wants_relative_pointer()
    };
    assert!(!wants(|b| b));
    assert!(wants(|b| b.plug::<bemu::mice::KempstonMouse>()));
    assert!(wants(|b| b.plug_amx_mouse()));
    assert!(!wants(|b| b.plug_gunstick()), "it aims: the pointer stays free");
}
