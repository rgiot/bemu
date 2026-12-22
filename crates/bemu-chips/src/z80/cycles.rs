//! The cycles each Z80 instruction is made of: opcode fetches, memory and I/O cycles, internal
//! T-states. One list, read by the build script (`build.rs` compiles this very file and writes
//! the table the Z80 reads at run time, see `tstates`) and by the reference timings of
//! `tstates`.

use super::OpcodePrefix;

/// One piece of an instruction: an opcode fetch or memory cycle of n T-states (the Z80 samples
/// /WAIT on its T2), an I/O cycle (T1, T2, TW*, T3: IORQ from T2, /WAIT sampled on TW*) or
/// internal T-states.
#[derive(Clone, Copy)]
pub(crate) enum Cycle {
    Bus(u8),
    Io,
    Internal(u8),
}
pub(crate) use Cycle::{Bus as B, Internal as I, Io as IO};

fn unprefixed(op: u8, taken: bool) -> Vec<Cycle> {
    let r = op & 7;
    let y = (op >> 3) & 7;
    match op {
        0x01 | 0x11 | 0x21 | 0x31 => vec![B(4), B(3), B(3)],
        0x02 | 0x12 | 0x0a | 0x1a => vec![B(4), B(3)],
        0x03 | 0x13 | 0x23 | 0x33 | 0x0b | 0x1b | 0x2b | 0x3b => vec![B(4), I(2)],
        0x34 | 0x35 => vec![B(4), B(3), I(1), B(3)],
        0x36 => vec![B(4), B(3), B(3)],
        0x09 | 0x19 | 0x29 | 0x39 => vec![B(4), I(7)],
        0x10 => {
            if taken {
                vec![B(4), I(1), B(3), I(5)]
            } else {
                vec![B(4), I(1), B(3)]
            }
        }
        0x18 => vec![B(4), B(3), I(5)],
        0x20 | 0x28 | 0x30 | 0x38 => {
            if taken {
                vec![B(4), B(3), I(5)]
            } else {
                vec![B(4), B(3)]
            }
        }
        0x22 | 0x2a => vec![B(4), B(3), B(3), B(3), B(3)],
        0x32 | 0x3a => vec![B(4), B(3), B(3), B(3)],
        0x76 => vec![B(4)],
        0x40..=0x7f => {
            if r == 6 || y == 6 {
                vec![B(4), B(3)]
            } else {
                vec![B(4)]
            }
        }
        0x80..=0xbf => {
            if r == 6 {
                vec![B(4), B(3)]
            } else {
                vec![B(4)]
            }
        }
        0xc0 | 0xc8 | 0xd0 | 0xd8 | 0xe0 | 0xe8 | 0xf0 | 0xf8 => {
            if taken {
                vec![B(4), I(1), B(3), B(3)]
            } else {
                vec![B(4), I(1)]
            }
        }
        0xc1 | 0xd1 | 0xe1 | 0xf1 | 0xc9 => vec![B(4), B(3), B(3)],
        0xc3 => vec![B(4), B(3), B(3)],
        0xcd => vec![B(4), B(3), B(3), I(1), B(3), B(3)],
        0xc5 | 0xd5 | 0xe5 | 0xf5 => vec![B(4), I(1), B(3), B(3)],
        0xd3 | 0xdb => vec![B(4), B(3), IO],
        0xe3 => vec![B(4), B(3), B(3), I(1), B(3), B(3), I(2)],
        0xf9 => vec![B(4), I(2)],
        _ if op >= 0xc0 && r == 2 => vec![B(4), B(3), B(3)],
        _ if op >= 0xc0 && r == 4 => {
            if taken {
                vec![B(4), B(3), B(3), I(1), B(3), B(3)]
            } else {
                vec![B(4), B(3), B(3)]
            }
        }
        _ if op >= 0xc0 && r == 6 => vec![B(4), B(3)],
        _ if op >= 0xc0 && r == 7 => vec![B(4), I(1), B(3), B(3)],
        _ if op < 0x40 && r == 6 => vec![B(4), B(3)],
        _ => vec![B(4)],
    }
}

fn cb(op: u8) -> Vec<Cycle> {
    if op & 7 == 6 {
        if op >> 6 == 1 {
            vec![B(4), B(4), B(3), I(1)]
        } else {
            vec![B(4), B(4), B(3), I(1), B(3)]
        }
    } else {
        vec![B(4), B(4)]
    }
}

