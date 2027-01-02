//! A machine as a front end drives it (the Android app, a libretro core): built from the settings,
//! given media (started by themselves), a keyboard and a joystick applied, run a frame at a time.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU8, Ordering};
use std::sync::Mutex;

use bemu_firmware::amsdos_file;
use bemu_basic::autorun::{self, MediaKind};
use bemu_display::display::{CrtProfile, DisplayMode, Warp};
use bemu_base::roms::cro::Cro;
use bemu_chips::fdc::{DriveKind, FdcDrive};
use crate::frame::FRAME_T_STATES;
use bemu_input::joystick::JoystickState;
use bemu_core::mice::Pointer;
use bemu_input::keyboard::{key_at, NB_LINES};
use bemu_core::monitor::Monitor;
use bemu_firmware::open_media::{self, Kind, Unknown};
use bemu_core::motherboard::{CpcModel, Motherboard};
use bemu_chips::psg::AudioConfig;
use bemu_basic::typist::Typist;
use image::RgbImage;

mod config;
mod heard;
mod waiting;
pub use waiting::Hurry;
pub use config::Config;
#[cfg(feature = "rewind")]
mod past;

/// The joystick's bits (see [`Input::joystick`]).
pub const JOY_UP: u8 = 1;
pub const JOY_DOWN: u8 = 2;
pub const JOY_LEFT: u8 = 4;
pub const JOY_RIGHT: u8 = 8;
pub const JOY_FIRE1: u8 = 16;
pub const JOY_FIRE2: u8 = 32;

/// What the touch screen holds, written by the UI thread, read once a frame.
#[derive(Default)]
pub struct Input {
    /// The keys held, a bit per key of each matrix line (1: held), by the firmware's key number
    /// (line * 8 + bit).
    keys: [AtomicU8; NB_LINES],
    /// The two joysticks: [`JOY_UP`] | [`JOY_FIRE1`]...
    joysticks: [AtomicU8; 2],
    /// The host's mouse since the last frame, for the pointing devices (see [`Config::mouse`]).
    mouse: Mutex<Pointer>,
    /// The buttons clicked since the last frame (a tap shorter than a frame is not lost).
    clicked: Mutex<[bool; 3]>,
    /// Where the picture was last drawn in the surface: left, top, width, height in its pixels.
    placed: Mutex<Option<[f32; 4]>>,
    /// The CRT can be drawn (the GPU has compute shaders).
    pub crt: AtomicBool,
    /// The phone was too slow for the CRT: the picture is raw now (the app says so once).
    pub crt_dropped: AtomicBool,
    /// Latest diagnostic snapshot, refreshed by the emulation thread.
    pub diagnostics: Mutex<String>,
}

impl Input {
    /// The key of number `index` (line * 8 + bit) held or released.
    pub fn key(&self, index: u8, down: bool) {
        let (line, bit) = (usize::from(index / 8), index % 8);
        if let Some(line) = self.keys.get(line) {
            if down {
                line.fetch_or(1 << bit, Ordering::Relaxed);
            } else {
                line.fetch_and(!(1 << bit), Ordering::Relaxed);
            }
        }
    }

    /// How many keys are held.
    pub fn keys_held(&self) -> u32 {
        self.keys.iter().map(|line| line.load(Ordering::Relaxed).count_ones()).sum()
    }

    pub fn release_keys(&self) {
        for line in &self.keys {
            line.store(0, Ordering::Relaxed);
        }
    }

    /// The joystick of `player`, 0 or 1 (no other is known), held so.
    pub fn joystick(&self, player: usize, bits: u8) {
        if let Some(joystick) = self.joysticks.get(player) {
            joystick.store(bits, Ordering::Relaxed);
        }
    }

    /// The host's mouse moved by (`dx`, `dy`), in picture widths and heights (see [`Pointer`]).
    pub fn mouse_moved(&self, dx: f32, dy: f32) {
        let mut mouse = self.mouse.lock().unwrap_or_else(|e| e.into_inner());
        mouse.dx += dx;
        mouse.dy += dy;
    }

    /// Where the host's mouse points on the picture (0..1 from its top left; `None`: off it), and
    /// its buttons held (left, right, middle).
    pub fn mouse_at(&self, at: Option<(f32, f32)>, buttons: [bool; 3]) {
        let mut mouse = self.mouse.lock().unwrap_or_else(|e| e.into_inner());
        mouse.at = at;
        mouse.buttons = buttons;
    }

    /// The picture was drawn at `placed` in the surface (left, top, width, height, its pixels).
    pub fn set_placed(&self, placed: Option<[f32; 4]>) {
        *self.placed.lock().unwrap_or_else(|e| e.into_inner()) = placed;
    }

    /// A finger on the touch screen at `at` (the surface's pixels), moved by `by`; `click`: a tap
    /// there (the left button, the gun's trigger). Measured on the picture where it was drawn.
    pub fn touch(&self, at: (f32, f32), by: (f32, f32), click: bool) {
        let placed = *self.placed.lock().unwrap_or_else(|e| e.into_inner());
        let Some([left, top, width, height]) = placed.filter(|p| p[2] > 0.0 && p[3] > 0.0) else {
            return;
        };
        self.mouse_moved(by.0 / width, by.1 / height);
        let on = ((at.0 - left) / width, (at.1 - top) / height);
        let on = ((0.0..1.0).contains(&on.0) && (0.0..1.0).contains(&on.1)).then_some(on);
        self.mouse_at(on, [false; 3]);
        if click {
            self.clicked.lock().unwrap_or_else(|e| e.into_inner())[0] = true;
        }
    }

    /// The mouse since the last frame: its move and its clicks taken.
    fn take_mouse(&self) -> Pointer {
        let mut mouse = self.mouse.lock().unwrap_or_else(|e| e.into_inner());
        let mut taken = *mouse;
        (mouse.dx, mouse.dy) = (0.0, 0.0);
        let clicked = std::mem::take(&mut *self.clicked.lock().unwrap_or_else(|e| e.into_inner()));
        for (held, clicked) in taken.buttons.iter_mut().zip(clicked) {
            *held |= clicked;
        }
        taken
    }
}

/// A medium given, kept for the next power on.
#[derive(Clone)]
struct Medium {
    kind: MediaKind,
    name: String,
    bytes: Vec<u8>,
    /// What the file was when it was given ([`mark`]): `bytes` change once the CPC writes on a disc.
    given: Option<u64>,
}

/// A mark of the bytes of a file as it is given, to know the same file given again from another
/// one of the same name (FNV-1a: kept in a saved machine, it must not change with the compiler).
fn mark(bytes: &[u8]) -> u64 {
    bytes.iter().fold(0xcbf2_9ce4_8422_2325, |hash, byte| (hash ^ u64::from(*byte)).wrapping_mul(0x0100_0000_01b3))
}

/// `name` with ` (n)` before its extension: the `n`th disc given under that name.
fn numbered(name: &str, n: usize) -> String {
    match name.rsplit_once('.') {
        Some((stem, extension)) if !stem.is_empty() => format!("{stem} ({n}).{extension}"),
        _ => format!("{name} ({n})"),
    }
}

/// Another disc at hand (see [`Machine::discs`]).
#[derive(Clone)]
struct Disc {
    name: String,
    bytes: Vec<u8>,
    /// As [`Medium::given`].
    given: Option<u64>,
}

impl Disc {
    fn new(name: String, bytes: Vec<u8>) -> Self {
        let given = Some(mark(&bytes));
        Self { name, bytes, given }
    }
}

/// One of the discs at hand, as a front end lists it.
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize)]
pub struct DiscAtHand {
    pub name: String,
    pub in_drive: bool,
}

/// The discs at hand for drive A (see [`Machine::discs`]).
#[derive(Clone, Debug, Default, PartialEq, Eq, serde::Serialize)]
pub struct Discs {
    pub discs: Vec<DiscAtHand>,
    /// The side up of the disc in drive A (`A` or `B`), where it can be turned over for its
    /// other side: an image with two sides in a 3" drive, which has one head.
    pub side: Option<char>,
}

/// The files of a saved machine (see [`Machine::save_state`]).
const STATE_FILE: &str = "state.json";
const SNAPSHOT_FILE: &str = "state.sna";
const MEDIUM_FILE: &str = "medium.bin";

/// The file of the `index`th other disc at hand of a saved machine.
fn disc_file(index: usize) -> String {
    format!("disc{index}.bin")
}

#[derive(serde::Serialize, serde::Deserialize)]
struct SavedState {
    config: Config,
    /// The medium's name and kind (its bytes: [`MEDIUM_FILE`]).
    medium: Option<(String, String)>,
    /// The names of the other discs at hand (their bytes: [`disc_file`]).
    #[serde(default)]
    discs: Vec<String>,
    /// The marks of the medium and of the other discs as they were given (none: a machine saved
    /// before they were kept).
    #[serde(default)]
    given: Vec<Option<u64>>,
    /// Which of the discs at hand is in drive A (none: as a power on leaves it), and whether it
    /// is turned over.
    #[serde(default)]
    in_drive: Option<usize>,
    #[serde(default)]
    turned_over: bool,
    /// The program is the medium's: see [`Machine::load_state`].
    #[serde(default)]
    of_medium: bool,
    /// Its autorun was not typed yet.
    #[serde(default)]
    typing: bool,
}

/// The name of a file of an archive, without its folders.
fn file_name(path: &str) -> String {
    path.rsplit(['/', '\\']).next().unwrap_or(path).to_owned()
}

