//! Emulation speed in wasm, without a page: `bench(sna, "6128plus", seconds, "auto")` plays a
//! snapshot with the monitor building the frames, as the page does (`bemu::frame::run_frame`, at
//! the precision asked), and returns the frames made. `bench_cartridge(cpr, "6128plus", seconds,
//! "auto")` does the same with a CPC+ cartridge.

use bemu::monitor::Monitor;
use bemu::motherboard::{CpcModel, Motherboard, MotherboardBuilder, Precision};
use std::path::{Path, PathBuf};
use wasm_bindgen::prelude::*;

#[wasm_bindgen]
pub fn bench(sna: &[u8], model: &str, seconds: usize, precision: &str) -> Result<usize, JsError> {
    let mut motherboard = machine(model, precision)?;
    bemu::snapshot::load_sna_bytes(&mut motherboard, sna).map_err(|e| JsError::new(&e))?;
    Ok(play(motherboard, seconds).1)
}

/// A CPC+ running the cartridge `cpr` for `seconds` emulated seconds, with the audio and the
/// monitor's frames, as the page has them; with `cards`, a PlayCity and an M4 are plugged, as in
/// the site's full tab. Returns the frames made.
#[wasm_bindgen]
pub fn bench_cartridge(
    cpr: &[u8],
    model: &str,
    seconds: usize,
    precision: &str,
    cards: bool,
) -> Result<usize, JsError> {
    let mut motherboard = machine(model, precision)?;
    #[cfg(all(feature = "ext-playcity", feature = "ext-m4"))]
    if cards {
        let m4 = bemu::m4::M4Board::with_bundled_rom_in_memory(bemu::m4::MemoryCard::new());
        motherboard.plug_expansion(Box::new(bemu::sound_cards::PlayCity::default()));
        motherboard.plug_expansion(Box::new(m4.map_err(|e| JsError::new(&e))?));
    }
    let cartridge = bemu::asic::Cartridge::from_bytes(cpr, "cartridge", None).map_err(|e| JsError::new(&e))?;
    motherboard.insert_cartridge(Some(cartridge));
    motherboard.restart();
    Ok(play(motherboard, seconds).1)
}

struct NoScreenshots;

impl bemu::csl_runner::ScreenshotSink for NoScreenshots {
    fn save(&mut self, _: &Path, _: &str, _: &image::RgbImage) -> Result<PathBuf, String> {
        Err("no screenshot in a bench".to_owned())
    }
}

/// A CSL script that uses the one file `name`, played as the site's validation tab plays it
/// (`bemu::frame::play_frame`); [`ScriptBench::free`] stops it, its machine goes on as the page's.
#[wasm_bindgen]
pub struct ScriptBench {
    runner: bemu::csl_runner::CslRunner,
    machine: Option<Motherboard>,
}

#[wasm_bindgen]
impl ScriptBench {
    #[wasm_bindgen(constructor)]
    pub fn new(text: &str, name: &str, file: Vec<u8>, precision: &str) -> Result<Self, JsError> {
        let mut files = bemu::csl_runner::MemFiles::default();
        files.insert(name, file);
        let mut runner = bemu::csl_runner::CslRunner::with_io(Box::new(files), Box::new(NoScreenshots), "screenshots");
        runner.take_no_screenshots();
        bemu::frame::start_script(&mut runner, &mut machine("6128", precision)?);
        runner.start_text(text, ".").map_err(|e| JsError::new(&e))?;
        Ok(Self { runner, machine: None })
    }

    /// The script's next `seconds`, one frame in `shown_in` with its picture. Returns the frames made.
    pub fn play(&mut self, seconds: usize, shown_in: usize) -> usize {
        if let Some(machine) = self.machine.take() {
            let end = machine.t_state_counter().value() / 4_000_000 + seconds;
            let (machine, frames) = play(machine, end);
            self.machine = Some(machine);
            return frames;
        }
        let (mut frames, mut played, end) = (0, 0usize, self.runner.elapsed_us() + seconds as u64 * 1_000_000);
        while self.runner.elapsed_us() < end {
            played += 1;
            let step = if played.is_multiple_of(shown_in) {
                bemu::frame::play_frame(&mut self.runner)
            } else {
                bemu::frame::play_unseen(&mut self.runner)
            };
            match step {
                bemu::frame::ScriptStep::Frame => frames += 1,
                bemu::frame::ScriptStep::Running => {}
                bemu::frame::ScriptStep::Done(_) => break,
            }
            if self.runner.motherboard().psg().pending_samples() > 4096 {
                self.runner.motherboard_mut().take_audio_samples();
            }
        }
        frames
    }

    /// The script stopped: its machine goes on as the page's.
    pub fn free(&mut self) {
        self.machine = Some(bemu::frame::end_script(&mut self.runner));
    }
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

/// The machine to its second `seconds`, a frame at a time as [`crate::emulator::Emulator`] runs it.
fn play(mut motherboard: Motherboard, seconds: usize) -> (Motherboard, usize) {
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
    (motherboard, frames)
}
