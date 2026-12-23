//! What drives the machine: the commands of the menus and of the debug API (and the host's
//! settings they change), the CSL scripts, the frame loop and its pacing, the machine a frontend
//! drives, the screenshots and the sound exported.

pub mod commands;
pub mod debugger;
pub mod csl_runner;
pub mod catart;
pub mod frame;
pub mod pacer;
pub mod precision;
#[cfg(not(target_arch = "wasm32"))]
pub mod machine;
#[cfg(not(target_arch = "wasm32"))]
pub mod webp;
pub mod sound_export;
pub mod shakerland;
pub mod session_store;
#[cfg(feature = "os-symbos")]
pub mod symbos;
#[cfg(all(feature = "music", not(target_arch = "wasm32")))]
pub mod music;
