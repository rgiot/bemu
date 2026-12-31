//! The debugger's own pieces: the breakpoints (execution, memory, IO, conditions), the memory as
//! a debugger looks through it (paging), the disassembler and the terminal monitor.

pub mod debug;
pub mod breakpoints;
pub mod condition;
pub mod counters;
pub mod paging;
pub mod vocabulary;