/// The disc images `bytes` holds: the file itself, or the discs of an archive, the first first.
fn discs_of(name: &str, bytes: Vec<u8>) -> Result<Vec<Disc>, String> {
    let entries = open_media::archive_entries(&bytes, &[]);
    if entries.is_empty() {
        if is_archive(&bytes) {
            return Err(format!("{name}: no disc in this archive"));
        }
        return match open_media::classify(name, &bytes) {
            Ok(Kind::Disc) => Ok(vec![Disc::new(name.to_owned(), bytes)]),
            _ => Err(format!("{name}: not a disc (only a disc goes in the drive of a running machine)")),
        };
    }
    let discs = entries
        .iter()
        .filter(|entry| entry.kind == Kind::Disc)
        .map(|entry| {
            let data = open_media::archive_file(&bytes, &entry.path).map_err(|e| format!("{name}: {e}"))?;
            Ok(Disc::new(file_name(&entry.path), data))
        })
        .collect::<Result<Vec<_>, String>>()?;
    if discs.is_empty() {
        return Err(format!("{name}: no disc in this archive"));
    }
    Ok(discs)
}

fn kind_name(kind: MediaKind) -> &'static str {
    match kind {
        MediaKind::Disc => "disc",
        MediaKind::Tape => "tape",
        MediaKind::Cartridge => "cartridge",
        MediaKind::Snapshot => "snapshot",
    }
}

fn kind_of(name: &str) -> Option<MediaKind> {
    Some(match name {
        "disc" => MediaKind::Disc,
        "tape" => MediaKind::Tape,
        "cartridge" => MediaKind::Cartridge,
        "snapshot" => MediaKind::Snapshot,
        _ => return None,
    })
}

/// The groups to choose from when `name`, whose best file ([`Machine::load`]) is a CRO of several of
/// them, is loaded: what follows a `#` after `name` to load each, and what it is. Else none.
pub fn groups_to_choose(name: &str, bytes: &[u8]) -> Vec<(String, String)> {
    match open_media::archive_entries(bytes, &["ym"]).into_iter().next() {
        Some(entry) if entry.kind == Kind::Cartridge => {
            let data = open_media::archive_file(bytes, &entry.path).unwrap_or_default();
            let groups = bemu_core::cro::to_choose(&entry.path, &data).into_iter();
            groups.map(|(number, what)| (format!("{}#{number}", entry.path), what)).collect()
        }
        Some(_) => Vec::new(),
        None => bemu_core::cro::to_choose(name, bytes),
    }
}

/// Whether `bytes` are an archive (zip, 7z, gzip), which `archive_entries` found nothing in.
fn is_archive(bytes: &[u8]) -> bool {
    bytes.starts_with(b"PK\x03\x04") || bytes.starts_with(b"7z\xbc\xaf\x27\x1c") || bytes.starts_with(b"Rar!\x1a\x07") || bytes.starts_with(&[0x1f, 0x8b])
}

pub struct Machine {
    pub config: Config,
    sd: PathBuf,
    pub motherboard: Motherboard,
    monitor: Monitor,
    typist: Option<Typist>,
    seen: waiting::Seen,
    heard: heard::Heard,
    medium: Option<Medium>,
    /// The other discs at hand: those of the archive the medium came from, and those inserted
    /// since ([`Self::insert`]). With the medium, when it is a disc, before them: [`Self::discs`].
    others: Vec<Disc>,
    /// Which of the discs at hand is in drive A.
    in_drive: Option<usize>,
    /// The program running came from the medium: a power on starts it again.
    of_medium: bool,
    audio: Option<AudioConfig>,
    /// Where the machine was ([`Self::keep_past`]).
    #[cfg(feature = "rewind")]
    past: Option<past::Past>,
}

impl Machine {
    /// A machine as `config` says, the M4's SD card in `sd`, switched on.
    pub fn new(config: Config, sd: PathBuf) -> Result<Self, String> {
        let motherboard = config.build(None, &sd)?;
        Ok(Self {
            config,
            sd,
            motherboard,
            monitor: Monitor::default(),
            typist: None,
            seen: waiting::Seen::default(),
            heard: heard::Heard::default(),
            medium: None,
            others: Vec::new(),
            in_drive: None,
            of_medium: false,
            audio: None,
            #[cfg(feature = "rewind")]
            past: None,
        })
    }

    /// Another CPC just bought, as `config` says: no medium, no disc at hand. The picture, the
    /// sound and the mouse stay as they are.
    pub fn start_afresh(&mut self, config: Config) -> Result<(), String> {
        let mut machine = Self::new(config.on_the_host_of(&self.config), self.sd.clone())?;
        machine.set_audio(self.audio);
        #[cfg(feature = "rewind")]
        machine.keep_past(self.past.is_some());
        machine.heard = self.heard.passed_on();
        *self = machine;
        Ok(())
    }

    /// The sound wanted (none: silent).
    pub fn set_audio(&mut self, audio: Option<AudioConfig>) {
        if self.audio != audio {
            self.audio = audio;
            self.motherboard.set_audio_output(audio);
        }
    }

    /// The display of the settings; "ctm" is the colour monitor sold with the machine, so a CM14 on a
    /// CPC+ (which a cartridge makes of any model).
    pub fn display(&self) -> (DisplayMode, Warp) {
        let mut mode = self.config.display().unwrap_or(DisplayMode::RAW);
        if mode == DisplayMode::Crt(CrtProfile::Ctm644) && self.motherboard.model().is_plus() {
            mode = DisplayMode::Crt(CrtProfile::Cm14Krusty);
        }
        (mode, mode.warp(self.config.curvature()))
    }

    /// Apply live settings without disturbing the machine; hardware changes restart it.
    pub fn configure(&mut self, config: Config) -> Result<(), String> {
        config.display()?;
        let precision = config.precision()?;
        if !self.config.requires_restart(&config) {
            if config.mouse != self.config.mouse {
                config.plug_mouse(&mut self.motherboard)?;
            }
            // (the state is the same under each precision: nothing to restart)
            self.motherboard.set_precision(precision);
            self.config = config;
            return Ok(());
        }
        self.keep_drive();
        let old = std::mem::replace(&mut self.config, config);
        if let Err(e) = self.power_on() {
            self.config = old;
            return Err(e);
        }
        Ok(())
    }

    /// Switched off and on, the medium in it started again: a game of several discs from its
    /// first one, whichever is in the drive. The discs keep what the CPC wrote on them.
    pub fn reset(&mut self) -> Result<(), String> {
        self.keep_drive();
        self.power_on().map(drop)
    }

    /// What the app is given: a disc in drive A (DSK, HFE), a tape, a cartridge (the machine
    /// becomes a CPC+), a snapshot, an AMSDOS file (put in memory when the firmware waits for a
    /// key, and run with autorun), a YM song (played), or an archive (zip, 7z, tar.gz) holding one of them: its best
    /// entry, in any folder. The machine restarts with it and, with autorun, starts it. What is
    /// typed for it comes back.
    ///
    /// The other discs of an archive whose first disc is started are at hand for drive A
    /// ([`Self::discs`]): the next discs of a game.
    ///
    /// `games.cro#3`, or `archive.zip#games.cro#3`, is the group 3 of a CRO ([`groups_to_choose`]).
    pub fn load(&mut self, name: &str, bytes: Vec<u8>) -> Result<Option<String>, String> {
        if let (file, Some(group)) = bemu_base::roms::split_cro(name) {
            if let (_, Some(entry)) = bemu_media::disc_image::split_disc_spec(file) {
                let data = open_media::archive_file(&bytes, entry).map_err(|e| format!("{name}: {e}"))?;
                return self.load(&format!("{}#{group}", file_name(entry)), data);
            }
        }
        let entries = open_media::archive_entries(&bytes, &["ym"]);
        let (name, bytes, others) = match entries.first() {
            Some(entry) => {
                let data = open_media::archive_file(&bytes, &entry.path).map_err(|e| format!("{name}: {e}"))?;
                let others = entries[1..]
                    .iter()
                    .filter(|other| entry.kind == Kind::Disc && other.kind == Kind::Disc)
                    .filter_map(|other| {
                        let bytes = open_media::archive_file(&bytes, &other.path).ok()?;
                        Some(Disc::new(file_name(&other.path), bytes))
                    })
                    .collect();
                (file_name(&entry.path), data, others)
            }
            None if is_archive(&bytes) => {
                return Err(format!("{name}: nothing to open in this archive"));
            }
            None => (name.to_owned(), bytes, Vec::new()),
        };
        let name = name.as_str();
        if bemu_firmware::ym::is_ym(name) {
            return self.play_ym(name, &bytes);
        }
        let kind = open_media::classify(name, &bytes).map_err(|why| match why {
            Unknown::Page => format!("{name} is a web page, not a file"),
            Unknown::Unrecognised => {
                format!("{name}: not a disc, a cartridge, a snapshot, a tape or an AMSDOS file")
            }
        })?;
        let kind = match kind {
            Kind::Disc => MediaKind::Disc,
            Kind::Cartridge => MediaKind::Cartridge,
            Kind::Tape => MediaKind::Tape,
            Kind::Snapshot => {
                bemu_snapshot::snapshot::load_sna_bytes(&mut self.motherboard, &bytes)
                    .map_err(|e| format!("{name}: {e}"))?;
                self.typist = None;
                self.of_medium = false;
                return Ok(None);
            }
            Kind::Amsdos => {
                let typed = self.start_program(name, &bytes)?;
                self.of_medium = false;
                return Ok(typed);
            }
            Kind::Script => return Err(format!("{name}: CSL scripts are played by the desktop emulator")),
            Kind::Song => return Err(format!("{name}: only YM songs are played here")),
        };
        // (the discs as the CPC wrote them, should they come back)
        self.keep_drive();
        let old = self.medium.replace(Medium {
            kind,
            name: name.to_owned(),
            given: Some(mark(&bytes)),
            bytes,
        });
        let old_others = std::mem::replace(&mut self.others, others);
        let was_in_drive = self.in_drive.take();
        match self.power_on() {
            Ok(typed) => {
                self.of_medium = true;
                Ok(typed)
            }
            Err(e) => {
                self.medium = old;
                self.others = old_others;
                let _ = self.power_on();
                if let Some(index) = was_in_drive {
                    let _ = self.change_disc(index);
                }
                Err(e)
            }
        }
    }

