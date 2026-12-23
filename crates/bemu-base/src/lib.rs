//! What every part of the emulator shares: the chips' pins and their buffers, bit helpers,
//! counters, the CPC models, the ROMs embedded in the executable, the symbols of a program, the
//! mixing of audio streams.

pub mod chip;
pub mod device;
pub mod serde_arrays;
pub mod bits;
pub mod counter;
pub mod calendar;
pub mod history;
pub mod roms;
pub mod audio_mix;
pub mod symbols;
pub mod model;
pub mod shortcut;
