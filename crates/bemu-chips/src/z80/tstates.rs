//! Where a Z80 instruction really ends, in T-states, once the Gate Array has
//! aligned every bus cycle to a microsecond (ACCC 4.4.2).
//!
//! The CPC lengthens an instruction to a whole number of microseconds, but the
//! Z80A's own last T-state comes earlier when the instruction ends in internal
//! cycles (DEC HL: 6 T-states in a 2 us slot). The Gate Array sees the end of
//! the instruction - the start of an interrupt acknowledge - on that T-state,
//! which decides on which side of the R52 step the acknowledge falls
//! (SHAKER BR/A).

//!
//! The Z80 runs its real cycles (see `Z80::run_state`); what it takes from here is the internal
//! T-states of each instruction ([`internal_after`]). The rest is a reference: the CPC length of
//! each instruction under the Gate Array's /WAIT, which the tests compare the machine with.

use super::cycles::{cycles, Cycle, B, I, IO};
use super::OpcodePrefix;

// TIMINGS: for each prefix and opcode (`prefix as usize * 256 + opcode`), then for each of
// not taken / taken / repeating / both (`taken + 2 * repeat`), the internal T-states after 0 to
// 6 bus cycles, then the idle tail. Written by `build.rs` from `cycles`.
include!(concat!(env!("OUT_DIR"), "/z80_timings.rs"));

fn timing(prefix: OpcodePrefix, op: u8, taken: bool, repeat: bool) -> &'static [u8; 8] {
    &TIMINGS[prefix as usize * 256 + usize::from(op)][usize::from(taken) | usize::from(repeat) << 1]
}

/// The internal T-states that follow the `done`-th bus cycle of the instruction (opcode
/// fetches, memory and I/O cycles, counted from 1), before its next bus cycle or its end.
#[inline]
pub(crate) fn internal_after(
    prefix: OpcodePrefix,
    op: u8,
    taken: bool,
    repeat: bool,
    done: u8,
) -> u8 {
    // (no instruction has more than 6 bus cycles: nothing follows a 7th)
    match timing(prefix, op, taken, repeat).get(..7).and_then(|after| after.get(usize::from(done))) {
        Some(internal) => *internal,
        None => 0,
    }
}

/// T-states left idle at the end of the last microsecond of the instruction:
/// 0 to 3. `taken` is for conditional branches, `repeat` for the block
/// instructions that go round again.
#[inline]
pub(crate) fn idle_tail(prefix: OpcodePrefix, op: u8, taken: bool, repeat: bool) -> u8 {
    timing(prefix, op, taken, repeat)[7]
}

/// The T-state of each microsecond in which the Gate Array leaves /WAIT inactive (ACCC 4.4.2:
/// "3 Tw followed by a no Tw cycle"; the opcode fetch of an aligned instruction samples it on
/// its T2).
pub(crate) const FREE_T_STATE: u32 = 1;

/// An instruction run through the Gate Array's /WAIT, from an aligned start (T1 of its opcode
/// fetch on the first T-state of a microsecond).
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct BusTiming {
    /// T-states from the start to the end of the instruction's last T-state.
    pub t_states: u32,
    /// The T-state (from the start) on which IORQ goes active (T2 of the I/O cycle), for an I/O
    /// instruction.
    pub iorq_t: Option<u32>,
    /// The T3 of that I/O cycle, the last T-state IORQ is active on.
    pub iorq_end_t: Option<u32>,
}

impl BusTiming {
    /// The microseconds it takes on a CPC (the next instruction is aligned again).
    pub fn microseconds(&self) -> u32 {
        self.t_states.div_ceil(4)
    }
}

/// ACCC 4.4.2: the Z80 samples /WAIT on T2 of an opcode fetch or a memory cycle and on TW* of
/// an I/O cycle, and adds wait states while it is active; the Gate Array drives it for 3
/// T-states out of 4.
fn run_cycles(cycles: &[Cycle]) -> BusTiming {
    let waits_from = |sample: u32| -> u32 {
        let mut s = sample;
        while s % 4 != FREE_T_STATE {
            s += 1;
        }
        s - sample
    };
    let mut t = 0u32;
    let mut iorq_t = None;
    let mut iorq_end_t = None;
    for c in cycles {
        match *c {
            B(n) => t += u32::from(n) + waits_from(t + 1),
            IO => {
                iorq_t = Some(t + 1);
                t += 4 + waits_from(t + 2);
                iorq_end_t = Some(t - 1);
            }
            I(n) => t += u32::from(n),
        }
    }
    BusTiming {
        t_states: t,
        iorq_t,
        iorq_end_t,
    }
}

/// The T-states (from the start of an aligned instruction, through the Gate Array's /WAIT) on
/// which the last `writes` memory cycles of the instruction, its memory writes, start their T2:
/// /WR goes active then, whatever /WAIT does after. `prefix` as for [`cpc_bus_timing`].
pub fn memory_write_t_states(prefix: u8, op: u8, taken: bool, writes: usize) -> Vec<u32> {
    write_t_states(prefix, op, taken, writes, false)
}

