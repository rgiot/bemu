//! The machine: the motherboard that wires the chips and the extensions together, the monitor
//! that shows its picture, its state, and the host's input (keyboard, joysticks, mouse).

pub mod motherboard;
pub mod monitor;
pub mod joystick;
pub mod state;
pub mod input;
pub mod mice;
#[cfg(any(feature = "ext-playcity", feature = "ext-digiblaster"))]
pub mod sound_cards;
