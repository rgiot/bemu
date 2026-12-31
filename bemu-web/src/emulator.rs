//! [`Emulator`]: the machine, its picture, keys, files, sound and CSL scripts, for `bemu.js`.

use std::cell::RefCell;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::rc::Rc;

use bemu::display::PictureSize;
use bemu::csl_runner::{CslReport, CslRunner, MemFiles, ScreenshotSink};
use bemu::frame::{ScriptStep, FRAME_T_STATES};
use bemu::disc_image::{load_disc_bytes, DiscImage};
use bemu::display::{CrtProfile, DisplayMode};
use bemu::fdc::{DriveKind, FdcDrive};
use bemu::input::{HostInput, HostKey, HostKeyboard};
use bemu::monitor::Monitor;
use bemu::pacer::{Env, Pacer};
use bemu::roms::cro::Cro;
use bemu::motherboard::Motherboard;
use bemu::psg::AudioConfig;
use image::RgbImage;
use js_sys::{Array, Function, Object, Reflect, Uint8Array};
use wasm_bindgen::prelude::*;

use crate::config::Config;
use crate::gfx::{Canvas, Gfx};
use crate::keys;
use crate::ui::{KeyOf, WebUi};

/// T-states after which a frame is given up (a machine that never synchronises): two frames.
const MAX_FRAME_T_STATES: usize = 2 * FRAME_T_STATES;

type Callback = Rc<RefCell<Option<Function>>>;

/// The configured machine.
fn build_machine(config: &Config) -> Result<Motherboard, JsError> {
    let kinds = config.drive_kinds().map_err(|e| JsError::new(&e))?;
    let mut motherboard = config.machine().map_err(|e| JsError::new(&e))?.build();
    for (drive, kind) in [FdcDrive::A, FdcDrive::B].into_iter().zip(kinds) {
        motherboard.fdc_mut().set_drive_kind(drive, kind);
    }
    Ok(motherboard)
}

/// `image` goes in the drive `unit`. A 3" drive nobody `asked` for becomes a 3.5" one if the disc has
/// two sides, as in bemu's window when a disc starts by itself.
fn insert_fitting(machine: &mut Motherboard, unit: usize, image: DiscImage, asked: bool) {
    let (drive, fdc) = (fdc_drive(unit), machine.fdc_mut());
    if !asked && image.is_double_sided() && fdc.drive_kind(drive) == DriveKind::ThreeInch {
        fdc.set_drive_kind(drive, DriveKind::ThreeAndHalfInch);
    }
    fdc.insert_image(drive, Some(image));
}

#[wasm_bindgen]
pub struct Emulator {
    config: Config,
    display: DisplayMode,
    /// See `Config::curvature`.
    curvature: f32,
    gfx: Gfx,
    /// The machine, when no script plays it.
    motherboard: Motherboard,
    monitor: Monitor,
    frame: Option<RgbImage>,
    /// The M4's SD card, in memory: the page's files, whether the board is plugged or not.
    #[cfg(feature = "ext-m4")]
    m4_card: bemu::m4::MemoryCard,
    /// The CPC+ cartridge the page inserted, for a new machine (kept while the model is a CPC+).
    cartridge: Option<bemu::asic::Cartridge>,
    /// The CRO it is, with its group: a set of ROMs is of a CPC too.
    cro: Option<(Cro, Option<String>)>,
    /// The upper ROMs the page inserted (slot, image), for a new machine.
    roms: Vec<(u8, Vec<u8>)>,
    /// A CSL script playing, with its own machine.
    csl: Option<CslRunner>,
    /// What the script playing, or the last one, played (the CSL log window).
    csl_log: Option<bemu::csl_runner::CslLog>,
    /// Files a CSL script names.
    files: MemFiles,
    on_screenshot: Callback,
    on_csl_done: Callback,
    audio_rate: Option<u32>,
    keyboard: HostKeyboard,
    /// Keys held, by physical key (`KeyboardEvent.code`), so that a release matches its press
    /// whatever the modifiers made of the key meanwhile.
    held: HashMap<String, HostKey>,
    /// The same keys by their place (the positional keyboard's).
    placed: HashMap<String, HostKey>,
    typed: Vec<char>,
    /// Those of the keys' auto-repeat.
    repeated: Vec<char>,
    /// Avoid repeating the same browser gamepad access error on every frame.
    gamepad_error_reported: bool,
    /// Frames completed, see [`Self::frame_count`].
    frames: u64,
    /// When the last frame started, as [`Env::now`] says it.
    frame_started_ms: f64,
    /// Which frames to run at each refresh and sound report (`pacer_*`).
    pacer: Pacer,
    /// The page's clock (`performance.now()`), for the pacer.
    clock: Option<Function>,
    /// The menus, the palette and the debugger (`config.menu`, WebGPU / WebGL only).
    ui: Option<WebUi>,
    /// The debugger without the menus (none with them: theirs is the one): what [`Self::api`]
    /// asks, a debugger in the page's host (cpclib-dap) driving it.
    debugger: Option<bemu::debug_server::DebugServer>,
    /// The CRTC / Gate Array writes drawn on the picture (Video > Overlay).
    overlay: Option<bemu::overlay::Overlay>,
    /// What it shows: the writes, the interrupts.
    overlay_shown: (bool, bool),
    /// The page's mouse, for the CPC's pointing devices.
    mouse: crate::mouse::PageMouse,
    /// The canvas's device pixels per CSS pixel.
    pixel_ratio: f32,
    /// See [`Self::drive_leds`].
    drive_leds: bemu::fdc::LedMeter,
}

#[wasm_bindgen]
impl Emulator {
    /// An emulator drawing in `canvas`, configured by `config` (see `config.rs`); on WebGPU when
    /// `webgpu`, else on Canvas 2D (raw picture only). Fails when WebGPU does, leaving the canvas
    /// unusable for Canvas 2D.
    pub async fn create(canvas: JsValue, config: JsValue, webgpu: bool) -> Result<Emulator, JsError> {
        console_error_panic_hook::set_once();
        let config = Config::from_js(config).map_err(|e| JsError::new(&e))?;
        let display = config.display().map_err(|e| JsError::new(&e))?;
        let curvature = config.curvature().map_err(|e| JsError::new(&e))?;
        let keyboard = config.keyboard().map_err(|e| JsError::new(&e))?;
        let motherboard = build_machine(&config)?;
        let canvas = Canvas::from_js(canvas).map_err(|e| JsError::new(&e))?;
        let mut gfx = Gfx::new(canvas, webgpu).await.map_err(|e| JsError::new(&e))?;
        gfx.prewarm(display, curvature);
        let ui = (config.menu != Some(false) && gfx.backend() == "webgpu").then(|| {
            WebUi::new(bemu::commands::HostSettings {
                display,
                display_plus: config.display.is_none().then_some(false),
                curvature,
                black_level: config.black_level(),
                brightness: config.brightness.unwrap_or(0),
                hhold: config.h_hold.unwrap_or(0),
                vhold: config.v_hold.unwrap_or(0),
                keyboard,
                ..Default::default()
            })
        });
        Ok(Emulator {
            monitor: config.monitor(),
            config,
            display,
            curvature,
            gfx,
            motherboard,
            frame: None,
            #[cfg(feature = "ext-m4")]
            m4_card: bemu::m4::MemoryCard::new(),
            cartridge: None,
            cro: None,
            roms: Vec::new(),
            csl: None,
            csl_log: None,
            files: MemFiles::default(),
            on_screenshot: Rc::default(),
            on_csl_done: Rc::default(),
            audio_rate: None,
            keyboard: HostKeyboard::new(keyboard),
            held: HashMap::new(),
            placed: HashMap::new(),
            typed: Vec::new(),
            repeated: Vec::new(),
            gamepad_error_reported: false,
            frames: 0,
            frame_started_ms: 0.0,
            pacer: Pacer::new(),
            clock: None,
            debugger: ui.is_none().then(bemu::commands::debugger),
            ui,
            overlay: None,
            overlay_shown: (false, false),
            mouse: Default::default(),
            pixel_ratio: 1.0,
            drive_leds: bemu::fdc::LedMeter::default(),
        })
    }

    /// "webgpu" or "canvas2d".
    pub fn backend(&self) -> String {
        self.gfx.backend().to_owned()
    }

    /// Physical size needed to display the CTM mask without downscaling, or zero without GPU.
    pub fn ctm_min_width(&self) -> u32 {
        if self.gfx.backend() == "webgpu" { CrtProfile::Ctm644.params().output_size().0 as u32 } else { 0 }
    }

