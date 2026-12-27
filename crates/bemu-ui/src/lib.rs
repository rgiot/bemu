//! The interface (egui): the menu bar, the command palette, the debugger's windows, the views of
//! the chips, the settings, the online catalogues; drawn by the GPU over the picture.

#[macro_use]
extern crate bemu_commands;

pub mod ui;
#[cfg(all(feature = "databases", not(target_arch = "wasm32")))]
pub mod catalogue_view;
