//! The machine: the motherboard that wires the chips and the extensions together, the monitor
//! that shows its picture, its state, and the host's input (keyboard, joysticks, mouse).

pub mod motherboard;
pub mod monitor;
pub mod video_out;
pub mod state;
pub mod input;
/// The CPC's pointing devices (a crate of their own) and the host's mouse they follow.
pub mod mice {
    pub use bemu_input::joystick_port::{JoystickPortDevice, Pointer, Screen};
    pub use bemu_ext_mice::*;
}
#[cfg(any(feature = "ext-playcity", feature = "ext-digiblaster"))]
pub mod sound_cards;
