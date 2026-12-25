//! The CPC's pointing devices, moved by the host's mouse ([`Pointer`]): the Kempston mouse and
//! the MultiPlay (two ports for mice or joysticks) on the expansion port, the AMX mouse and the
//! Gunstick (a light gun) on the joystick port.

mod amx;
mod gunstick;
mod kempston;
mod multiplay;

pub use amx::AmxMouse;
pub use bemu_input::joystick_port::Pointer;
pub use gunstick::Gunstick;
pub use kempston::KempstonMouse;
pub use multiplay::MultiPlay;
