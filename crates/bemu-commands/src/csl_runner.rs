//! Plays CSL scripts (*CPC Script Language*, see `CSL-STANDARD-EN.pdf`) on a
//! [`Motherboard`]: the way the Shaker test-suite drives an emulator.
//!
//! A script picks the CRTC, resets the machine, inserts a disc, types on the
//! keyboard and waits; the programs it starts request screenshots with SSM
//! codes (`ED xx ED yy`, see `SSM-STANDARD-EN.pdf`). The runner keeps the
//! emulated time itself - one CSL time unit is one microsecond, that is four
//! Z80 T-states - and feeds the keyboard matrix from a schedule of press and
//! release events, so keystrokes go through the firmware's own scan.
//!
//! Only what a test-suite needs is implemented; the instructions that don't
//! apply (tape, snapshots, ROM configuration...) are recorded in
//! [`CslReport::ignored`] rather than silently dropped.

use bemu_base::counter::reached;
use std::collections::{HashMap, VecDeque};
use std::path::{Path, PathBuf};

use cpclib_csl::{
    parse_csl_with_rich_errors, CrtcModel as CslCrtc, CslError, CslInstruction, CslScript, Drive,
    KeyElement, ResetType, SpecialKey,
};

use crate::commands::{
    Arg, Command, CommandError, CommandTarget, HostRequest, HostSettings, Outcome, TypingDelays,
};
use bemu_chips::crtc::CrtcType;
use bemu_media::disc_image::split_disc_spec;
use bemu_chips::fdc::FdcDrive;
use bemu_input::keyboard::CpcKey;
#[cfg(test)]
use bemu_input::keyboard::KeyboardLayout;
use bemu_core::monitor::{AnyMonitor, Monitor};
use bemu_core::motherboard::{Motherboard, MotherboardBuilder, RunEnd};
use crate::frame::HiddenFrame;
use crate::shakerland::Manifest;

/// Z80 T-states per CSL time unit (4MHz clock, microsecond unit).
const T_STATES_PER_UNIT: usize = 4;

/// T-states after which a screenshot gives up waiting for a whole
/// frame (two are needed): several frames' worth, for a machine that never
/// synchronises.
const MAX_FRAME_T_STATES: usize = 1_000_000;

/// How long a drive stays empty when a script changes its disc, in emulated microseconds.
const DISC_CHANGE_US: u64 = 500_000;

/// SSM code that releases `wait_ssm0000` (SSM standard).
const SSM_WAIT_RELEASE: u16 = 0x0000;
/// SSM code asking for a screenshot named by `screenshot_name`.
const SSM_NAMED_SCREENSHOT: u16 = 0xfffe;
/// SSM code asking for a snapshot named by `snapshot_name`.
const SSM_NAMED_SNAPSHOT: u16 = 0xffff;

/// The last version of the CSL standard the runner knows.
const CSL_VERSION: &str = "1.6";

/// Default `wait_ssm0000`/`wait_ssm`/`wait_driveonoff` timeout, in emulated
/// microseconds: an unattended multi-hour run must not hang forever on a
/// program that, because of some remaining bug, never raises the code or
/// never cycles the drive motor. [`CslRunner::set_wait_timeout_us`] can
/// shorten it, e.g. for a test that deliberately waits for a code that
/// never comes. The CSL standard itself sets no limit, so this one must
/// outlast the slowest genuine test: Shaker C9 B (CRTC 2, add line
/// trigger) takes about 235 s of ~1500 frame-synchronised trials.
const DEFAULT_WAIT_TIMEOUT_US: u64 = 300_000_000;

/// A screenshot the script produced.
#[derive(Debug, Clone)]
pub struct Screenshot {
    /// File written.
    pub path: PathBuf,
    /// The SSM code that requested it (`None` for the `screenshot` instruction).
    pub ssm_code: Option<u16>,
    /// The CRTC of the machine that took it.
    pub crtc: CrtcType,
    /// Emulated microseconds since the runner started.
    pub at_us: u64,
}

/// One line of the CSL log: an instruction the script played (or an SSM code that took a
/// picture), when, and the picture it took.
#[derive(Debug, Clone)]
pub struct CslLogEntry {
    /// Emulated microseconds since the runner started.
    pub at_us: u64,
    pub text: String,
    /// The screenshot it took (its file, a copy of at most [`LOG_PICTURE_WIDTH`] pixels wide).
    pub picture: Option<(PathBuf, std::sync::Arc<image::RgbImage>)>,
}

/// The instructions of `script`, read from `text`, with their lines.
fn numbered(script: &cpclib_csl::CslScript, text: &str) -> VecDeque<(usize, CslInstruction)> {
    let spans = script.spans().unwrap_or_default();
    let (mut line, mut at) = (1, 0);
    let lines = script.iter().enumerate().map(|(number, instruction)| {
        if let Some(span) = spans.get(number) {
            let start = span.start.clamp(at, text.len());
            line += text.as_bytes()[at..start].iter().filter(|byte| **byte == b'\n').count();
            at = start;
        }
        (line, instruction.clone())
    });
    lines.collect()
}

/// The script `text`, and a note if it has instructions newer than its `csl_version`: played all the
/// same (the scripts of the Shaker say 1.0 and use `wait_ssm`, of the 1.5).
fn parse(text: &str, name: Option<String>) -> Result<(CslScript, Option<String>), CslError> {
    let error = match parse_csl_with_rich_errors(text, name.clone()) {
        Ok(script) => return Ok((script, None)),
        Err(error) => error,
    };
    let declared = text
        .lines()
        .find_map(|line| line.trim_start().strip_prefix("csl_version "))
        .and_then(|version| version.split_whitespace().next());
    match declared {
        // (of the same length: the instructions stay where they are in the text)
        Some(version)
            if error.message.contains("requires CSL version")
                && version.len() == CSL_VERSION.len() =>
        {
            let newer = text.replacen(
                &format!("csl_version {version}"),
                &format!("csl_version {CSL_VERSION}"),
                1,
            );
            let script = parse_csl_with_rich_errors(&newer, name)?;
            Ok((
                script,
                Some(format!("played as CSL {CSL_VERSION}: {}", error.message)),
            ))
        }
        _ => Err(error),
    }
}

/// What is wrong in the script `text`: the line, from 1, and why.
pub fn check(text: &str) -> Result<(), (usize, String)> {
    let parsed = parse(text, None);
    parsed.map(drop).map_err(|error| (error.line_col().0, error.message))
}

/// The pictures of the log are kept this wide at most (hundreds of them in a Shaker run).
pub(crate) const LOG_PICTURE_WIDTH: u32 = 400;

/// The log's copy of a screenshot, as the screen shows it: a monitor's frame has each line
/// once (768 x 272), the screen twice as tall (a CRT filter's picture is already so), at most
/// [`LOG_PICTURE_WIDTH`] wide.
pub(crate) fn log_picture(frame: &image::RgbImage) -> image::RgbImage {
    let (width, height) = frame.dimensions();
    let lines = if width > 2 * height { 2 } else { 1 };
    let shown = width.min(LOG_PICTURE_WIDTH).max(1);
    let shown_height = (height * lines * shown / width.max(1)).max(1);
    if (shown, shown_height) == (width, height) {
        frame.clone()
    } else {
        bemu_display::display::resize::resize(frame, shown, shown_height)
    }
}

/// The instructions a script played, in order: shared with the window that shows them, kept by
/// the host once the runner is gone.
#[derive(Debug, Clone, Default)]
pub struct CslLog(
    std::sync::Arc<std::sync::Mutex<Vec<CslLogEntry>>>,
    std::sync::Arc<std::sync::Mutex<Option<Playing>>>,
);

/// Where a script is.
#[derive(Debug, Clone)]
pub struct Playing {
    /// The script, as it was started.
    pub text: std::sync::Arc<str>,
    /// The line of its instruction playing, from 1.
    pub line: usize,
}

impl CslLog {
    /// The entries, locked while the guard lives.
    pub fn entries(&self) -> std::sync::MutexGuard<'_, Vec<CslLogEntry>> {
        self.0
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    /// The log as text: a line an instruction, its time, the file of its screenshot.
    pub fn text(&self) -> String {
        self.entries()
            .iter()
            .map(|entry| {
                let mut line = format!("{:>10.3} s  {}", entry.at_us as f64 / 1e6, entry.text);
                if let Some((path, _)) = &entry.picture {
                    line.push_str(&format!("  -> {}", path.display()));
                }
                line.push('\n');
                line
            })
            .collect()
    }

    /// The line playing (`None`: the script is over).
    pub fn playing(&self) -> Option<Playing> {
        self.1.lock().unwrap_or_else(std::sync::PoisonError::into_inner).clone()
    }

    /// The script `text` is at `line`.
    pub fn set_playing(&self, playing: Option<Playing>) {
        *self.1.lock().unwrap_or_else(std::sync::PoisonError::into_inner) = playing;
    }

    /// Tells two logs apart (another script, another log).
    pub fn id(&self) -> usize {
        std::sync::Arc::as_ptr(&self.0) as usize
    }

    fn push(&self, at_us: u64, text: String) {
        self.entries().push(CslLogEntry {
            at_us,
            text,
            picture: None,
        });
    }
}

/// What happened during a script.
#[derive(Debug, Clone, Default)]
pub struct CslReport {
    pub screenshots: Vec<Screenshot>,
    /// SSM codes seen (whether or not they produced a picture).
    pub ssm_codes: Vec<u16>,
    /// Instructions the runner does not implement.
    pub ignored: Vec<String>,
    /// Emulated microseconds played.
    pub elapsed_us: u64,
    /// What the script wrote (`snapshot`) where the files are not on a disk: name and bytes.
    pub files: Vec<(String, Vec<u8>)>,
}

/// A change of state of some keys, due at an emulated time.
struct KeyEvent {
    due_t_states: usize,
    keys: Vec<CpcKey>,
    pressed: bool,
}

/// Where a script's files come from: the files around it on disc ([`FsFiles`]), or files
/// given as bytes ([`MemFiles`], what a web page has).
pub trait CslFiles {
    /// The script `name` names (`csl_load`, or the one started), from `base_dir`: its path,
    /// whose directory the files it names are looked up from, and its text.
    fn script(&mut self, base_dir: &Path, name: &str) -> Result<(PathBuf, String), String>;
    /// The disc image `disk_insert` names, from `base_dir`. A substitute (a script naming a disc
    /// it does not ship with) is noted in `notes`.
    fn disc(
        &mut self,
        base_dir: &Path,
        name: &str,
        notes: &mut Vec<String>,
    ) -> Result<Vec<u8>, String>;
    /// The snapshot `snapshot_load` names, in `dir`.
    fn snapshot(&mut self, dir: &Path, name: &str) -> Result<Vec<u8>, String>;
    /// The tape `tape_insert` names, in `dir`.
    fn tape(&mut self, dir: &Path, name: &str) -> Result<Vec<u8>, String>;
    /// The CPC+ cartridge `rom_config C` names (a .cpr or an .xpr, or a zip holding one), in `dir`.
    fn cartridge(&mut self, dir: &Path, name: &str) -> Result<Vec<u8>, String>;
    /// The upper ROM `rom_config U` names, in `dir`: asked only where the files are not on a disk, an
    /// `inner://` embedded ROM or a file of the disk being read by the `rom-load` command itself.
    fn rom(&mut self, dir: &Path, name: &str) -> Result<Vec<u8>, String>;
    /// The text `key_from_file` names, in `dir`.
    fn text(&mut self, dir: &Path, name: &str) -> Result<Vec<u8>, String>;
    /// Whether the files are on a disk: what the script writes (`snapshot`) goes there.
    fn on_disk(&self) -> bool {
        true
    }
}

/// Where a ROM of `rom_config` goes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum RomPlace {
    Upper(u8),
    Lower,
    Multiface2,
}

/// Where the screenshots go.
pub trait ScreenshotSink {
    /// Keep `frame` as `file` (`<name>.png`) of the screenshot directory `dir`; returns its path.
    fn save(&mut self, dir: &Path, file: &str, frame: &image::RgbImage) -> Result<PathBuf, String>;
}

