// wgpu's `Send` chain, checked by cubecl's `get_resource` (src/display/gpu.rs), is deeper than 128
#![recursion_limit = "256"]

// the global allocator, chosen for the platform (see Cargo.toml): every program linking bemu has
// it, the desktop app, the tests, the libretro core, the Android library
extern crate swc_malloc;

pub use bemu_chips::asic;
pub use bemu_chips::cartridge;
pub use bemu_firmware::amsdos_file;
pub use bemu_firmware::open_media;
pub use bemu_basic::autorun;
pub use bemu_base::chip;

#[cfg(feature = "ext-booster")]
pub use bemu_ext_booster::booster;
#[cfg(feature = "ext-albireo")]
pub use bemu_ext_albireo::ch376;
pub use bemu_chips::crtc;
#[cfg(all(feature = "assembler", not(target_arch = "wasm32")))]
pub use bemu_commands::{builder, handover};
pub use bemu_commands::{id, name};
pub use bemu_commands::csl_runner;
pub use bemu_commands::poke_games;
#[cfg(feature = "drive-sounds")]
pub use bemu_commands::drive_sound;
#[cfg(feature = "keyboard-sounds")]
pub use bemu_commands::keyboard_sound;
#[cfg(feature = "ext-c4cpc")]
pub use bemu_ext_c4cpc::c4cpc;
#[cfg(feature = "ext-xmem")]
pub use bemu_ext_xmem::{xmass, xmem};
#[cfg(feature = "ext-gotek")]
pub use bemu_ext_gotek::gotek;
#[cfg(feature = "ext-vortex")]
pub use bemu_ext_vortex::vortex;
#[cfg(feature = "ext-ulifac")]
pub use bemu_ext_ulifac::ulifac;
#[cfg(feature = "ext-link")]
pub mod link;
#[cfg(feature = "ext-picogx")]
pub use bemu_ext_picogx::picogx;
#[cfg(feature = "ext-dandanator")]
pub use bemu_ext_dandanator::dandanator;
pub use bemu_media::disc_image;
pub use bemu_ext_dmp2000::dmp2000;
pub use bemu_chips::expansion;
pub use bemu_chips::expansion_port;
pub use bemu_chips::fdc;
pub use bemu_chips::ga;
pub use bemu_media::hfe;
pub use bemu_input::keyboard;
#[cfg(feature = "ext-m4")]
pub use bemu_ext_m4::m4;
#[cfg(all(feature = "ext-m4-wifi", not(target_arch = "wasm32")))]
pub use bemu_ext_m4::m4_net;
#[cfg(feature = "ext-nova")]
pub use bemu_ext_nova::nova;
#[cfg(feature = "ext-multiface")]
pub use bemu_ext_multiface::{hackit, mirage, multiface};
pub use bemu_display::overlay;
pub use bemu_display::keys_shown;
pub use bemu_chips::pal;
pub use bemu_chips::ppi;
pub use bemu_base::audio_mix;
pub use bemu_commands::pacer;
pub use bemu_commands::precision;
#[cfg(feature = "update")]
pub use bemu_commands::update;
pub use bemu_chips::psg;
pub use bemu_base::roms;
pub use bemu_commands::shakerland;
pub use bemu_commands::session_store;
pub use bemu_snapshot::snapshot;
#[cfg(any(feature = "ext-playcity", feature = "ext-digiblaster", feature = "ext-speech"))]
pub use bemu_core::sound_cards;
pub use bemu_commands::sound_export;
pub use bemu_core::state;
pub use bemu_base::symbols;
pub use bemu_version as version;
pub use bemu_media::tape;
pub use bemu_media::volume;
pub use bemu_core::cro;
pub use bemu_basic::typist;
#[cfg(not(target_arch = "wasm32"))]
pub use bemu_commands::webp;
#[cfg(feature = "ext-willy")]
pub use bemu_ext_willy::willy;
pub use bemu_chips::z80;

pub use bemu_chips::memory;
pub use bemu_debug::paging;

pub use bemu_core::monitor;

/// The machine a front end drives (Android, libretro): settings, media, input, one frame at a time.
#[cfg(not(target_arch = "wasm32"))]
pub use bemu_commands::machine;
pub use bemu_commands::machine_spec;

/// The windows of the online catalogues (Demozoo, Pouet, CPC Power, CPCRulez).
#[cfg(all(feature = "databases", feature = "gui", not(target_arch = "wasm32")))]
pub use bemu_ui::catalogue_view;

pub use bemu_core::motherboard;

pub use bemu_base::counter;
pub use bemu_debug::debug;
// an HTTP server on a socket, with threads: not in a web page
pub use bemu_basic::basic_program;
pub use bemu_debug::breakpoints;
pub use bemu_commands::commands;
#[cfg(feature = "debug")]
pub use bemu_debug_server::debug_server;
pub use bemu_display::display;
pub use bemu_commands::frame;
pub use bemu_core::input;
pub use bemu_input::joystick;
pub use bemu_core::mice;
#[cfg(feature = "gui")]
pub use bemu_ui::ui;


#[cfg(all(test, feature = "debug"))]
mod integration_tests;