    /// Whether what a power on starts is a disc: the first of the discs at hand.
    fn starts_a_disc(&self) -> bool {
        self.medium.as_ref().is_some_and(|medium| medium.kind == MediaKind::Disc)
    }

    /// The name and the bytes of the `index`th disc at hand.
    fn disc(&self, index: usize) -> Option<(&str, &[u8])> {
        let medium = self.medium.as_ref().filter(|medium| medium.kind == MediaKind::Disc);
        let mut discs = medium
            .map(|medium| (medium.name.as_str(), medium.bytes.as_slice()))
            .into_iter()
            .chain(self.others.iter().map(|disc| (disc.name.as_str(), disc.bytes.as_slice())));
        discs.nth(index)
    }

    /// The mark of the `index`th disc at hand as it was given.
    fn given(&self, index: usize) -> Option<u64> {
        let first = usize::from(self.starts_a_disc());
        if index < first {
            self.medium.as_ref().and_then(|medium| medium.given)
        } else {
            self.others.get(index - first).and_then(|disc| disc.given)
        }
    }

    fn disc_mut(&mut self, index: usize) -> Option<(&mut String, &mut Vec<u8>)> {
        let first = usize::from(self.starts_a_disc());
        if index < first {
            self.medium.as_mut().map(|medium| (&mut medium.name, &mut medium.bytes))
        } else {
            self.others.get_mut(index - first).map(|disc| (&mut disc.name, &mut disc.bytes))
        }
    }

    /// The disc of drive A, if the CPC wrote on it, kept as it is now among the discs at hand:
    /// what that disc is from now on.
    fn keep_drive(&mut self) {
        let Some(index) = self.in_drive else { return };
        if !self.motherboard.fdc().is_modified(FdcDrive::A) {
            return;
        }
        let Some(written) = self.motherboard.fdc().image(FdcDrive::A).map(|disc| disc.to_bytes()) else {
            return;
        };
        if let Some((name, bytes)) = self.disc_mut(index) {
            *bytes = written;
            if !name.to_ascii_lowercase().ends_with(".dsk") {
                name.push_str(".dsk");
            }
        }
    }

    /// The model that runs, which a cartridge may have chosen, and whether it is played as a console
    /// (a cartridge in a CPC+): its pad, and its pause button.
    pub fn running(&self) -> (CpcModel, bool) {
        let model = self.motherboard.model();
        let cartridge = self.medium.as_ref().is_some_and(|medium| medium.kind == MediaKind::Cartridge);
        (model, model == CpcModel::Gx4000 || model.is_plus() && cartridge)
    }

    /// The discs at hand for drive A: the disc started and the other discs of its archive, then
    /// those inserted since, with the one in the drive marked.
    pub fn discs(&self) -> Discs {
        let discs = (0..)
            .map_while(|index| self.disc(index).map(|(name, _)| (index, name)))
            .map(|(index, name)| DiscAtHand {
                name: name.to_owned(),
                in_drive: self.in_drive == Some(index),
            })
            .collect();
        let fdc = self.motherboard.fdc();
        let two_sides = fdc.image(FdcDrive::A).is_some_and(|disc| disc.is_double_sided());
        let side = two_sides
            .then(|| if fdc.disc_side(FdcDrive::A) == 0 { 'A' } else { 'B' });
        Discs { discs, side }
    }

    /// The `index`th disc at hand put in drive A while the machine runs on, nothing typed: the
    /// next disc a game asks for. The disc taken out keeps what the CPC wrote on it. The name of
    /// the disc now in the drive.
    pub fn change_disc(&mut self, index: usize) -> Result<String, String> {
        let (name, bytes) = self.disc(index).ok_or_else(|| "no such disc at hand".to_owned())?;
        let name = name.to_owned();
        if self.in_drive == Some(index) {
            return Ok(name);
        }
        let disc = bemu_media::disc_image::load_disc_bytes(bytes, &name, None)?;
        self.keep_drive();
        let fdc = self.motherboard.fdc_mut();
        fdc.set_drive_kind(FdcDrive::A, config::DRIVE);
        fdc.insert_image(FdcDrive::A, Some(disc));
        self.in_drive = Some(index);
        Ok(name)
    }

    /// A disc given while the machine runs on: put in drive A with no restart and nothing typed,
    /// and at hand from now on. An archive: all its discs at hand, its first in the drive. A
    /// file given again is the disc at hand, with what the CPC wrote on it; another disc under
    /// the name of one at hand is a new one, its name numbered (`game (2).dsk`). The name of the
    /// disc now in the drive.
    pub fn insert(&mut self, name: &str, bytes: Vec<u8>) -> Result<String, String> {
        let given = discs_of(name, bytes)?;
        for disc in &given {
            bemu_media::disc_image::load_disc_bytes(&disc.bytes, &disc.name, None)?;
        }
        let mut first = None;
        for disc in given {
            let mut disc = disc;
            let wanted = disc.name.clone();
            let index = (2..).find_map(|n| {
                let named = |name: &str| name.eq_ignore_ascii_case(&disc.name);
                let at_hand = (0..).map_while(|index| self.disc(index)).position(|(name, _)| named(name));
                match at_hand {
                    // the file given again (or a disc of a machine saved before the marks were kept)
                    Some(index) if self.given(index).is_none_or(|given| Some(given) == disc.given) => Some(Some(index)),
                    // another disc under that name
                    Some(_) => {
                        disc.name = numbered(&wanted, n);
                        None
                    }
                    None => Some(None),
                }
            });
            let index = index.flatten().unwrap_or_else(|| {
                self.others.push(disc);
                usize::from(self.starts_a_disc()) + self.others.len() - 1
            });
            first.get_or_insert(index);
        }
        self.change_disc(first.expect("discs_of gives a disc"))
    }

    /// The disc of drive A taken out and put back the other side up: its second side is read by a
    /// 3" drive, which has one head, until the disc is turned again or changed. The side now up:
    /// `A` or `B`.
    pub fn turn_disc_over(&mut self) -> Result<char, String> {
        let fdc = self.motherboard.fdc_mut();
        if fdc.image(FdcDrive::A).is_none() {
            return Err("no disc to turn over in drive A".to_owned());
        }
        fdc.set_drive_kind(FdcDrive::A, DriveKind::ThreeInch);
        match fdc.flip_disc(FdcDrive::A) {
            Some(0) => {
                fdc.set_drive_kind(FdcDrive::A, config::DRIVE);
                Ok('A')
            }
            _ => Ok('B'),
        }
    }

    /// An AMSDOS file: the machine restarts (its medium, if any, stays in), and once the firmware
    /// waits for a key the program is put in memory and, with autorun, started (BASIC: `RUN` typed;
    /// a binary: `MC START PROGRAM`).
    fn start_program(&mut self, name: &str, bytes: &[u8]) -> Result<Option<String>, String> {
        let program = amsdos_file::parse(bytes).map_err(|e| format!("{name}: {e}"))?;
        self.power_on_with(false)?;
        program.check(&self.motherboard).map_err(|e| format!("{name}: {e}"))?;
        let run = self.config.autorun;
        let text = if run { program.typed_to_start().unwrap_or_default() } else { "" };
        let typist = autorun::typist(text, &self.motherboard).with_inject(Box::new(move |motherboard| {
            if let Err(error) = program.load(motherboard) {
                eprintln!("load-file: {error}");
            } else if run {
                program.start(motherboard);
            }
        }));
        self.typist = Some(typist);
        Ok(Some(text.to_owned()).filter(|text| !text.is_empty()))
    }

    /// A YM song (see [`bemu_firmware::ym`]): the machine restarts with no medium and plays it.
    fn play_ym(&mut self, name: &str, bytes: &[u8]) -> Result<Option<String>, String> {
        let song = bemu_firmware::ym::YmSong::parse(bytes).map_err(|e| format!("{name}: {e}"))?;
        self.keep_drive();
        let old = self.medium.take();
        let old_others = std::mem::take(&mut self.others);
        let was_in_drive = self.in_drive.take();
        let image = self
            .power_on_with(false)
            .and_then(|_| song.image(&self.motherboard).map_err(|e| format!("{name}: {e}")));
        match image {
            Ok(image) => {
                image.start(&mut self.motherboard);
                self.of_medium = false;
                Ok(None)
            }
            // a song that cannot be played: what was in the machine is in it again
            Err(e) => {
                self.medium = old;
                self.others = old_others;
                let _ = self.power_on();
                if let Some(index) = was_in_drive {
                    let _ = self.change_disc(index);
                }
                Err(e)
            }
        }
    }

    /// The machine built again, the medium inserted and its autorun typed; what is typed.
    fn power_on(&mut self) -> Result<Option<String>, String> {
        self.power_on_with(true)
    }