/// The files of the file system, as the CSL players look them up: case-insensitively, in the
/// script's directory and its parents.
#[derive(Default)]
pub struct FsFiles {
    /// Archives (zip, 7z, tar.gz) whose discs `disk_insert` finds when no file of that name is on disc.
    archives: Vec<(String, Vec<u8>)>,
}

impl FsFiles {
    /// A file given as bytes, named `name`: an archive (a production's download) the discs are
    /// looked up in, or a disc image itself, taken for a `disk_insert` of its name, after the folders.
    pub fn with_archive(mut self, name: &str, bytes: Vec<u8>) -> Self {
        self.archives.push((file_key(name), bytes));
        self
    }
}

impl CslFiles for FsFiles {
    fn script(&mut self, base_dir: &Path, name: &str) -> Result<(PathBuf, String), String> {
        let path = resolve(base_dir, name);
        let found = [
            path.clone(),
            path.with_extension("csl"),
            path.with_extension("CSL"),
        ]
        .into_iter()
        .find_map(|candidate| find_case_insensitive(&candidate))
        .ok_or_else(|| format!("no script {}", path.display()))?;
        let text = read_text(&found)?;
        Ok((found, text))
    }

    fn disc(
        &mut self,
        base_dir: &Path,
        name: &str,
        notes: &mut Vec<String>,
    ) -> Result<Vec<u8>, String> {
        // The Shaker scripts sit in one directory per module while the disc
        // is shared by all of them: look in the parent directories too.
        let on_disc = base_dir
            .ancestors()
            .take(3)
            .find_map(|dir| find_case_insensitive(&resolve(dir, name)));
        if on_disc.is_none() {
            if let Some(bytes) = self.archives.iter().find_map(|(file, bytes)| {
                (*file == file_key(name))
                    .then(|| bytes.clone())
                    .or_else(|| bemu_media::disc_image::zip_entry_by_file_name(bytes, name))
            }) {
                return Ok(bytes);
            }
        }
        let path = on_disc
            .or_else(|| only_disc_image_nearby(base_dir, name, notes))
            .unwrap_or_else(|| resolve(base_dir, name));
        std::fs::read(&path).map_err(|e| format!("{}: {e}", path.display()))
    }

    fn snapshot(&mut self, dir: &Path, name: &str) -> Result<Vec<u8>, String> {
        let path = resolve(dir, name);
        std::fs::read(&path).map_err(|e| format!("{}: {e}", path.display()))
    }

    fn tape(&mut self, dir: &Path, name: &str) -> Result<Vec<u8>, String> {
        let path = resolve(dir, name);
        let path = find_case_insensitive(&path).unwrap_or(path);
        std::fs::read(&path).map_err(|e| format!("{}: {e}", path.display()))
    }

    fn rom(&mut self, dir: &Path, name: &str) -> Result<Vec<u8>, String> {
        self.tape(dir, name)
    }

    /// Looked up like a tape: in `dir`, case-insensitively.
    fn cartridge(&mut self, dir: &Path, name: &str) -> Result<Vec<u8>, String> {
        self.tape(dir, name)
    }

    fn text(&mut self, dir: &Path, name: &str) -> Result<Vec<u8>, String> {
        self.tape(dir, name)
    }
}

/// Files given as bytes, by name: the directories a script names them with are ignored and the
/// case does not matter.
#[derive(Default, Clone)]
pub struct MemFiles {
    files: HashMap<String, Vec<u8>>,
}

impl MemFiles {
    pub fn insert(&mut self, name: &str, bytes: Vec<u8>) {
        self.files.insert(file_key(name), bytes);
    }

    fn get(&self, name: &str) -> Option<&Vec<u8>> {
        self.files.get(&file_key(name))
    }
}

/// The file name of `name` (a CSL path, maybe with `\`), lower case.
fn file_key(name: &str) -> String {
    name.replace('\\', "/")
        .rsplit('/')
        .next()
        .unwrap_or_default()
        .to_lowercase()
}

impl CslFiles for MemFiles {
    fn on_disk(&self) -> bool {
        false
    }

    fn script(&mut self, _base_dir: &Path, name: &str) -> Result<(PathBuf, String), String> {
        let bytes = [name.to_owned(), format!("{name}.csl")]
            .iter()
            .find_map(|candidate| self.get(candidate))
            .ok_or_else(|| format!("no script {name}"))?;
        let text = String::from_utf8_lossy(bytes);
        Ok((
            PathBuf::from(file_key(name)),
            text.trim_start_matches('\u{feff}').to_owned(),
        ))
    }

    fn disc(
        &mut self,
        _base_dir: &Path,
        name: &str,
        notes: &mut Vec<String>,
    ) -> Result<Vec<u8>, String> {
        if let Some(bytes) = self.get(name) {
            return Ok(bytes.clone());
        }
        // a disc inside an archive (zip, 7z, tar.gz) given (a production's download), by its file name
        if let Some(bytes) = self
            .files
            .values()
            .find_map(|bytes| bemu_media::disc_image::zip_entry_by_file_name(bytes, name))
        {
            return Ok(bytes);
        }
        // as on disc: the only disc image (or archive) given stands in for one the script names wrongly
        let mut discs = self.files.iter().filter(|(file, _)| {
            [".dsk", ".hfe", ".zip", ".7z", ".rar", ".gz", ".tgz"]
                .iter()
                .any(|ext| file.ends_with(ext))
        });
        match (discs.next(), discs.next()) {
            (Some((file, bytes)), None) => {
                notes.push(format!(
                    "disk_insert: {name:?} not found, using {file} instead"
                ));
                Ok(bytes.clone())
            }
            _ => Err(format!("{name}: no such disc image")),
        }
    }

    fn snapshot(&mut self, _dir: &Path, name: &str) -> Result<Vec<u8>, String> {
        self.get(name)
            .cloned()
            .ok_or_else(|| format!("{name}: no such snapshot"))
    }

    fn tape(&mut self, _dir: &Path, name: &str) -> Result<Vec<u8>, String> {
        self.get(name)
            .cloned()
            .ok_or_else(|| format!("{name}: no such tape"))
    }

    fn rom(&mut self, _dir: &Path, name: &str) -> Result<Vec<u8>, String> {
        self.get(name)
            .cloned()
            .ok_or_else(|| format!("{name}: no such ROM"))
    }

    /// By file name, wherever the script puts the directory (`addFile("game.cpr", ...)` on the web).
    fn cartridge(&mut self, _dir: &Path, name: &str) -> Result<Vec<u8>, String> {
        self.get(name)
            .cloned()
            .ok_or_else(|| format!("{name}: no such cartridge"))
    }

    fn text(&mut self, _dir: &Path, name: &str) -> Result<Vec<u8>, String> {
        self.get(name)
            .cloned()
            .ok_or_else(|| format!("{name}: no such file"))
    }
}

/// Screenshots saved as PNG files.
#[derive(Default)]
pub struct PngFiles;

impl ScreenshotSink for PngFiles {
    fn save(&mut self, dir: &Path, file: &str, frame: &image::RgbImage) -> Result<PathBuf, String> {
        std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
        let path = dir.join(file);
        frame.save(&path).map_err(|e| e.to_string())?;
        Ok(path)
    }
}

/// What [`CslRunner::advance`] stopped on.
#[derive(Debug)]
pub enum Progress {
    /// The time given is spent; the script goes on.
    Running,
    /// The monitor completed a frame ([`CslRunner::last_frame`]); the script goes on.
    Frame,
    /// The script is over.
    Done(CslReport),
}

/// The instruction being played, while it takes emulated time.
enum Wait {
    /// `wait`: until this T-state.
    Until(usize),
    /// `key_output`: until this T-state, the keys typed and the third `key_delay` waited.
    Typing(usize),
    /// `wait_vsyncoffon`, first until the VSYNC is off...
    VsyncOff,
    /// ...then until it is on.
    VsyncOn,
    /// `wait_ssm0000` / `wait_ssm`: until the code is raised, or the deadline.
    Ssm {
        code: u16,
        deadline: usize,
        instruction: &'static str,
        raised: bool,
    },
    /// `wait_driveonoff`: until the motor has gone on then off `count` times, or the deadline.
    DriveOnOff {
        count: u32,
        done: u32,
        on: bool,
        deadline: usize,
    },
}

pub struct CslRunner {
    motherboard: Motherboard,
    /// The machine the script's settings apply to (see [`Self::set_machine`]).
    base: MotherboardBuilder,
    /// Chosen by `crtc_select`, applied at the next `reset` (at once when it is another variant
    /// of the chip fitted).
    crtc: CrtcType,
    /// Chosen by `gate_array`, applied at the next `reset`.
    gate_array: bemu_chips::ga::GateArrayType,
    /// Chosen by `memory_exp`, applied at the next `reset`.
    memory_exp: cpclib_csl::MemoryExpansion,
    /// Chosen by `cpc_model` and `rom_config C` (a CPC+ cartridge), applied at the next `reset`.
    model: Option<bemu_core::motherboard::CpcModel>,
    /// The CPC+ cartridge `rom_config C` names (its file and bytes), inserted at the next `reset`.
    cartridge: Option<(String, Vec<u8>)>,
    /// The upper ROMs `rom_config` names (slot, file), fitted at the next `reset`.
    roms: Vec<(RomPlace, String, Option<Vec<u8>>)>,
    /// Where `rom_config` looks (`rom_dir`), else `base_dir`.
    rom_dir: Option<PathBuf>,
    /// The settings of the commands the script runs (typing delays, snapshot version).
    settings: HostSettings,
    /// The kind of each drive (3" by default), kept across resets.
    drive_kinds: [bemu_chips::fdc::DriveKind; 2],
    files: Box<dyn CslFiles>,
    screenshots: Box<dyn ScreenshotSink>,
    /// See [`Self::take_no_screenshots`].
    no_screenshots: bool,
    /// The machine runs without its picture: see [`Self::set_unseen`].
    unseen: bool,
    /// The frame the monitor is not shown, while it lasts: see [`Self::hide_frame`].
    hidden: Option<HiddenFrame>,
    /// The instructions left to play, and the one playing.
    script: VecDeque<(usize, CslInstruction)>,
    /// The line of the instruction executed.
    line: usize,
    /// The text of the script, whose lines [`Self::script`] has.
    text: std::sync::Arc<str>,
    /// Its file, and its `csl_version`, for an error.
    name: String,
    version: Option<String>,
    waiting: Option<Wait>,
    key_events: VecDeque<KeyEvent>,
    /// When the last scheduled key event is over, in T-states of this machine.
    keys_busy_until: usize,
    screenshot_name: Option<String>,
    /// The zoom of the screenshot being taken (`screenshot 0.5`, `screenshot 440px`).
    screenshot_scale: Option<cpclib_csl::ScreenshotScale>,
    screenshot_dir: PathBuf,
    /// The name `snapshot_name` gives the snapshots (`bemu` otherwise).
    snapshot_name: Option<String>,
    /// Base directory for the discs and the scripts loaded by name.
    base_dir: PathBuf,
    /// Where `snapshot_load` looks (`snapshot_dir`), else `base_dir`.
    snapshot_dir: Option<PathBuf>,
    /// Where `tape_insert` looks (`tape_dir`), else `base_dir`.
    tape_dir: Option<PathBuf>,
    /// Count of screenshots per file stem, to keep repeated codes apart.
    taken: HashMap<String, usize>,
    /// The beam is always followed, so that a screenshot is the last whole frame the
    /// monitor displayed when it was requested (what AMSpiriT saves).
    monitor: Box<dyn AnyMonitor>,
    /// How screenshots are rendered (`None`: the monitor's frame as is).
    display: Option<Box<dyn bemu_display::display::DisplayFilter>>,
    last_frame: Option<image::RgbImage>,
    /// The monitor completed a frame since [`Self::advance`] last said so.
    new_frame: bool,
    /// Machines are rebuilt on reset; this accumulates their time.
    elapsed_before_reset_us: u64,
    /// Print each screenshot and reset as it happens.
    verbose: bool,
    /// The Shaker module ('A'-'E') currently running, for naming screenshots
    /// the way <https://shaker.logonsystem.eu/tests> does (see [`Manifest`]).
    /// `None` outside of a `set_module` call: screenshots then keep the
    /// generic `<crtc>_<code>` naming.
    module: Option<char>,
    manifest: Option<&'static Manifest>,
    /// See [`Self::set_wait_timeout_us`].
    wait_timeout_us: u64,
    report: CslReport,
    /// What the script played (see [`Self::log`]).
    log: CslLog,
    /// See [`Self::take_new_notes`].
    new_notes: Vec<String>,
    /// The SSM codes raised while the last `key_output` was typed, for the `wait_ssm` after it.
    ssm_while_typing: Vec<u16>,
}

