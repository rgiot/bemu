//! The CPC's pointing devices, moved by the host's mouse ([`Pointer`]): the Kempston mouse on
//! the expansion port, the AMX mouse and the Gunstick (a light gun) on the joystick port.

mod amx;
mod gunstick;
mod kempston;

pub use amx::AmxMouse;
pub use bemu_chips::joystick_port::Pointer;
pub use gunstick::Gunstick;
pub use kempston::KempstonMouse;