    /// [`Self::power_on`], the autorun typed only if `autorun` (not for a machine restored).
    fn power_on_with(&mut self, autorun: bool) -> Result<Option<String>, String> {
        let medium = self.medium.clone();
        let cartridge = medium.as_ref().filter(|m| m.kind == MediaKind::Cartridge);
        // a cartridge needs a CPC+
        let model = match (cartridge, self.config.model()?) {
            // (a CRO chooses its machine)
            (Some(medium), model) if !model.is_plus() && !Cro::is_cro(&medium.bytes) => Some(CpcModel::Cpc6128Plus),
            _ => None,
        };
        let mut motherboard = self.config.build(model, &self.sd)?;
        let mut typed = None;
        // without a disc to start, the disc put in the drive by hand stays in it
        let mut in_drive = self.in_drive.filter(|_| !self.starts_a_disc());
        if let Some(index) = in_drive {
            let disc = self.disc(index).and_then(|(name, bytes)| bemu_media::disc_image::load_disc_bytes(bytes, name, None).ok());
            in_drive = disc.as_ref().map(|_| index);
            if disc.is_some() {
                motherboard.fdc_mut().insert_image(FdcDrive::A, disc);
            }
        }
        if let Some(medium) = &medium {
            let name = medium.name.as_str();
            match medium.kind {
                MediaKind::Disc => {
                    let disc = bemu_media::disc_image::load_disc_bytes(&medium.bytes, name, None)?;
                    typed = autorun::disc_command_on(&disc, &motherboard);
                    motherboard.fdc_mut().insert_image(FdcDrive::A, Some(disc));
                    in_drive = Some(0);
                }
                MediaKind::Tape => {
                    let tape = bemu_media::tape::Tape::from_bytes(&medium.bytes).map_err(|e| format!("{name}: {e}"))?;
                    motherboard.insert_tape(Some(tape));
                    typed = Some(autorun::tape_command(motherboard.has_disc_interface()));
                }
                MediaKind::Cartridge => {
                    if Cro::is_cro(&medium.bytes) {
                        let cro = Cro::from_buffer(&medium.bytes).map_err(|e| format!("{name}: {e}"))?;
                        let group = bemu_base::roms::split_cro(name).1;
                        bemu_core::cro::put(&mut motherboard, &cro, group, bemu_core::cro::Machine::Best)?;
                    } else {
                        let cartridge = bemu_chips::asic::Cartridge::from_bytes(&medium.bytes, name, None)?;
                        motherboard.insert_cartridge(Some(cartridge));
                        motherboard.restart();
                    }
                }
                MediaKind::Snapshot => {}
            }
        }
        motherboard.set_audio_output(self.audio);
        let typed = typed.filter(|_| self.config.autorun && autorun);
        // typed as soon as the firmware waits for a key (BASIC's prompt)
        self.typist = typed.as_deref().map(|text| autorun::typist(text, &motherboard));
        self.motherboard = motherboard;
        self.monitor = Monitor::default();
        self.in_drive = in_drive;
        Ok(typed)
    }

    /// The machine saved in `dir` (the app going to the background, which Android may then end):
    /// the settings, the medium and the other discs at hand (each as the CPC wrote it, if it did)
    /// and a snapshot.
    pub fn save_state(&mut self, dir: &Path) -> Result<(), String> {
        std::fs::create_dir_all(dir).map_err(|e| format!("{}: {e}", dir.display()))?;
        // the disc as the CPC wrote it: what it is from now on
        self.keep_drive();
        let sna = bemu_snapshot::snapshot::save_sna_bytes(&self.motherboard)?;
        let state = SavedState {
            config: self.config.clone(),
            medium: self.medium.as_ref().map(|m| (m.name.clone(), kind_name(m.kind).to_owned())),
            discs: self.others.iter().map(|disc| disc.name.clone()).collect(),
            given: std::iter::once(self.medium.as_ref().and_then(|medium| medium.given))
                .chain(self.others.iter().map(|disc| disc.given))
                .collect(),
            in_drive: self.in_drive,
            turned_over: self.motherboard.fdc().disc_side(FdcDrive::A) != 0,
            of_medium: self.of_medium,
            typing: self.typing(),
        };
        let write = |name: &str, bytes: &[u8]| {
            // a state half written is never read
            let path = dir.join(name);
            bemu_base::file::write_whole(&path, bytes)
                .map_err(|e| format!("{}: {e}", path.display()))
        };
        if let Some(medium) = &self.medium {
            write(MEDIUM_FILE, &medium.bytes)?;
        }
        for (index, disc) in self.others.iter().enumerate() {
            write(&disc_file(index), &disc.bytes)?;
        }
        // (the discs of a machine saved before, with more of them)
        let mut stale = self.others.len();
        while std::fs::remove_file(dir.join(disc_file(stale))).is_ok() {
            stale += 1;
        }
        write(SNAPSHOT_FILE, &sna)?;
        write(STATE_FILE, serde_json::to_string(&state).map_err(|e| e.to_string())?.as_bytes())
    }

    /// The machine saved in `dir` by [`Self::save_state`], if it was saved with `config` (other
    /// settings: a new machine instead), restored as it was, without its autorun.
    pub fn restore(config: Config, sd: PathBuf, dir: &Path) -> Option<Self> {
        let state = Self::saved(dir).filter(|state| state.config == config)?;
        Self::restored(state, config, sd, dir)
    }

    /// What `dir` says of the machine saved in it.
    fn saved(dir: &Path) -> Option<SavedState> {
        serde_json::from_slice(&std::fs::read(dir.join(STATE_FILE)).ok()?).ok()
    }

    /// Become the machine saved in `dir`, which had its own model, ROMs and expansions; the
    /// picture, the sound and the mouse stay the host's. This machine is left as it is if it
    /// cannot be.
    ///
    /// With `restart`, this machine's settings instead and the medium started again: its discs as
    /// the CPC wrote them (a machine saved before its autorun was typed starts again too: nothing
    /// was running). Refused when the program saved was not the medium's (a snapshot, an
    /// AMSDOS file, a song): a power on would start something else.
    pub fn load_state(&mut self, dir: &Path, restart: bool) -> Result<(), String> {
        let state = Self::saved(dir).ok_or_else(|| "nothing saved here".to_owned())?;
        let host = self.config.clone();
        let hardware = if restart { host.clone() } else { state.config.clone() };
        let config = hardware.on_the_host_of(&host);
        let start = restart || state.typing;
        if start && !(state.of_medium && state.medium.is_some()) {
            return Err("this program does not start from its medium".to_owned());
        }
        let mut machine = Self::restored(state, config, self.sd.clone(), dir)
            .ok_or_else(|| "the machine saved cannot be read".to_owned())?;
        if start {
            machine.reset()?;
        }
        machine.set_audio(self.audio);
        #[cfg(feature = "rewind")]
        machine.keep_past(self.past.is_some());
        machine.heard = self.heard.passed_on();
        *self = machine;
        Ok(())
    }

    fn restored(state: SavedState, config: Config, sd: PathBuf, dir: &Path) -> Option<Self> {
        let sna = std::fs::read(dir.join(SNAPSHOT_FILE)).ok()?;
        let mut machine = Self::new(config, sd).ok()?;
        machine.of_medium = state.of_medium;
        if let Some((name, kind)) = state.medium {
            machine.medium = Some(Medium {
                kind: kind_of(&kind)?,
                name,
                bytes: std::fs::read(dir.join(MEDIUM_FILE)).ok()?,
                given: state.given.first().copied().flatten(),
            });
        }
        for (index, name) in state.discs.into_iter().enumerate() {
            let bytes = std::fs::read(dir.join(disc_file(index))).ok()?;
            let given = state.given.get(index + 1).copied().flatten();
            machine.others.push(Disc { name, bytes, given });
        }
        machine.in_drive = state.in_drive;
        machine.power_on_with(false).ok()?;
        // the disc that was in the drive, the side up that was
        if let Some(index) = state.in_drive.filter(|&index| machine.in_drive != Some(index)) {
            machine.change_disc(index).ok()?;
        }
        if state.turned_over {
            machine.turn_disc_over().ok()?;
        }
        bemu_snapshot::snapshot::load_sna_bytes(&mut machine.motherboard, &sna).ok()?;
        Some(machine)
    }

    /// Forget the machine saved in `dir` (it could not be restored, or it is outdated).
    pub fn forget_state(dir: &Path) {
        for name in [STATE_FILE, SNAPSHOT_FILE, MEDIUM_FILE] {
            let _ = std::fs::remove_file(dir.join(name));
        }
        let mut disc = 0;
        while std::fs::remove_file(dir.join(disc_file(disc))).is_ok() {
            disc += 1;
        }
    }

    /// Text typed on the keyboard, as `--type` does (CSL escapes: `\(RET)`...).
    pub fn type_text(&mut self, text: &str) {
        let now = self.motherboard.t_state_counter().value() as f64
            / bemu_basic::typist::T_STATES_PER_SECOND as f64;
        self.typist = Some(Typist::new(text, now, self.motherboard.keyboard_layout()));
    }

    /// Whether the device the mouse moves counts moves (a mouse), not points (the gun): the host
    /// may capture its pointer for it.
    pub fn wants_relative_pointer(&self) -> bool {
        self.motherboard.wants_relative_pointer()
    }

    /// Whether something is being typed for the user (the autorun).
    pub fn typing(&self) -> bool {
        self.typist.as_ref().is_some_and(|typist| !typist.is_done())
    }

    /// The keys and the joystick of `input` on the matrix, then what the typist holds.
    fn apply(&mut self, input: &Input) {
        let matrix = self.motherboard.keyboard_mut();
        matrix.release_all();
        for (line, held) in input.keys.iter().enumerate() {
            let held = held.load(Ordering::Relaxed);
            for bit in 0..8 {
                if held & (1 << bit) != 0 {
                    if let Some(key) = key_at(line * 8 + bit) {
                        matrix.set_pressed(key, true);
                    }
                }
            }
        }
        // (the second one is wired to the keys 6, 5, R, T, G and F)
        for (joystick, line) in input.joysticks.iter().zip([9, 6]) {
            let joy = joystick.load(Ordering::Relaxed);
            if joy == 0 {
                continue;
            }
            let axis = |minus: u8, plus: u8| i8::from(joy & plus != 0) - i8::from(joy & minus != 0);
            JoystickState {
                x: axis(JOY_LEFT, JOY_RIGHT),
                y: axis(JOY_UP, JOY_DOWN),
                fire: [joy & JOY_FIRE1 != 0, joy & JOY_FIRE2 != 0, false],
            }
            .apply_to_matrix(self.motherboard.keyboard_mut(), line);
        }
        self.motherboard.pointer(&input.take_mouse());
        if let Some(typist) = &mut self.typist {
            typist.update(&mut self.motherboard);
            if typist.is_done() {
                self.typist = None;
            }
        }
    }