impl CslRunner {
    /// `output_dir` receives the screenshots; the files come from the file system.
    pub fn new(output_dir: impl Into<PathBuf>) -> Self {
        Self::with_io(Box::new(FsFiles::default()), Box::new(PngFiles), output_dir)
    }

    /// The files come from `files`, the screenshots (of `output_dir`) go to `screenshots`.
    pub fn with_io(
        files: Box<dyn CslFiles>,
        screenshots: Box<dyn ScreenshotSink>,
        output_dir: impl Into<PathBuf>,
    ) -> Self {
        let base = MotherboardBuilder::default();
        let crtc = CrtcType::default();
        CslRunner {
            motherboard: Self::machine(
                base,
                crtc,
                bemu_chips::ga::GateArrayType::default(),
                cpclib_csl::MemoryExpansion::Kb128,
                None,
            ),
            base,
            gate_array: bemu_chips::ga::GateArrayType::default(),
            memory_exp: cpclib_csl::MemoryExpansion::Kb128,
            model: None,
            cartridge: None,
            roms: Vec::new(),
            rom_dir: None,
            settings: HostSettings {
                typing: Some(TypingDelays::default()),
                ..HostSettings::default()
            },
            crtc,
            drive_kinds: Default::default(),
            files,
            screenshots,
            no_screenshots: false,
            unseen: false,
            hidden: None,
            script: VecDeque::new(),
            text: "".into(),
            name: "script".into(),
            version: None,
            line: 0,
            waiting: None,
            key_events: VecDeque::new(),
            keys_busy_until: 0,
            screenshot_name: None,
            screenshot_scale: None,
            screenshot_dir: output_dir.into(),
            snapshot_name: None,
            base_dir: PathBuf::from("."),
            snapshot_dir: None,
            tape_dir: None,
            taken: HashMap::new(),
            monitor: Box::new(Monitor::default()),
            display: None,
            last_frame: None,
            new_frame: false,
            elapsed_before_reset_us: 0,
            verbose: false,
            module: None,
            manifest: None,
            wait_timeout_us: DEFAULT_WAIT_TIMEOUT_US,
            log: CslLog::default(),
            new_notes: Vec::new(),
            report: CslReport::default(),
            ssm_while_typing: Vec::new(),
        }
    }

    /// How finely the script's machine is stepped, from its next instruction on. Nothing of
    /// the machine's state changes. The precision is the host's, not the script's: the machine
    /// a `reset` rebuilds has the precision of the one it replaces (see [`Self::rebuild`]),
    /// whether it was set here or on the machine itself ([`Self::motherboard_mut`]).
    pub fn set_precision(&mut self, precision: bemu_core::motherboard::Precision) {
        self.base.set_precision(precision);
        self.motherboard.set_precision(precision);
    }

    /// The machine (model, CRTC, Gate Array, memory, brand...) the script starts with and
    /// `reset` rebuilds; the script's `crtc_select`, `gate_array` and `memory_exp` change it at
    /// its next `reset`. The machine is rebuilt now.
    pub fn set_machine(&mut self, machine: MotherboardBuilder) {
        self.base = machine;
        self.crtc = machine.crtc();
        self.gate_array = machine.gate_array_type();
        self.memory_exp = cpclib_csl::MemoryExpansion::Kb128;
        let discs = [0, 1].map(|unit| self.motherboard.fdc().image(drive(unit)).cloned());
        self.motherboard = Self::machine(
            self.base,
            self.crtc,
            self.gate_array,
            self.memory_exp,
            self.model,
        );
        for (unit, disc) in discs.into_iter().enumerate() {
            self.motherboard
                .fdc_mut()
                .set_drive_kind(drive(unit), self.drive_kinds[unit]);
            self.motherboard.fdc_mut().insert_image(drive(unit), disc);
        }
    }

    /// Render the screenshots through `filter` (a CRT of [`bemu_display::display::DisplayMode::filter_on`]...)
    /// instead of saving the monitor's frame as is.
    pub fn set_display_filter(&mut self, filter: Option<Box<dyn bemu_display::display::DisplayFilter>>) {
        self.display = filter;
    }

    /// The monitor's black level knob (see `--black-level`): the level its model draws a black
    /// ink at then.
    pub fn set_black_level(&mut self, knob: u8) {
        self.monitor.set_black_knob(knob);
    }

    /// The monitor the screenshots are of, in place of the CTM 644 (a GT65 for `--display gt65`,
    /// see `DisplayMode::monitor`): a new one, to set before its knobs.
    pub fn set_monitor(&mut self, monitor: Box<dyn AnyMonitor>) {
        self.monitor = monitor;
    }

    /// The monitor's H-hold and V-hold knobs, -100 to 100 (see `--hhold`).
    pub fn set_holds(&mut self, hhold: i8, vhold: i8) {
        self.monitor.set_holds(hhold, vhold);
    }

    /// Make drive `unit` (0 = A, 1 = B) a 3" or a 3.5" one, now and after each `reset`.
    pub fn set_drive_kind(&mut self, unit: usize, kind: bemu_chips::fdc::DriveKind) {
        self.drive_kinds[unit] = kind;
        self.motherboard.fdc_mut().set_drive_kind(drive(unit), kind);
    }

    /// Print progress on stderr while running.
    pub fn set_verbose(&mut self, verbose: bool) {
        self.verbose = verbose;
    }

    /// How long `wait_ssm0000`, `wait_ssm` and `wait_driveonoff` wait
    /// (emulated microseconds) before giving up and letting the script
    /// carry on, logging an ignored note instead of blocking forever.
    /// Defaults to [`DEFAULT_WAIT_TIMEOUT_US`]; a test that deliberately
    /// waits for a code that never comes should shorten it first.
    pub fn set_wait_timeout_us(&mut self, timeout_us: u64) {
        self.wait_timeout_us = timeout_us;
    }

    /// Name screenshots the way <https://shaker.logonsystem.eu/tests> does
    /// for this Shaker module ('A'-'E'): looks up each SSM code in the
    /// bundled [`Manifest`] for `<test id>_CRTC<n>_<subtest>.png` instead of
    /// the generic `<module>_CRTC<n>_<code>.png`.
    pub fn set_module(&mut self, module: char) {
        static MANIFEST: std::sync::OnceLock<Manifest> = std::sync::OnceLock::new();
        self.module = Some(module);
        self.manifest = Some(MANIFEST.get_or_init(Manifest::bundled));
    }

    /// `memory`: `Kb128` keeps the memory of `base`; `model`, when given, replaces its model.
    fn machine(
        base: MotherboardBuilder,
        crtc: CrtcType,
        gate_array: bemu_chips::ga::GateArrayType,
        memory: cpclib_csl::MemoryExpansion,
        model: Option<bemu_core::motherboard::CpcModel>,
    ) -> Motherboard {
        use cpclib_csl::MemoryExpansion::*;
        let mut builder = base;
        builder
            .set_crtc(crtc)
            .set_gate_array_type(gate_array)
            .enable_interruptions();
        if let Some(model) = model {
            builder.set_model(model);
        }
        match memory {
            Kb128 => {}
            Kb256Standard | Kb256Silicon => {
                builder.set_extra_ram_pages(3);
            }
            Kb512DkTronics => {
                builder.set_extra_ram_pages(7);
            }
            Mb4 => {
                builder.plug_large_ram_expansion(64);
            }
        }
        builder.build()
    }

    /// The host only shows the machine: the screenshots the script and its programs ask for are
    /// not taken (nor told in the report), so that a host that is late may leave out the picture
    /// of some frames (see [`crate::frame::play_unseen`]).
    pub fn take_no_screenshots(&mut self) {
        self.no_screenshots = true;
    }

    /// Whether a frame may be played without its picture: nothing needs it but the host's screen.
    pub fn can_run_unseen(&self) -> bool {
        self.no_screenshots && crate::frame::can_run_unseen(&self.motherboard)
    }

    /// From now on, the machine runs without its picture or with it.
    pub(crate) fn set_unseen(&mut self, unseen: bool) {
        self.unseen = unseen;
        self.motherboard.set_video(!unseen);
    }

    /// The next frame is not shown to the monitor (see [`crate::frame::play_unseen`]), until
    /// [`Self::frame_hidden`].
    pub(crate) fn hide_frame(&mut self) -> HiddenFrame {
        let hidden = HiddenFrame::starts(&self.motherboard, &mut *self.monitor);
        self.hidden = Some(hidden);
        hidden
    }

    /// The frame hidden is over: the next one has its picture.
    pub(crate) fn frame_hidden(&mut self) {
        self.hidden = None;
        self.set_unseen(false);
    }

    /// The machine being driven.
    pub fn motherboard(&self) -> &Motherboard {
        &self.motherboard
    }

    pub fn motherboard_mut(&mut self) -> &mut Motherboard {
        &mut self.motherboard
    }

    /// The monitor the frames are drawn on.
    pub fn monitor_mut(&mut self) -> &mut dyn AnyMonitor {
        &mut *self.monitor
    }

    /// The last whole frame the monitor displayed.
    pub fn last_frame(&self) -> Option<&image::RgbImage> {
        self.last_frame.as_ref()
    }

    /// Emulated microseconds played since the runner was created.
    pub fn elapsed_us(&self) -> u64 {
        self.elapsed_before_reset_us
            + (self.motherboard.t_state_counter().value() / T_STATES_PER_UNIT) as u64
    }

    /// Play a whole script file (following its `csl_load` chain).
    pub fn run_file(&mut self, path: impl AsRef<Path>) -> Result<CslReport, String> {
        self.start_file(path)?;
        self.run_to_end()
    }

    /// Play a script given as text; discs are looked up in `base_dir`.
    pub fn run_text(
        &mut self,
        text: &str,
        base_dir: impl Into<PathBuf>,
    ) -> Result<CslReport, String> {
        self.start_text(text, base_dir)?;
        self.run_to_end()
    }

    fn run_to_end(&mut self) -> Result<CslReport, String> {
        loop {
            if let Progress::Done(report) = self.advance(usize::MAX)? {
                return Ok(report);
            }
        }
    }

    /// Start a script file, played by [`Self::advance`].
    pub fn start_file(&mut self, path: impl AsRef<Path>) -> Result<(), String> {
        let name = path.as_ref().to_string_lossy().into_owned();
        self.load_script(&name, Path::new(""))
    }

    /// Start a script given as text, played by [`Self::advance`]; its files are looked up
    /// from `base_dir`.
    pub fn start_text(&mut self, text: &str, base_dir: impl Into<PathBuf>) -> Result<(), String> {
        self.base_dir = base_dir.into();
        let (script, note) = parse(text, None).map_err(|e| e.to_string())?;
        if let Some(note) = note {
            self.note(note);
        }
        self.script = numbered(&script, text);
        self.text = text.into();
        (self.name, self.version) = ("script".into(), None);
        self.waiting = None;
        Ok(())
    }

    /// The script `name` (from `dir`) replaces what is left of the one playing.
    fn load_script(&mut self, name: &str, dir: &Path) -> Result<(), String> {
        let (path, text) = self.files.script(dir, name)?;
        let (script, note) = parse(&text, Some(path.display().to_string()))
            .map_err(|e| format!("{}: {e}", path.display()))?;
        if let Some(note) = note {
            self.note(note);
        }
        self.base_dir = path.parent().unwrap_or(Path::new(".")).to_path_buf();
        self.script = numbered(&script, &text);
        self.text = text.into();
        (self.name, self.version) = (path.display().to_string(), None);
        self.waiting = None;
        Ok(())
    }

