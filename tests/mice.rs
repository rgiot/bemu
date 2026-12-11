//! The pointing devices read by Z80 code, as a program does, the host's mouse moving them.

use bemu::mice::HostMouse;
use bemu::motherboard::{Motherboard, MotherboardBuilder};
use bemu::z80::{HasValue, Reg16};

fn machine(program: &[u8]) -> Motherboard {
    let mut builder = MotherboardBuilder::default();
    builder
        .disable_lower_rom()
        .disable_upper_rom()
        .plug_kempston_mouse();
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
    bemu::mice::apply(
        &mut motherboard,
        &HostMouse { dx: 10.0, dy: -4.0, buttons: [true, false, false], at: None },
    );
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
    bemu::mice::apply(
        &mut motherboard,
        &HostMouse { dx: -2.0, buttons: [false, true, false], ..Default::default() },
    );
    run(&mut motherboard, 1000);
    assert_eq!(line(&motherboard), 0xff & !0x04 & !0x20);
    run(&mut motherboard, 2 * 4_000_000 / 300);
    assert_eq!(line(&motherboard), 0xff & !0x20, "the steps sent");
}