    pub fn ctm_min_height(&self) -> u32 {
        if self.gfx.backend() == "webgpu" { CrtProfile::Ctm644.params().output_size().1 as u32 } else { 0 }
    }

    /// Minimum physical canvas size for the CTM phosphor mask; zero for other modes.
    pub fn ctm_width(&self) -> u32 {
        if self.display == DisplayMode::Crt(CrtProfile::Ctm644) {
            self.ctm_min_width()
        } else {
            0
        }
    }

    pub fn ctm_height(&self) -> u32 {
        if self.ctm_width() != 0 { self.ctm_min_height() } else { 0 }
    }

    /// A new machine as `config` says (a script playing stops); the discs stay in.
    pub fn configure(&mut self, config: JsValue) -> Result<(), JsError> {
        let config = Config::from_js(config).map_err(|e| JsError::new(&e))?;
        let display = config.display().map_err(|e| JsError::new(&e))?;
        let curvature = config.curvature().map_err(|e| JsError::new(&e))?;
        let keyboard = config.keyboard().map_err(|e| JsError::new(&e))?;
        let motherboard = build_machine(&config)?;
        self.keyboard.set_mapping(keyboard);
        self.config = config;
        self.display = display;
        self.curvature = curvature;
        self.csl = None;
        if let Some(ui) = &mut self.ui {
            ui.settings.keyboard = keyboard;
            ui.settings.display = display;
            ui.settings.display_plus = self.config.display.is_none().then_some(false);
            ui.settings.curvature = curvature;
            ui.settings.black_level = self.config.black_level();
            ui.settings.brightness = self.config.brightness.unwrap_or(0);
            ui.settings.hhold = self.config.h_hold.unwrap_or(0);
            ui.settings.vhold = self.config.v_hold.unwrap_or(0);
        }
        self.replace_machine(motherboard);
        Ok(())
    }

    /// Switch the machine off and on.
    pub fn reset(&mut self) -> Result<(), JsError> {
        self.csl = None;
        let motherboard = build_machine(&self.config)?;
        self.replace_machine(motherboard);
        Ok(())
    }

    /// "raw" (or "raw-ctm", "raw-cm14"...), "ctm", "cm14", "trinitron", "gt65", "gt64", "mm12" or "atari" (Canvas 2D shows them raw).
    pub fn set_display(&mut self, name: &str) -> Result<(), JsError> {
        let config = Config { display: Some(name.to_owned()), ..self.config.clone() };
        self.display = config.display().map_err(|e| JsError::new(&e))?;
        self.config = config;
        if let Some(ui) = &mut self.ui {
            ui.settings.display = self.display;
            // (chosen for the machine as it is)
            ui.settings.display_plus = None;
        }
        Ok(())
    }

    /// How finely the machine is stepped from the next instruction on: "ga" (every tick of the
    /// Gate Array, 16 MHz), "nop" (on the Z80's clock, 4 MHz, by short cuts) or "auto". The
    /// machine runs on, a script's too: its state is the same under each. A later `reset()`
    /// (the page's, or a script's) keeps it.
    pub fn set_precision(&mut self, precision: &str) -> Result<(), JsError> {
        let asked: bemu::motherboard::Precision = precision.parse().map_err(|e: String| JsError::new(&e))?;
        self.motherboard.set_precision(asked);
        if let Some(runner) = &mut self.csl {
            runner.set_precision(asked);
        }
        self.config.precision = Some(asked.name().to_owned());
        Ok(())
    }

    /// The precision the machine is stepped at, as the status bar says it: "ga", "nop", "auto",
    /// "auto, too slow", or "ga (device)" and its like where something keeps the machine on the
    /// Gate Array's ticks whatever was asked.
    pub fn precision_shown(&self) -> String {
        let machine = self.csl.as_ref().map_or(&self.motherboard, CslRunner::motherboard);
        machine.precision_shown().to_owned()
    }

    /// How curved a CRT's glass is, times its profile's bulge: 0 (flat) to 4 (WebGPU only).
    pub fn set_curvature(&mut self, curvature: f32) -> Result<(), JsError> {
        let config = Config { curvature: Some(curvature), ..self.config.clone() };
        self.curvature = config.curvature().map_err(|e| JsError::new(&e))?;
        self.config = config;
        if let Some(ui) = &mut self.ui {
            ui.settings.curvature = self.curvature;
        }
        Ok(())
    }

    /// The canvas's drawing buffer was resized.
    pub fn resize(&mut self, width: u32, height: u32) {
        self.gfx.resize(width, height);
    }

    /// Insert a disc in drive 0 (A) or 1 (B): a DSK, or a zip, 7z or tar.gz archive (its first DSK, or the
    /// one named `entry`).
    pub fn insert_disc(&mut self, drive: u8, bytes: &[u8], entry: Option<String>) -> Result<(), JsError> {
        let image = load_disc_bytes(bytes, "disc", entry.as_deref()).map_err(|e| JsError::new(&e))?;
        self.put_disc(usize::from(drive.min(1)), image);
        Ok(())
    }

    /// Changes the disc of a running machine at once: the program sees the new disc on its next access.
    pub fn swap_disc(&mut self, drive: u8, bytes: &[u8], entry: Option<String>) -> Result<(), JsError> {
        let image = load_disc_bytes(bytes, "disc", entry.as_deref()).map_err(|e| JsError::new(&e))?;
        self.put_disc(usize::from(drive.min(1)), image);
        Ok(())
    }

    pub fn eject(&mut self, drive: u8) {
        let unit = usize::from(drive.min(1));
        self.motherboard.fdc_mut().insert_image(fdc_drive(unit), None);
        if let Some(runner) = &mut self.csl {
            runner.motherboard_mut().fdc_mut().insert_image(fdc_drive(unit), None);
        }
    }

    /// A CDT (or TZX) tape in the cassette deck, rewound, PLAY down: it plays when the CPC starts
    /// the motor. Returns what was skipped of it.
    pub fn insert_tape(&mut self, bytes: &[u8]) -> Result<Vec<String>, JsError> {
        let tape = bemu::tape::Tape::from_bytes(bytes).map_err(|e| JsError::new(&e))?;
        let notes = tape.notes.clone();
        self.machine().insert_tape(Some(tape));
        Ok(notes)
    }

    pub fn eject_tape(&mut self) {
        self.machine().insert_tape(None);
    }

    /// The deck's keys: "play", "stop" or "rewind".
    pub fn tape_control(&mut self, key: &str) -> Result<(), JsError> {
        let deck = self.machine().tape_deck_mut().ok_or_else(|| JsError::new("no tape inserted"))?;
        match key {
            "play" => deck.set_playing(true),
            "stop" => deck.set_playing(false),
            "rewind" => deck.rewind(),
            other => return Err(JsError::new(&format!("{other}: play, stop or rewind"))),
        }
        Ok(())
    }

    /// Where the tape is, in seconds from its start, and whether PLAY is down; none without a tape.
    pub fn tape_position(&self) -> Option<Vec<f64>> {
        let machine = self.csl.as_ref().map_or(&self.motherboard, CslRunner::motherboard);
        machine
            .tape_deck()
            .map(|deck| vec![deck.position_seconds(), deck.tape().duration_seconds(), f64::from(u8::from(deck.playing()))])
    }

    /// A CPC+ cartridge (a CPR, XPR or CRO file, or a zip holding one; the group of a CRO: `3`, `game.cro#3`) in the
    /// machine, which restarts to boot it. A CRO that is made for another machine changes it.
    pub fn insert_cartridge(&mut self, bytes: &[u8], entry: Option<String>) -> Result<(), JsError> {
        let error = |e: String| JsError::new(&e);
        // (what follows the last `#`: in a zip, the group of the CRO before it)
        let spec = entry.as_deref().map(bemu::roms::split_cro);
        let (file, group) = spec.unwrap_or_default();
        let named = Some(file).filter(|file| !file.is_empty());
        let (_, image) = bemu::cartridge::unpacked(bytes, "cartridge", named).map_err(error)?;
        if Cro::is_cro(&image) {
            let group = group.or(named.filter(|_| Cro::is_cro(bytes))).map(str::to_owned);
            let cro = Cro::from_buffer(&image).map_err(error)?;
            bemu::cro::put(self.machine(), &cro, group.as_deref(), bemu::cro::Machine::Kept).map_err(error)?;
            (self.cartridge, self.cro) = (None, Some((cro, group)));
            return Ok(());
        }
        if !self.machine().model().is_plus() {
            return Err(JsError::new("a cartridge goes in a CPC+ (model 464plus, 6128plus or gx4000)"));
        }
        // checked before anything changes: a bad file leaves the machine as it was
        let cartridge = bemu::asic::Cartridge::from_bytes(bytes, "cartridge", entry.as_deref())
            .map_err(|e| JsError::new(&e))?;
        self.cro = None;
        self.cartridge = Some(cartridge.clone());
        let machine = self.machine();
        machine.insert_cartridge(Some(cartridge));
        machine.restart();
        Ok(())
    }

