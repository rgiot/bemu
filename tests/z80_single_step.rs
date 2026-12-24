//! The Z80 core against a sample of SingleStepTests' Z80 cases
//! (https://github.com/SingleStepTests/z80, MIT; `tests/z80_single_step/sample.py` picks them):
//! every opcode, prefixes included, from a random state. Unlike `z80_reference`, they give MEMPTR
//! (WZ) and Q, and cover EI, DI, IM, HALT and RETI.
//!
//! Not compared: the T-states (the Gate Array's /WAIT stretches them) and Q afterwards.
//!
//! The cases come from an emulator (JSMoo), not a real Z80. [`left_out`] says where bemu does not
//! follow them.

use bemu::motherboard::{Motherboard, MotherboardBuilder};
use bemu::z80::{HasValue, InterruptMode, Reg16, Reg8};
use std::collections::BTreeMap;

const VECTORS: &str = include_str!("z80_single_step/vectors.txt");

const REGISTERS: [(&str, Reg16); 12] = [
    ("AF", Reg16::Af),
    ("BC", Reg16::Bc),
    ("DE", Reg16::De),
    ("HL", Reg16::Hl),
    ("AF'", Reg16::Af2),
    ("BC'", Reg16::Bc2),
    ("DE'", Reg16::De2),
    ("HL'", Reg16::Hl2),
    ("IX", Reg16::Ix),
    ("IY", Reg16::Iy),
    ("SP", Reg16::Sp),
    ("PC", Reg16::Pc),
];
// the fields after them
const I: usize = 12;
const R: usize = 13;
const IFF1: usize = 14;
const IFF2: usize = 15;
const WZ: usize = 16;
const Q: usize = 17;
const IM: usize = 18;

fn state(field: &str) -> Vec<u16> {
    field
        .split(',')
        .map(|value| u16::from_str_radix(value, 16).unwrap())
        .collect()
}

/// `address=byte` pairs.
fn bytes(field: &str) -> Vec<(u16, u8)> {
    field
        .split(',')
        .map(|pair| {
            let (address, byte) = pair.split_once('=').unwrap();
            (
                u16::from_str_radix(address, 16).unwrap(),
                u8::from_str_radix(byte, 16).unwrap(),
            )
        })
        .collect()
}

fn load(motherboard: &mut Motherboard, before: &[u16], memory: &[(u16, u8)], port: Option<u8>) {
    for &(address, byte) in memory {
        motherboard.write_buffer(address, &[byte]);
    }
    if let Some(byte) = port {
        motherboard.set_floating_bus(byte);
    }
    let cpu = motherboard.cpu_mut();
    for ((_, register), &value) in REGISTERS.iter().zip(before) {
        cpu.reg16_mut(*register).set(value);
    }
    cpu.set_memptr(before[WZ]);
    cpu.set_i_and_r(before[I] as u8, before[R] as u8);
    cpu.set_iffs(before[IFF1] != 0, before[IFF2] != 0);
    cpu.set_q(before[Q] as u8);
    cpu.set_im(match before[IM] {
        0 => InterruptMode::Mode0,
        1 => InterruptMode::Mode1,
        _ => InterruptMode::Mode2,
    });
}

/// What differs from the case's state after the instruction.
fn differences(motherboard: &Motherboard, after: &[u16], memory: &[(u16, u8)]) -> Vec<String> {
    let cpu = motherboard.cpu();
    let mut found: Vec<(&str, u16, u16)> = REGISTERS
        .iter()
        .zip(after)
        .map(|((name, register), &value)| (*name, cpu.reg16(*register).value(), value))
        .collect();
    found.extend([
        ("I", cpu.reg8(Reg8::I).value().into(), after[I]),
        ("R", cpu.reg8(Reg8::R).value().into(), after[R]),
        ("IFF1", cpu.iff1().into(), after[IFF1]),
        ("IFF2", cpu.iff2().into(), after[IFF2]),
        ("WZ", cpu.memptr(), after[WZ]),
        ("IM", cpu.im() as u16, after[IM]),
    ]);
    let registers = found
        .into_iter()
        .filter(|(_, ours, theirs)| ours != theirs)
        .map(|(name, ours, theirs)| format!("{name} {ours:04x}, expected {theirs:04x}"));
    let memory = memory.iter().filter_map(|&(address, byte)| {
        let ours = motherboard.read_byte(address);
        (ours != byte).then(|| format!("[{address:04x}] {ours:02x}, expected {byte:02x}"))
    });
    registers.chain(memory).collect()
}

/// - HALT: they have PC after it, bemu on it while the CPU waits.
/// - SCF and CCF after a DD or FD: they have the prefix clear Q, which moves X and Y; nothing
///   here tells what a real Z80 does.
fn left_out(opcode: &str) -> bool {
    matches!(
        opcode,
        "76" | "dd76" | "fd76" | "dd37" | "fd37" | "dd3f" | "fd3f"
    )
}

#[test]
fn every_opcode_ends_as_in_the_single_step_cases() {
    let mut failures: BTreeMap<&str, Vec<String>> = BTreeMap::new();
    // (more cases than the ones here, from sample.py)
    let more = std::env::var("Z80_SINGLE_STEP_VECTORS")
        .ok()
        .map(|path| std::fs::read_to_string(path).unwrap());
    for line in more.as_deref().unwrap_or(VECTORS).lines() {
        let fields: Vec<&str> = line.split(' ').collect();
        let [case, before, after, memory_before, memory_after, ports] = fields[..] else {
            panic!("{line}");
        };
        let opcode = case.split('#').next().unwrap();
        if left_out(opcode) {
            continue;
        }
        let port = ports.strip_prefix('r').map(|port| bytes(port)[0].1);
        // (a machine of its own: HALT, EI and the prefixes leave something behind)
        let mut motherboard = MotherboardBuilder::default()
            .disable_lower_rom()
            .disable_upper_rom()
            .build();
        load(
            &mut motherboard,
            &state(before),
            &bytes(memory_before),
            port,
        );
        motherboard.watch_io_writes(true);
        motherboard.execute_next_opcode_no_video();
        let mut differences = differences(&motherboard, &state(after), &bytes(memory_after));
        let written: Vec<(u16, u8)> = motherboard.take_io_writes().collect();
        let expected = ports.strip_prefix('w').map(bytes).unwrap_or_default();
        if written != expected {
            differences.push(format!("OUT {written:04x?}, expected {expected:04x?}"));
        }
        if !differences.is_empty() {
            failures
                .entry(opcode)
                .or_default()
                .push(format!("{case}: {}", differences.join("; ")));
        }
    }
    let report: Vec<String> = failures
        .iter()
        .map(|(opcode, cases)| format!("{opcode}: {} cases, e.g. {}", cases.len(), cases[0]))
        .collect();
    assert!(
        report.is_empty(),
        "{} opcodes differ:\n{}",
        report.len(),
        report.join("\n")
    );
}
