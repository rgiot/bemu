//! What drives the machine: the commands of the menus and of the debug API (and the host's
//! settings they change), the CSL scripts, the frame loop and its pacing, the machine a frontend
//! drives, the screenshots and the sound exported.

pub mod bus_trace;
pub mod commands;
pub mod debugger;
pub mod csl_runner;
pub mod catart;
pub mod frame;
pub mod pacer;
pub mod precision;
#[cfg(not(target_arch = "wasm32"))]
pub mod machine;
pub mod machine_spec;
#[cfg(not(target_arch = "wasm32"))]
pub mod webp;
pub mod sound_export;
pub mod shakerland;
pub mod session_store;
mod background;
#[cfg(any(feature = "os-symbos", feature = "os-futureos", feature = "os-impdos", feature = "drive-sounds", feature = "poke-games"))]
mod downloads;
#[cfg(feature = "drive-sounds")]
pub mod drive_sound;
#[cfg(feature = "keyboard-sounds")]
pub mod keyboard_sound;
#[cfg(any(feature = "drive-sounds", feature = "keyboard-sounds"))]
mod recorded;
#[cfg(feature = "os-impdos")]
pub mod impdos;
#[cfg(feature = "os-futureos")]
pub mod futureos;
#[cfg(feature = "os-symbos")]
pub mod symbos;
#[cfg(all(feature = "music", not(target_arch = "wasm32")))]
pub mod music;
#[cfg(all(feature = "assembler", not(target_arch = "wasm32")))]
pub mod assembler;
#[cfg(all(feature = "assembler", not(target_arch = "wasm32")))]
pub mod ansi;
#[cfg(all(feature = "assembler", not(target_arch = "wasm32")))]
pub mod builder;
#[cfg(all(feature = "assembler", not(target_arch = "wasm32")))]
pub mod handover;
#[cfg(all(feature = "assembler", not(target_arch = "wasm32")))]
pub mod cpclib_tools;
#[cfg(feature = "update")]
pub mod update;
pub mod candidate;
#[cfg(all(feature = "assembler", not(target_arch = "wasm32")))]
pub mod language_server;
#[cfg(all(feature = "bndbuild", not(target_arch = "wasm32")))]
mod tool_output;
pub mod input_log;
pub mod source_map;
pub mod memory_search;
pub mod poke_games;
pub mod pokes;
pub mod states;