    /// One frame of the machine, `input` held: its picture (none when the CRTC made none).
    pub fn run_frame(&mut self, input: &Input) -> Option<RgbImage> {
        self.apply(input);
        #[cfg(feature = "rewind")]
        self.before_running();
        let picture = crate::frame::run_frame(&mut self.motherboard, &mut self.monitor, None, None, 2 * FRAME_T_STATES);
        #[cfg(feature = "rewind")]
        self.after_running();
        picture
    }

    /// One frame nobody sees: no pixels are generated (the sync, the sound and the interrupts go on).
    /// A light gun plugged sees the screen, so its frames are drawn all the same.
    pub fn run_frame_hidden(&mut self, input: &Input) {
        if !crate::frame::can_run_unseen(&self.motherboard) {
            self.run_frame(input);
            return;
        }
        self.apply(input);
        #[cfg(feature = "rewind")]
        self.before_running();
        crate::frame::run_hidden(&mut self.motherboard, &mut self.monitor);
        #[cfg(feature = "rewind")]
        self.after_running();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(feature = "rewind")]
    #[test]
    fn a_player_goes_back() {
        let mut machine = Machine::new(Config::default(), sd()).unwrap();
        machine.keep_past(true);
        let input = Input::default();
        for _ in 0..100 {
            machine.run_frame(&input);
        }
        // (RAM nothing uses)
        let value = |machine: &Machine| machine.motherboard.read_byte(0x9000);
        for n in 0..200u8 {
            machine.motherboard.write_byte(0x9000, n);
            machine.run_frame(&input);
        }
        let now = (machine.motherboard.t_state_counter().value(), machine.motherboard.ram_dump());
        assert!(machine.past() > 5.0, "{}", machine.past());
        assert!(machine.go_back(2.0).unwrap().is_some());
        let then = value(&machine);
        assert!((95..=102).contains(&then), "{then}");
        // what came after is still there, to the instruction
        machine.go_back(0.0).unwrap();
        assert!(now == (machine.motherboard.t_state_counter().value(), machine.motherboard.ram_dump()));
        // played on from a time of the past, it is not any more: another future is
        machine.go_back(2.0).unwrap();
        for _ in 0..30 {
            machine.run_frame(&input);
        }
        machine.go_back(0.0).unwrap();
        assert_eq!(value(&machine), then);
        machine.go_back(1.6).unwrap();
        assert!((then - 55..then).contains(&value(&machine)), "{}", value(&machine));
    }

    /// What the player held is in the past: a replay goes where the machine went.
    #[cfg(feature = "rewind")]
    #[test]
    fn the_keys_held_are_in_the_past() {
        let mut machine = Machine::new(Config::default(), sd()).unwrap();
        machine.keep_past(true);
        let input = Input::default();
        for frame in 0..200 {
            input.key(69, frame / 7 % 2 == 1);
            machine.run_frame(&input);
        }
        let now = machine.motherboard.ram_dump();
        machine.go_back(1.5).unwrap();
        assert!(now != machine.motherboard.ram_dump());
        machine.go_back(0.0).unwrap();
        assert!(now == machine.motherboard.ram_dump());
    }

    #[cfg(feature = "rewind")]
    #[test]
    fn another_program_has_no_past() {
        let mut machine = Machine::new(Config::default(), sd()).unwrap();
        machine.keep_past(true);
        let input = Input::default();
        for _ in 0..100 {
            machine.run_frame_hidden(&input);
        }
        assert!(machine.past() > 1.5);
        machine.reset().unwrap();
        machine.run_frame(&input);
        assert!(machine.past() < 0.1);
        machine.start_afresh(Config::default()).unwrap();
        assert!(machine.past() == 0.0 && machine.go_back(1.0).is_err());
        machine.load("game.dsk", game_disc()).unwrap();
        machine.run_frame(&input);
        // (the autorun is being typed)
        assert_eq!(machine.past(), 0.0);
        machine.keep_past(false);
        assert!(machine.go_back(1.0).is_err());
    }

