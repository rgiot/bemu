//! What every part of the emulator shares: the chips' pins and their buffers, bit helpers,
//! counters, the CPC models, the ROMs embedded in the executable, the symbols of a program, the
//! mixing of audio streams.

// (the permit of the short cuts, `bemu_base::shortcut::Shortcuts`, is a type with nothing in
// it: unsafe code could make one out of thin air)
#![forbid(unsafe_code)]

pub mod chip;
pub mod device;
pub mod serde_arrays;
pub mod serial_link;
pub mod bits;
pub mod counter;
pub mod file;
pub mod calendar;
pub mod history;
pub mod roms;
pub mod audio_mix;
pub mod source_lines;
pub mod symbols;
pub mod numbers;
pub mod notes;
pub mod model;
pub mod shortcut;
