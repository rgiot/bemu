//! Speed of the Z80 alone: a RAM and a /WAIT high one T-state in four (as the Gate Array's
//! READY), running a loop that mixes the instruction families, for a number of T-states:
//! `cargo run --release -p bemu-chip-z80 --example z80_speed -- [millions of T-states]`
//!
//! It prints the nanoseconds per T-state and a hash of the registers and of the RAM at the end:
//! the same run gives the same hash, whatever is done to make the core faster.

use bemu_base::chip::*;
use bemu_chip_z80::{Z80Pin, Z80};
use std::time::Instant;

const PROGRAM: &str = "
    org 0x4000
start
    ld sp, 0x9000
    ld hl, 0x8000
    ld de, 0x8100
    ld bc, 0x0040
    ldir
    ld ix, 0x8200
    ld iy, 0x8300
    ld hl, 0x8000
    ld b, 32
loop
    ld a, (hl)
    add a, b
    xor (hl)
    ld (hl), a
    inc hl
    rlca
    and 0x7f
    ld (ix+5), a
    add a, (ix+5)
    inc (iy+3)
    rl (ix+2)
    bit 3, (hl)
    jr z, skip
    set 2, (hl)
skip
    push hl
    push bc
    call routine
    pop bc
    pop hl
    srl a
    rr c
    sla e
    dec de
    ex de, hl
    add hl, de
    sbc hl, bc
    ld (0x8400), hl
    ld hl, (0x8400)
    ex de, hl
    cp 0x10
    jp nc, over
    neg
over
    exx
    inc bc
    ld d, e
    exx
    out (c), a
    in a, (0x7f)
    djnz loop
    jp start
routine
    ld a, r
    or c
    daa
    cpl
    ld c, a
    ret
";

fn main() {
    let millions: u64 = std::env::args().nth(1).and_then(|s| s.parse().ok()).unwrap_or(40);
    let program = cpclib_asm::assemble(PROGRAM).unwrap_or_else(|e| panic!("{e}"));

    let mut cpu = Z80::default();
    for pin in [
        Z80Pin::Neg_MREQ,
        Z80Pin::Neg_RD,
        Z80Pin::Neg_WR,
        Z80Pin::Neg_M1,
        Z80Pin::Neg_RFSH,
        Z80Pin::Neg_IORQ,
        Z80Pin::Neg_INT,
        Z80Pin::Neg_NMI,
        Z80Pin::Neg_WAIT,
    ] {
        cpu.set_pin(pin, true);
    }
    cpu.set_pc(0x4000);
    let mut ram = vec![0u8; 0x10000];
    for (i, byte) in ram.iter_mut().enumerate() {
        *byte = (i as u8).wrapping_mul(31) ^ (i >> 8) as u8;
    }
    ram[0x4000..0x4000 + program.len()].copy_from_slice(&program);

    let t_states = millions * 1_000_000;
    let start = Instant::now();
    for t in 0..t_states {
        cpu.set_pin(Z80Pin::Neg_WAIT, t % 4 == 1);
        // the bench answers a read: the RAM, or a port's byte
        if !cpu.get_pin(Z80Pin::Neg_RD) {
            let byte = if !cpu.get_pin(Z80Pin::Neg_MREQ) {
                ram[usize::from(cpu.get_address_from_pins())]
            } else {
                0x5a
            };
            cpu.set_data_on_pins(byte);
        }
        cpu.set_pin(Z80Pin::Neg_CLK, false);
        cpu.save_pins_state();
        cpu.set_pin(Z80Pin::Neg_CLK, true);
        cpu.tick();
        if !cpu.get_pin(Z80Pin::Neg_WR) && !cpu.get_pin(Z80Pin::Neg_MREQ) {
            ram[usize::from(cpu.get_address_from_pins())] = cpu.get_data_from_pins();
        }
    }
    let elapsed = start.elapsed();

    let mut hash = 0xcbf2_9ce4_8422_2325_u64;
    let mut mix = |byte: u8| hash = (hash ^ u64::from(byte)).wrapping_mul(0x0000_0100_0000_01b3);
    let registers = [
        cpu.pc(),
        cpu.sp(),
        cpu.af(),
        cpu.af2(),
        cpu.bc(),
        cpu.de(),
        cpu.hl(),
        cpu.ix(),
        cpu.iy(),
        cpu.memptr(),
    ];
    registers.iter().flat_map(|r| r.to_le_bytes()).for_each(&mut mix);
    ram.iter().copied().for_each(&mut mix);
    println!(
        "{t_states} T-states in {elapsed:.3?}: {:.2} ns per T-state, hash {hash:016x}",
        elapsed.as_nanos() as f64 / t_states as f64
    );
}