fn ed(op: u8, repeat: bool) -> Vec<Cycle> {
    let r = op & 7;
    match op {
        0x40..=0x7f => match r {
            0 | 1 => vec![B(4), B(4), IO],
            2 => vec![B(4), B(4), I(7)],
            3 => vec![B(4), B(4), B(3), B(3), B(3), B(3)],
            5 => vec![B(4), B(4), B(3), B(3)],
            7 if matches!(op, 0x47 | 0x4f | 0x57 | 0x5f) => vec![B(4), B(4), I(1)],
            7 if matches!(op, 0x67 | 0x6f) => vec![B(4), B(4), B(3), I(4), B(3)],
            _ => vec![B(4), B(4)],
        },
        0xa0 | 0xa8 | 0xb0 | 0xb8 => {
            let mut v = vec![B(4), B(4), B(3), B(3), I(2)];
            if repeat {
                v.push(I(5));
            }
            v
        }
        0xa1 | 0xa9 | 0xb1 | 0xb9 => {
            let mut v = vec![B(4), B(4), B(3), I(5)];
            if repeat {
                v.push(I(5));
            }
            v
        }
        // INI/IND: the port is read, then the byte written to (HL)
        0xa2 | 0xaa | 0xb2 | 0xba => {
            let mut v = vec![B(4), B(4), I(1), IO, B(3)];
            if repeat {
                v.push(I(5));
            }
            v
        }
        // OUTI/OUTD: (HL) is read, then written to the port
        0xa3 | 0xab | 0xb3 | 0xbb => {
            let mut v = vec![B(4), B(4), I(1), B(3), IO];
            if repeat {
                v.push(I(5));
            }
            v
        }
        _ => vec![B(4), B(4)],
    }
}

/// DD/FD prefixed instruction
fn indexed(op: u8, taken: bool, repeat: bool) -> Vec<Cycle> {
    let r = op & 7;
    let y = (op >> 3) & 7;
    match op {
        0x21 => vec![B(4), B(4), B(3), B(3)],
        0x22 | 0x2a => vec![B(4), B(4), B(3), B(3), B(3), B(3)],
        0x23 | 0x2b | 0xf9 => vec![B(4), B(4), I(2)],
        0x09 | 0x19 | 0x29 | 0x39 => vec![B(4), B(4), I(7)],
        0x34 | 0x35 => vec![B(4), B(4), B(3), I(5), B(3), I(1), B(3)],
        0x36 => vec![B(4), B(4), B(3), B(3), I(2), B(3)],
        0x26 | 0x2e => vec![B(4), B(4), B(3)],
        0x40..=0x7f if op != 0x76 && (r == 6 || y == 6) => vec![B(4), B(4), B(3), I(5), B(3)],
        0x80..=0xbf if r == 6 => vec![B(4), B(4), B(3), I(5), B(3)],
        0xe1 => vec![B(4), B(4), B(3), B(3)],
        0xe5 => vec![B(4), B(4), I(1), B(3), B(3)],
        0xe3 => vec![B(4), B(4), B(3), B(3), I(1), B(3), B(3), I(2)],
        0xe9 => vec![B(4), B(4)],
        0x24 | 0x25 | 0x2c | 0x2d | 0x40..=0xbf => vec![B(4), B(4)],
        _ => {
            // not touching HL: the prefix is an extra M1, then the plain instruction
            let mut v = vec![B(4)];
            v.extend(match op {
                0xed => ed(op, repeat),
                _ => unprefixed(op, taken),
            });
            v
        }
    }
}

fn indexed_cb(op: u8) -> Vec<Cycle> {
    if op >> 6 == 1 {
        vec![B(4), B(4), B(3), B(3), I(2), B(3), I(1)]
    } else {
        vec![B(4), B(4), B(3), B(3), I(2), B(3), I(1), B(3)]
    }
}

pub(crate) fn cycles(prefix: OpcodePrefix, op: u8, taken: bool, repeat: bool) -> Vec<Cycle> {
    match prefix {
        OpcodePrefix::None => unprefixed(op, taken),
        OpcodePrefix::Cb => cb(op),
        OpcodePrefix::Ed => ed(op, repeat),
        OpcodePrefix::Dd | OpcodePrefix::Fd => indexed(op, taken, repeat),
        OpcodePrefix::DdCb | OpcodePrefix::FdCb => indexed_cb(op),
    }
}

/// The internal T-states that follow the `done`-th bus cycle of the instruction (opcode
/// fetches, memory and I/O cycles, counted from 1), before its next bus cycle or its end.
#[allow(dead_code)] // run by the build script (and the tests): the chip reads the table
pub(crate) fn internal_after(
    prefix: OpcodePrefix,
    op: u8,
    taken: bool,
    repeat: bool,
    done: u8,
) -> u8 {
    let mut seen = 0;
    let mut internal = 0;
    for c in cycles(prefix, op, taken, repeat) {
        match c {
            I(n) if seen == done => internal += n,
            I(_) => {}
            _ => {
                if seen == done {
                    break;
                }
                seen += 1;
            }
        }
    }
    internal
}

/// T-states left idle at the end of the last microsecond of the instruction:
/// 0 to 3. `taken` is for conditional branches, `repeat` for the block
/// instructions that go round again.
#[allow(dead_code)] // run by the build script (and the tests): the chip reads the table
pub(crate) fn idle_tail(prefix: OpcodePrefix, op: u8, taken: bool, repeat: bool) -> u8 {
    // (INI/IND as OUTI/OUTD here, as this was calibrated with)
    let op = if matches!(prefix, OpcodePrefix::Ed) && matches!(op, 0xa2 | 0xaa | 0xb2 | 0xba) {
        op | 1
    } else {
        op
    };
    let mut offset = 0u32;
    for c in cycles(prefix, op, taken, repeat) {
        match c {
            B(n) => offset = ((offset + 3) & !3) + u32::from(n),
            IO => offset = ((offset + 3) & !3) + 4,
            I(n) => offset += u32::from(n),
        }
    }
    (((offset + 3) & !3) - offset) as u8
}