    /// The groups to choose from in a cartridge file: `ENTRY\tWHAT` each, the entry for
    /// `insert_cartridge`; none when it is not a CRO of several of them.
    pub fn cartridge_groups(&self, bytes: &[u8]) -> Vec<String> {
        let groups = bemu::cro::to_choose("", bytes).into_iter();
        groups.map(|(entry, what)| format!("{entry}\t{what}")).collect()
    }

    /// The cartridge out of the machine, which restarts (on the system cartridge's BASIC).
    pub fn eject_cartridge(&mut self) {
        self.cartridge = None;
        self.cro = None;
        let machine = self.machine();
        machine.insert_cartridge(None);
        machine.restart();
    }

    /// An upper ROM (a 16 KB image: Protext, Maxam, UniDOS...) in `slot`, 0 to 255. The machine is not
    /// reset: the firmware finds the ROM at the next reset. It stays in through `reset()` and `configure()`.
    pub fn insert_rom(&mut self, slot: u8, bytes: &[u8]) -> Result<(), JsError> {
        self.machine().set_upper_rom(slot, Some(bytes)).map_err(|e| JsError::new(&e))?;
        self.roms.retain(|(taken, _)| *taken != slot);
        self.roms.push((slot, bytes.to_vec()));
        Ok(())
    }

    /// Empty the upper ROM `slot`.
    pub fn remove_rom(&mut self, slot: u8) -> Result<(), JsError> {
        self.machine().set_upper_rom(slot, None).map_err(|e| JsError::new(&e))?;
        self.roms.retain(|(taken, _)| *taken != slot);
        Ok(())
    }

    /// A Dandanator Mini (a 512 KB romset, uploaded: what the CPC programs stays in memory, see
    /// `dandanator_flash`) on the expansion port, in place of the CPC's ROMs: the machine restarts to boot it.
    pub fn insert_dandanator(&mut self, romset: &[u8]) -> Result<(), JsError> {
        #[cfg(feature = "ext-dandanator")]
        {
            use bemu::dandanator::Dandanator;
            let machine = self.machine();
            machine.unplug_expansion::<Dandanator>();
            machine.plug_expansion(Box::new(Dandanator::new(romset)));
            machine.restart();
            Ok(())
        }
        #[cfg(not(feature = "ext-dandanator"))]
        {
            let _ = romset;
            Err(JsError::new("this build has no Dandanator"))
        }
    }

    /// The Dandanator unplugged; the machine restarts.
    pub fn remove_dandanator(&mut self) {
        #[cfg(feature = "ext-dandanator")]
        {
            let machine = self.machine();
            machine.unplug_expansion::<bemu::dandanator::Dandanator>();
            machine.restart();
        }
    }

    /// The Dandanator's flash (512 KB), with what the CPC programmed in it; none without one.
    pub fn dandanator_flash(&self) -> Option<Vec<u8>> {
        #[cfg(feature = "ext-dandanator")]
        {
            let machine = self.csl.as_ref().map_or(&self.motherboard, CslRunner::motherboard);
            machine.expansion_port()?.device::<bemu::dandanator::Dandanator>().map(|card| card.flash().to_vec())
        }
        #[cfg(not(feature = "ext-dandanator"))]
        None
    }

    /// A Nova (an ethernet card with 128 KB of NVRAM, kept in memory) on the expansion port.
    pub fn plug_nova(&mut self) -> Result<(), JsError> {
        #[cfg(feature = "ext-nova")]
        {
            use bemu::nova::Nova;
            let card = Nova::new(None).map_err(|e| JsError::new(&e))?;
            let machine = self.machine();
            machine.unplug_expansion::<Nova>();
            machine.plug_expansion(Box::new(card));
            Ok(())
        }
        #[cfg(not(feature = "ext-nova"))]
        Err(JsError::new("this build has no Nova"))
    }

    /// The Nova unplugged.
    pub fn unplug_nova(&mut self) {
        #[cfg(feature = "ext-nova")]
        self.machine().unplug_expansion::<bemu::nova::Nova>();
    }

    /// An Albireo (a CH376 board) on the expansion port, its USB key the FAT image `image`: what the CPC
    /// writes stays in memory.
    pub fn insert_albireo(&mut self, image: Vec<u8>) -> Result<(), JsError> {
        #[cfg(feature = "ext-albireo")]
        {
            use bemu::ch376::Albireo;
            let machine = self.machine();
            machine.unplug_expansion::<Albireo>();
            machine.plug_expansion(Box::new(Albireo::with_image(image)));
            Ok(())
        }
        #[cfg(not(feature = "ext-albireo"))]
        {
            let _ = image;
            Err(JsError::new("this build has no Albireo"))
        }
    }

    /// The Albireo unplugged.
    pub fn remove_albireo(&mut self) {
        #[cfg(feature = "ext-albireo")]
        self.machine().unplug_expansion::<bemu::ch376::Albireo>();
    }

    /// An M4 board (Duke's SD/WiFi board; its ROM v2.0.8 in upper ROM slot 6) on the expansion port, its SD
    /// card the files the page keeps in memory (`m4_put_file`...): the CPC reads them with `|DIR`, `|CD`,
    /// `LOAD`, `RUN"` and the M4 tools, and what it saves is there for the page to take. The machine
    /// restarts, so that the firmware finds the ROM. The WiFi, HTTP and the board's web page are not
    /// emulated.
    pub fn plug_m4(&mut self) -> Result<(), JsError> {
        #[cfg(feature = "ext-m4")]
        {
            use bemu::m4::M4Board;
            let card = M4Board::with_bundled_rom_in_memory(self.m4_card.clone()).map_err(|e| JsError::new(&e))?;
            let machine = self.machine();
            machine.unplug_expansion::<M4Board>();
            machine.plug_expansion(Box::new(card));
            machine.restart();
            Ok(())
        }
        #[cfg(not(feature = "ext-m4"))]
        Err(JsError::new("this build has no M4"))
    }

    /// The M4 unplugged; the machine restarts. Its files stay for the next `plug_m4`.
    pub fn unplug_m4(&mut self) {
        #[cfg(feature = "ext-m4")]
        {
            let machine = self.machine();
            machine.unplug_expansion::<bemu::m4::M4Board>();
            machine.restart();
        }
    }

    /// `path` ("games/demo.bin") of the M4's card written with `bytes`, its folders made.
    pub fn m4_put_file(&mut self, path: &str, bytes: Vec<u8>) -> Result<(), JsError> {
        #[cfg(feature = "ext-m4")]
        return self.m4_card.write_file(path, bytes).map_err(|e| JsError::new(&e));
        #[cfg(not(feature = "ext-m4"))]
        {
            let _ = (path, bytes);
            Err(JsError::new("this build has no M4"))
        }
    }

    /// The file `path` of the M4's card; none if there is none.
    pub fn m4_get_file(&self, path: &str) -> Option<Vec<u8>> {
        #[cfg(feature = "ext-m4")]
        return self.m4_card.read_file(path);
        #[cfg(not(feature = "ext-m4"))]
        {
            let _ = path;
            None
        }
    }

    /// The folder `path` of the M4's card: `[{ name, folder, size }]`, folders first; none if it is not a folder.
    pub fn m4_list(&self, path: &str) -> Option<Array> {
        #[cfg(feature = "ext-m4")]
        return self.m4_card.list(path).map(|entries| {
            entries
                .into_iter()
                .map(|(name, folder, size)| {
                    let entry = Object::new();
                    let _ = Reflect::set(&entry, &"name".into(), &name.into());
                    let _ = Reflect::set(&entry, &"folder".into(), &folder.into());
                    let _ = Reflect::set(&entry, &"size".into(), &(size as f64).into());
                    JsValue::from(entry)
                })
                .collect()
        });
        #[cfg(not(feature = "ext-m4"))]
        {
            let _ = path;
            None
        }
    }