    /// Play the script for about `t_states` T-states of emulated time, stopping early when the
    /// monitor completes a frame or the script ends.
    /// The instructions played so far, and their pictures: the host keeps it to show it.
    /// The notes (a disc substituted, an instruction not supported...) since the last call.
    pub fn take_new_notes(&mut self) -> Vec<String> {
        std::mem::take(&mut self.new_notes)
    }

    pub fn log(&self) -> CslLog {
        self.log.clone()
    }

    pub fn advance(&mut self, t_states: usize) -> Result<Progress, String> {
        let mut spent = 0usize;
        loop {
            match &self.waiting {
                None => match self.script.pop_front() {
                    Some((line, instruction)) => {
                        self.line = line;
                        if !matches!(
                            instruction,
                            CslInstruction::Comment(_)
                                | CslInstruction::Empty
                                | CslInstruction::CslVersion(_)
                        ) {
                            self.log.push(self.elapsed_us(), instruction.to_string());
                            self.log.set_playing(Some(Playing { text: self.text.clone(), line }));
                        }
                        let noted = self.report.ignored.len();
                        self.execute(&instruction)
                            .map_err(|error| self.located(&instruction, &error))?;
                        // told as they happen, not only in the report at the end
                        for note in self.report.ignored.iter().skip(noted) {
                            self.log.push(self.elapsed_us(), format!("note: {note}"));
                            self.new_notes.push(note.clone());
                        }
                    }
                    None => {
                        self.log.set_playing(None);
                        self.report.elapsed_us = self.elapsed_us();
                        return Ok(Progress::Done(std::mem::take(&mut self.report)));
                    }
                },
                Some(_) => {
                    if self.wait_is_over() {
                        self.waiting = None;
                        continue;
                    }
                    let before = self.motherboard.t_state_counter().value();
                    let codes = self.step(t_states.saturating_sub(spent));
                    spent = spent.saturating_add(
                        self.motherboard
                            .t_state_counter()
                            .value()
                            .saturating_sub(before),
                    );
                    match &mut self.waiting {
                        Some(Wait::Ssm { code, raised, .. }) => *raised |= codes.contains(code),
                        Some(Wait::Typing(_)) => self.ssm_while_typing.extend(codes),
                        _ => {}
                    }
                }
            }
            if std::mem::take(&mut self.new_frame) {
                return Ok(Progress::Frame);
            }
            if spent >= t_states {
                return Ok(Progress::Running);
            }
        }
    }

    /// Whether the instruction playing is over, checked before each machine step.
    fn wait_is_over(&mut self) -> bool {
        let now = self.motherboard.t_state_counter().value();
        match self.waiting.as_mut() {
            None => true,
            Some(Wait::Until(target) | Wait::Typing(target)) => reached(now, *target),
            Some(Wait::VsyncOff) => {
                if !self.motherboard.crtc_vsync() {
                    self.waiting = Some(Wait::VsyncOn);
                }
                false
            }
            Some(Wait::VsyncOn) => self.motherboard.crtc_vsync(),
            Some(Wait::Ssm {
                code,
                deadline,
                instruction,
                raised,
            }) => {
                if *raised {
                    return true;
                }
                if !reached(now, *deadline) {
                    return false;
                }
                let note = format!(
                    "{instruction}: gave up waiting for SSM code {code:04X} after {} µs (PC {:04X})",
                    self.wait_timeout_us,
                    self.motherboard.pc()
                );
                self.note(note);
                true
            }
            Some(Wait::DriveOnOff {
                count,
                done,
                on,
                deadline,
            }) => {
                if reached(now, *deadline) {
                    let note = format!(
                        "wait_driveonoff: gave up after {} µs, motor never cycled {count} time(s)",
                        self.wait_timeout_us
                    );
                    self.note(note);
                    return true;
                }
                let motor = self.motherboard.fdc().motor();
                if !*on && motor {
                    *on = true;
                } else if *on && !motor {
                    *on = false;
                    *done += 1;
                    if *done >= (*count).max(1) {
                        return true;
                    }
                }
                false
            }
        }
    }

    /// What the standard asks to tell when a script stops: its name, the line, the instruction, the
    /// reason, the version of the script and the one supported.
    fn located(&self, instruction: &CslInstruction, error: &str) -> String {
        let (name, line, instruction) = (&self.name, self.line, instruction.to_string());
        let error = error
            .strip_prefix(&format!("{instruction}: "))
            .unwrap_or(error);
        let version = self.version.as_deref().unwrap_or("no csl_version");
        format!("{name}, line {line}: {instruction}: {error} ({version}; bemu plays up to {CSL_VERSION})")
    }

    /// A note of the report, printed too when verbose.
    fn note(&mut self, note: String) {
        if self.verbose {
            eprintln!("[{:>9} µs] {note}", self.elapsed_us());
        }
        self.report.ignored.push(note);
    }

    /// Play one instruction: the script's own state (the waits, the folders, the machine
    /// chosen for the next `reset`) here, everything that acts on the machine or its media as
    /// the commands of the menus, run on this runner (see [`Self::commands_of`]).
    fn execute(&mut self, instruction: &CslInstruction) -> Result<(), String> {
        use CslInstruction::*;
        match instruction {
            CslVersion(_) => self.version = Some(instruction.to_string()),
            Comment(_) | Empty => {}
            InstructionWithComment(inner, _) => return self.execute(inner),
            // the CRTC comes with its machine: 3 is a CPC+'s ASIC, the others are a CPC's. Another
            // variant of the chip fitted (1A, 1B) is fitted at once: Shaker's module B goes from
            // 1A to 1B without a reset for its test O
            CrtcSelect(model) => {
                self.crtc = crtc_type(*model);
                let model = self.model.unwrap_or(self.base.model());
                self.model = Some(model.for_crtc(self.crtc.number()));
                if self.motherboard.crtc_type().number() == self.crtc.number() {
                    self.motherboard.change_crtc(self.crtc)?;
                }
            }
            GateArray(model) => {
                self.gate_array = match model {
                    cpclib_csl::GateArrayModel::Model40010 => bemu_chips::ga::GateArrayType::Ga40010,
                    cpclib_csl::GateArrayModel::Model40007
                    | cpclib_csl::GateArrayModel::Model40008 => bemu_chips::ga::GateArrayType::Ga40007_8,
                }
            }
            MemoryExp(expansion) => self.memory_exp = *expansion,
            CpcModel(model) => {
                use bemu_core::motherboard::CpcModel as Model;
                self.model = Some(match model {
                    cpclib_csl::CpcModel::Cpc464 => Model::Cpc464,
                    cpclib_csl::CpcModel::Cpc664 => Model::Cpc664,
                    cpclib_csl::CpcModel::Cpc6128 => Model::Cpc6128,
                    cpclib_csl::CpcModel::Cpc6128Plus => Model::Cpc6128Plus,
                    cpclib_csl::CpcModel::Cpc464Plus => Model::Cpc464Plus,
                    cpclib_csl::CpcModel::GX4000 => Model::Gx4000,
                });
                // and the machine with its CRTC (the later of the two instructions wins)
                if self.model.is_some_and(|model| model.is_plus()) {
                    self.crtc = CrtcType::Crtc3;
                } else if self.crtc == CrtcType::Crtc3 {
                    self.crtc = CrtcType::default();
                }
            }
            RomDir(dir) => self.rom_dir = Some(resolve(&self.base_dir, dir.as_str())),
            RomConfig(config) => {
                let path = resolve(
                    self.rom_dir.as_ref().unwrap_or(&self.base_dir),
                    config.filename.as_str(),
                );
                match config.rom_type {
                    // a CPC+ cartridge, for the next reset
                    cpclib_csl::RomType::Cartridge => {
                        // through the script's files, not `std::fs`: a web page has bytes (`addFile`), no disc
                        let dir = self.rom_dir.clone().unwrap_or_else(|| self.base_dir.clone());
                        // (`games.cro#3`: the group of a CRO)
                        let (file, group) = bemu_base::roms::split_cro(config.filename.as_str());
                        let bytes = self
                            .files
                            .cartridge(&dir, file)
                            .map_err(|e| format!("rom_config {}: {e}", config.filename))?;
                        // checked now, as the script names it
                        let name = path.display().to_string();
                        let groups = bemu_core::cro::to_choose(&name, &bytes);
                        if !groups.is_empty() {
                            let groups: String = groups.iter().map(|(number, what)| format!("#{number} {what}\n")).collect();
                            return Err(format!("rom_config {}: which of its groups?\n{groups}", config.filename));
                        }
                        if bemu_base::roms::cro::Cro::is_cro(&bytes) {
                            let cro = bemu_base::roms::cro::Cro::from_buffer(&bytes)?;
                            bemu_base::roms::chosen_group(&cro, group)?;
                        } else {
                            bemu_chips::asic::Cartridge::from_bytes(&bytes, &name, None)?;
                        }
                        self.cartridge = Some((name, bytes));
                    }
                    // a ROM, for the next reset
                    _ => {
                        let place = match &config.rom_type {
                            cpclib_csl::RomType::Lower => RomPlace::Lower,
                            cpclib_csl::RomType::Multiface2 => RomPlace::Multiface2,
                            _ => RomPlace::Upper(config.num),
                        };
                        self.roms.retain(|(there, _, _)| *there != place);
                        let name = config.filename.as_str();
                        // where there is no disk (a web page) the file is one given as bytes; an
                        // embedded ROM (`inner://`) needs no file
                        let bytes = if self.files.on_disk() || name.starts_with("inner://") {
                            None
                        } else {
                            let dir = self.rom_dir.clone().unwrap_or_else(|| self.base_dir.clone());
                            Some(
                                self.files
                                    .rom(&dir, bemu_base::roms::split_cro(name).0)
                                    .map_err(|e| format!("rom_config {name}: {e}"))?,
                            )
                        };
                        let file = if bytes.is_some() { name.to_owned() } else { path.display().to_string() };
                        self.roms.push((place, file, bytes));
                    }
                }
            }
            Wait(us) => {
                let target =
                    self.motherboard.t_state_counter().value() + *us as usize * T_STATES_PER_UNIT;
                self.waiting = Some(self::Wait::Until(target));
            }
            WaitVsyncOffOn => self.waiting = Some(self::Wait::VsyncOff),
            WaitSsm0000 => self.wait_for_ssm_code(SSM_WAIT_RELEASE, "wait_ssm0000"),
            // `wait_ssm <code>` (CSL v1.5): like `wait_ssm0000`, but for any code - including one a
            // `screenshot`-triggering value like `0xFFFE` would also raise, since this only waits
            // for it, it does not suppress the screenshot that code still asks for (see
            // [`Self::after_instruction`]).
            WaitSsm(code) => self.wait_for_ssm_code(*code, "wait_ssm"),
            // `wait_driveonoff [<count>]`: waits for the FDC's own motor line to go on then off
            // again, `count` times (default 1).
            WaitDriveOnOff(count) => {
                let deadline = self.motherboard.t_state_counter().value()
                    + self.wait_timeout_us as usize * T_STATES_PER_UNIT * (*count).max(1) as usize;
                self.waiting = Some(self::Wait::DriveOnOff {
                    count: *count,
                    done: 0,
                    on: false,
                    deadline,
                });
            }
            DiskInsert { drive, .. }
                if self
                    .motherboard
                    .fdc()
                    .has_disk(self::drive(drive_unit(*drive))) =>
            {
                // changing a disc is taking the first one out, then putting the other in: the
                // drive stays empty (not ready) a moment, which is what a program asking for
                // another disc waits for
                let eject = match drive {
                    Drive::A => "drive-a-remove-disc",
                    Drive::B => "drive-b-remove-disc",
                };
                if let Err(error) = Command::new(eject).and_then(|command| command.execute(self)) {
                    return Err(format!("{instruction}: {error}"));
                }
                self.script.push_front((self.line, instruction.clone()));
                let target = self.motherboard.t_state_counter().value()
                    + DISC_CHANGE_US as usize * T_STATES_PER_UNIT;
                self.waiting = Some(self::Wait::Until(target));
            }
            // taken as the VSYNC starts
            Screenshot {
                wait_vsync: true,
                scale,
            } => {
                self.script.push_front((
                    self.line,
                    Screenshot {
                        wait_vsync: false,
                        scale: *scale,
                    },
                ));
                self.waiting = Some(self::Wait::VsyncOff);
            }
            Snapshot { wait_vsync: true } => {
                self.script
                    .push_front((self.line, Snapshot { wait_vsync: false }));
                self.waiting = Some(self::Wait::VsyncOff);
            }
            DiskDir(dir) => self.base_dir = resolve(&self.base_dir, dir.as_str()),
            ScreenshotName(name) => self.screenshot_name = Some(name.as_str().to_owned()),
            ScreenshotDir(dir) => {
                self.screenshot_dir = PathBuf::from(dir.as_str().replace('\\', "/"))
            }
            SnapshotName(name) => self.snapshot_name = Some(name.as_str().to_owned()),
            SnapshotDir(dir) => self.snapshot_dir = Some(resolve(&self.base_dir, dir.as_str())),
            TapeDir(dir) => self.tape_dir = Some(resolve(&self.base_dir, dir.as_str())),
            CslLoad(name) => {
                let dir = self.base_dir.clone();
                self.load_script(name.as_str(), &dir)
                    .map_err(|e| format!("csl_load: {e}"))?;
            }
            Reset(_)
            | DiskInsert { .. }
            | TapeInsert(_)
            | TapePlay
            | TapeStop
            | TapeRewind
            | SnapshotLoad(_)
            | Snapshot { .. }
            | SnapshotVersion(_)
            | Screenshot { .. }
            | KeyDelay { .. }
            | KeyOutput(_)
            | KeyFromFile(_)
            | KeyboardWrite(_)
            | Joystick { .. } => {
                // the media the script names are needed: a script that cannot find them stops
                let needed = matches!(
                    instruction,
                    DiskInsert { .. } | TapeInsert(_) | SnapshotLoad(_) | KeyFromFile(_)
                );
                let played = self.elapsed_us();
                for command in self.commands_of(instruction)? {
                    let id = command.id;
                    match command.execute(self) {
                        Ok(Outcome::Done(Some(message))) if self.verbose => {
                            eprintln!("[{:>9} µs] {id}: {message}", self.elapsed_us())
                        }
                        Ok(Outcome::Done(_)) => {}
                        Ok(Outcome::NeedsArg(_)) => {
                            self.note(format!("{instruction}: {id} needs an argument"))
                        }
                        Err(error) if needed => return Err(format!("{instruction}: {error}")),
                        Err(error) => self.note(format!("{instruction}: {error}")),
                    }
                }
                if matches!(instruction, Reset(ResetType::Soft)) {
                    // the same machine goes on, maybe with its clock from 0
                    let counted = self.elapsed_us() - self.elapsed_before_reset_us;
                    self.elapsed_before_reset_us = played.saturating_sub(counted);
                }
                if matches!(instruction, SnapshotLoad(_) | Reset(ResetType::Soft)) {
                    // the snapshot's keyboard, not the keys typed before
                    self.key_events.clear();
                    self.keys_busy_until = 0;
                }
            }
        }
        Ok(())
    }

