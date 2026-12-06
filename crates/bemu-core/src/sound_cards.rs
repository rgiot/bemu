//! The sound expansions demos use, each a crate of its own: the PlayCity (two more AY chips and
//! a Z80 CTC, on the expansion port) and the Digiblaster (a DAC on the printer port).

#[cfg(feature = "ext-digiblaster")]
pub use bemu_ext_digiblaster::*;
#[cfg(feature = "ext-playcity")]
pub use bemu_ext_playcity::*;