    /// A file, or a folder and what is in it, taken from the M4's card; false if there was none.
    pub fn m4_remove(&mut self, path: &str) -> bool {
        #[cfg(feature = "ext-m4")]
        return self.m4_card.remove(path);
        #[cfg(not(feature = "ext-m4"))]
        {
            let _ = path;
            false
        }
    }

    /// A folder (and the ones above it) made on the M4's card.
    pub fn m4_make_dir(&mut self, path: &str) -> Result<(), JsError> {
        #[cfg(feature = "ext-m4")]
        return self.m4_card.make_dir(path).map_err(|e| JsError::new(&e));
        #[cfg(not(feature = "ext-m4"))]
        {
            let _ = path;
            Err(JsError::new("this build has no M4"))
        }
    }

    /// Record what the CPC writes to the cassette port (`SAVE` on the CPC) until `stop_tape_recording`.
    pub fn start_tape_recording(&mut self) {
        self.machine().start_tape_recording();
    }

    /// The recording as a CDT file; none when nothing was being recorded.
    pub fn stop_tape_recording(&mut self) -> Option<Vec<u8>> {
        self.machine().stop_tape_recording()
    }

    /// What a DMP2000 printer (`dmp2000: true`) printed, as files named after `prefix`:
    /// `[{ name, data }]` with `prefix.txt` (the text), `prefix.prn` (the bytes the CPC sent) and
    /// `prefix_001.png`... (the sheets with ink). None without a printer.
    pub fn printout(&self, prefix: &str) -> Option<Array> {
        let machine = self.csl.as_ref().map_or(&self.motherboard, CslRunner::motherboard);
        let printer = machine.printer_port()?.device_as::<bemu::dmp2000::Dmp2000>()?;
        Some(
            printer
                .files(prefix)
                .into_iter()
                .map(|(name, data)| {
                    let file = Object::new();
                    let _ = Reflect::set(&file, &"name".into(), &name.into());
                    let _ = Reflect::set(&file, &"data".into(), &Uint8Array::from(data.as_slice()));
                    JsValue::from(file)
                })
                .collect(),
        )
    }

    /// Load an SNA snapshot in the machine.
    pub fn load_snapshot(&mut self, bytes: &[u8]) -> Result<(), JsError> {
        bemu::snapshot::load_sna_bytes(self.machine(), bytes)
            .map(|_| ())
            .map_err(|e| JsError::new(&e))
    }

    /// A file a CSL script names (`disk_insert`, `snapshot_load`, `csl_load`), by its name.
    pub fn add_file(&mut self, name: &str, bytes: Vec<u8>) {
        self.files.insert(name, bytes);
    }

    /// `callback(name, pngBytes)` for each screenshot of a CSL script.
    pub fn on_screenshot(&mut self, callback: Option<Function>) {
        *self.on_screenshot.borrow_mut() = callback;
    }

    /// `callback(report)` when a CSL script ends: `{ screenshots, ssmCodes, ignored, elapsedUs }`,
    /// or `{ error }`.
    pub fn on_csl_done(&mut self, callback: Option<Function>) {
        *self.on_csl_done.borrow_mut() = callback;
    }

    /// Play the CSL script `text` live, on a machine of its own (of the configuration, the
    /// script's `crtc_select`... applied at its `reset`). The keyboard is the script's until
    /// it ends; the machine then stays as the script left it.
    pub fn run_csl(&mut self, text: &str, screenshots: bool) -> Result<(), JsError> {
        let mut runner = CslRunner::with_io(
            Box::new(self.files.clone()),
            Box::new(JsScreenshots(self.on_screenshot.clone())),
            "screenshots"
        );
        if !screenshots {
            runner.take_no_screenshots();
        }
        runner.set_machine(self.config.machine().map_err(|e| JsError::new(&e))?);
        // (one that does not read changes nothing: the machine keeps its sound)
        runner.start_text(text, ".").map_err(|e| JsError::new(&e))?;
        self.stop_csl();
        bemu::frame::start_script(&mut runner, &mut self.motherboard);
        self.csl_log = Some(runner.log());
        self.csl = Some(runner);
        Ok(())
    }

    /// Stop the script playing; its machine goes on.
    pub fn stop_csl(&mut self) {
        if let Some(mut runner) = self.csl.take() {
            self.adopt(&mut runner);
        }
    }

    pub fn csl_running(&self) -> bool {
        self.csl.is_some()
    }

    /// A key pressed: `code` and `key` of the `KeyboardEvent`, `ctrl_or_meta` its modifiers.
    pub fn key_down(&mut self, code: &str, key: &str, ctrl_or_meta: bool) {
        self.key_event(code, key, true, ctrl_or_meta, false, false, false);
    }

    /// A key pressed or released, with its modifiers: the menus, the palette and their fields
    /// take it when they have the focus (or for a shortcut, Ctrl+Shift+P), the CPC otherwise.
    /// Whether the interface took it.
    #[allow(clippy::too_many_arguments)]
    pub fn key_event(&mut self, code: &str, key: &str, pressed: bool, ctrl: bool, shift: bool, alt: bool, meta: bool) -> bool {
        if let Some(ui) = &mut self.ui {
            let whose = ui.key(code, key, pressed, ctrl, shift, alt, meta);
            if whose == KeyOf::CpcCharacter {
                self.typed.extend(keys::typed_char(key, false));
                return true;
            }
            if whose == KeyOf::Interface {
                // a key released while the menus have the keyboard is released on the CPC too
                // (pressed before they took it: Ctrl and Shift of Ctrl+Shift+P)
                if !pressed {
                    self.key_up(code);
                }
                return true;
            }
        }
        if pressed {
            self.cpc_key_down(code, key, ctrl || meta);
        } else {
            self.key_up(code);
        }
        false
    }

    /// The pointer over the canvas, at (`x`, `y`) CSS pixels: "move", "down", "up" or "leave",
    /// `button` as `PointerEvent.button`, moved by (`dx`, `dy`) CSS pixels (`movementX` /
    /// `movementY`: a locked pointer's moves too). For the interface and the CPC's mouse;
    /// whether the interface is under it.
    pub fn ui_pointer(&mut self, kind: &str, x: f32, y: f32, button: u8, dx: f32, dy: f32) -> bool {
        let over = self.ui.as_mut().is_some_and(|ui| ui.pointer(kind, x, y, button));
        let at = (x * self.pixel_ratio, y * self.pixel_ratio);
        // a click on the picture locks the pointer for a mouse: that click is the page's
        if kind == "down"
            && button == 0
            && !over
            && !self.mouse.locked()
            && self.wants_pointer_lock()
            && crate::mouse::on_picture(at, self.gfx.placed())
        {
            self.mouse.ask_lock();
            return over;
        }
        self.mouse.event(kind, at, button, over);
        if kind == "move" {
            self.mouse.moved_by((dx * self.pixel_ratio, dy * self.pixel_ratio));
        }
        over
    }

    /// Whether the last click asked for the pointer to be locked (taken): the page calls
    /// `requestPointerLock()`.
    pub fn take_pointer_lock_request(&mut self) -> bool {
        self.mouse.take_lock_request()
    }

    /// The pointer was locked to the canvas (`pointerlockchange`) or given back.
    pub fn pointer_locked(&mut self, locked: bool) {
        self.mouse.set_locked(locked);
    }

    /// Whether the device plugged counts the mouse's moves (a mouse, not the gun): the page locks
    /// the pointer for it, and gives it back when it is unplugged.
    /// Not while a beam position is asked (Add raster breakpoint): the pointer clicks the picture.
    pub fn wants_pointer_lock(&self) -> bool {
        self.motherboard.wants_relative_pointer()
            && !self.ui.as_ref().is_some_and(|ui| ui.gui.wants_beam_position())
    }

    /// The wheel over the canvas, in CSS pixels.
    pub fn ui_wheel(&mut self, dx: f32, dy: f32) {
        if let Some(ui) = &mut self.ui {
            ui.wheel(dx, dy);
        }
    }

    /// The canvas's device pixels per CSS pixel (`devicePixelRatio`).
    pub fn ui_scale(&mut self, pixels_per_point: f32) {
        if pixels_per_point.is_finite() && pixels_per_point > 0.0 {
            self.pixel_ratio = pixels_per_point;
        }
        if let Some(ui) = &mut self.ui {
            ui.set_pixels_per_point(pixels_per_point);
        }
    }

    /// The page's speed (times real time, `Infinity` at full speed), for the menus.
    pub fn ui_speed(&mut self, speed: f64) {
        if let Some(ui) = &mut self.ui {
            ui.page_speed(if speed.is_finite() {
                bemu::commands::Speed::Factor(speed as f32)
            } else {
                bemu::commands::Speed::Max
            });
        }
    }

