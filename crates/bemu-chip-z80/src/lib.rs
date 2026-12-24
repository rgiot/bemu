//! The Z80 of a CPC, on its own: a chip a board clocks one T-state at a time, which shows on its
//! pins what the real one does (`z80.rs` and the modules it declares). What each instruction is
//! made of comes from cpclib's tokens (`decoder.rs`), through tables `build.rs` writes
//! (`opcodes.rs`, `states.rs`, `tstates.rs`). bemu-chips re-exports this crate as
//! `bemu_chips::z80`.

// (the permit of the short cuts, `bemu_base::shortcut::Shortcuts`, is a type with nothing in
// it: unsafe code could make one out of thin air)
#![forbid(unsafe_code)]

pub(crate) mod alu;
mod arithmetic;
pub mod decoder;
mod disassembled;
pub use disassembled::DisassembledInstruction;
mod registers;
mod cycles;
#[cfg(test)]
mod opcode_build;
mod opcodes;
mod registers_identifiers;
mod states;
mod tstates;
pub use tstates::{cpc_bus_timing, memory_strobe_t_states, memory_write_t_states, BusTiming};
mod z80;
#[cfg(test)]
mod bench;

pub use registers::*;
pub use registers_identifiers::*;
pub use opcodes::*;
pub use states::*;
pub use z80::*;