    /// The commands an instruction acting on the machine or its media is played with: the
    /// ones of the menus, the files it names given as bytes.
    fn commands_of(&mut self, instruction: &CslInstruction) -> Result<Vec<Command>, String> {
        use CslInstruction::*;
        let command = |id: &str, arg: Option<Arg>| {
            match arg {
                Some(arg) => Command::with_arg(id, arg),
                None => Command::new(id),
            }
            .map_err(|e| e.to_string())
        };
        Ok(match instruction {
            Reset(kind) => return self.reset_commands(*kind),
            DiskInsert { drive, filename } => {
                // `games.zip#side b.dsk`: the archive is the file to find
                let (path, _) = split_disc_spec(filename.as_str());
                let data = self
                    .files
                    .disc(&self.base_dir, path, &mut self.report.ignored)?;
                let id = match drive {
                    Drive::A => "drive-a-select-disc",
                    Drive::B => "drive-b-select-disc",
                };
                vec![command(
                    id,
                    Some(Arg::Bytes {
                        name: filename.as_str().to_owned(),
                        data,
                    }),
                )?]
            }
            TapeInsert(name) => {
                let dir = self
                    .tape_dir
                    .clone()
                    .unwrap_or_else(|| self.base_dir.clone());
                let data = self.files.tape(&dir, name.as_str())?;
                // inserted, not playing: tape_play presses PLAY
                vec![
                    command(
                        "tape-insert",
                        Some(Arg::Bytes {
                            name: name.as_str().to_owned(),
                            data,
                        }),
                    )?,
                    command("tape-stop", None)?,
                ]
            }
            TapePlay => vec![command("tape-play", None)?],
            TapeStop => vec![command("tape-stop", None)?],
            TapeRewind => vec![command("tape-rewind", None)?],
            SnapshotLoad(name) => {
                let dir = self
                    .snapshot_dir
                    .clone()
                    .unwrap_or_else(|| self.base_dir.clone());
                let data = self.files.snapshot(&dir, name.as_str())?;
                vec![command(
                    "snapshot-load",
                    Some(Arg::Bytes {
                        name: name.as_str().to_owned(),
                        data,
                    }),
                )?]
            }
            Snapshot { .. } => vec![self.snapshot_command("bemu")?],
            SnapshotVersion(version) => {
                if *version == cpclib_csl::SnapshotVersion::V1 {
                    self.note("snapshot_version 1: not written, a version 3 instead".to_owned());
                }
                vec![command(
                    match version {
                        cpclib_csl::SnapshotVersion::V2 => "snapshot-version-2",
                        // the V1 one is not written any more: the closest
                        cpclib_csl::SnapshotVersion::V1 | cpclib_csl::SnapshotVersion::V3 => {
                            "snapshot-version-3"
                        }
                    },
                    None,
                )?]
            }
            // named by the runner (see the request)
            Screenshot { scale, .. } => {
                // the zoom for the request the command makes
                self.screenshot_scale = *scale;
                vec![command("screenshot-save", Some(Arg::Path(PathBuf::new())))?]
            }
            KeyDelay {
                press_delay,
                delay_after_key,
                delay_after_cr,
            } => vec![command(
                "autotype-delays",
                Some(Arg::Text(format!(
                    "{press_delay} {} {}",
                    delay_after_key.unwrap_or(*press_delay),
                    delay_after_cr.or(*delay_after_key).unwrap_or(*press_delay)
                ))),
            )?],
            KeyOutput(output) => vec![command(
                "autotype-text",
                Some(Arg::Text(csl_text(output.elements()))),
            )?],
            KeyFromFile(name) => {
                let data = self.files.text(&self.base_dir, name.as_str())?;
                vec![command(
                    "autotype-file",
                    Some(Arg::Bytes {
                        name: name.as_str().to_owned(),
                        data,
                    }),
                )?]
            }
            KeyboardWrite(rows) => vec![command(
                "keyboard-write",
                Some(Arg::Text(
                    rows.iter()
                        .map(|row| format!("{row:02X}"))
                        .collect::<Vec<_>>()
                        .join(" "),
                )),
            )?],
            Joystick { port, input } => vec![command(
                "joystick-write",
                Some(Arg::Text(format!("{port} {input}"))),
            )?],
            _ => Vec::new(),
        })
    }

    /// The command that saves a snapshot, named by `snapshot_name`, or else `name`.
    fn snapshot_command(&mut self, name: &str) -> Result<Command, String> {
        let stem = self
            .snapshot_name
            .clone()
            .unwrap_or_else(|| name.to_owned());
        let file = self.numbered(stem.trim_end_matches(".sna"), "sna");
        let dir = self.snapshot_dir.as_ref().unwrap_or(&self.base_dir);
        let arg = if self.files.on_disk() {
            Arg::Path(dir.join(file))
        } else {
            Arg::Text(file)
        };
        Command::with_arg("snapshot-save", arg).map_err(|e| e.to_string())
    }

    /// `reset`: the machine the script chose (`cpc_model`, `crtc_select`, `gate_array`,
    /// `memory_exp`, `rom_config`) set with the commands of the Machine menu, then switched off
    /// and on (Machine > Power cycle), or reset with its memory kept (`reset soft`).
    fn reset_commands(&mut self, kind: ResetType) -> Result<Vec<Command>, String> {
        use cpclib_csl::MemoryExpansion::*;
        let mut ids: Vec<String> = Vec::new();
        let mb = &self.motherboard;
        let model = self.model.unwrap_or(self.base.model());
        if model != mb.model() {
            ids.push(format!("machine-platform-{}", platform_id(model)));
        }
        // a CPC+'s CRTC is in its ASIC
        if !model.is_plus() {
            ids.push(format!(
                "machine-crtc-{}",
                crate::commands::crtc_choice(self.crtc)
            ));
        }
        ids.push(
            match self.gate_array {
                bemu_chips::ga::GateArrayType::Ga40010 => "machine-ga-40010",
                _ => "machine-ga-40007",
            }
            .to_owned(),
        );
        ids.push(match self.memory_exp {
            Kb128 => match self.base.ram_kb() {
                Some(kb) => format!("machine-ram-{kb}"),
                None => "machine-ram-default".to_owned(),
            },
            Kb256Standard | Kb256Silicon => "machine-ram-256".to_owned(),
            Kb512DkTronics => "machine-ram-512".to_owned(),
            Mb4 => "machine-ram-4160".to_owned(),
        });
        let mut commands = ids
            .iter()
            .map(|id| Command::new(id).map_err(|e| e.to_string()))
            .collect::<Result<Vec<_>, _>>()?;
        if let Some((name, data)) = self.cartridge.clone().filter(|_| model.is_plus()) {
            commands.push(
                Command::with_arg("cartridge-insert", Arg::Bytes { name, data })
                    .map_err(|e| e.to_string())?,
            );
        }
        for (place, file, bytes) in &self.roms {
            let (command, file) = match place {
                RomPlace::Upper(slot) => ("rom-load", format!("{slot}={file}")),
                RomPlace::Lower => ("rom-lower-load", file.clone()),
                RomPlace::Multiface2 => ("multiface-select-rom", file.clone()),
            };
            let arg = match bytes {
                Some(data) => Arg::Bytes { name: file, data: data.clone() },
                None => Arg::Text(file),
            };
            commands.push(Command::with_arg(command, arg).map_err(|e| e.to_string())?);
        }
        let reset = match kind {
            ResetType::Hard => "machine-reset-hard",
            ResetType::Soft => "machine-reset-soft",
        };
        commands.push(Command::new(reset).map_err(|e| e.to_string())?);
        Ok(commands)
    }

    /// `stem.ext`, or `stem_N.ext` the Nth time the name is used.
    fn numbered(&mut self, stem: &str, extension: &str) -> String {
        let count = self.taken.entry(format!("{stem}.{extension}")).or_insert(0);
        let file = if *count == 0 {
            format!("{stem}.{extension}")
        } else {
            format!("{stem}_{count}.{extension}")
        };
        *count += 1;
        file
    }

    // ------------------------------------------------------------- machine

