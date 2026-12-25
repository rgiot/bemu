//! The monitor's frames made into what is shown and recorded: the raw picture or a CRT's (the
//! `bemu-crt` model), drawn on the GPU or read back, resized without moiré, the timing
//! overlay, and the keys being pressed.

pub mod display;
pub mod keys_shown;
pub mod overlay;