    /// Whether the page is fullscreen, for the menus.
    pub fn ui_fullscreen(&mut self, on: bool) {
        if let Some(ui) = &mut self.ui {
            ui.page_fullscreen(on);
        }
    }

    /// Whether the page skips frames when too slow (its `frameSkip`), for the menus.
    pub fn ui_frame_skip(&mut self, on: bool) {
        if let Some(ui) = &mut self.ui {
            ui.page_frame_skip(on);
        }
    }

    /// The page's volume (0-1) and mute, for the menus.
    pub fn ui_volume(&mut self, volume: f64, muted: bool) {
        if let Some(ui) = &mut self.ui {
            ui.page_volume(volume, muted);
        }
    }

    /// Whether the page has the menus.
    pub fn has_ui(&self) -> bool {
        self.ui.is_some()
    }

    /// What the menus ask the page to do since the last call (see `ui.rs`, `PageRequest`).
    pub fn take_ui_requests(&mut self) -> Result<JsValue, JsError> {
        let requests = self.ui.as_mut().map(|ui| std::mem::take(&mut ui.page)).unwrap_or_default();
        serde_wasm_bindgen::to_value(&requests).map_err(|e| JsError::new(&e.to_string()))
    }

    /// The preferences and the windows the page kept (the text of the last `keep` request), at
    /// its start; what its configuration sets stays as it is.
    pub fn ui_restore(&mut self, text: &str, frame_skip_given: bool) {
        if let Some(ui) = &mut self.ui {
            let mut given = self.config.preferences_given();
            if frame_skip_given {
                given.push("frameSkip");
            }
            ui.restore(text, &given, &mut self.motherboard);
        }
    }

    /// The page's clipboard, for the field of the interface that has the keyboard (the answer
    /// to a `readClipboard` request).
    pub fn ui_paste(&mut self, text: &str) {
        if let Some(ui) = &mut self.ui {
            ui.paste(text);
        }
    }

    /// The file the page picked for the command `id` (a `pickFile` request).
    pub fn answer_file(&mut self, id: &str, name: String, bytes: Vec<u8>) {
        if let Some(ui) = &mut self.ui {
            ui.answer_file(id, name, bytes);
        }
    }

    fn cpc_key_down(&mut self, code: &str, key: &str, ctrl_or_meta: bool) {
        // a key held is pressed again by the browser: a repeat
        let mut repeat = false;
        if let Some(host_key) = keys::host_key(code, key) {
            repeat = self.held.insert(code.to_owned(), host_key).is_some();
        }
        if let Some(placed) = keys::placed_key(code) {
            repeat |= self.placed.insert(code.to_owned(), placed).is_some();
        }
        if let Some(c) = keys::typed_char(key, ctrl_or_meta) {
            if repeat { &mut self.repeated } else { &mut self.typed }.push(c);
        }
    }

    pub fn key_up(&mut self, code: &str) {
        self.held.remove(code);
        self.placed.remove(code);
    }

    /// Every key up (the page lost the focus).
    pub fn release_keys(&mut self) {
        self.held.clear();
        self.placed.clear();
        if let Some(ui) = &mut self.ui {
            ui.release_keys();
        }
    }

    /// "symbolic" (a key types its character) or "positional" (a key presses the CPC key at
    /// its place, for games).
    pub fn set_keyboard(&mut self, mapping: &str) -> Result<(), JsError> {
        let config = Config { keyboard: Some(mapping.to_owned()), ..self.config.clone() };
        let mapping = config.keyboard().map_err(|e| JsError::new(&e))?;
        self.keyboard.set_mapping(mapping);
        self.config = config;
        if let Some(ui) = &mut self.ui {
            ui.settings.keyboard = mapping;
        }
        Ok(())
    }

    /// Run the machine to its next frame, and show it.
    pub fn run_frame(&mut self) -> Result<(), JsError> {
        self.advance_frame()?;
        self.redraw()
    }

    /// Run the machine to its next frame without showing it ([`Self::redraw`] shows the last
    /// one): several frames a refresh, at more than real time, only the last needs drawing.
    pub fn advance_frame(&mut self) -> Result<(), JsError> {
        // the API's commands applied, its pause told (paused, no instruction runs to do it)
        if let Some(debugger) = &mut self.debugger {
            debugger.poll_with(&mut self.motherboard, Some(&self.monitor));
        }
        // a step back asked (the menus, the API): the machine run again from its checkpoint
        let debugger = api_debugger(&mut self.ui, &mut self.debugger);
        bemu::frame::step_back(debugger, &mut self.motherboard, &mut self.monitor);
        if self.ui.as_ref().is_some_and(WebUi::paused) || self.debugger.as_ref().is_some_and(|d| d.paused()) {
            return Ok(());
        }
        match self.csl.as_mut().map(bemu::frame::play_frame) {
            Some(step) => self.csl_frame(step)?,
            None => self.free_frame()
        }
        Ok(())
    }

    /// Run the machine for a frame's time without any picture: a frame nobody will see (above real
    /// time, all but the last frame of a refresh), about a quarter faster. A CSL script keeps its
    /// picture (its screenshots need it), unless it was started without them.
    pub fn advance_frame_unseen(&mut self) -> Result<(), JsError> {
        if self.csl.as_ref().is_some_and(|runner| !runner.can_run_unseen())
            || self.ui.as_ref().is_some_and(|ui| ui.debugger.is_active())
            || self.debugger.as_ref().is_some_and(|d| d.is_active())
            // a step back is made by advance_frame, a paused machine stays where it is
            || self.ui.as_ref().is_some_and(|ui| ui.debugger.paused() || ui.debugger.has_step_back())
            || self.debugger.as_ref().is_some_and(|d| d.paused() || d.has_step_back())
            || !bemu::frame::can_run_unseen(&self.motherboard)
        {
            return self.advance_frame();
        }
        if let Some(runner) = &mut self.csl {
            let step = bemu::frame::play_unseen(runner);
            // (a frame's time passed: it counts as one, though no picture came)
            self.frames += u64::from(matches!(step, ScriptStep::Running));
            return self.csl_frame(step);
        }
        self.apply_keyboard();
        // the past kept for a step back has a checkpoint before each run, seen or not
        let debugger = api_debugger(&mut self.ui, &mut self.debugger);
        bemu::frame::run_hidden_with(debugger, &mut self.motherboard, &mut self.monitor);
        self.frames += 1;
        Ok(())
    }

    /// The debug API, in the page (it has no HTTP server): `method` and `path` (`GET`,
    /// `/api/ping`), the query as in a URL (`a=1&b=%262`, decoded here) and the body, answered
    /// as the desktop's server answers them, by the same code (`DebugServer::handle_with`):
    /// `{ status, contentType, body, headers }`, the body a `Uint8Array`, the headers
    /// `[name, value]` pairs. The debugger of the menus when they are shown, else the page's own.
    pub fn api(&mut self, method: &str, path: &str, query: &str, body: Vec<u8>) -> JsValue {
        let request = bemu::debug_server::ApiRequest {
            method: method.to_ascii_uppercase(),
            path: path.to_owned(),
            query: bemu::debug_server::query_pairs(query),
            body,
        };
        let debugger = api_debugger(&mut self.ui, &mut self.debugger);
        let response = debugger.handle_with(&request, &mut self.motherboard, Some(&self.monitor));
        let object = Object::new();
        let _ = Reflect::set(&object, &"status".into(), &JsValue::from(response.status));
        let _ = Reflect::set(&object, &"contentType".into(), &JsValue::from(response.content_type));
        let _ = Reflect::set(&object, &"body".into(), &Uint8Array::from(response.body.as_slice()));
        let headers = Array::new();
        for (name, value) in &response.headers {
            headers.push(&Array::of2(&name.into(), &value.into()));
        }
        let _ = Reflect::set(&object, &"headers".into(), &headers);
        object.into()
    }

    /// The debug events since the previous call, as `/api/events` streams them (`event:
    /// NAME\ndata: JSON\n\n` each). The first call subscribes the page: from then on the
    /// debugger sees every instruction, as a served one does.
    pub fn debug_events(&mut self) -> Array {
        api_debugger(&mut self.ui, &mut self.debugger).local_events().into_iter().map(JsValue::from).collect()
    }

    /// Frames the machine produced since it was created (for the page's speed figures).
    pub fn frame_count(&self) -> f64 {
        self.frames as f64
    }