    /// Machine > Power cycle: the machine built again as it is configured now (model, CRTC,
    /// Gate Array, RAM, cartridge, upper ROMs), from the base the runner was given; the discs,
    /// the tape and the sound recorded so far go in the new one.
    fn rebuild(&mut self) {
        if self.verbose {
            eprintln!("[{:>9} µs] reset, CRTC {}", self.elapsed_us(), self.crtc);
        }
        self.elapsed_before_reset_us = self.elapsed_us();
        let live = &self.motherboard;
        let mut builder = self.base;
        builder
            .set_crtc(live.crtc_type())
            .set_gate_array_type(live.gate_array_type())
            .enable_interruptions();
        if live.model() != self.base.model() {
            builder.set_model(live.model());
        }
        let mut motherboard = builder.build();
        let previous = &mut self.motherboard;
        // how finely the machine is stepped is its host's choice (the command line's, the
        // window's menu, a page's `setPrecision`), and what its host said of its own speed:
        // the script's reset changes neither
        motherboard.set_precision(previous.precision());
        motherboard.set_fallback(previous.fallback());
        self.base.set_precision(previous.precision());
        // what the reset could not keep, for the report
        let mut lost = Vec::new();
        if motherboard.total_ram_kb() != previous.total_ram_kb() {
            if let Err(e) = motherboard.set_total_ram_kb(Some(previous.total_ram_kb())) {
                lost.push(format!("reset: the RAM not kept: {e}"));
            }
        }
        for slot in 0..=255 {
            if motherboard.upper_rom(slot) != previous.upper_rom(slot) {
                let rom = previous.upper_rom(slot).map(<[u8]>::to_vec);
                if let Err(e) = motherboard.set_upper_rom(slot, rom.as_deref()) {
                    lost.push(format!("reset: the ROM of slot {slot} not kept: {e}"));
                }
            }
        }
        if motherboard.lower_rom() != previous.lower_rom() {
            let rom = previous.lower_rom().map(<[u8]>::to_vec);
            if let Err(e) = motherboard.set_lower_rom(rom.as_deref()) {
                lost.push(format!("reset: the lower ROM not kept: {e}"));
            }
        }
        if let Some(cartridge) = previous
            .cartridge()
            .filter(|_| motherboard.model().is_plus())
        {
            motherboard.insert_cartridge(Some(cartridge.clone()));
            motherboard.restart();
        }
        // The sound recorded so far (and its settings) outlives the machine.
        motherboard
            .psg_mut()
            .take_audio_output_from(previous.psg_mut());
        motherboard.take_cassette_and_watches_from(previous);
        for unit in 0..2 {
            let fdc = motherboard.fdc_mut();
            fdc.set_drive_kind(drive(unit), self.drive_kinds[unit]);
            fdc.insert_image(drive(unit), previous.fdc().image(drive(unit)).cloned());
        }
        self.motherboard = motherboard;
        self.key_events.clear();
        self.keys_busy_until = 0;
        self.ssm_while_typing.clear();
        for note in lost {
            self.note(note);
        }
    }

    // ---------------------------------------------------------------- time

    /// The instructions up to the next one that something may follow: a frame, a due key event,
    /// an SSM request, the end of the wait or of `t_states` (one at least). Then whatever the
    /// last one made happen. Returns the SSM codes it raised.
    fn step(&mut self, t_states: usize) -> Vec<u16> {
        if let Some(hidden) = self.hidden.filter(|_| !self.unseen) {
            hidden.last_steps(&mut self.motherboard, &mut *self.monitor);
            return self.after_instruction();
        }
        let end = self.quiet_until(t_states);
        // (the instructions run in the monitor's own code: no call per tick through `dyn`)
        let frame = match (end, self.unseen) {
            (Some(end), true) => {
                self.motherboard.run_unseen_to(end);
                None
            }
            (None, true) => {
                self.motherboard.execute_next_opcode_no_video();
                None
            }
            (Some(end), false) => match self.monitor.run_to_frame(&mut self.motherboard, None, end - 1) {
                RunEnd::Frame(frame) => Some(frame),
                RunEnd::Trigger | RunEnd::Ssm | RunEnd::OutOfTime => None,
            },
            (None, false) => self.monitor.step(&mut self.motherboard),
        };
        if frame.is_some() {
            self.last_frame = frame;
            self.new_frame = true;
        }
        self.after_instruction()
    }

    /// The T-state the machine can run to with nothing to look at after each instruction, for
    /// `t_states` at most. None when the wait is for something of the machine.
    fn quiet_until(&self, t_states: usize) -> Option<usize> {
        let end = match self.waiting.as_ref()? {
            Wait::Until(target) | Wait::Typing(target) => *target,
            Wait::Ssm { deadline, .. } => *deadline,
            Wait::VsyncOff | Wait::VsyncOn | Wait::DriveOnOff { .. } => return None,
        };
        let key = self.key_events.front().map_or(end, |event| event.due_t_states);
        let now = self.motherboard.t_state_counter().value();
        let left = |at: usize| if reached(now, at) { 0 } else { at.wrapping_sub(now) };
        // (none at the counter's last value)
        now.checked_add(1)?;
        Some(now.saturating_add(left(end).min(left(key)).min(t_states).max(1)))
    }

    fn after_instruction(&mut self) -> Vec<u16> {
        self.apply_due_key_events();
        let codes = self.motherboard.cpu_mut().take_ssm_codes();
        for &code in &codes {
            self.report.ssm_codes.push(code);
            match code {
                SSM_WAIT_RELEASE => {}
                SSM_NAMED_SNAPSHOT => {
                    let name = format!("BEMU_{}_{code:04X}", self.crtc.number());
                    self.log
                        .push(self.elapsed_us(), format!("SSM 0x{code:04X}: snapshot"));
                    let saved = self
                        .snapshot_command(&name)
                        .and_then(|command| command.execute(self).map_err(|e| e.to_string()));
                    if let Err(error) = saved {
                        self.note(format!("snapshot {code:04X}: {error}"));
                    }
                }
                // the other FFxx are reserved: marks for other tools, no picture
                0xff00.. if code != SSM_NAMED_SCREENSHOT => {}
                // one frame later the picture is the same: the Shaker
                // programs draw once then spin
                code => {
                    let name = (code == SSM_NAMED_SCREENSHOT)
                        .then(|| self.screenshot_name.clone())
                        .flatten();
                    if let Err(error) = self.screenshot(Some(code), name.as_deref(), None) {
                        let note = format!("screenshot {code:04X}: {error}");
                        self.log.push(self.elapsed_us(), format!("note: {note}"));
                        self.note(note);
                    }
                }
            }
        }
        codes
    }

    /// Bounded: a script waiting for a code that never comes must not hang an unattended run
    /// forever.
    ///
    /// A code the program raised while the previous `key_output` was still being typed counts:
    /// the script's `key_output ' '` then `wait_ssm0000` waits for the program's answer to the key,
    /// which comes before `key_output` is over (it also waits the third `key_delay`, 400 ms in
    /// the Shaker scripts). Without it every such wait ran into its timeout (Shaker module E).
    fn wait_for_ssm_code(&mut self, code: u16, instruction: &'static str) {
        if std::mem::take(&mut self.ssm_while_typing).contains(&code) {
            return;
        }
        let deadline = self.motherboard.t_state_counter().value()
            + self.wait_timeout_us as usize * T_STATES_PER_UNIT;
        self.waiting = Some(Wait::Ssm {
            code,
            deadline,
            instruction,
            raised: false,
        });
    }

    // ------------------------------------------------------------ keyboard

    /// `key_output`: types the keys one after the other and only then lets the script go on: each key
    /// is held `press` and followed by `after_key`, and the third `key_delay` value is waited once the
    /// whole output is typed (the standard says "after a CR"). The Shaker scripts are timed that way
    /// (CPCSyntaxError plays them so too): their waits after a key are often shorter than the test
    /// they wait for (`wait 2200000 ; 2315008` for AI's second screen) and only add up with the
    /// typing time, otherwise the next key lands while the test still runs and the rest of the
    /// module is out of step.
    fn schedule_keys(&mut self, elements: &[KeyElement]) {
        let now = self.motherboard.t_state_counter().value();
        // (the time of the last keys, once they are all typed, is over)
        let busy = !self.key_events.is_empty() && !reached(now, self.keys_busy_until);
        let mut at = if busy { self.keys_busy_until } else { now };
        let delays = self.settings.typing.unwrap_or_default();
        let units = |us: u64| us as usize * T_STATES_PER_UNIT;

        let mut no_delay_next = false;
        for element in elements {
            if matches!(element, KeyElement::Special(SpecialKey::NoDelayNextKey)) {
                no_delay_next = true;
                continue;
            }
            let Some(keys) = keys_of(element, self.motherboard.keyboard_layout()) else {
                self.report.ignored.push(format!("key {element}"));
                continue;
            };
            self.key_events.push_back(KeyEvent {
                due_t_states: at,
                keys: keys.clone(),
                pressed: true,
            });
            at += units(delays.press_us);
            self.key_events.push_back(KeyEvent {
                due_t_states: at,
                keys,
                pressed: false,
            });
            if !std::mem::take(&mut no_delay_next) {
                at += units(delays.after_key_us);
            }
        }
        at += units(delays.after_text_us);
        self.keys_busy_until = at;
        // the script goes on once the keys are typed
        self.ssm_while_typing.clear();
        self.waiting = Some(Wait::Typing(at));
    }

    fn apply_due_key_events(&mut self) {
        while let Some(event) = self.key_events.front() {
            if !reached(self.motherboard.t_state_counter().value(), event.due_t_states) {
                break;
            }
            let event = self.key_events.pop_front().unwrap();
            for key in event.keys {
                self.motherboard
                    .keyboard_mut()
                    .set_pressed(key, event.pressed);
            }
        }
    }

    // --------------------------------------------------------- screenshots

    /// Save the last whole frame the monitor displayed (the next one when there is none yet).
    /// Zoomed by `scale` when given (resized without moiré, [`bemu_display::display::resize`]), the file
    /// named with its width (`<name>-<width>`) unless the script named it.
    fn screenshot(
        &mut self,
        ssm_code: Option<u16>,
        name: Option<&str>,
        scale: Option<cpclib_csl::ScreenshotScale>,
    ) -> Result<(), String> {
        if self.no_screenshots {
            return Ok(());
        }
        let start = self.motherboard.t_state_counter().value();
        while self.last_frame.is_none() {
            if self.motherboard.t_state_counter().value() - start > MAX_FRAME_T_STATES {
                let crtc = self.motherboard.crtc_registers();
                return Err(format!(
                    "the machine displays no complete frame (R0-R9: {:?}, PC {:04X})",
                    &crtc[..10],
                    self.motherboard.pc()
                ));
            }
            self.last_frame = self.monitor.step(&mut self.motherboard);
            self.apply_due_key_events();
            self.new_frame |= self.last_frame.is_some();
        }
        let frame = self.last_frame.clone().unwrap();
        let frame = match &mut self.display {
            Some(filter) => filter.render_to_image(&frame),
            // the monitor's frame has each line once: twice, the screen's shape
            None => image::imageops::resize(
                &frame,
                frame.width(),
                frame.height() * 2,
                image::imageops::FilterType::Nearest,
            ),
        };
        let frame = match scale {
            Some(scale) => {
                let (width, height) = scale.apply(frame.width(), frame.height());
                bemu_display::display::resize::resize(&frame, width, height)
            }
            None => frame,
        };

        let stem = match (name, ssm_code) {
            (Some(name), _) => name.trim_end_matches(".png").to_owned(),
            (None, Some(code)) => match (self.module, self.manifest) {
                (Some(module), Some(manifest)) => manifest.file_stem(module, self.crtc.number(), code),
                _ => format!("BEMU_{}_{code:04X}", self.crtc.number()),
            },
            (None, None) => format!("BEMU_{}", self.crtc.number()),
        };
        // a zoomed picture the script did not name: its width tells it from the full one
        let stem = match (scale, name) {
            (Some(_), None) => format!("{stem}-{}", frame.width()),
            _ => stem,
        };
        let count = self.taken.entry(stem.clone()).or_insert(0);
        let file = if *count == 0 {
            format!("{stem}.png")
        } else {
            format!("{stem}_{count}.png")
        };
        *count += 1;

        let path = self.screenshots.save(&self.screenshot_dir, &file, &frame)?;
        if self.verbose {
            eprintln!("[{:>9} µs] {}", self.elapsed_us(), path.display());
        }
        // in the log: on the instruction that asked for it, on a line of its own for an SSM code
        let picture = log_picture(&frame);
        if let Some(code) = ssm_code {
            self.log
                .push(self.elapsed_us(), format!("SSM 0x{code:04X}: screenshot"));
        }
        if let Some(entry) = self.log.entries().last_mut() {
            entry.picture = Some((path.clone(), std::sync::Arc::new(picture)));
        }
        self.report.screenshots.push(Screenshot {
            path,
            ssm_code,
            crtc: self.crtc,
            at_us: self.elapsed_us(),
        });
        Ok(())
    }
}

