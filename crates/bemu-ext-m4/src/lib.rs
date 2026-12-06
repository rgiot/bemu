//! The M4 board: its SD card a host folder, its ROM embedded, its WiFi on the host's network.

mod fat;
pub mod m4;
#[cfg(all(feature = "wifi", not(target_arch = "wasm32")))]
pub mod m4_net;
