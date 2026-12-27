//! When the memory writes of every Z80 instruction reach the RAM, to the 16 MHz tick.
//!
//! `tests/fixtures/memory_write_times.txt` is what the Shaker tests were checked with (all 2273
//! pictures as before): a change of the write timing that they would see shows here in a few
//! seconds, without running them.
//!
//! The board that held the late writes itself (before the Z80 timed them on its own pins) gave
//! the same table, but for the late writes one tick sooner: it wrote them at the end of its
//! tick, after every reader of the RAM, where the board now writes at the start of the next one,
//! before every reader. No reader of the RAM comes between the two.
//!
//! Since the 40010 of the schematic is fitted (`Motherboard::fit_gate_array`) the table is that
//! chip's: the RAM takes a write on the Gate Array's /MWE strobe only, period 14 of its
//! sequencer. Against the older automaton's table every write keeps its address and its byte;
//! 906 of the 1117 rows have a write 4 ticks sooner, 146 have one 8 ticks later (the writes
//! the older automaton let in on its periods 2 and 6). The Shaker pictures this moves were
//! judged on photos of a real CPC (A1 page A: all 21 rows as on the photo).
//!
//! To make the table again: `BEMU_WRITE_TIMES=/some/file cargo test --test it memory_write_times::`.

use bemu::{
    chip::{Chip, ReadAddressChip, ReadDataChip},
    motherboard::{Motherboard, MotherboardBuilder},
    z80::{HasValue, Reg16, Z80Pin},
};

/// The addresses the instructions can write to, with the registers of [`machine`].
fn watched() -> Vec<u16> {
    (0x3f70..=0x4090)
        .chain(0x7ff0..=0x8001)
        .chain([0xff20, 0xff21])
        .collect()
}

/// A machine about to run `op` at &100, the watched RAM full of `fill`.
fn machine(prefix: u8, op: u8, flags: u8, fill: u8) -> Motherboard {
    let mut mb = MotherboardBuilder::default()
        .disable_lower_rom()
        .disable_upper_rom()
        .build();
    for addr in watched() {
        mb.write_buffer(addr, &[fill]);
    }
    let bytes: Vec<u8> = match prefix {
        0xdc => vec![0xdd, 0xcb, 0x00, op, 0, 0],
        0xfc => vec![0xfd, 0xcb, 0x00, op, 0, 0],
        0x00 => vec![op, 0x00, 0x40, 0, 0, 0],
        p => vec![p, op, 0x00, 0x40, 0, 0],
    };
    mb.write_buffer(0x100, &bytes);
    let cpu = mb.cpu_mut();
    cpu.reg16_mut(Reg16::Pc).set(0x100);
    cpu.reg16_mut(Reg16::Af).set(0x5a00 | u16::from(flags));
    // (port &FF20 selects nothing: the I/O instructions change no memory mapping)
    cpu.reg16_mut(Reg16::Bc).set(0xff20);
    cpu.reg16_mut(Reg16::De).set(0x4010);
    cpu.reg16_mut(Reg16::Hl).set(0x4000);
    cpu.reg16_mut(Reg16::Ix).set(0x4000);
    cpu.reg16_mut(Reg16::Iy).set(0x4000);
    cpu.reg16_mut(Reg16::Sp).set(0x8000);
    mb
}

/// One change of the RAM: the tick (from the start of the instruction) it was seen after, the
/// address and the byte, and whether the Z80 showed that write on its pins just before.
struct Change {
    tick: usize,
    addr: u16,
    byte: u8,
    on_pins: bool,
}

/// The RAM changes of one instruction, and of the microsecond after it.
fn changes(prefix: u8, op: u8, flags: u8, fill: u8) -> Vec<Change> {
    let ticks = machine(prefix, op, flags, fill).execute_next_opcode().len() + 16;
    let mut mb = machine(prefix, op, flags, fill);
    let watched = watched();
    let read = |mb: &Motherboard| -> Vec<u8> { watched.iter().map(|&a| mb.read_byte(a)).collect() };
    let mut before = read(&mb);
    let mut out = vec![];
    for tick in 0..ticks {
        let cpu = mb.cpu();
        let shown = (!cpu.get_pin(Z80Pin::Neg_MREQ) && !cpu.get_pin(Z80Pin::Neg_WR))
            .then(|| (cpu.get_address_from_pins(), cpu.get_data_from_pins()));
        mb.tick();
        let after = read(&mb);
        for (i, &addr) in watched.iter().enumerate() {
            if after[i] != before[i] {
                out.push(Change {
                    tick,
                    addr,
                    byte: after[i],
                    on_pins: shown == Some((addr, after[i])),
                });
            }
        }
        before = after;
    }
    out
}

/// Every instruction, with both states of the flags and two fillings of the RAM (so that a write
/// of any byte changes it at least once).
fn every_case() -> Vec<(u8, u8, u8, u8)> {
    let mut cases = vec![];
    for prefix in [0x00u8, 0xcb, 0xed, 0xdd, 0xfd, 0xdc, 0xfc] {
        for op in 0..=255u8 {
            if matches!(prefix, 0x00 | 0xdd | 0xfd) && matches!(op, 0xcb | 0xed | 0xdd | 0xfd) {
                continue;
            }
            for flags in [0x00u8, 0xff] {
                for fill in [0x00u8, 0xff] {
                    cases.push((prefix, op, flags, fill));
                }
            }
        }
    }
    cases
}

fn table() -> String {
    let mut out = String::new();
    for (prefix, op, flags, fill) in every_case() {
        let changes = changes(prefix, op, flags, fill);
        if changes.is_empty() {
            continue;
        }
        out += &format!("{prefix:02X} {op:02X} f={flags:02X} ram={fill:02X}:");
        for c in changes {
            out += &format!(" {}:{:04X}={:02X}", c.tick, c.addr, c.byte);
        }
        out += "\n";
    }
    out
}

#[test]
fn every_memory_write_lands_on_its_known_tick() {
    let table = table();
    if let Ok(path) = std::env::var("BEMU_WRITE_TIMES") {
        std::fs::write(path, &table).unwrap();
        return;
    }
    let expected = include_str!("fixtures/memory_write_times.txt");
    let bad: Vec<String> = expected
        .lines()
        .zip(table.lines())
        .filter(|(e, t)| e != t)
        .map(|(e, t)| format!("expected {e}\n     got {t}"))
        .collect();
    assert!(bad.is_empty(), "{} lines differ\n{}", bad.len(), bad.join("\n"));
    assert_eq!(expected.lines().count(), table.lines().count());
}

/// Pins only: the memory takes a byte because the Z80 showed it, with /MREQ and /WR low, on the
/// tick before. No write reaches the RAM by another way.
#[test]
fn every_memory_write_is_on_the_pins_of_the_z80() {
    let mut bad = vec![];
    for (prefix, op, flags, fill) in every_case() {
        for c in changes(prefix, op, flags, fill) {
            if !c.on_pins {
                bad.push(format!(
                    "{prefix:02X} {op:02X} f={flags:02X} ram={fill:02X}: {:04X}={:02X} at tick {}",
                    c.addr, c.byte, c.tick
                ));
            }
        }
    }
    assert!(bad.is_empty(), "{} writes not on the pins\n{}", bad.len(), bad[..bad.len().min(40)].join("\n"));
}
