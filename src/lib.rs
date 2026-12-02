// wgpu's `Send` chain, checked by cubecl's `get_resource` (src/display/gpu.rs), is deeper than 128
#![recursion_limit = "256"]

pub use bemu_chips::asic;
pub mod amsdos_file;
pub mod open_media;
pub mod autorun;
pub use bemu_base::chip;

#[cfg(feature = "booster")]
pub mod booster;
pub(crate) use bemu_base::calendar;
#[cfg(feature = "albireo")]
pub mod ch376;
pub use bemu_chips::crtc;
pub mod csl_runner;
#[cfg(feature = "dandanator")]
pub mod dandanator;
pub use bemu_media::disc_image;
pub mod dmp2000;
mod dmp2000_charsets;
pub use bemu_chips::expansion;
pub use bemu_chips::expansion_port;
pub use bemu_chips::fdc;
pub use bemu_chips::ga;
pub use bemu_media::hfe;
pub use bemu_chips::keyboard;
#[cfg(feature = "m4")]
pub mod m4;
#[cfg(all(feature = "m4-wifi", not(target_arch = "wasm32")))]
pub mod m4_net;
#[cfg(feature = "nova")]
pub mod nova;
pub mod overlay;
pub use bemu_chips::pal;
pub use bemu_chips::ppi;
pub use bemu_base::audio_mix;
pub mod pacer;
pub use bemu_chips::psg;
pub use bemu_base::roms;
pub mod shakerland;
pub mod snapshot;
#[cfg(any(feature = "playcity", feature = "digiblaster"))]
pub mod sound_cards;
pub mod sound_export;
pub mod state;
pub use bemu_base::symbols;
pub use bemu_media::tape;
pub mod typist;
#[cfg(not(target_arch = "wasm32"))]
pub mod webp;
#[cfg(feature = "willy")]
pub mod willy;
pub use bemu_chips::z80;

pub use bemu_chips::memory;
pub mod paging;

pub mod monitor;

/// The machine a front end drives (Android, libretro): settings, media, input, one frame at a time.
#[cfg(not(target_arch = "wasm32"))]
pub mod machine;

/// The windows of the online catalogues (Demozoo, Pouet, CPC Power, CPCRulez).
#[cfg(all(feature = "databases", feature = "gui", not(target_arch = "wasm32")))]
pub mod catalogue_view;

pub mod motherboard;

pub use bemu_base::counter;
pub mod debug;
// an HTTP server on a socket, with threads: not in a web page
pub mod basic_program;
pub mod breakpoints;
pub mod commands;
pub mod debug_server;
pub mod display;
pub mod frame;
pub mod input;
pub mod joystick;
#[cfg(feature = "gui")]
pub mod ui;


#[cfg(test)]
mod integration_tests;