    // ------------------------------------------------------------ the pacer (see bemu::pacer)

    /// The page's clock in milliseconds (`performance.now()`, or a fake one), for the pacer.
    pub fn set_clock(&mut self, clock: Function) {
        self.clock = Some(clock);
    }

    /// Run `f` with the pacer taken out of `self`, which it drives.
    fn with_pacer<R>(&mut self, f: impl FnOnce(&mut Pacer, &mut Emulator) -> Result<R, String>) -> Result<R, JsError> {
        let mut pacer = std::mem::take(&mut self.pacer);
        let result = f(&mut pacer, self);
        self.pacer = pacer;
        result.map_err(|e| JsError::new(&e))
    }

    pub fn pacer_start(&mut self) {
        self.pacer.start();
    }

    pub fn pacer_pause(&mut self) {
        self.pacer.pause();
    }

    pub fn pacer_running(&self) -> bool {
        self.pacer.running()
    }

    pub fn pacer_refreshes_per_frame(&self) -> u32 {
        self.pacer.refreshes_per_frame()
    }

    /// 'auto' (true): a machine too slow for real time makes no picture for some frames.
    pub fn pacer_frame_skip(&mut self, on: bool) {
        self.pacer.set_frame_skip(on);
    }

    /// Times real time: 1, more, or `Infinity`. What is queued of the sound is dropped.
    pub fn pacer_set_speed(&mut self, speed: f64) -> Result<(), JsError> {
        self.with_pacer(|pacer, env| {
            pacer.set_speed(env, speed);
            Ok(())
        })
    }

    /// While paused: one more frame, shown.
    pub fn pacer_step_frame(&mut self) -> Result<(), JsError> {
        self.with_pacer(|pacer, env| pacer.step_frame(env))
    }

    /// The display or the frame changed: draw at once while paused.
    pub fn pacer_redraw_if_paused(&mut self) -> Result<(), JsError> {
        self.with_pacer(|pacer, env| pacer.redraw_if_paused(env))
    }

    /// The sound goes to a worklet playing at `rate` (see [`Self::enable_audio`]).
    pub fn pacer_attach_audio(&mut self, rate: f64) -> Result<(), JsError> {
        self.with_pacer(|pacer, env| {
            pacer.attach_audio(env, rate);
            Ok(())
        })
    }

    pub fn pacer_detach_audio(&mut self) {
        self.pacer.detach_audio();
    }

    /// The sound made since the last call, to post to the worklet.
    pub fn pacer_take_outgoing(&mut self) -> Vec<f32> {
        self.pacer.take_outgoing()
    }

    /// One refresh of the display, at `time` (ms): the frames to run, the picture to draw. The
    /// 'stats' event (an object) when a second has passed, else `undefined`.
    pub fn pacer_tick(&mut self, time: f64) -> Result<JsValue, JsError> {
        let report = self.with_pacer(|pacer, env| pacer.tick(env, time))?;
        Ok(report.map_or(JsValue::UNDEFINED, |r| stats_object(&r)))
    }

    /// Between two refreshes: a slow machine makes the frame that the next one will draw.
    pub fn pacer_catch_up(&mut self) -> Result<(), JsError> {
        self.with_pacer(|pacer, env| pacer.catch_up(env))
    }

    /// The worklet's report of its queue: the new sound target (seconds) when an underrun made it
    /// grow, else `NaN`. The frames the speakers will miss are emulated at once.
    pub fn pacer_audio_report(&mut self, fill: f64, playing: bool, received: f64, underruns: f64) -> Result<f64, JsError> {
        self.with_pacer(|pacer, env| pacer.audio_report(env, fill, playing, received, underruns))
            .map(|target| target.unwrap_or(f64::NAN))
    }

    /// Seconds of sound queued and not yet played, at `now` (ms).
    pub fn pacer_audio_buffered(&self, now: f64) -> f64 {
        self.pacer.audio_buffered(now)
    }

    /// Type `text` on the keyboard, a character after the other as the host's typed characters
    /// are (`\n` is RETURN). Not while a CSL script plays: the keyboard is the script's.
    pub fn type_text(&mut self, text: &str) {
        self.typed.extend(text.chars().filter(|&c| c != '\r'));
    }

    /// The last frame, as a PNG file of the monitor's picture (768x272, raw); none before the
    /// first frame.
    pub fn screenshot(&self) -> Result<Option<Vec<u8>>, JsError> {
        let Some(frame) = &self.frame else {
            return Ok(None);
        };
        let mut png = Vec::new();
        image::DynamicImage::ImageRgb8(frame.clone())
            .write_to(&mut png, image::ImageOutputFormat::Png)
            .map_err(|e| JsError::new(&e.to_string()))?;
        Ok(Some(png))
    }

    /// The LEDs of the drives A and B since the last call, 0 (dark) to 1, as the desktop shows them:
    /// lit while the FDC selects the drive, the motor on or off.
    pub fn drive_leds(&mut self) -> Vec<f32> {
        let machine = self.csl.as_ref().map_or(&self.motherboard, CslRunner::motherboard);
        self.drive_leds.look(machine.fdc()).to_vec()
    }

    /// Whether the disc drive motor is running, i.e. the drive is being accessed.
    pub fn drive_active(&self) -> bool {
        let machine = self.csl.as_ref().map_or(&self.motherboard, CslRunner::motherboard);
        machine.fdc().motor()
    }

    /// How many disc transfers the machine has begun (wrapping): the drive light flashes when it changes.
    pub fn drive_transfers(&self) -> u32 {
        let machine = self.csl.as_ref().map_or(&self.motherboard, CslRunner::motherboard);
        machine.fdc().executions()
    }

    /// The DSK image in drive 0 (A) or 1 (B), as the machine has written it; none if empty.
    pub fn disc_image(&self, drive: u8) -> Option<Vec<u8>> {
        let machine = self.csl.as_ref().map_or(&self.motherboard, CslRunner::motherboard);
        machine.fdc().image(fdc_drive(usize::from(drive.min(1)))).map(DiscImage::to_bytes)
    }

    /// The machine's state as a version 3 SNA file (the script's machine while one plays).
    pub fn save_snapshot(&self) -> Result<Vec<u8>, JsError> {
        let machine = self.csl.as_ref().map_or(&self.motherboard, CslRunner::motherboard);
        bemu::snapshot::save_sna_bytes(machine).map_err(|e| JsError::new(&e))
    }

    /// Show the last frame again.
    pub fn redraw(&mut self) -> Result<(), JsError> {
        let ui = match self.ui.take() {
            Some(mut ui) => {
                let size = self.gfx.size();
                let csl = self.csl.is_some();
                let log = self.csl_log.clone();
                let output = ui.frame(size, self.machine(), csl, log);
                // the menus changed the display, the keyboard (a new mapping releases the keys:
                // only on a change)
                let settings = &ui.settings;
                self.display = settings.display;
                self.curvature = settings.curvature;
                self.keyboard.set_chosen(&settings.chosen_keys);
                if self.keyboard.mapping() != settings.keyboard {
                    self.keyboard.set_mapping(settings.keyboard);
                }
                if settings.black_level != self.config.black_level()
                    || settings.brightness != self.config.brightness.unwrap_or(0)
                    || (Some(settings.hhold), Some(settings.vhold)) != (self.config.h_hold, self.config.v_hold)
                {
                    self.config.black_level = Some(settings.black_level);
                    self.config.brightness = Some(settings.brightness);
                    self.config.h_hold = Some(settings.hhold);
                    self.config.v_hold = Some(settings.vhold);
                    self.monitor = self.config.monitor();
                }
                let overlay = (settings.overlay, settings.overlay_interrupts);
                if overlay != self.overlay_shown {
                    self.overlay_shown = overlay;
                    self.overlay = bemu::overlay::Overlay::showing(overlay.0, overlay.1);
                    self.motherboard.watch_io_writes(self.overlay.is_some());
                }
                Some((ui, output))
            },
            None => None
        };
        // paused (the debugger stopped it): the frame being drawn up to the beam, the last one
        // after it, the beam's lines
        let paused = ui
            .as_ref()
            .filter(|(ui, _)| ui.paused() && self.csl.is_none())
            .map(|_| self.monitor.paused_picture(self.frame.as_ref()));
        let shown_frame = paused.as_ref().or(self.frame.as_ref());
        let result = match (shown_frame, ui) {
            (Some(frame), Some((mut ui, output))) => {
                self.gfx.set_picture_size(PictureSize::of(ui.settings.free_zoom, ui.settings.native_zoom));
                self.gfx.set_hardware(ui.settings.crt_gpu);
                self.gfx.set_afterglow(ui.settings.afterglow);
                let shown = self.gfx.show_with_ui(frame, self.display, self.curvature, Some((&ui.gui, output)));
                let shown = shown.map(|undrawn| {
                    if let Some(output) = undrawn {
                        ui.not_drawn(output);
                    }
                });
                // the status bar says what draws the picture (always the GPU on a page)
                let renderer = self.gfx.renderer();
                if ui.settings.crt_renderer != renderer {
                    ui.settings.crt_renderer = renderer;
                }
                self.ui = Some(ui);
                shown
            },
            (None, Some((mut ui, output))) => {
                ui.not_drawn(output);
                self.ui = Some(ui);
                Ok(())
            },
            (Some(frame), None) => self.gfx.show(frame, self.display, self.curvature),
            (None, None) => Ok(())
        };
        result.map_err(|e| JsError::new(&e))
    }

