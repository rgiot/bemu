//! bemu-droid: the bemu Amstrad CPC emulator on Android, its native side.
//!
//! Everything of the emulator stays in Rust (the machine, the CTM's CRT on the GPU, the sound,
//! the media and their autorun); the app (Kotlin, `org.bemu.droid`) shows the surface and the
//! touch controls, and calls the functions of [`jni_api`] through its `Native` object.

pub mod catalogues;
pub mod film;
pub mod governor;
pub mod performance;

// the machine and its settings are the core's, shared with the other front ends
pub use bemu::machine::{self, Config, Hurry, Input, JOY_DOWN, JOY_FIRE1, JOY_FIRE2, JOY_LEFT, JOY_RIGHT, JOY_UP, Machine};

#[cfg(target_os = "android")]
mod audio;
#[cfg(target_os = "android")]
mod gfx;
#[cfg(target_os = "android")]
mod hint;
#[cfg(target_os = "android")]
mod jni_api;
#[cfg(target_os = "android")]
mod runner;