/// As [`memory_write_t_states`], but the T-states on which the Gate Array strobes the RAM: the
/// last T2 or TW of each write cycle, the one /WAIT is inactive on. The 40010 lowers /MWE only
/// there (two sixteenths of a microsecond, schematic sheet 4), wherever the cycle began.
pub fn memory_strobe_t_states(prefix: u8, op: u8, taken: bool, writes: usize) -> Vec<u32> {
    write_t_states(prefix, op, taken, writes, true)
}

fn write_t_states(prefix: u8, op: u8, taken: bool, writes: usize, strobe: bool) -> Vec<u32> {
    let prefix = match prefix {
        0xcb => OpcodePrefix::Cb,
        0xed => OpcodePrefix::Ed,
        0xdd => OpcodePrefix::Dd,
        0xfd => OpcodePrefix::Fd,
        0xdc => OpcodePrefix::DdCb,
        0xfc => OpcodePrefix::FdCb,
        _ => OpcodePrefix::None,
    };
    let cycles = cycles(prefix, op, taken, false);
    let bus = cycles.iter().filter(|c| matches!(c, B(_))).count();
    let waits_from = |sample: u32| -> u32 {
        let mut s = sample;
        while s % 4 != FREE_T_STATE {
            s += 1;
        }
        s - sample
    };
    let (mut t, mut seen, mut out) = (0u32, 0usize, Vec::new());
    for c in cycles {
        match c {
            B(n) => {
                let waits = waits_from(t + 1);
                if seen + writes >= bus {
                    out.push(t + 1 + if strobe { waits } else { 0 });
                }
                seen += 1;
                t += u32::from(n) + waits;
            }
            IO => t += 4 + waits_from(t + 2),
            I(n) => t += u32::from(n),
        }
    }
    out
}

/// The CPC timing of an instruction (`prefix` as the first byte: 0, CB, ED, DD, FD; 0xDC/0xFC
/// for DD CB/FD CB): its T-states once stretched by the Gate Array, and where its I/O falls.
pub fn cpc_bus_timing(prefix: u8, op: u8, taken: bool, repeat: bool) -> BusTiming {
    let prefix = match prefix {
        0xcb => OpcodePrefix::Cb,
        0xed => OpcodePrefix::Ed,
        0xdd => OpcodePrefix::Dd,
        0xfd => OpcodePrefix::Fd,
        0xdc => OpcodePrefix::DdCb,
        0xfc => OpcodePrefix::FdCb,
        _ => OpcodePrefix::None,
    };
    run_cycles(&cycles(prefix, op, taken, repeat))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn idle(prefix: OpcodePrefix, op: u8) -> u8 {
        idle_tail(prefix, op, false, false)
    }

    /// The table `build.rs` writes is what the cycle lists give, for every instruction.
    #[test]
    fn the_generated_table_is_the_cycle_lists() {
        use crate::z80::cycles;
        for prefix in OpcodePrefix::ALL {
            for op in 0..=255u8 {
                for (taken, repeat) in [(false, false), (true, false), (false, true), (true, true)] {
                    for done in 0..=9 {
                        assert_eq!(
                            internal_after(prefix, op, taken, repeat, done),
                            cycles::internal_after(prefix, op, taken, repeat, done),
                            "{prefix:?} {op:#04x} {taken} {repeat} after {done}"
                        );
                    }
                    assert_eq!(
                        idle_tail(prefix, op, taken, repeat),
                        cycles::idle_tail(prefix, op, taken, repeat),
                        "{prefix:?} {op:#04x} {taken} {repeat}"
                    );
                }
            }
        }
    }

    #[test]
    fn instructions_ending_with_two_or_more_idle_t_states() {
        // SHAKER BR/A on a real CPC: DEC HL, DEC IY, LD A,I and LD A,R are
        // acknowledged in their last microsecond (#C4)...
        assert_eq!(idle(OpcodePrefix::None, 0x2b), 2);
        assert_eq!(idle(OpcodePrefix::Fd, 0x2b), 2);
        assert_eq!(idle(OpcodePrefix::Ed, 0x57), 3);
        assert_eq!(idle(OpcodePrefix::Ed, 0x5f), 3);
    }

    #[test]
    fn instructions_ending_with_at_most_one_idle_t_state() {
        // ...while these, #CC, are acknowledged one microsecond later
        assert_eq!(idle(OpcodePrefix::None, 0x00), 0);
        assert_eq!(idle(OpcodePrefix::None, 0x83), 0);
        assert_eq!(idle(OpcodePrefix::Ed, 0x62), 1); // SBC HL,HL
        assert_eq!(idle(OpcodePrefix::Cb, 0x86), 1); // RES 0,(HL)
        assert_eq!(idle(OpcodePrefix::Fd, 0x70), 1); // LD (IY+d),B
        assert_eq!(idle(OpcodePrefix::Ed, 0x44), 0); // NEG
    }

    #[test]
    fn indexed_cb_is_longer_than_the_plain_count() {
        // ACCC 29: SET n,(IX+n') officially 23 T-states, 27 or 28 on a CPC
        assert_eq!(idle(OpcodePrefix::DdCb, 0xc6), 1);
    }
}
