//! The sound expansions demos use, each a crate of its own: the PlayCity (two more AY chips and
//! a Z80 CTC, on the expansion port), the Digiblaster (a DAC on the printer port) and the AmDrum (a DAC
//! on the expansion port), the speech synthesisers; and the Play2CPC, made of a PlayCity's parts.

#[cfg(feature = "ext-digiblaster")]
pub use bemu_ext_digiblaster::*;
#[cfg(feature = "ext-playcity")]
pub use bemu_ext_playcity::*;
#[cfg(feature = "ext-speech")]
pub use bemu_ext_speech::*;