/// The runner is what the commands of the script act on: its machine, its settings (typing
/// delays, snapshot version); the screenshots go to its sink, the files it writes to its disk or
/// its report.
impl CommandTarget for CslRunner {
    fn motherboard(&self) -> &Motherboard {
        &self.motherboard
    }
    fn motherboard_mut(&mut self) -> &mut Motherboard {
        &mut self.motherboard
    }
    fn settings(&self) -> Option<&HostSettings> {
        Some(&self.settings)
    }
    fn settings_mut(&mut self) -> Option<&mut HostSettings> {
        Some(&mut self.settings)
    }
    fn has_file_system(&self) -> bool {
        self.files.on_disk()
    }
    fn csl_running(&self) -> bool {
        true
    }
    fn can(&self, request: &HostRequest) -> bool {
        matches!(
            request,
            HostRequest::Screenshot(_) | HostRequest::SaveFile { .. }
        )
    }
    fn request(&mut self, request: HostRequest) -> Result<(), CommandError> {
        match request {
            // the name `screenshot_name` gave, the runner's own otherwise
            HostRequest::Screenshot(path) => {
                let name = path
                    .filter(|path| !path.as_os_str().is_empty())
                    .map(|path| path.display().to_string())
                    .or_else(|| self.screenshot_name.clone());
                let scale = self.screenshot_scale.take();
                if let Err(error) = self.screenshot(None, name.as_deref(), scale) {
                    self.note(format!("screenshot: {error}"));
                }
                Ok(())
            }
            HostRequest::SaveFile { name, data } => {
                self.report.files.push((name, data));
                Ok(())
            }
            _ => Err(CommandError::Unsupported),
        }
    }

    /// `key_output` typed on the runner's clock, the script waiting for the keys.
    fn type_text(&mut self, text: &str) -> Result<(), CommandError> {
        let output = cpclib_csl::KeyOutput::try_from(text).map_err(CommandError::Invalid)?;
        self.schedule_keys(output.elements());
        Ok(())
    }

    fn power_cycle(&mut self) {
        self.rebuild();
    }
}

// ---------------------------------------------------------------- helpers

/// `elements` as the text of an Auto-type command: escaped as CSL writes them, quoted (what
/// [`cpclib_csl::KeyOutput::try_from`] reads back as they are).
fn csl_text(elements: &[KeyElement]) -> String {
    fn push(text: &mut String, element: &KeyElement) {
        match element {
            KeyElement::Character(c @ ('\'' | '{' | '}' | '\\')) => {
                text.push_str(&format!("\\({c})"))
            }
            KeyElement::Simultaneous(elements) => {
                text.push('{');
                for element in elements {
                    push(text, element);
                }
                text.push('}');
            }
            element => text.push_str(&element.to_string()),
        }
    }
    let mut text = String::from("'");
    for element in elements {
        push(&mut text, element);
    }
    text.push('\'');
    text
}

/// The id of `model` in the Machine > Platform commands.
fn platform_id(model: bemu_core::motherboard::CpcModel) -> &'static str {
    use bemu_core::motherboard::CpcModel::*;
    match model {
        Cpc464 => "cpc464",
        Cpc664 => "cpc664",
        Cpc6128 => "cpc6128",
        Cpc464Plus => "cpc464plus",
        Cpc6128Plus => "cpc6128plus",
        Gx4000 => "gx4000",
    }
}

/// Published Shaker scripts have shipped with a `disk_insert` naming a
/// disc from a previous release that is no longer in the package (e.g.
/// `SHAKER-A-0.CSL` still says `shaker26.dsk`, present only as
/// `shaker27.dsk`) - real players reportedly get away with this because
/// whatever disc the emulator already had mounted stays in the drive
/// when the named one fails to load. Since there is nothing "already
/// mounted" here, the fallback instead looks for the one disc image
/// that actually sits near the script and uses that.
fn only_disc_image_nearby(
    base_dir: &Path,
    wanted: &str,
    notes: &mut Vec<String>,
) -> Option<PathBuf> {
    let mut found: Vec<PathBuf> = Vec::new();
    for dir in base_dir.ancestors().take(3) {
        let Ok(entries) = std::fs::read_dir(dir) else {
            continue;
        };
        for entry in entries.flatten() {
            let path = entry.path();
            let is_disc = path
                .extension()
                .is_some_and(|ext| ext.eq_ignore_ascii_case("dsk"));
            if is_disc && !found.contains(&path) {
                found.push(path);
            }
        }
        if !found.is_empty() {
            break; // a closer directory's discs take priority
        }
    }
    match found.as_slice() {
        [only] => {
            notes.push(format!(
                "disk_insert: {wanted:?} not found, using {} instead",
                only.display()
            ));
            Some(only.clone())
        }
        _ => None, // none, or too ambiguous to guess
    }
}

fn drive_unit(drive: Drive) -> usize {
    match drive {
        Drive::A => 0,
        Drive::B => 1,
    }
}

fn drive(unit: usize) -> FdcDrive {
    if unit == 0 { FdcDrive::A } else { FdcDrive::B }
}

/// CSL type names to ours (`1` is a 1A).
fn crtc_type(model: CslCrtc) -> CrtcType {
    match model {
        CslCrtc::Type0 => CrtcType::Crtc0,
        CslCrtc::Type1 | CslCrtc::Type1A => CrtcType::Crtc1A,
        CslCrtc::Type1B => CrtcType::Crtc1B,
        CslCrtc::Type2 => CrtcType::Crtc2,
        CslCrtc::Type3 => CrtcType::Crtc3,
        CslCrtc::Type4 => CrtcType::Crtc4,
    }
}

/// CSL files come from Windows: backslashes, arbitrary case, sometimes a
/// dangling BOM.
fn read_text(path: &Path) -> Result<String, String> {
    let bytes = std::fs::read(path).map_err(|e| format!("{}: {e}", path.display()))?;
    let text = String::from_utf8_lossy(&bytes);
    Ok(text.trim_start_matches('\u{feff}').to_owned())
}

fn resolve(base: &Path, name: &str) -> PathBuf {
    let name = name.replace('\\', "/");
    let name = name.strip_prefix("Z:").unwrap_or(&name);
    let path = Path::new(name);
    if path.is_absolute() {
        path.to_path_buf()
    } else {
        base.join(path)
    }
}

/// `path` if it exists, else the entry of its directory that differs only by case.
fn find_case_insensitive(path: &Path) -> Option<PathBuf> {
    if path.exists() {
        return Some(path.to_path_buf());
    }
    let wanted = path.file_name()?.to_string_lossy().to_lowercase();
    std::fs::read_dir(path.parent()?)
        .ok()?
        .flatten()
        .find(|entry| entry.file_name().to_string_lossy().to_lowercase() == wanted)
        .map(|entry| entry.path())
}

pub use bemu_input::keyboard::keys_of_char;


pub use bemu_basic::typist::{keys_of, keys_of_text};

#[cfg(test)]
mod test {
    use super::*;

    #[test]
    fn a_text_is_typed_with_the_csl_codes() {
        use CpcKey::*;
        let keys = keys_of_text(r"|rz\(RET)\(ESC)", KeyboardLayout::default()).unwrap();
        assert_eq!(
            keys,
            vec![vec![Shift, At], vec![R], vec![Z], vec![Return], vec![Esc]]
        );
    }

    #[test]
    fn a_key_output_goes_through_the_autotype_text_unchanged() {
        for script in [
            r#"key_output 'RUN"DISC"\(RET)'"#,
            r"key_output '\(')\({)\(})\(\)a{\(SHI)\(CTR)x}\(KOF)b'",
        ] {
            let instructions = parse_csl_with_rich_errors(script, None).unwrap();
            let Some(CslInstruction::KeyOutput(output)) =
                instructions.instructions().first().cloned()
            else {
                panic!("{script}: {instructions:?}");
            };
            let text = csl_text(output.elements());
            let back = cpclib_csl::KeyOutput::try_from(text.as_str()).unwrap();
            assert_eq!(back, output, "{script} -> {text}");
        }
    }

    #[test]
    fn a_group_in_braces_is_one_stroke() {
        use CpcKey::*;
        let keys = keys_of_text(r"a{\(CTR)h}\(RET)", KeyboardLayout::default()).unwrap();
        assert_eq!(keys, vec![vec![A], vec![Control, H], vec![Return]]);
        // braces around plain characters are only characters
        let keys = keys_of_text("{h}", KeyboardLayout::default()).unwrap();
        assert_eq!(keys.len(), 3);
    }

    #[test]
    fn characters_map_to_the_keys_of_a_uk_keyboard() {
        assert_eq!(keys_of_char('r'), Some(vec![CpcKey::R]));
        assert_eq!(keys_of_char('R'), Some(vec![CpcKey::Shift, CpcKey::R]));
        assert_eq!(keys_of_char('"'), Some(vec![CpcKey::Shift, CpcKey::Digit2]));
        assert_eq!(keys_of_char('7'), Some(vec![CpcKey::Digit7]));
        assert_eq!(keys_of_char('é'), None);
    }

    #[test]
    fn simultaneous_keys_are_pressed_together_once() {
        let group = KeyElement::Simultaneous(vec![
            KeyElement::Character('A'),
            KeyElement::Special(SpecialKey::Shift),
        ]);
        assert_eq!(
            keys_of(&group, KeyboardLayout::Uk),
            Some(vec![CpcKey::Shift, CpcKey::A])
        );
    }

    #[test]
    fn windows_paths_are_resolved_case_insensitively() {
        let base = Path::new("/base");
        assert_eq!(
            resolve(base, r"sub\SHAKE.CSL"),
            Path::new("/base/sub/SHAKE.CSL")
        );
        assert_eq!(resolve(base, r"Z:\tmp\a.dsk"), Path::new("/tmp/a.dsk"));
    }

    /// `snapshot_load` (looked up in `snapshot_dir`) gives the machine the snapshot's state.
    #[test]
    fn snapshot_load_restores_the_machine() {
        use cpclib::sna::{Snapshot, SnapshotFlag, SnapshotVersion};
        let dir = std::env::temp_dir().join(format!("bemu_csl_sna_{}", std::process::id()));
        std::fs::create_dir_all(dir.join("snaps")).unwrap();
        let mut snapshot = Snapshot::default();
        snapshot.set_value(SnapshotFlag::Z80_PC, 0x4000).unwrap();
        snapshot
            .set_value(SnapshotFlag::CRTC_REG(Some(1)), 32)
            .unwrap();
        snapshot
            .save(
                dir.join("snaps").join("T.SNA").to_str().unwrap(),
                SnapshotVersion::V2,
            )
            .unwrap();

        let mut runner = CslRunner::new(dir.join("out"));
        let report = runner.run_text(
            "csl_version 1.0\nsnapshot_dir 'snaps'\nsnapshot_load 'T.SNA'\n",
            &dir,
        );
        let _ = std::fs::remove_dir_all(&dir);
        report.unwrap();
        assert_eq!(runner.motherboard.crtc_regs_r(1), 32);
        assert_ne!(
            runner.motherboard.pc(),
            0,
            "the snapshot's PC (then a few frames run)"
        );
    }

    /// Screenshots kept in memory, shared with the test.
    #[derive(Clone, Default)]
    struct Collected(std::rc::Rc<std::cell::RefCell<Vec<(String, image::RgbImage)>>>);

    impl ScreenshotSink for Collected {
        fn save(
            &mut self,
            dir: &Path,
            file: &str,
            frame: &image::RgbImage,
        ) -> Result<PathBuf, String> {
            self.0.borrow_mut().push((file.to_owned(), frame.clone()));
            Ok(dir.join(file))
        }
    }