    /// Produce sound at `sample_rate` (the `AudioContext`'s), stereo: see [`Self::audio_samples`].
    pub fn enable_audio(&mut self, sample_rate: u32) {
        self.audio_rate = Some(sample_rate);
        self.machine().set_audio_output(Some(AudioConfig::stereo(sample_rate)));
    }

    /// The sound since the previous call: stereo samples, interleaved.
    pub fn audio_samples(&mut self) -> Vec<f32> {
        let mut samples = self.machine().take_audio_samples();
        // Audio > Mono: both channels the mix of the two
        if self.ui.as_ref().is_some_and(|ui| !ui.settings.stereo) {
            bemu::audio_mix::fold_to_mono(&mut samples, 2);
        }
        // Audio > Record WAV: what the page plays
        if let Some((recorded, ..)) = self.ui.as_mut().and_then(|ui| ui.wav.as_mut()) {
            recorded.extend_from_slice(&samples);
        }
        samples
    }
}


impl Emulator {
    /// The machine running: the script's, or the page's.
    fn machine(&mut self) -> &mut Motherboard {
        match self.csl.as_mut() {
            Some(runner) => runner.motherboard_mut(),
            None => &mut self.motherboard
        }
    }

    /// A disc goes in the drive `unit` of the machine that runs, and of the page's: the next one
    /// takes its discs.
    fn put_disc(&mut self, unit: usize, image: DiscImage) {
        let asked = self.config.drive_is_asked(unit);
        if let Some(runner) = &mut self.csl {
            insert_fitting(runner.motherboard_mut(), unit, image.clone(), asked);
        }
        insert_fitting(&mut self.motherboard, unit, image, asked);
    }

    /// `motherboard` replaces the machine: the discs, the cartridge and the ROMs go in, the sound goes on.
    fn replace_machine(&mut self, mut motherboard: Motherboard) {
        motherboard.psg_mut().take_audio_output_from(self.motherboard.psg_mut());
        if let (Some(rate), None) = (self.audio_rate, motherboard.psg().audio_config()) {
            motherboard.set_audio_output(Some(AudioConfig::stereo(rate)));
        }
        // (as they are now: what was written to them, inserted or ejected from the menu too)
        for unit in 0..2 {
            if let Some(disc) = self.motherboard.fdc().image(fdc_drive(unit)) {
                insert_fitting(&mut motherboard, unit, disc.clone(), self.config.drive_is_asked(unit));
            }
        }
        // the cards on the expansion port stay plugged, with what they hold (the Nova's NVRAM, the
        // Albireo's key, the Dandanator's flash), but those the new machine comes with
        motherboard.plug_expansions_missing(self.motherboard.unplug_expansions());
        // the cartridge and the upper ROMs stay in (a CPC has no cartridge port: the cartridge waits)
        if motherboard.model().is_plus() {
            if let Some(cartridge) = &self.cartridge {
                motherboard.insert_cartridge(Some(cartridge.clone()));
            }
        }
        if let Some((cro, group)) = &self.cro {
            // (it was put in the machine before this one: it is a good one)
            let _ = bemu::cro::put(&mut motherboard, cro, group.as_deref(), bemu::cro::Machine::Kept);
        }
        for (slot, rom) in &self.roms {
            // a slot a model refuses (the disc interface's) is not fatal for the machine
            let _ = motherboard.set_upper_rom(*slot, Some(rom));
        }
        // the deck keeps its tape, where it is
        motherboard.take_cassette_and_watches_from(&mut self.motherboard);
        self.motherboard = motherboard;
        self.monitor = self.config.monitor();
    }

    /// The machine of a script that ends goes on as the page's.
    fn adopt(&mut self, runner: &mut CslRunner) {
        self.motherboard = bemu::frame::end_script(runner);
        self.monitor = self.config.monitor();
    }

    fn csl_frame(&mut self, step: ScriptStep) -> Result<(), JsError> {
        match step {
            ScriptStep::Frame => {
                self.frames += 1;
                // the script's frame, copied in the one already allocated
                if let Some(source) = self.csl.as_ref().and_then(CslRunner::last_frame) {
                    match &mut self.frame {
                        Some(frame) if frame.dimensions() == source.dimensions() => frame.copy_from_slice(source),
                        frame => *frame = Some(source.clone())
                    }
                }
            },
            ScriptStep::Running => {},
            ScriptStep::Done(result) => {
                let mut runner = self.csl.take().expect("a script plays");
                self.adopt(&mut runner);
                let report = match &result {
                    Ok(report) => report_object(report),
                    Err(e) => {
                        let object = Object::new();
                        let _ = Reflect::set(&object, &"error".into(), &e.into());
                        object.into()
                    }
                };
                if let Some(callback) = self.on_csl_done.borrow().as_ref() {
                    callback.call1(&JsValue::NULL, &report).map_err(|e| JsError::new(&format!("{e:?}")))?;
                }
            }
        }
        Ok(())
    }

    /// The page's machine, with the host keyboard, to its next frame (`bemu::frame::run_frame`:
    /// the debugger and the overlay as the window has them).
    fn free_frame(&mut self) {
        self.apply_keyboard();
        let frame = bemu::frame::run_frame(
            &mut self.motherboard,
            &mut self.monitor,
            self.ui.as_mut().map(|ui| &mut ui.debugger).or(self.debugger.as_mut()),
            self.overlay.as_mut(),
            MAX_FRAME_T_STATES
        );
        if let Some(mut frame) = frame {
            if let Some(overlay) = &mut self.overlay {
                overlay.draw_and_clear(&mut frame);
            }
            self.frames += 1;
            // the previous frame is drawn in next
            if let Some(previous) = self.frame.replace(frame) {
                self.monitor.recycle(previous);
            }
        }
    }
}

impl Emulator {
    /// The host keyboard to the page's machine, once a frame.
    fn apply_keyboard(&mut self) {
        let mut input = HostInput {
            down: self.held.values().copied().collect(),
            typed: std::mem::take(&mut self.typed),
            repeated: std::mem::take(&mut self.repeated),
            placed: self.placed.values().copied().collect(),
            joysticks: bemu::joystick::Joysticks::default(),
            mouse: Default::default(),
        };
        self.apply_gamepads(&mut input);
        // each joystick from its source, with its autofire (Machine > Joystick)
        if let Some(ui) = &self.ui {
            let now = self.motherboard.t_state_counter().value();
            let joysticks = ui.settings.joysticks(input.joysticks, ui.gui.simulated_joysticks());
            input.joysticks = ui.settings.autofire(joysticks, now);
        }
        let mut pointer = self.mouse.take(self.gfx.placed());
        // a beam position asked (Add raster breakpoint): a click on the picture gives it, not
        // the CPC's mouse or gun
        if let Some(ui) = self.ui.as_mut() {
            let (display, curvature, monitor) = (self.display, self.curvature, &self.monitor);
            pointer = ui.gui.pointer_of_the_machine(pointer, |at| {
                bemu::frame::beam_of_pointer(at, display, curvature, monitor)
            });
        }
        self.motherboard.pointer(&pointer);
        // the debugger types (Auto-type, the palette): the host keyboard would release its key
        if self.ui.as_ref().is_some_and(|ui| ui.debugger.is_typing()) {
            return;
        }
        self.keyboard.apply(&mut self.motherboard, &input);
        if let Some(ui) = &self.ui {
            self.keyboard.apply_virtual_keys(&mut self.motherboard, &ui.gui.virtual_keys_held());
            ui.settings.log_inputs(&mut self.motherboard);
        }
    }

