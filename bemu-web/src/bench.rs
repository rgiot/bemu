//! Emulation speed in wasm, without a page: `bench(sna, "6128plus", seconds, "auto")` plays a
//! snapshot with the monitor building the frames, as the page does (`bemu::frame::run_frame`, at
//! the precision asked), and returns the frames made. `bench_cartridge(cpr, "6128plus", seconds,
//! "auto")` does the same with a CPC+ cartridge.

use bemu::monitor::Monitor;
use bemu::motherboard::{CpcModel, Motherboard, MotherboardBuilder, Precision};
use wasm_bindgen::prelude::*;

#[wasm_bindgen]
pub fn bench(sna: &[u8], model: &str, seconds: usize, precision: &str) -> Result<usize, JsError> {
    let mut motherboard = machine(model, precision)?;
    bemu::snapshot::load_sna_bytes(&mut motherboard, sna).map_err(|e| JsError::new(&e))?;
    Ok(play(motherboard, seconds))
}

/// A CPC+ running the cartridge `cpr` for `seconds` emulated seconds, with the audio and the
/// monitor's frames, as the page has them. Returns the frames made.
#[wasm_bindgen]
pub fn bench_cartridge(cpr: &[u8], model: &str, seconds: usize, precision: &str) -> Result<usize, JsError> {
    let mut motherboard = machine(model, precision)?;
    let cartridge = bemu::asic::Cartridge::from_bytes(cpr, "cartridge", None).map_err(|e| JsError::new(&e))?;
    motherboard.insert_cartridge(Some(cartridge));
    motherboard.restart();
    Ok(play(motherboard, seconds))
}

fn machine(model: &str, precision: &str) -> Result<Motherboard, JsError> {
    let mut builder = MotherboardBuilder::default();
    builder.enable_interruptions();
    builder.set_model(model.parse::<CpcModel>().map_err(|e| JsError::new(&e))?);
    builder.set_precision(precision.parse::<Precision>().map_err(|e| JsError::new(&e))?);
    let mut motherboard = builder.build();
    motherboard.set_audio_output(Some(bemu::psg::AudioConfig::stereo(48_000)));
    Ok(motherboard)
}

/// The machine for `seconds`, a frame at a time as [`crate::emulator::Emulator`] runs it.
fn play(mut motherboard: Motherboard, seconds: usize) -> usize {
    let mut monitor = Monitor::default();
    let mut frames = 0;
    let end = seconds * 4_000_000;
    while motherboard.t_state_counter().value() < end {
        if let Some(frame) = bemu::frame::run_frame(&mut motherboard, &mut monitor, None, None, 160_000) {
            frames += 1;
            monitor.recycle(frame);
        }
        if motherboard.psg().pending_samples() > 4096 {
            motherboard.take_audio_samples();
        }
    }
    frames
}
