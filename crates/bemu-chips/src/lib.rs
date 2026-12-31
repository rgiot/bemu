//! The chips of a CPC and of a CPC+, each on its own: the Z80, the CRTCs (types 0 to 4), the
//! Gate Array and the ASIC, the PSG, the PPI, the FDC, the memory and its paging (the PAL, the RAM
//! expansions), the expansion port's bus.

// (the permit of the short cuts, `bemu_base::shortcut::Shortcuts`, is a type with nothing in
// it: unsafe code could make one out of thin air)
#![forbid(unsafe_code)]

/// The Z80, in its own crate (bemu-chip-z80), under the path it always had.
pub use bemu_chip_z80 as z80;
pub mod crtc;
pub mod ga;
pub mod ga40010;
pub mod video;
pub mod asic;
pub mod psg;
mod psg_generators;
pub mod trace;
pub mod ppi;
pub mod drive_port;
pub mod fdc;
pub mod flash;
pub mod memory;
pub mod expansion_port;
pub mod cartridge;
pub mod cartridge_port;
pub mod pal;
pub mod expansion;