    /// The browser's gamepads (`navigator.getGamepads()`) to `input`'s joysticks, once a frame.
    /// Gamepad 0 → joystick 0 (line 9), gamepad 1 → joystick 1 (line 6).
    fn apply_gamepads(&mut self, input: &mut HostInput) {
        use wasm_bindgen::JsCast;
        use web_sys::{Gamepad, GamepadButton};
        let Some(window) = web_sys::window() else { return };
        let navigator = window.navigator();
        let gamepads = match navigator.get_gamepads() {
            Ok(gamepads) => {
                self.gamepad_error_reported = false;
                gamepads
            }
            Err(error) => {
                if !self.gamepad_error_reported {
                    web_sys::console::warn_2(&"bemu: unable to read gamepads".into(), &error);
                    self.gamepad_error_reported = true;
                }
                return;
            }
        };
        for slot in 0..2u32 {
            let joy = match slot {
                0 => &mut input.joysticks.joy0,
                _ => &mut input.joysticks.joy1,
            };
            let value = gamepads.get(slot);
            if value.is_null() || value.is_undefined() {
                continue;
            }
            let Ok(gamepad) = value.dyn_into::<Gamepad>() else {
                web_sys::console::warn_1(&"bemu: invalid gamepad entry".into());
                continue;
            };
            if !gamepad.connected() {
                continue;
            }
            // left stick: axes 0 = X, 1 = Y (digital: one axis at a time)
            let axes = gamepad.axes();
            let axis = |index| {
                if index < axes.length() { axes.get(index).as_f64() } else { Some(0.0) }
            };
            if let (Some(raw_x), Some(raw_y)) = (axis(0), axis(1)) {
                let dead = 0.5;
                let dx = if raw_x.abs() > dead { raw_x.signum() as i8 } else { 0 };
                let dy = if raw_y.abs() > dead { raw_y.signum() as i8 } else { 0 };
                if dx != 0 && dy != 0 {
                    if raw_x.abs() >= raw_y.abs() {
                        joy.x = dx;
                        joy.y = 0;
                    } else {
                        joy.x = 0;
                        joy.y = dy;
                    }
                } else {
                    joy.x = dx;
                    joy.y = dy;
                }
            } else {
                web_sys::console::warn_1(&"bemu: invalid gamepad axes".into());
            }
            // buttons 0/1/2 (South/East/West on typical gamepads) → fire2/fire1/fire3:
            // the main button is Fire 2 (bit 4), the one of a one-button joystick (pin 6)
            let buttons = gamepad.buttons();
            for index in 0..buttons.length().min(3) {
                match buttons.get(index).dyn_into::<GamepadButton>() {
                    Ok(button) => joy.fire[[1, 0, 2][index as usize]] = button.pressed(),
                    Err(_) => web_sys::console::warn_1(&"bemu: invalid gamepad button".into()),
                }
            }
        }
    }
}

fn fdc_drive(unit: usize) -> FdcDrive {
    if unit == 0 {
        FdcDrive::A
    }
    else {
        FdcDrive::B
    }
}

/// `{ screenshots: [names], ssmCodes, ignored, elapsedUs }`.
fn report_object(report: &CslReport) -> JsValue {
    let object = Object::new();
    let names: Array = report
        .screenshots
        .iter()
        .map(|shot| JsValue::from(shot.path.file_name().unwrap_or_default().to_string_lossy().into_owned()))
        .collect();
    let codes: Array = report.ssm_codes.iter().map(|&code| JsValue::from(code)).collect();
    let ignored: Array = report.ignored.iter().map(|note| JsValue::from(note.as_str())).collect();
    let _ = Reflect::set(&object, &"screenshots".into(), &names);
    let _ = Reflect::set(&object, &"ssmCodes".into(), &codes);
    let _ = Reflect::set(&object, &"ignored".into(), &ignored);
    let _ = Reflect::set(&object, &"elapsedUs".into(), &JsValue::from(report.elapsed_us as f64));
    object.into()
}

/// The screenshots of a script, to the page's callback as PNG files.
struct JsScreenshots(Callback);

impl ScreenshotSink for JsScreenshots {
    fn save(&mut self, dir: &Path, file: &str, frame: &RgbImage) -> Result<PathBuf, String> {
        if let Some(callback) = self.0.borrow().as_ref() {
            let mut png = Vec::new();
            image::DynamicImage::ImageRgb8(frame.clone())
                .write_to(&mut png, image::ImageOutputFormat::Png)
                .map_err(|e| e.to_string())?;
            callback
                .call2(&JsValue::NULL, &JsValue::from(file), &Uint8Array::from(png.as_slice()))
                .map_err(|e| format!("screenshot callback: {e:?}"))?;
        }
        Ok(dir.join(file))
    }
}

/// The debugger [`Emulator::api`] asks: the menus' when they are shown, else the page's own.
fn api_debugger<'a>(
    ui: &'a mut Option<WebUi>,
    own: &'a mut Option<bemu::debug_server::DebugServer>,
) -> &'a mut bemu::debug_server::DebugServer {
    match (ui, own) {
        (Some(ui), _) => &mut ui.debugger,
        (None, Some(debugger)) => debugger,
        (None, None) => unreachable!("a page has the menus' debugger or its own"),
    }
}

/// An error of the page's calls as plain text.
fn js_message(error: JsError) -> String {
    let value: JsValue = error.into();
    js_sys::Error::from(value).message().into()
}

impl Env for Emulator {
    // (the machine that runs: a script's while one plays)
    fn at_auto_precision(&self) -> bool {
        let machine = self.csl.as_ref().map_or(&self.motherboard, CslRunner::motherboard);
        machine.precision() == bemu::motherboard::Precision::Auto
    }

    fn set_fallback(&mut self, fallback: bemu::motherboard::Fallback) {
        self.motherboard.set_fallback(fallback);
        if let Some(runner) = &mut self.csl {
            runner.motherboard_mut().set_fallback(fallback);
        }
    }

    fn now(&mut self) -> f64 {
        self.clock
            .as_ref()
            .and_then(|clock| clock.call0(&JsValue::NULL).ok())
            .and_then(|now| now.as_f64())
            .unwrap_or(0.0)
    }

    fn run_frame(&mut self, unseen: bool) -> Result<(), String> {
        if self.ui.is_none() {
            let result = if unseen { self.advance_frame_unseen() } else { self.advance_frame() };
            return result.map_err(js_message);
        }
        let starts = self.now();
        let result = if unseen { self.advance_frame_unseen() } else { self.advance_frame() };
        let ends = self.now();
        if let Some(ui) = &mut self.ui {
            ui.settings.frame_times.push(bemu::commands::FrameTime {
                emulation_ms: (ends - starts) as f32,
                turn_ms: (starts - self.frame_started_ms) as f32,
                seen: !unseen,
            });
        }
        self.frame_started_ms = starts;
        result.map_err(js_message)
    }

    fn take_audio(&mut self) -> Vec<f32> {
        self.audio_samples()
    }

    fn draw(&mut self) -> Result<(), String> {
        self.redraw().map_err(js_message)
    }
}

/// The 'stats' event of `engine.js`: `{ fps, speed, performance: {..}, audio }`.
fn stats_object(report: &bemu::pacer::StatsReport) -> JsValue {
    let set = |object: &Object, key: &str, value: f64| {
        let _ = Reflect::set(object, &key.into(), &JsValue::from_f64(value));
    };
    let performance = Object::new();
    set(&performance, "frameMs", report.frame_ms);
    set(&performance, "maxFrameMs", report.max_frame_ms);
    set(&performance, "drawMs", report.draw_ms);
    set(&performance, "draws", f64::from(report.draws));
    set(&performance, "drawFps", report.draw_fps);
    set(&performance, "refreshFps", report.refresh_fps);
    set(&performance, "replaced", f64::from(report.replaced));
    set(&performance, "hidden", report.hidden);
    let object = Object::new();
    set(&object, "fps", report.fps);
    set(&object, "speed", report.speed);
    let _ = Reflect::set(&object, &"performance".into(), &performance);
    let audio = match report.audio {
        Some((underruns, buffered_ms, target_ms, playing)) => {
            let audio = Object::new();
            set(&audio, "underruns", underruns);
            set(&audio, "bufferedMs", buffered_ms);
            set(&audio, "targetMs", target_ms);
            let _ = Reflect::set(&audio, &"playing".into(), &JsValue::from_bool(playing));
            audio.into()
        }
        None => JsValue::NULL,
    };
    let _ = Reflect::set(&object, &"audio".into(), &audio);
    object.into()
}