    /// `screenshot 0.25` and `screenshot 200px` take the same frame, zoomed down and named by
    /// their width; `screenshot_name` names a zoomed one as it says.
    #[test]
    fn a_screenshot_is_zoomed_as_the_script_says() {
        let script = "csl_version 1.6\nreset\nwait 1000000\nscreenshot\nscreenshot 0.25\n\
                      screenshot 200px\nscreenshot_name 'small'\nscreenshot vsync 0.5\n";
        let shots = Collected::default();
        let mut runner = CslRunner::with_io(
            Box::new(MemFiles::default()),
            Box::new(shots.clone()),
            "out",
        );
        runner.run_text(script, ".").unwrap();
        let shots = shots.0.borrow();
        assert_eq!(shots.len(), 4);
        let (name, full) = &shots[0];
        let (w, h) = full.dimensions();
        assert_eq!(name, "BEMU_0.png");
        assert_eq!((w, h), (768, 544), "each line of the frame twice");
        assert_eq!(full.get_pixel(w / 2, 100), full.get_pixel(w / 2, 101));
        assert_eq!(shots[1].1.dimensions(), (w / 4, h / 4));
        assert_eq!(shots[1].0, format!("BEMU_0-{}.png", w / 4));
        assert_eq!(shots[2].1.width(), 200);
        assert_eq!(shots[2].0, "BEMU_0-200.png");
        assert_eq!(shots[3].0, "small.png");
        assert_eq!(shots[3].1.width(), w / 2);
    }

    /// The log lists the instructions played (not the comments), each screenshot on the
    /// instruction that took it, in a small copy.
    #[test]
    fn the_log_lists_the_instructions_and_their_pictures() {
        let script = "csl_version 1.0\n; a comment\nreset\nwait 1000000\nscreenshot\n";
        let mut runner = CslRunner::with_io(
            Box::new(MemFiles::default()),
            Box::new(Collected::default()),
            "out",
        );
        let log = runner.log();
        runner.run_text(script, ".").unwrap();
        let entries = log.entries();
        let texts: Vec<&str> = entries.iter().map(|e| e.text.as_str()).collect();
        assert_eq!(texts.len(), 3, "{texts:?}");
        assert!(texts[0].starts_with("reset"), "{texts:?}");
        assert!(texts[2].starts_with("screenshot"), "{texts:?}");
        assert!(entries[0].picture.is_none());
        let (path, picture) = entries[2].picture.as_ref().expect("its picture");
        assert_eq!(path, &Path::new("out").join("BEMU_0.png"));
        assert!(picture.width() <= LOG_PICTURE_WIDTH);
        // the screen's shape: the frame's lines shown twice (768 x 272 is 4:3 as 768 x 544)
        let ratio = picture.width() as f32 / picture.height() as f32;
        assert!(
            (ratio - 768.0 / 544.0).abs() < 0.05,
            "{:?}",
            picture.dimensions()
        );
        assert!(entries[1].at_us < entries[2].at_us);
    }

    /// Played a little at a time, a script does exactly what it does in one go: the same
    /// emulated time, codes and screenshots, and the frames come out on the way.
    #[test]
    fn a_script_advanced_step_by_step_plays_as_in_one_go() {
        let script = "csl_version 1.0\ncrtc_select 1\nreset\nwait 1500000\nkey_output 'print 1\\(RET)'\n\
                      wait 600000\nwait_vsyncoffon\nscreenshot\nwait 20000\nscreenshot\n";
        let whole = Collected::default();
        let mut runner = CslRunner::with_io(
            Box::new(MemFiles::default()),
            Box::new(whole.clone()),
            "out",
        );
        let expected = runner.run_text(script, ".").unwrap();

        let steps = Collected::default();
        let mut runner = CslRunner::with_io(
            Box::new(MemFiles::default()),
            Box::new(steps.clone()),
            "out",
        );
        runner.start_text(script, ".").unwrap();
        let mut frames = 0;
        let report = loop {
            match runner.advance(5_000).unwrap() {
                Progress::Running => {}
                Progress::Frame => frames += 1,
                Progress::Done(report) => break report,
            }
        };
        assert_eq!(report.elapsed_us, expected.elapsed_us);
        assert_eq!(report.ssm_codes, expected.ssm_codes);
        assert_eq!(report.ignored, expected.ignored);
        assert_eq!(*steps.0.borrow(), *whole.0.borrow(), "the same screenshots");
        assert_eq!(steps.0.borrow().len(), 2);
        // a frame every 19.968 ms (the monitor locks after a frame or two)
        let expected_frames = (report.elapsed_us / 19_968) as i64;
        assert!(
            (frames - expected_frames).abs() <= 3,
            "{frames} frames in {} µs",
            report.elapsed_us
        );
    }

    /// Files given as bytes are found by their name whatever the directory and case a script
    /// names them with; the only disc image given stands in for a disc not given.
    #[test]
    fn files_given_as_bytes_are_found_by_name() {
        let mut files = MemFiles::default();
        files.insert("Shaker27.DSK", vec![1]);
        files.insert("next.csl", b"\xef\xbb\xbfcsl_version 1.0".to_vec());
        let mut notes = Vec::new();
        let base = Path::new("x");
        assert_eq!(
            files.disc(base, r"Z:\discs\SHAKER27.dsk", &mut notes),
            Ok(vec![1])
        );
        assert!(notes.is_empty());
        assert_eq!(files.disc(base, "shaker26.dsk", &mut notes), Ok(vec![1]));
        assert_eq!(notes.len(), 1, "the substitution is noted");
        assert_eq!(
            files.script(base, "NEXT").map(|(_, text)| text),
            Ok("csl_version 1.0".to_owned())
        );
        assert!(files.snapshot(base, "a.sna").is_err());
        files.insert("other.dsk", vec![2]);
        assert!(
            files.disc(base, "shaker26.dsk", &mut notes).is_err(),
            "two discs: no guess"
        );
    }

    /// A cartridge `rom_config` names comes from the files given as bytes (a web page has no disc).
    #[test]
    fn a_cartridge_is_given_as_bytes() {
        let mut files = MemFiles::default();
        files.insert("Game.CPR", bemu_base::roms::PLUS_SYSTEM_UK.to_vec());
        assert_eq!(
            files.cartridge(Path::new("x"), "Z:/roms/game.cpr").map(|bytes| bytes.len()),
            Ok(bemu_base::roms::PLUS_SYSTEM_UK.len())
        );
        assert!(files.cartridge(Path::new("x"), "other.cpr").is_err());

        let mut runner = CslRunner::with_io(
            Box::new(files),
            Box::new(Collected::default()),
            "out",
        );
        runner
            .execute(&cpclib_csl::CslInstruction::RomConfig(cpclib_csl::RomConfig {
                num: 0,
                rom_type: cpclib_csl::RomType::Cartridge,
                filename: "game.cpr".into(),
            }))
            .unwrap();
        assert!(runner.cartridge.is_some());
    }

    /// An upper ROM `rom_config` names, given as bytes, is in its slot after the script's `reset`.
    #[test]
    fn an_upper_rom_is_given_as_bytes() {
        let mut files = MemFiles::default();
        files.insert("Tool.ROM", vec![0xa5; 0x4000]);
        let mut runner = CslRunner::with_io(Box::new(files), Box::new(Collected::default()), "out");
        runner
            .run_text("csl_version 1.1\nrom_config U 5 'Z:\\roms\\tool.rom'\nreset\n", "x")
            .unwrap();
        assert_eq!(runner.motherboard().upper_rom(5).map(|rom| rom[0]), Some(0xa5));
        // a ROM that is not given is an error, as it names a file
        let mut runner = CslRunner::with_io(Box::new(MemFiles::default()), Box::new(Collected::default()), "out");
        let error = runner.run_text("csl_version 1.1\nrom_config U 5 'other.rom'\nreset\n", "x").unwrap_err();
        assert!(error.contains("no such ROM"), "{error}");
    }

    /// The lower ROM and the ROMs of a CRO, by a script: in the machine after its `reset`.
    #[test]
    fn a_lower_rom_and_a_rom_of_a_cro_are_given_as_bytes() {
        use bemu_base::roms::cro::{Cro, Group, Rom, RomKind};
        let mut group = Group::new(2, "Two");
        group.roms = vec![
            Rom::new(RomKind::Low, 0, 0, "OS", vec![0x11; 0x4000]),
            Rom::new(RomKind::High, 6, 1, "TOOL", vec![0x22; 0x4000]),
        ];
        let mut files = MemFiles::default();
        files.insert("set.cro", Cro::from(vec![Group::new(0, "None"), group]).to_bytes());
        let mut runner = CslRunner::with_io(Box::new(files), Box::new(Collected::default()), "out");
        runner
            .run_text("csl_version 1.1\nrom_config L 0 'set.cro#2:OS'\nrom_config U 6 'set.cro#2:1'\nreset\n", "x")
            .unwrap();
        assert_eq!(runner.motherboard().upper_rom(6).map(|rom| rom[0]), Some(0x22));
        assert_eq!(runner.motherboard().lower_rom().map(|rom| rom[0]), Some(0x11));
    }

    /// A disc a script names is found inside a zip archive given, by its file name; a lone archive
    /// stands in for a disc not found.
    #[test]
    fn discs_are_found_in_given_archives() {
        use std::io::Write;
        let mut zip = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
        let options = zip::write::SimpleFileOptions::default();
        zip.start_file("dist/Demo.DSK", options).unwrap();
        zip.write_all(&[7]).unwrap();
        let archive = zip.finish().unwrap().into_inner();
        let mut files = MemFiles::default();
        files.insert("demo.zip", archive.clone());
        let (mut notes, base) = (Vec::new(), Path::new("x"));
        assert_eq!(files.disc(base, "DEMO.dsk", &mut notes), Ok(vec![7]));
        assert!(notes.is_empty());
        assert_eq!(
            files.disc(base, "other.dsk", &mut notes),
            Ok(archive),
            "the lone archive stands in"
        );
        assert_eq!(notes.len(), 1);
    }

    #[test]
    fn the_um6845r_names_are_crtc_1a_and_1b() {
        assert_eq!(crtc_type(CslCrtc::Type1), CrtcType::Crtc1A);
        assert_eq!(crtc_type(CslCrtc::Type1A), CrtcType::Crtc1A);
        assert_eq!(crtc_type(CslCrtc::Type1B), CrtcType::Crtc1B);
        assert_eq!(crtc_type(CslCrtc::Type4), CrtcType::Crtc4);
    }

    /// `joystick 0 right fire1` holds them down on line 9 (bit 3 right, bit 5 fire 1) until
    /// the next `joystick 0`; joystick 1 is line 6.
    #[test]
    fn a_joystick_is_held_until_released() {
        let mut runner = CslRunner::with_io(
            Box::new(MemFiles::default()),
            Box::new(Collected::default()),
            "out",
        );
        runner
            .run_text(
                "csl_version 1.6\nreset\njoystick 0 right fire1\nwait 1000\n",
                ".",
            )
            .unwrap();
        assert_eq!(
            runner.motherboard().keyboard().line(9),
            0xFF & !(1 << 3) & !(1 << 5)
        );
        runner
            .run_text(
                "csl_version 1.6\njoystick 1 up\nwait 1000\njoystick 0\nwait 1000\n",
                ".",
            )
            .unwrap();
        assert_eq!(runner.motherboard().keyboard().line(9), 0xFF);
        assert_eq!(runner.motherboard().keyboard().line(6), 0xFF & !1);
    }

    #[test]
    fn the_line_playing_is_known() {
        let mut runner =
            CslRunner::with_io(Box::new(MemFiles::default()), Box::new(Collected::default()), "out");
        let text = "; a script\ncsl_version 1.6\n\nwait 100\nwait 200000 ; long\nwait 100\n";
        runner.start_text(text, ".").unwrap();
        runner.advance(1000).unwrap();
        let playing = runner.log().playing().unwrap();
        assert_eq!((&*playing.text, playing.line), (text, 5));
        runner.run_text(text, ".").unwrap();
        assert!(runner.log().playing().is_none());
    }
}
