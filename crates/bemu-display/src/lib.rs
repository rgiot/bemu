//! The monitor's frames made into what is shown and recorded: the raw picture or a CRT's (the
//! `cubecl-crt` model), drawn on the GPU or read back, resized without moiré, and the timing
//! overlay.

pub mod display;
pub mod overlay;