    fn sd() -> PathBuf {
        let dir = std::env::temp_dir().join(format!("bemu-machine-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    /// A data disc with GAME.BIN: LD A,&42 : LD (&9000),A : DI : JR $.
    pub(super) fn game_disc() -> Vec<u8> {
        use cpclib_amsdos::{AmsdosAddBehavior, AmsdosFile, AmsdosFileName, AmsdosManagerMut};
        let mut disc = cpclib_disc::builder::single_head_data_dsk();
        let name = AmsdosFileName::try_from("GAME.BIN").unwrap();
        let code = [0x3e, 0x42, 0x32, 0x00, 0x90, 0xf3, 0x18, 0xfe];
        let file = AmsdosFile::binary_file_from_buffer(&name, 0x4000, 0x4000, &code).unwrap();
        AmsdosManagerMut::new_from_disc(&mut disc, cpclib_disc::edsk::Head::A)
            .add_file(&file, None, false, false, AmsdosAddBehavior::FailIfPresent)
            .unwrap();
        let mut bytes = Vec::new();
        disc.to_buffer(&mut bytes);
        bytes
    }

    #[test]
    fn a_disc_given_starts_by_itself() {
        let mut machine = Machine::new(Config::default(), sd()).unwrap();
        let typed = machine.load("game.dsk", game_disc()).unwrap();
        assert_eq!(typed.as_deref(), Some("RUN\"GAME.BIN\\(RET)"));
        let input = Input::default();
        let mut frames = 0;
        while machine.motherboard.t_state_counter().value() < 10 * 4_000_000 {
            if machine.run_frame(&input).is_some() {
                frames += 1;
            }
        }
        assert!(frames > 400, "{frames} frames");
        assert!(!machine.typing());
        assert_eq!(machine.motherboard.read_bank_byte(2, 0x1000), Some(0x42), "GAME.BIN ran");
    }

    #[test]
    fn the_setting_plugs_the_mouse_the_host_moves() {
        use bemu_core::mice::{AmxMouse, Gunstick, KempstonMouse};
        let config = Config { mouse: "kempston".into(), ..Config::default() };
        let mut machine = Machine::new(config.clone(), sd()).unwrap();
        assert!(machine.wants_relative_pointer(), "a mouse counts moves");
        let input = Input::default();
        input.mouse_moved(10.0 / 384.0, 0.0);
        input.mouse_at(None, [true, false, false]);
        machine.run_frame(&input);
        let kempston = |machine: &Machine| {
            let port = machine.motherboard.expansion_port().unwrap();
            let mouse = port.device::<KempstonMouse>().unwrap();
            (mouse.x(), mouse.buttons())
        };
        assert_eq!(kempston(&machine), (10, 0xfe), "10 mode 1 pixels, the left button held");
        machine.run_frame(&input);
        assert_eq!(kempston(&machine).0, 10, "a move is taken once");

        // a tap on the touch screen: the picture drawn at (100, 0), 768 pixels wide
        input.set_placed(Some([100.0, 0.0, 768.0, 544.0]));
        input.touch((300.0, 100.0), (20.0, 0.0), true);
        machine.run_frame(&input);
        assert_eq!(kempston(&machine), (20, 0xfe), "10 more pixels, the tap a click");
        machine.run_frame(&input);
        assert_eq!(kempston(&machine), (20, 0xff), "clicked once");

        // another device without a restart, then none
        machine.configure(Config { mouse: "gunstick".into(), ..config.clone() }).unwrap();
        assert!(!machine.motherboard.has_expansion::<KempstonMouse>());
        assert!(machine.motherboard.has_joystick_port::<Gunstick>());
        assert!(!machine.wants_relative_pointer(), "the gun points");
        machine.configure(Config { mouse: "amx".into(), ..config.clone() }).unwrap();
        assert!(machine.motherboard.has_joystick_port::<AmxMouse>());
        machine.configure(Config::default()).unwrap();
        assert!(machine.motherboard.joystick_port().is_none());
        assert!(machine.configure(Config { mouse: "trackball".into(), ..config }).is_err());
    }

    #[test]
    fn the_touch_keys_and_joystick_reach_the_matrix() {
        let mut machine = Machine::new(Config::default(), sd()).unwrap();
        let input = Input::default();
        // A: line 8, bit 5
        input.key(8 * 8 + 5, true);
        input.joystick(0, JOY_UP | JOY_FIRE1);
        input.joystick(1, JOY_LEFT | JOY_FIRE2);
        input.joystick(2, JOY_DOWN);
        machine.apply(&input);
        let matrix = machine.motherboard.keyboard_mut();
        assert!(matrix.is_pressed(bemu_input::keyboard::CpcKey::A));
        assert!(matrix.is_pressed(bemu_input::keyboard::CpcKey::Joy0Up));
        assert!(matrix.is_pressed(bemu_input::keyboard::CpcKey::Joy0Fire1));
        assert!(matrix.is_pressed(bemu_input::keyboard::CpcKey::Joy1Left));
        assert!(matrix.is_pressed(bemu_input::keyboard::CpcKey::Joy1Fire2));
        assert!(!matrix.is_pressed(bemu_input::keyboard::CpcKey::Joy0Down));
        assert!(!matrix.is_pressed(bemu_input::keyboard::CpcKey::Joy1Down));
        assert_eq!(input.keys_held(), 1, "a joystick is no key heard");
        input.key(8 * 8 + 5, false);
        input.joystick(0, 0);
        input.joystick(1, 0);
        machine.apply(&input);
        let matrix = machine.motherboard.keyboard_mut();
        assert!(!matrix.is_pressed(bemu_input::keyboard::CpcKey::A));
        assert!(!matrix.is_pressed(bemu_input::keyboard::CpcKey::Joy0Up));
        assert!(!matrix.is_pressed(bemu_input::keyboard::CpcKey::Joy1Left));
    }

    #[test]
    fn live_settings_preserve_machine_and_failed_changes_do_not_reset_it() {
        let mut machine = Machine::new(Config::default(), sd()).unwrap();
        machine.load("game.dsk", game_disc()).unwrap();
        machine.run_frame(&Input::default());
        machine.motherboard.write_bank_byte(1, 0x123, 0x99);
        let ticks = machine.motherboard.t_state_counter().value();
        let pc = machine.motherboard.pc();
        assert!(machine.typing());
        let live = Config {
            display: "raw".to_owned(),
            curvature: 0.0,
            autorun: false,
            audio: false,
            ..machine.config.clone()
        };
        machine.configure(live.clone()).unwrap();
        assert_eq!(machine.config, live);
        assert!(machine.display().0.is_raw());
        assert_eq!(machine.motherboard.t_state_counter().value(), ticks);
        assert_eq!(machine.motherboard.pc(), pc);
        assert_eq!(machine.motherboard.read_bank_byte(1, 0x123), Some(0x99));
        assert!(machine.typing());
        assert!(machine.motherboard.fdc().image(FdcDrive::A).is_some());

        let invalid_display = Config { display: "invalid".to_owned(), ..live.clone() };
        assert!(machine.configure(invalid_display).is_err());
        // a flat panel's monitor is not this machine's
        let panel = Config { display: "lcd".to_owned(), ..live.clone() };
        assert!(machine.configure(panel).is_err());
        let invalid_hardware = Config { model: "invalid".to_owned(), ..live.clone() };
        assert!(machine.configure(invalid_hardware).is_err());
        assert_eq!(machine.config, live);
        assert_eq!(machine.motherboard.t_state_counter().value(), ticks);
        assert_eq!(machine.motherboard.pc(), pc);
        assert_eq!(machine.motherboard.read_bank_byte(1, 0x123), Some(0x99));
        assert!(machine.typing());
    }

    #[cfg(feature = "ext-m4")]
    #[test]
    fn hardware_settings_restart_the_machine() {
        // RulezCharge off (the default): its ROM comes with the M4's WiFi only
        let mut machine = Machine::new(Config { m4: true, ..Config::default() }, sd()).unwrap();
        machine.run_frame(&Input::default());
        machine.motherboard.write_bank_byte(1, 0x123, 0x99);
        let changed = Config { m4: false, ..machine.config.clone() };
        machine.configure(changed).unwrap();
        assert!(!machine.motherboard.has_expansion::<bemu_ext_m4::m4::M4Board>());
        assert_ne!(machine.motherboard.read_bank_byte(1, 0x123), Some(0x99));
    }

    #[test]
    fn a_machine_saved_comes_back_as_it_was() {
        let dir = sd().join("state");
        Machine::forget_state(&dir);
        let mut machine = Machine::new(Config::default(), sd()).unwrap();
        machine.load("game.dsk", game_disc()).unwrap();
        let input = Input::default();
        while machine.motherboard.t_state_counter().value() < 7 * 4_000_000 {
            machine.run_frame(&input);
        }
        assert_eq!(machine.motherboard.read_bank_byte(2, 0x1000), Some(0x42), "GAME.BIN ran");
        // the RAM and the CPU as they are, and a sector "written"
        machine.motherboard.write_bank_byte(1, 0x0123, 0x99);
        let pc = machine.motherboard.pc();
        machine.save_state(&dir).unwrap();

        let restored = Machine::restore(Config::default(), sd(), &dir).expect("restored");
        assert_eq!(restored.motherboard.read_bank_byte(2, 0x1000), Some(0x42));
        assert_eq!(restored.motherboard.read_bank_byte(1, 0x0123), Some(0x99));
        assert_eq!(restored.motherboard.pc(), pc);
        assert!(restored.motherboard.fdc().image(FdcDrive::A).is_some(), "the disc is back in");
        assert!(restored.typist.is_none(), "no autorun for a machine restored");
        // other settings: not this machine
        let other = Config { model: "464".to_owned(), ..Config::default() };
        assert!(Machine::restore(other, sd(), &dir).is_none());
        Machine::forget_state(&dir);
        assert!(Machine::restore(Config::default(), sd(), &dir).is_none());
    }

    /// Saved in the middle of a load, the machine goes on as the one that was not.
    fn goes_on_as_if_never_saved(machine: &mut Machine, name: &str) -> Machine {
        let dir = sd().join(name);
        Machine::forget_state(&dir);
        machine.save_state(&dir).unwrap();
        let mut loaded = Machine::new(Config::default(), sd()).unwrap();
        loaded.load_state(&dir, false).unwrap();
        let input = Input::default();
        for _ in 0..500 {
            machine.run_frame_hidden(&input);
            loaded.run_frame_hidden(&input);
        }
        assert_eq!(loaded.motherboard.pc(), machine.motherboard.pc());
        for bank in 0..4 {
            let differs = (0..0x4000).find(|&at| loaded.motherboard.read_bank_byte(bank, at) != machine.motherboard.read_bank_byte(bank, at));
            assert_eq!(differs, None, "bank {bank}");
        }
        loaded
    }

    #[test]
    fn a_machine_saved_while_its_disc_is_read_goes_on() {
        let mut machine = Machine::new(Config::default(), sd()).unwrap();
        machine.load("game.dsk", game_disc()).unwrap();
        let input = Input::default();
        let reading = (0..500).any(|_| {
            machine.run_frame_hidden(&input);
            !machine.typing() && machine.motherboard.fdc().motor() && machine.motherboard.fdc().phase_name() == "execution"
        });
        assert!(reading, "the disc is read");
        assert_ne!(machine.motherboard.read_bank_byte(2, 0x1000), Some(0x42), "not loaded yet");
        let loaded = goes_on_as_if_never_saved(&mut machine, "state-reading");
        assert_eq!(loaded.motherboard.read_bank_byte(2, 0x1000), Some(0x42), "GAME.BIN ran");
    }

    #[test]
    fn a_machine_saved_while_its_tape_plays_goes_on() {
        let data: Vec<u8> = (0..4000u32).map(|i| (i * 7) as u8 | 1).collect();
        let tape = bemu_media::tape::cdt_of_binary("GAME", 0x4000, 0x4000, &data, 2000);
        let mut machine = Machine::new(Config::default(), sd()).unwrap();
        machine.load("game.cdt", tape).unwrap();
        let input = Input::default();
        let last = |machine: &Machine| machine.motherboard.read_bank_byte(1, 3999) == Some(data[3999]);
        let begun = (0..4000).any(|_| {
            machine.run_frame_hidden(&input);
            machine.motherboard.read_bank_byte(1, 1000) == Some(data[1000])
        });
        assert!(begun && !last(&machine), "half loaded");
        let loaded = goes_on_as_if_never_saved(&mut machine, "state-tape");
        assert!(loaded.motherboard.tape_deck().unwrap().position_seconds() > 1.0);
        // (the head moved on: the rest is read)
        let mut loaded = loaded;
        assert!((0..3000).any(|_| { loaded.run_frame_hidden(&input); last(&loaded) }), "the whole tape is read");
    }

    #[test]
    fn a_program_saved_comes_back_on_its_own_machine_or_starts_again_with_its_disc_as_written() {
        let dir = sd().join("state-slot");
        Machine::forget_state(&dir);
        let old = Config { model: "664".to_owned(), ..Config::default() };
        let mut machine = Machine::new(old, sd()).unwrap();
        machine.load("game.dsk", game_disc()).unwrap();
        // left before its autorun: nothing runs yet, it is started
        machine.save_state(&dir).unwrap();
        let mut other = Machine::new(Config { display: "gt65".to_owned(), ..Config::default() }, sd()).unwrap();
        other.load_state(&dir, false).unwrap();
        assert!(other.typing(), "started");
        assert_eq!(other.config.model, "664");

        run_seconds(&mut machine, 7);
        save(&mut machine, b"SAVED");
        machine.motherboard.write_bank_byte(1, 0x0123, 0x99);
        machine.save_state(&dir).unwrap();
        let mut other = Machine::new(Config { display: "gt65".to_owned(), ..Config::default() }, sd()).unwrap();
        other.load_state(&dir, false).unwrap();
        assert_eq!(other.motherboard.model(), CpcModel::Cpc664, "its machine");
        assert_eq!(other.config.display, "gt65", "this host's monitor");
        assert_eq!(other.motherboard.read_bank_byte(1, 0x0123), Some(0x99));
        assert!(!other.typing());

        // started again: the settings of now, the disc as the game wrote it
        let mut again = Machine::new(Config::default(), sd()).unwrap();
        again.load_state(&dir, true).unwrap();
        assert_eq!(again.motherboard.model(), CpcModel::Cpc6128);
        assert!(again.typing(), "its autorun");
        assert_eq!(saved(&again), *b"SAVED");

        // a snapshot is not what a power on starts
        let sna = bemu_snapshot::snapshot::save_sna_bytes(&again.motherboard).unwrap();
        again.load("game.sna", sna).unwrap();
        again.save_state(&dir).unwrap();
        assert!(other.load_state(&dir, true).is_err());
        assert!(other.load_state(&dir, false).is_ok());
        // another CPC: nothing of the program stays
        let mut bare = Machine::new(Config::default(), sd()).unwrap();
        bare.load("game.dsk", game_disc()).unwrap();
        bare.start_afresh(Config { model: "464".to_owned(), ..Config::default() }).unwrap();
        assert_eq!(bare.motherboard.model(), CpcModel::Cpc464);
        assert!(bare.discs().discs.is_empty() && !bare.typing());
        // nothing there: the machine is left as it is
        Machine::forget_state(&dir);
        assert!(other.load_state(&dir, false).is_err());
        assert!(other.motherboard.fdc().image(FdcDrive::A).is_some());
    }

    #[test]
    fn a_cartridge_switches_to_a_cpc_plus_and_bad_files_are_refused() {
        let mut machine = Machine::new(Config::default(), sd()).unwrap();
        assert!(machine.load("notes.txt", b"hello".to_vec()).is_err());
        assert!(machine.load("broken.dsk", b"MV - CPC garbage".to_vec()).is_err());
        assert!(!machine.motherboard.model().is_plus(), "the machine as it was");
        assert_eq!(machine.running(), (CpcModel::Cpc6128, false));
        // a cartridge of one bank
        let mut cpr = b"RIFF\x0c\x40\0\0AMS!cb00\0\x40\0\0".to_vec();
        cpr.resize(20 + 0x4000, 0);
        machine.load("game.cpr", cpr).unwrap();
        assert_eq!(machine.running(), (CpcModel::Cpc6128Plus, true), "played as on a GX4000");
    }

    /// "ctm" is the monitor sold with the machine.
    #[test]
    fn a_cpc_plus_has_its_own_monitor() {
        let shown = |model: &str, display: &str| {
            let config = Config { model: model.to_owned(), display: display.to_owned(), ..Config::default() };
            Machine::new(config, sd()).unwrap().display().0
        };
        assert_eq!(shown("6128", "ctm"), DisplayMode::Crt(CrtProfile::Ctm644));
        assert_eq!(shown("6128plus", "ctm"), DisplayMode::Crt(CrtProfile::Cm14Krusty));
        assert_eq!(shown("6128plus", "raw"), DisplayMode::RAW);
        assert_eq!(shown("6128plus", "gt65"), DisplayMode::Crt(CrtProfile::Gt65));
    }

    fn zip(files: &[(&str, &[u8])]) -> Vec<u8> {
        use std::io::Write;
        let mut writer = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
        for (name, data) in files {
            writer.start_file(*name, zip::write::SimpleFileOptions::default()).unwrap();
            writer.write_all(data).unwrap();
        }
        writer.finish().unwrap().into_inner()
    }

    /// An AMSDOS file: a binary (`kind_byte` 2) or BASIC (0), header and checksum included.
    fn amsdos(kind_byte: u8, load: u16, exec: u16, data: &[u8]) -> Vec<u8> {
        let mut header = vec![0u8; 128];
        header[1..9].copy_from_slice(b"TEST    ");
        header[9..12].copy_from_slice(b"BIN");
        header[18] = kind_byte;
        header[21..23].copy_from_slice(&load.to_le_bytes());
        header[24..26].copy_from_slice(&(data.len() as u16).to_le_bytes());
        header[26..28].copy_from_slice(&exec.to_le_bytes());
        header[64..66].copy_from_slice(&(data.len() as u16).to_le_bytes());
        let sum: u16 = header[..67].iter().map(|&b| u16::from(b)).sum();
        header[67..69].copy_from_slice(&sum.to_le_bytes());
        header.extend_from_slice(data);
        header
    }

    fn run_seconds(machine: &mut Machine, seconds: usize) {
        let input = Input::default();
        while machine.motherboard.t_state_counter().value() < seconds * 4_000_000 {
            machine.run_frame(&input);
        }
    }

    #[test]
    fn a_zip_opens_its_disc_in_any_folder() {
        let mut machine = Machine::new(Config::default(), sd()).unwrap();
        let archive = zip(&[("readme.txt", b"hi"), ("games/deep/game.dsk", &game_disc())]);
        let typed = machine.load("pack.zip", archive).unwrap();
        assert_eq!(typed.as_deref(), Some("RUN\"GAME.BIN\\(RET)"));
        assert!(machine.motherboard.fdc().image(FdcDrive::A).is_some());
        run_seconds(&mut machine, 10);
        assert_eq!(machine.motherboard.read_bank_byte(2, 0x1000), Some(0x42), "GAME.BIN ran");
        assert!(machine.load("empty.zip", zip(&[("readme.txt", b"hi")])).is_err());
    }

    /// A blank data disc: the second disc of a game.
    fn data_disc() -> Vec<u8> {
        let mut bytes = Vec::new();
        cpclib_disc::builder::single_head_data_dsk().to_buffer(&mut bytes);
        bytes
    }

    /// The first bytes of a sector of the disc in drive A (track 30, a game's saved position).
    fn saved(machine: &Machine) -> Vec<u8> {
        let disc = machine.motherboard.fdc().image(FdcDrive::A).expect("a disc in drive A");
        disc.track(0, 30).unwrap().sectors[0].data[..5].to_vec()
    }

    fn save(machine: &mut Machine, what: &[u8; 5]) {
        let written = machine.motherboard.fdc_mut().edit_image(FdcDrive::A, |disc| disc.write_sector_bytes(0, 30, 0, 0, 0, what));
        written.unwrap().unwrap();
    }

    fn names(machine: &Machine) -> Vec<(String, bool)> {
        machine.discs().discs.into_iter().map(|disc| (disc.name, disc.in_drive)).collect()
    }

    #[test]
    fn the_discs_of_an_archive_are_changed_without_a_restart() {
        let mut machine = Machine::new(Config::default(), sd()).unwrap();
        let archive = zip(&[("Game (disc 1).dsk", &game_disc()), ("readme.txt", b"hi"), ("Game (disc 2).dsk", &data_disc())]);
        let typed = machine.load("game.zip", archive).unwrap();
        assert_eq!(typed.as_deref(), Some("RUN\"GAME.BIN\\(RET)"));
        assert_eq!(names(&machine), [("Game (disc 1).dsk".to_owned(), true), ("Game (disc 2).dsk".to_owned(), false)]);
        assert_eq!(machine.discs().side, None, "a disc of one side is not turned over");
        run_seconds(&mut machine, 10);
        assert_eq!(machine.motherboard.read_bank_byte(2, 0x1000), Some(0x42), "GAME.BIN ran");

        // the second disc: the game runs on
        let swaps = machine.motherboard.fdc().disc_swaps();
        assert_eq!(machine.change_disc(1).as_deref(), Ok("Game (disc 2).dsk"));
        assert_eq!(machine.motherboard.read_bank_byte(2, 0x1000), Some(0x42), "no restart");
        assert!(machine.typist.is_none(), "nothing typed");
        assert_eq!(machine.motherboard.fdc().disc_swaps(), swaps + 1, "the drive saw its disc change");
        assert_eq!(names(&machine), [("Game (disc 1).dsk".to_owned(), false), ("Game (disc 2).dsk".to_owned(), true)]);
        assert_eq!(saved(&machine), [0xe5; 5], "the blank disc");
        // the same again changes nothing; a disc that is not there is refused
        assert!(machine.change_disc(1).is_ok());
        assert_eq!(machine.motherboard.fdc().disc_swaps(), swaps + 1);
        assert!(machine.change_disc(2).is_err());

        // what the game writes on a disc stays on it when it is taken out
        save(&mut machine, b"SAVED");
        machine.change_disc(0).unwrap();
        assert_eq!(saved(&machine), [0xe5; 5], "the first disc");
        machine.change_disc(1).unwrap();
        assert_eq!(saved(&machine), b"SAVED");

        // a reset starts the game again from its first disc, the second still at hand as written
        machine.reset().unwrap();
        assert_eq!(names(&machine), [("Game (disc 1).dsk".to_owned(), true), ("Game (disc 2).dsk".to_owned(), false)]);
        assert!(machine.typist.is_some(), "the first disc is started");
        machine.change_disc(1).unwrap();
        assert_eq!(saved(&machine), b"SAVED");

        // another file opened: its discs, not these
        machine.load("game.dsk", game_disc()).unwrap();
        assert_eq!(names(&machine), [("game.dsk".to_owned(), true)]);
    }

    #[test]
    fn a_disc_is_inserted_in_a_running_machine() {
        let mut machine = Machine::new(Config::default(), sd()).unwrap();
        // in a machine with nothing in it
        assert_eq!(machine.discs(), Discs::default());
        assert_eq!(machine.insert("saves.dsk", data_disc()).as_deref(), Ok("saves.dsk"));
        assert_eq!(names(&machine), [("saves.dsk".to_owned(), true)]);
        assert!(machine.typist.is_none(), "nothing typed");
        // (a reset leaves in the drive the disc put there by hand)
        save(&mut machine, b"SAVED");
        machine.reset().unwrap();
        assert_eq!(names(&machine), [("saves.dsk".to_owned(), true)]);
        assert_eq!(saved(&machine), b"SAVED");
        assert!(machine.typist.is_none());

        // beside a game
        machine.load("game.dsk", game_disc()).unwrap();
        run_seconds(&mut machine, 10);
        assert_eq!(machine.motherboard.read_bank_byte(2, 0x1000), Some(0x42), "GAME.BIN ran");
        assert_eq!(machine.insert("disc2.dsk", data_disc()).as_deref(), Ok("disc2.dsk"));
        assert_eq!(machine.motherboard.read_bank_byte(2, 0x1000), Some(0x42), "no restart");
        assert_eq!(names(&machine), [("game.dsk".to_owned(), false), ("disc2.dsk".to_owned(), true)]);
        // the discs of an archive: all at hand, the first in the drive; a name at hand is that disc
        save(&mut machine, b"SAVED");
        let archive = zip(&[("disc3.dsk", &data_disc()), ("DISC2.DSK", &data_disc())]);
        assert_eq!(machine.insert("more.zip", archive).as_deref(), Ok("disc2.dsk"));
        machine.change_disc(2).unwrap();
        assert_eq!(
            names(&machine),
            [("game.dsk".to_owned(), false), ("disc2.dsk".to_owned(), false), ("disc3.dsk".to_owned(), true)]
        );
        machine.change_disc(1).unwrap();
        assert_eq!(saved(&machine), b"SAVED", "the disc at hand, not the file given again");
        // another disc under the name of one at hand is not that one: at hand too, its name numbered
        assert_eq!(machine.insert("Disc2.dsk", game_disc()).as_deref(), Ok("Disc2 (2).dsk"));
        assert_eq!(names(&machine).last(), Some(&("Disc2 (2).dsk".to_owned(), true)));
        assert_eq!(machine.insert("disc2.dsk", game_disc()).as_deref(), Ok("Disc2 (2).dsk"), "given again");
        assert_eq!(machine.insert("DISC2.DSK", data_disc()).as_deref(), Ok("disc2.dsk"));
        assert_eq!(saved(&machine), b"SAVED");
        assert_eq!(names(&machine).len(), 4);

        // only discs go in the drive of a running machine
        let before = names(&machine);
        assert!(machine.insert("notes.txt", b"hello".to_vec()).is_err());
        assert!(machine.insert("broken.dsk", b"MV - CPC garbage".to_vec()).is_err());
        assert!(machine.insert("empty.zip", zip(&[("readme.txt", b"hi")])).is_err());
        assert_eq!(names(&machine), before);
        assert_eq!(machine.motherboard.read_bank_byte(2, 0x1000), Some(0x42), "still running");
    }

    #[test]
    fn a_disc_of_two_sides_is_turned_over() {
        let mut bytes = Vec::new();
        cpclib_disc::builder::double_head_data42_dsk().to_buffer(&mut bytes);
        let mut machine = Machine::new(Config::default(), sd()).unwrap();
        assert!(machine.turn_disc_over().is_err(), "no disc");
        machine.insert("two.dsk", bytes).unwrap();
        assert_eq!(machine.discs().side, Some('A'));
        assert_eq!(machine.turn_disc_over(), Ok('B'));
        assert_eq!(machine.discs().side, Some('B'));
        // (its second side is the one a 3" drive reads, saved and restored so)
        let dir = sd().join("state-side");
        machine.save_state(&dir).unwrap();
        assert_eq!(Machine::restore(Config::default(), sd(), &dir).unwrap().discs().side, Some('B'));
        Machine::forget_state(&dir);
        assert_eq!(machine.turn_disc_over(), Ok('A'));
        assert_eq!(machine.motherboard.fdc().drive_kind(FdcDrive::A), config::DRIVE, "both its sides read");
    }

    #[test]
    fn a_machine_saved_comes_back_with_its_discs() {
        let dir = sd().join("state-discs");
        Machine::forget_state(&dir);
        let mut machine = Machine::new(Config::default(), sd()).unwrap();
        let archive = zip(&[("disc1.dsk", &game_disc()), ("disc2.dsk", &data_disc()), ("disc3.dsk", &data_disc())]);
        machine.load("game.zip", archive).unwrap();
        run_seconds(&mut machine, 7);
        machine.change_disc(2).unwrap();
        save(&mut machine, b"SAVED");
        machine.save_state(&dir).unwrap();

        let mut restored = Machine::restore(Config::default(), sd(), &dir).expect("restored");
        let discs = [("disc1.dsk".to_owned(), false), ("disc2.dsk".to_owned(), false), ("disc3.dsk".to_owned(), true)];
        assert_eq!(names(&restored), discs);
        assert_eq!(saved(&restored), b"SAVED", "the third disc is in the drive, as written");
        assert_eq!(restored.motherboard.read_bank_byte(2, 0x1000), Some(0x42));
        restored.change_disc(1).unwrap();
        assert_eq!(saved(&restored), [0xe5; 5]);

        // saved again with fewer discs: the files of the others go
        restored.load("game.dsk", game_disc()).unwrap();
        restored.save_state(&dir).unwrap();
        assert!(!dir.join(disc_file(0)).exists());
        let again = Machine::restore(Config::default(), sd(), &dir).expect("restored");
        assert_eq!(names(&again), [("game.dsk".to_owned(), true)]);
        Machine::forget_state(&dir);
    }

    /// A YM3 of 100 frames, register by register: R0 &40 (&20 on the CPC), R8 volume 15.
    fn ym() -> Vec<u8> {
        let mut registers = [0u8; 14];
        registers[0] = 0x40;
        registers[8] = 15;
        registers[13] = 0xff;
        let mut ym = b"YM3!".to_vec();
        for value in registers {
            ym.extend([value; 100]);
        }
        ym
    }

    /// A YM song is played by bemu's player, alone or in an archive.
    #[test]
    fn a_ym_song_is_played() {
        for (name, bytes) in [("tune.ym", ym()), ("tunes.zip", zip(&[("music/TUNE.YM", &ym())]))] {
            let mut machine = Machine::new(Config::default(), sd()).unwrap();
            assert_eq!(machine.load(name, bytes).unwrap(), None, "{name}");
            run_seconds(&mut machine, 1);
            let psg = machine.motherboard.psg();
            assert_eq!((psg.register(0), psg.register(8)), (0x20, 15), "{name}");
        }
        let mut machine = Machine::new(Config::default(), sd()).unwrap();
        assert!(machine.load("broken.ym", b"YM9!".to_vec()).is_err());

        // a song that cannot be played leaves the discs of a game where they were
        let archive = zip(&[("Game (disc 1).dsk", &game_disc()), ("Game (disc 2).dsk", &data_disc())]);
        machine.load("game.zip", archive).unwrap();
        machine.change_disc(1).unwrap();
        let before = names(&machine);
        let error = machine.load("empty.ym", b"YM3!".to_vec()).unwrap_err();
        assert!(error.contains("empty.ym"), "{error}");
        assert_eq!(names(&machine), before);
        assert!(machine.motherboard.fdc().image(FdcDrive::A).is_some());
    }

    #[test]
    fn a_web_page_is_refused() {
        let mut machine = Machine::new(Config::default(), sd()).unwrap();
        let error = machine.load("game.dsk", b"<!DOCTYPE html><html></html>".to_vec()).unwrap_err();
        assert!(error.contains("web page"), "{error}");
    }

    #[test]
    fn an_amsdos_binary_is_started_at_its_prompt() {
        let code = [0x3e, 0x42, 0x32, 0x00, 0x90, 0xf3, 0x18, 0xfe];
        let file = amsdos(2, 0x4000, 0x4000, &code);
        let mut machine = Machine::new(Config::default(), sd()).unwrap();
        assert_eq!(machine.load("game.bin", file.clone()).unwrap(), None);
        run_seconds(&mut machine, 10);
        assert_eq!(machine.motherboard.read_bank_byte(2, 0x1000), Some(0x42), "the binary ran");
        // without autorun it is only put in memory
        let config = Config { autorun: false, ..Config::default() };
        let mut machine = Machine::new(config, sd()).unwrap();
        machine.load("game.bin", file.clone()).unwrap();
        run_seconds(&mut machine, 10);
        assert_ne!(machine.motherboard.read_bank_byte(2, 0x1000), Some(0x42));
        assert_eq!(machine.motherboard.read_bank_byte(1, 0), Some(0x3e));
        // inside an archive too
        let mut machine = Machine::new(Config::default(), sd()).unwrap();
        machine.load("pack.zip", zip(&[("a/GAME.BIN", &file)])).unwrap();
        run_seconds(&mut machine, 10);
        assert_eq!(machine.motherboard.read_bank_byte(2, 0x1000), Some(0x42));
    }

    /// A CRO of several groups gives them to choose from, in an archive too, and loads the one told.
    #[test]
    fn a_group_of_a_cro_is_chosen() {
        use bemu_base::roms::cro::{Group, Rom, RomKind};
        let group = |number: u32| {
            let mut group = Group::new(number, format!("Game {number}"));
            group.roms = vec![Rom::new(RomKind::Bankable, 0, 0, "page 0", vec![number as u8; 0x4000])];
            group
        };
        let cro = Cro::from(vec![group(1), group(4)]).to_bytes();
        let archive = zip(&[("deep/games.cro", &cro), ("readme.txt", b"hi")]);
        for (name, bytes, second) in [("games.cro", &cro, "4"), ("pack.zip", &archive, "deep/games.cro#4")] {
            let groups = groups_to_choose(name, bytes);
            assert_eq!(groups.iter().map(|(spec, _)| spec.as_str()).nth(1), Some(second));
            let mut machine = Machine::new(Config::default(), sd()).unwrap();
            machine.load(&format!("{name}#{second}"), bytes.clone()).unwrap();
            let there = machine.motherboard.cartridge().and_then(|cartridge| cartridge.group());
            assert_eq!(there.map(|group| group.number), Some(4), "{name}");
            assert!(machine.motherboard.model().is_plus());
        }
        assert!(groups_to_choose("game.dsk", &game_disc()).is_empty());
    }

    #[test]
    fn an_amsdos_basic_program_is_run() {
        // no program: "RUN" is typed whatever it holds; a bad header is refused
        let mut machine = Machine::new(Config::default(), sd()).unwrap();
        let mut bad = amsdos(0, 0x170, 0, &[0, 0, 0]);
        bad[10] ^= 1;
        assert!(machine.load("bad.bas", bad).is_err());
        let typed = machine.load("p.bas", amsdos(0, 0x170, 0, &[0, 0, 0])).unwrap();
        assert_eq!(typed.as_deref(), Some("RUN\\(RET)"));
    }
}
