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
#[allow(clippy::module_inception)] // the Z80 itself, in its module with its tables
mod z80;
#[cfg(test)]
mod bench;

pub use registers::*;
pub use registers_identifiers::*;
pub use opcodes::*;
pub use states::*;
pub use z80::*;
