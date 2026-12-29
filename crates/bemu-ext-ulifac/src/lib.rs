//! The ULIfAC (ikonsgr): a ROM board, a RAM expansion and a serial port with a USB key behind it,
//! on the expansion port. [`ulifac`] is the card, made of its RAM and ROM board ([`board`]) and
//! what it gives away byte by byte ([`streams`]), of its microcontroller ([`pic`]), which answers
//! for the card's ROM ([`rom`]) out of its program ([`firmware`]).

pub mod board;
pub mod firmware;
pub mod pc;
pub mod pic;
pub mod rom;
pub mod streams;
pub mod ulifac;
pub mod wifi;
