//! Times the Gate Array alone: its pins driven as a board would (a CRTC's 64 us line and 312
//! lines, a video byte every half microsecond, a Z80 that fetches opcodes and writes an ink on
//! each line), one period of its 16 MHz clock at a time. The hash is of every pin and colour:
//! it only moves when the chip's behaviour does.
//!
//! `cargo run --release -p bemu-chips --example ga_speed -- [millions of ticks] [kind]`, the
//! kind being `40010` (the default), `40007`, `costdown` or `plus`.

use std::time::Instant;

use bemu_base::chip::Chip;
use bemu_chips::ga40010::{CostDownAsicGa, Ga, Ga40007_8, Ga40010, GaKind, GaPin, PlusAsicGa};

fn run<V: GaKind>(ticks: u64) {
    let mut ga = Ga::<V>::default();
    let mut hash = 0xcbf2_9ce4_8422_2325u64;
    let mut random = 0x2545_f491u32;
    let mut video = 0;
    let start = Instant::now();
    for tick in 0..ticks {
        let us = tick / 16;
        let (column, line) = (us % 64, us / 64 % 312);
        // the Z80: an opcode fetch every 4 us, with its refresh; an ink written on each line
        let t = tick % 64;
        let out = column < 4;
        let (m1_n, mreq_n, rd_n, iorq_n) = if out {
            (true, true, true, !(20..56).contains(&(tick % 256)))
        } else {
            (t >= 8, !((2..8).contains(&t) || (10..14).contains(&t)), !(2..8).contains(&t), true)
        };
        bemu_base::set_pins!(&mut ga, GaPin;
            Neg_M1 => m1_n, Neg_MREQ => mreq_n, Neg_RD => rd_n, Neg_IORQ => iorq_n,
            A15 => !out && us & 16 != 0, A14 => out || us & 32 != 0,
            HSYNC => (46..60).contains(&column),
            HSYNC_MID_TICK => (46..60).contains(&column),
            VSYNC => (280..288).contains(&line),
            DISPEN => column < 40 && line < 200,
        );
        if tick % 8 == 0 {
            random ^= random << 13;
            random ^= random >> 17;
            random ^= random << 5;
            video = random as u8;
        }
        // (the 74LS244 puts the Z80's byte on the chip's side of the bus)
        let byte = if out { 0x40 | (line as u8 & 0x1f) } else { video };
        ga.set_byte_on_pins(GaPin::D0, byte);
        ga.execute_tick();
        let colour = ga.colour_out().map_or(0xff, u64::from);
        let entry = ga.plus().and_then(|plus| plus.shown()).map_or(0xff, u64::from);
        hash = (hash ^ ga.pins_buffer().1 ^ colour << 40 ^ entry << 48)
            .wrapping_mul(0x0000_0100_0000_01b3);
        hash ^= hash >> 29;
    }
    let elapsed = start.elapsed();
    println!(
        "{:?}: {ticks} ticks in {elapsed:.3?}: {:.2} ns per tick, hash {hash:016x}",
        V::default(),
        elapsed.as_nanos() as f64 / ticks as f64
    );
}

fn main() {
    let mut args = std::env::args().skip(1);
    let millions: u64 = args.next().and_then(|a| a.parse().ok()).unwrap_or(50);
    let ticks = millions * 1_000_000;
    match args.next().as_deref() {
        None | Some("40010") => run::<Ga40010>(ticks),
        Some("40007") => run::<Ga40007_8>(ticks),
        Some("costdown") => run::<CostDownAsicGa>(ticks),
        Some("plus") => run::<PlusAsicGa>(ticks),
        Some(other) => eprintln!("unknown kind {other}: 40010, 40007, costdown or plus"),
    }
}
