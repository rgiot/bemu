//! The emulator's commands: everything the menus, the command palette, the shortcuts and the
//! debug server can ask the emulator to do, in one place.
//!
//! The Command pattern, the Rust way:
//!
//! * [`CommandSpec`] - the registry, generated from `crates/bemu-commands/menu-ui.csv` (the menu specification)
//!   by `build.rs`: an id (`machine-crtc-1`), its place in the menus, its kind (action, toggle,
//!   radio, input...), its shortcut and what it does.
//! * [`Command`] - the command object: an id and its argument. It is what a menu item, the
//!   palette, a key or a debug server route creates, queues on the [`CommandBus`] (the invoker)
//!   and later [executes](Command::execute) on a [`CommandTarget`] (the receiver).
//! * [`CommandTarget`] - what a command acts on: the machine, the debugger, and the host's side
//!   (the window or the web page: the display, the sound, files...). The desktop window, the web
//!   page and the debug server each implement it; a host that cannot do something (the debug
//!   server cannot show a window) answers [`CommandError::Unsupported`], and the command shows
//!   disabled there.
//!
//! The machine changes made by commands keep the machine running: a CRTC of another type takes
//! over the registers and counters of the previous one, the RAM keeps its content when it grows,
//! the cards are plugged and unplugged with the power on.

// (before the modules: they write the names of the commands with `id!`)
include!(concat!(env!("OUT_DIR"), "/commands_id.rs"));

pub mod cards;
pub mod config;
mod execute;
#[cfg(feature = "debug")]
mod forms;
#[cfg(feature = "debug")]
pub use forms::form_for_debugger;
pub(crate) use execute::crtc_choice;
mod host;
pub mod palette;
mod shortcuts;

#[cfg(all(feature = "os-symbos", feature = "ext-m4", feature = "ext-albireo", feature = "ext-xmem"))]
pub use execute::symbos_set_up;
#[cfg(all(feature = "os-futureos", feature = "ext-m4", feature = "ext-albireo", feature = "ext-nova"))]
pub use execute::futureos_set_up;
#[cfg(all(feature = "os-impdos", feature = "ext-m4", feature = "ext-albireo", feature = "ext-xmem"))]
pub use execute::impdos_set_up;
pub use execute::{disc_editor, forget_changed_discs, state};
pub use host::{
    Arrange, DeviceFiles, FrameTime, FrameTimes, HostRequest, HostSettings, MediaPaths, Recording, RestoreMode, Speed, Theme, TypingDelays, View,
    DEFAULT_DEBUG_PORT, RECENT_DISCS,
};
pub use shortcuts::{parse_chords, Chord, ChordKey, KeyPressed, Modifier, Press, Shortcuts, Taken};

use std::collections::VecDeque;
use std::path::PathBuf;

use crate::debugger::DebugServer;
use bemu_core::motherboard::Motherboard;

/// How a command shows in a menu.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    /// Does something at once.
    Action,
    /// A checkable item: on or off.
    Toggle,
    /// One of a group of exclusive choices (the items of the same submenu).
    Radio,
    /// Needs an argument (a file, an address, a value): asked when not given.
    Input,
    /// Starts something that runs until its stop command (a recording).
    StartStop,
    /// A submenu filled at run time (recent discs).
    Submenu,
}

/// A command of the registry (one row of `crates/bemu-commands/menu-ui.csv`).
#[derive(Debug)]
pub struct CommandSpec {
    /// The command's name, `area-verb`, as the palette matches it.
    pub id: &'static str,
    /// Its place in the menus, the last element being the item's label.
    pub path: &'static [&'static str],
    pub kind: Kind,
    /// The command that stops what this one started.
    pub stop_id: Option<&'static str>,
    /// Its chords by default (`Emu+F5, Emu+F8`): see [`Shortcuts`] for the ones it has.
    pub shortcut: Option<&'static str>,
    /// What it is for.
    pub aim: &'static str,
    /// When it is available, what it asks.
    pub note: &'static str,
}

/// What a key of the saved configuration is of (its prefix in the `Config` column of
/// `crates/bemu-commands/menu-ui.csv`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Scope {
    /// The machine (`machine.key`): kept with the session, as its media are, and in a
    /// configuration file.
    Machine,
    /// A preference of the host that a configuration file holds too: the display, the keyboard.
    Display,
    /// A preference of the host alone (`host.key`): the sound, the interface, the debugger's
    /// options. Loading a configuration file leaves it as it is.
    Host,
}

/// A radio group of the saved configuration (the `Config` column of `crates/bemu-commands/menu-ui.csv`).
#[derive(Debug)]
pub(crate) struct ConfigGroup {
    /// Its key in the JSON.
    pub key: &'static str,
    pub scope: Scope,
    /// The commands of its items.
    pub items: &'static [&'static str],
    /// The item a configuration without the key (or File > Machine > Restore) goes back to.
    pub default: &'static str,
}

/// A value of the saved configuration: a number an input command sets, or a switch a toggle
/// command flips.
#[derive(Debug)]
pub(crate) struct ConfigValue {
    /// Its key in the JSON.
    pub key: &'static str,
    pub scope: Scope,
    /// The input command that sets it.
    pub id: &'static str,
}

include!(concat!(env!("OUT_DIR"), "/commands_table.rs"));

impl CommandSpec {
    /// The item's label: the last element of its menu path.
    pub fn label(&self) -> &'static str {
        self.path.last().copied().unwrap_or(self.id)
    }

    /// The menus leading to the item.
    pub fn menus(&self) -> &'static [&'static str] {
        &self.path[..self.path.len().saturating_sub(1)]
    }

    /// The radio group: the radio items of the same submenu are exclusive.
    pub fn group(&self) -> &'static [&'static str] {
        self.menus()
    }

}

/// The extensions of the file an input command asks when it is chosen in a menu, for the commands
/// that always ask one (a page lays its file input over the item, as a browser opens a file
/// chooser only from the user's own click). The commands that ask one only in some states
/// (toggles, a cartridge on a CPC without one) are not here.
pub fn file_picker(id: &str) -> Option<&'static [&'static str]> {
    const DISCS: &[&str] = &["dsk", "hfe", "zip", "7z", "rar", "gz"];
    const ROMS: &[&str] = execute::ROMS;
    const SOURCES: &[&str] = execute::SOURCES;
    const PROJECTS: &[&str] = execute::PROJECTS;
    Some(match id {
        "drive-a-select-disc" | "drive-a-insert-no-autorun" | "drive-b-select-disc" | "tools-disc-catalog" | "disc-editor-open" => DISCS,
        "tools-disc-convert" => &["dsk", "hfe"],
        "tape-insert" => bemu_media::tape::EXTENSIONS,
        "albireo-select-path" | "ulifac-select-usb" | "drive-a-gotek-image" | "drive-b-gotek-image" => &["img", "ima", "bin", "fat"],
        "snapshot-load" | "compare-file-a" | "compare-file-b" => &["sna"],
        // any file: the header tells whether it is one
        "load-file" | "run-file" | "program-put" | "program-start" | "memory-block-load" | "assembler-language-server" | "file-open" | "drive-a-import-file" | "drive-b-import-file" | "disc-editor-import" => &[],
        "music-open" => execute::open::SONGS,
        "config-load" => &["json"],
        "csl-load" | "csl-open" => &["csl"],
        "basic-open" => execute::open::LISTINGS,
        "assembler-open" => SOURCES,
        "build-project-open" => PROJECTS,
        "symbols-load" => &["sym", "lst", "txt", "asm"],
        "project-open" | "project-save-as" => execute::PROJECT_FILES,
        "source-map-load" => &["json", "map"],
        "pokes-load" => execute::POKES,
        "input-replay" => execute::INPUTS,
        "rom-lower-load" | "printer-select-rom" | "m4-select-rom" | "multiface-select-rom" | "imager-select-rom" | "hackit-select-rom"
        | "vortex-select-rom" => ROMS,
        "ulifac-select-firmware" => &["hex"],
        "willy-s2p-select-soundfont" => &["sf2"],
        "autotype-file" | "basic-load" | "basic-put" => &["txt", "bas", "asc"],
        "cartridge-insert" | "play2cpc-select-cartridge" => execute::CARTRIDGES,
        _ => return None,
    })
}

/// Whether the command `id` does not exist in this build, so that no menu, nor the palette, shows it
/// (the online catalogues and the assemblers are not on the web, nor without their feature).
pub fn absent(id: &str) -> bool {
    if matches!(id, "view-assembler" | "assembler-open" | "symbol-source" | "assembler-save" | "assembler-language-server"
        | "view-build" | "build-project-open" | "build-project-save" | "build-target" | "build-target-open" | "build-command" | "build-start"
        | "view-csl-script" | "view-basic-editor" | "csl-open" | "csl-save" | "basic-open" | "basic-save" | "cpclib-tools-download" | "cpclib-tools-automatically-toggle"
        | "cpclib-lsp-own-toggle") {
        return !cfg!(all(feature = "assembler", not(target_arch = "wasm32")));
    }
    if matches!(id, "view-states" | "state-keep" | "state-delete" | "view-media") {
        return cfg!(target_arch = "wasm32");
    }
    // (the other systems have no menu bar of their own)
    if id == "ui-menu-system-toggle" {
        return !cfg!(target_os = "macos");
    }
    matches!(id, "demozoo-open" | "pouet-open" | "cpc-power-open" | "cpc-rulez-open" | "nvg-open")
        && !cfg!(all(feature = "databases", feature = "gui", not(target_arch = "wasm32")))
}

/// A host key and the CPC key chosen for it, as the command `keyboard-key-choose` takes them.
pub fn key_choice(choice: &(bemu_core::input::HostKey, bemu_input::keyboard::CpcKey)) -> String {
    format!("{:?}={:?}", choice.0, choice.1)
}

/// Every command, in menu order.
pub fn all() -> &'static [CommandSpec] {
    COMMANDS
}

/// The command named `id`, or the start command `id` stops.
pub fn spec(id: &str) -> Option<&'static CommandSpec> {
    COMMANDS
        .iter()
        .find(|spec| spec.id == id || spec.stop_id == Some(id))
}

/// A command's argument.
#[derive(Clone, Debug, PartialEq)]
pub enum Arg {
    /// Text: what to type, an address or symbol, a value.
    Text(String),
    /// A number (a value, a slot, a port).
    Number(i64),
    /// A file or a folder of the host.
    Path(PathBuf),
    /// A file's content, where there is no file system (a web page): its name and bytes.
    Bytes { name: String, data: Vec<u8> },
}

impl Arg {
    /// The argument as text (a number as decimal, a path as given).
    pub fn text(&self) -> String {
        match self {
            Arg::Text(text) => text.clone(),
            Arg::Number(n) => n.to_string(),
            Arg::Path(path) => path.display().to_string(),
            Arg::Bytes { name, .. } => name.clone(),
        }
    }

    /// The argument as a number, written as [`bemu_base::numbers`] reads them (`-` before it for
    /// a negative one).
    pub fn number(&self) -> Result<i64, CommandError> {
        match self {
            Arg::Number(n) => Ok(*n),
            other => {
                let text = other.text();
                let t = text.trim();
                let value = match t.strip_prefix('-') {
                    Some(positive) => bemu_base::numbers::parse(positive).map(|value| -i64::from(value)),
                    None => bemu_base::numbers::parse(t).map(i64::from),
                };
                value.ok_or_else(|| CommandError::Invalid(format!("{t}: not a number")))
            }
        }
    }

    /// The file's name and content.
    pub fn bytes(&self) -> Result<(String, Vec<u8>), CommandError> {
        match self {
            Arg::Bytes { name, data } => Ok((name.clone(), data.clone())),
            Arg::Path(path) => std::fs::read(path)
                .map(|data| (path.display().to_string(), data))
                .map_err(|e| CommandError::Failed(format!("{}: {e}", path.display()))),
            Arg::Text(text) => Arg::Path(PathBuf::from(text)).bytes(),
            Arg::Number(_) => Err(CommandError::Invalid("a file is expected".into())),
        }
    }

    /// A path of the host (not a file given as bytes).
    pub fn path(&self) -> Result<PathBuf, CommandError> {
        match self {
            Arg::Path(path) => Ok(path.clone()),
            Arg::Text(text) => Ok(PathBuf::from(text)),
            _ => Err(CommandError::Unsupported),
        }
    }
}

/// What a command asks when it was given no argument.
#[derive(Clone, Debug, PartialEq)]
pub enum ArgKind {
    /// A file to read, with the extensions it may have.
    OpenFile(&'static [&'static str]),
    /// A file to write, with its extensions and a default name.
    SaveFile(&'static [&'static str], &'static str),
    /// A folder of the host.
    Folder,
    /// A line of text.
    Text,
    /// A CPU address, or a symbol.
    Address,
    /// A number between two bounds, with a default.
    Number { min: i64, max: i64, default: i64 },
    /// A decimal number between two bounds, with a default (the curvature: 1.5).
    Decimal { min: f64, max: f64, default: f64 },
    /// One of a list of values (`(value, label)`).
    Choice(&'static [(&'static str, &'static str)]),
    /// One of the values a file holds (`(value, label)`).
    Pick(Vec<(String, String)>),
    /// A line of the BASIC program in memory: its number, one of the program's (completed
    /// from them as it is typed).
    BasicLine,
    /// A position of the beam, `LINE,NOP` (line 0-311 since the frame started, NOP 0-63 in the
    /// line): typed, or clicked on the picture.
    BeamPosition,
    /// The definition of a counter, `NAME on line reset vsync backup LENGTH`
    /// ([`bemu_debug::counters::CounterBank::define_as`]): typed, or made in a form.
    Counter,
}

/// The question asked for an argument.
#[derive(Clone, Debug, PartialEq)]
pub struct ArgPrompt {
    pub id: &'static str,
    pub title: &'static str,
    pub kind: ArgKind,
}

/// Why a command did not run.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum CommandError {
    /// No command of that name.
    Unknown(String),
    /// This host cannot do it (the debug server has no window, a page no folders...).
    Unsupported,
    /// Not now (no disc to remove, not paused...).
    Unavailable(String),
    /// The argument is wrong.
    Invalid(String),
    /// It failed (a file that cannot be read...).
    Failed(String),
    /// The changes of the disc in that drive would be lost: to be asked first.
    UnsavedDisc(bemu_chips::fdc::FdcDrive),
}

impl std::fmt::Display for CommandError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            CommandError::Unknown(id) => write!(f, "{id}: no such command"),
            CommandError::Unsupported => write!(f, "not available here"),
            CommandError::Unavailable(why)
            | CommandError::Invalid(why)
            | CommandError::Failed(why) => f.write_str(why),
            CommandError::UnsavedDisc(drive) => write!(f, "drive {drive:?}: the disc has changes that are not saved"),
        }
    }
}

impl std::error::Error for CommandError {}

/// What a command did.
#[derive(Clone, Debug, PartialEq)]
pub enum Outcome {
    /// Done; with a message to show.
    Done(Option<String>),
    /// It needs an argument: ask it, then run the command again with it.
    NeedsArg(ArgPrompt),
}

pub(crate) type CommandResult = Result<Outcome, CommandError>;

/// How a command shows in the menus now.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct CommandState {
    /// It can run now.
    pub enabled: bool,
    /// Its check mark (a toggle on, the radio item selected, a recording running).
    pub checked: bool,
}

impl CommandState {
    pub(crate) const DISABLED: Self = Self {
        enabled: false,
        checked: false,
    };

    pub fn enabled(enabled: bool) -> Self {
        Self {
            enabled,
            checked: false,
        }
    }

    pub fn checked(checked: bool) -> Self {
        Self {
            enabled: true,
            checked,
        }
    }
}

/// The receiver of the commands: what they act on.
///
/// Only the machine is required; the rest is the host's (a window, a web page, the debug
/// server), each default saying the host has none.
pub trait CommandTarget {
    fn motherboard(&self) -> &Motherboard;
    fn motherboard_mut(&mut self) -> &mut Motherboard;

    /// The debugger: breakpoints, stepping, history, counters.
    fn debugger(&self) -> Option<&DebugServer> {
        None
    }
    fn debugger_mut(&mut self) -> Option<&mut DebugServer> {
        None
    }
    /// Both at once, for the commands that need the two.
    fn debugger_and_motherboard(&mut self) -> Option<(&mut DebugServer, &mut Motherboard)> {
        None
    }

    /// The host's settings: display, sound, speed... (`None`: a host without them).
    fn settings(&self) -> Option<&HostSettings> {
        None
    }
    fn settings_mut(&mut self) -> Option<&mut HostSettings> {
        None
    }

    /// Ask the host for what only it can do (a window, a file dialog, a recording...).
    fn request(&mut self, request: HostRequest) -> Result<(), CommandError> {
        let _ = request;
        Err(CommandError::Unsupported)
    }
    /// Whether the host can do `request`'s kind of thing (for the menus' greying).
    fn can(&self, request: &HostRequest) -> bool {
        let _ = request;
        false
    }
    /// Whether `recording` is running.
    fn is_recording(&self, recording: Recording) -> bool {
        let _ = recording;
        false
    }
    /// The host reads and writes files on a disk (desktop), not only bytes (web page).
    fn has_file_system(&self) -> bool {
        cfg!(not(target_arch = "wasm32"))
    }
    /// Whether a person is asked before a disc goes with changes that no file has (by default they
    /// are lost: a script, the debug API, a page).
    fn asks_before_losing(&self) -> bool {
        false
    }
    /// The host's monitor can be a flat panel (the LCD rendering): a web page holds a tube's.
    fn has_flat_panel(&self) -> bool {
        cfg!(not(target_arch = "wasm32"))
    }
    /// The CSL script running, if any.
    fn csl_running(&self) -> bool {
        false
    }
    /// What the CSL script playing, or the last one, played (File > Show the CSL log).
    fn csl_log(&self) -> Option<crate::csl_runner::CslLog> {
        None
    }

    /// Type `text` on the CPC's keyboard (Tools > Auto-type, CSL's `key_output`; `\(RET)`,
    /// `\(WAIT n)`... as CSL writes them), at the pace of the settings' typing delays. By default
    /// the debugger types it; a CSL player types it on its own clock.
    fn type_text(&mut self, text: &str) -> Result<(), CommandError> {
        let layout = self.motherboard().keyboard_layout();
        let keys = crate::csl_runner::keys_of_text(text, layout).map_err(CommandError::Invalid)?;
        let typing = self.settings().and_then(|s| s.typing);
        let debugger = self.debugger_mut().ok_or(CommandError::Unsupported)?;
        if let Some(typing) = typing {
            debugger.set_key_delays(typing.press_us, typing.after_key_us);
        }
        debugger.type_keys(keys);
        Ok(())
    }

    /// A disc or a tape went in and the settings want it to start by itself: restart the machine
    /// and type `text` once BASIC is ready (File > Autorun). Only a host a person plays with does
    /// it: the default does nothing (a CSL script, the debug server, a test host keep their timing).
    fn autorun(&mut self, text: &str) {
        let _ = text;
    }

    /// Once the firmware waits for a key (BASIC's prompt, booted), `inject` runs on the machine
    /// at that instant (a program put in memory, started), then `text` is typed (CSL's
    /// `key_output`). By default at the firmware's next wait for a key, else at once; a window
    /// waits for the prompt of a machine just reset.
    fn when_ready(
        &mut self,
        text: &str,
        inject: Option<bemu_core::motherboard::PcTrigger>,
    ) -> Result<(), CommandError> {
        if let Some(inject) = inject {
            let motherboard = self.motherboard_mut();
            match bemu_basic::typist::km_wait_char(motherboard) {
                Some(address) => motherboard.on_pc(address, inject),
                None => inject(motherboard),
            }
        }
        if text.is_empty() {
            Ok(())
        } else {
            self.type_text(text)
        }
    }

    /// Switch the machine off and on (Machine > Power cycle, CSL's `reset`): RAM cleared. A
    /// CSL player builds the machine again from its configuration.
    fn power_cycle(&mut self) {
        self.motherboard_mut().power_cycle();
    }
}

impl Id {
    /// The name `id` writes, if a command has it.
    pub fn parse(id: &str) -> Option<Self> {
        static NAMES: std::sync::OnceLock<std::collections::HashMap<&'static str, Id>> = std::sync::OnceLock::new();
        NAMES.get_or_init(|| Id::ALL.iter().map(|id| (id.as_str(), *id)).collect()).get(id).copied()
    }
}

impl From<Id> for &'static str {
    fn from(id: Id) -> Self {
        id.as_str()
    }
}

impl AsRef<str> for Id {
    fn as_ref(&self) -> &str {
        self.as_str()
    }
}

impl PartialEq<Id> for &str {
    fn eq(&self, other: &Id) -> bool {
        *self == other.as_str()
    }
}

impl std::fmt::Display for Id {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        f.write_str(self.as_str())
    }
}

impl PartialEq<&str> for Id {
    fn eq(&self, other: &&str) -> bool {
        self.as_str() == *other
    }
}

impl PartialEq<str> for Id {
    fn eq(&self, other: &str) -> bool {
        self.as_str() == other
    }
}

/// A command object: what to run, with its argument.
#[derive(Clone, Debug, PartialEq)]
pub struct Command {
    pub id: Id,
    pub arg: Option<Arg>,
}

impl Command {
    /// The command named `id` (a start or stop command of the registry).
    pub fn new(id: impl AsRef<str>) -> Result<Self, CommandError> {
        let id = id.as_ref();
        // (a command of a feature this build leaves out has a name, and is not in the registry)
        let id = spec(id).and_then(|_| Id::parse(id)).ok_or_else(|| CommandError::Unknown(id.to_owned()))?;
        Ok(Self { id, arg: None })
    }

    pub fn with_arg(id: impl AsRef<str>, arg: Arg) -> Result<Self, CommandError> {
        Ok(Self {
            arg: Some(arg),
            ..Self::new(id)?
        })
    }

    pub fn spec(&self) -> &'static CommandSpec {
        spec(self.id.as_str()).expect("a command of the registry")
    }

    /// Run the command on `target`.
    pub fn execute(self, target: &mut dyn CommandTarget) -> CommandResult {
        execute::execute(self, target)
    }
}

/// What a command reported, for the host to show (a status line, a toast, the console).
#[derive(Clone, Debug, PartialEq)]
pub struct Report {
    /// The command; none for a name no command has.
    pub id: Option<Id>,
    pub result: Result<Option<String>, CommandError>,
}

impl Report {
    /// The command's name; empty for a name no command has.
    pub fn name(&self) -> &'static str {
        self.id.map_or("", Id::as_str)
    }
}

/// The invoker: the commands asked by the menus, the palette and the keys, run by the
/// emulation loop between two frames (never while the menus are drawn), the prompts for the
/// arguments they need, and the recent ones (for the palette).
#[derive(Default)]
pub struct CommandBus {
    /// The commands to run, with the drives whose disc each may lose.
    queue: VecDeque<Queued>,
    /// The threads of what the commands download, if the host does not wait for it.
    background: Option<crate::background::Background>,
    /// The commands that wait for what they asked it, and that.
    waiting: Vec<(String, Queued)>,
    /// What else goes on there, and the command it is of.
    jobs: Vec<(String, Id)>,
    losing: Option<Losing>,
    prompt: Option<ArgPrompt>,
    recent: VecDeque<&'static str>,
    reports: VecDeque<Report>,
    /// A window shows the BASIC assignments: they are followed (see [`Self::follow_basic_assignments`]).
    basic_assignments: bool,
    /// A window shows what the program does: it is followed (see [`Self::follow_activity`]).
    activity: bool,
}

/// A command to run.
#[derive(Clone, Debug)]
struct Queued {
    command: Command,
    /// The drives whose disc it may lose.
    agreed: [bool; 2],
    /// What it asked the background for in its runs before.
    ended: Vec<crate::background::Ended>,
}

impl Queued {
    fn new(command: Command, agreed: [bool; 2]) -> Self {
        Self { command, agreed, ended: Vec::new() }
    }
}

/// A command that did not run: the disc of `drive` would have gone with changes that no file has.
/// The host asks, then queues it again ([`CommandBus::push_losing`]), or not.
#[derive(Clone, Debug)]
pub struct Losing {
    pub command: Command,
    pub drive: bemu_chips::fdc::FdcDrive,
    /// The drives whose disc it may lose already.
    pub agreed: [bool; 2],
}

/// How many commands the palette remembers.
const RECENT: usize = 16;

impl CommandBus {
    pub fn push(&mut self, command: Command) {
        self.queue.push_back(Queued::new(command, [false; 2]));
    }

    /// Queue again what [`Self::take_losing`] gave, once its disc is saved, or may be lost
    /// (`agreed`).
    pub fn push_losing(&mut self, losing: Losing) {
        self.queue.push_back(Queued::new(losing.command, losing.agreed));
    }

    /// The last command that would have lost the changes of a disc, to be asked about.
    pub fn take_losing(&mut self) -> Option<Losing> {
        self.losing.take()
    }

    /// What the commands download is got in the background from now on; the host calls
    /// [`Self::run`] again and again.
    pub fn in_background(&mut self) {
        self.background.get_or_insert_default();
    }

    /// What ended in the background: the commands that waited for it run again.
    fn follow_background(&mut self) {
        use crate::background::End;
        for end in self.background.as_ref().map(|background| background.ended()).unwrap_or_default() {
            match end {
                End::Prepared(ended) => {
                    let (ready, waiting) = std::mem::take(&mut self.waiting).into_iter().partition(|(what, _)| *what == ended.0);
                    self.waiting = waiting;
                    for (_, mut queued) in ready {
                        queued.ended.push(ended.clone());
                        self.queue.push_back(queued);
                    }
                }
                End::Job(what, result) => {
                    let id = self.jobs.iter().position(|(job, _)| *job == what).map(|job| self.jobs.remove(job).1);
                    self.reports.push_back(Report { id, result: result.map(Some).map_err(CommandError::Failed) });
                }
            }
        }
    }

    /// `queued` run by `execute`; `None` when it waits for what is had in the background.
    fn execute(&mut self, queued: &Queued, execute: impl FnOnce(Command) -> CommandResult) -> Option<CommandResult> {
        let command = queued.command.clone();
        let Some(background) = &self.background else { return Some(execute(command)) };
        let id = command.id;
        let (result, run) = crate::background::during(queued.ended.clone(), || execute(command));
        for (what, work) in run.jobs {
            if self.jobs.iter().all(|(job, _)| *job != what) {
                background.work(what.clone(), work);
                self.jobs.push((what, id));
            }
        }
        let Some((what, work)) = run.awaited else { return Some(result) };
        self.reports.push_back(Report {
            id: Some(id),
            result: Ok(Some(format!("{what}: being downloaded, {} goes on after it", queued.command.spec().label()))),
        });
        if self.waiting.iter().all(|(waited, _)| *waited != what) {
            background.prepare(what.clone(), work);
        }
        if self.waiting.iter().all(|(_, waiting)| waiting.command != queued.command) {
            self.waiting.push((what, queued.clone()));
        }
        None
    }

    /// How many commands wait.
    pub fn queued(&self) -> usize {
        self.queue.len()
    }

    /// Queue the command named `id` (an unknown name is reported).
    pub fn push_id(&mut self, id: impl AsRef<str>) {
        match Command::new(id) {
            Ok(command) => self.push(command),
            Err(error) => self.reports.push_back(Report {
                id: None,
                result: Err(error),
            }),
        }
    }

    /// Queue the command named `id` with its argument, if it has one (an unknown name is
    /// reported, as by [`Self::push_id`]).
    pub fn push_with(&mut self, id: impl AsRef<str>, arg: Option<Arg>) {
        self.queue_with(id.as_ref(), arg, VecDeque::push_back);
    }

    /// [`Self::push_with`], before the commands queued already: what takes a thing off must not take off
    /// the one another window puts in its place.
    pub fn push_first_with(&mut self, id: impl AsRef<str>, arg: Option<Arg>) {
        self.queue_with(id.as_ref(), arg, VecDeque::push_front);
    }

    fn queue_with(&mut self, id: &str, arg: Option<Arg>, queue: fn(&mut VecDeque<Queued>, Queued)) {
        let command = match arg {
            Some(arg) => Command::with_arg(id, arg),
            None => Command::new(id),
        };
        match command {
            Ok(command) => queue(&mut self.queue, Queued::new(command, [false; 2])),
            Err(error) => self.reports.push_back(Report {
                id: None,
                result: Err(error),
            }),
        }
    }

    /// Run the queued commands. A command that needs an argument leaves its prompt for the
    /// host to ask.
    pub fn run(&mut self, target: &mut dyn CommandTarget) {
        if std::mem::take(&mut self.basic_assignments) {
            if let Some((debugger, motherboard)) = target.debugger_and_motherboard() {
                debugger.watch_basic_assignments(motherboard);
            }
        }
        if std::mem::take(&mut self.activity) {
            if let Some((debugger, motherboard)) = target.debugger_and_motherboard() {
                debugger.watch_activity(motherboard);
            }
        }
        // the held pokes, whatever the program wrote meanwhile
        let held: Vec<_> = target
            .settings()
            .map(|settings| settings.pokes.iter().filter(|poke| poke.held).cloned().collect())
            .unwrap_or_default();
        for poke in held {
            poke.apply(target.motherboard_mut());
        }
        // the update asked from the menus ran in the background: how it ended
        #[cfg(feature = "update")]
        if let Some((channel, result)) = crate::update::take_finished() {
            let id = match channel {
                crate::update::Channel::Release => id!("help-update"),
                crate::update::Channel::Latest => id!("help-update-latest"),
            };
            self.reports.push_back(Report { id: Some(id), result: result.map(Some).map_err(CommandError::Failed) });
        }
        self.follow_background();
        while let Some(queued) = self.queue.pop_front() {
            let (command_id, agreed) = (queued.command.id, queued.agreed);
            let id = command_id.as_str();
            let allow = |target: &mut dyn CommandTarget, drives| {
                if let Some(settings) = target.settings_mut() {
                    settings.media.may_lose = drives;
                }
            };
            allow(target, agreed);
            // (for the question, if it is not run)
            let kept = target.asks_before_losing().then(|| queued.command.clone());
            let result = self.execute(&queued, |command| command.execute(target));
            allow(target, [false; 2]);
            // (a window gives the program at each letter typed: nobody asked for it)
            if id != "basic-put" {
                self.recent.retain(|recent| *recent != id);
                self.recent.push_front(id);
                self.recent.truncate(RECENT);
            }
            let Some(result) = result else { continue };
            match result {
                Ok(Outcome::NeedsArg(prompt)) => self.prompt = Some(prompt),
                Err(CommandError::UnsavedDisc(drive)) if kept.is_some() => {
                    self.losing = kept.map(|command| Losing { command, drive, agreed });
                }
                Ok(Outcome::Done(message)) => self.reports.push_back(Report {
                    id: Some(command_id),
                    result: Ok(message),
                }),
                Err(error) => self.reports.push_back(Report {
                    id: Some(command_id),
                    result: Err(error),
                }),
            }
        }
    }

    /// A window shows what the program does: the debugger follows it a while longer (asked again
    /// each time it is drawn), from the next [`Self::run`].
    pub fn follow_activity(&mut self) {
        self.activity = true;
    }

    /// A window shows the BASIC program's assignments: the debugger follows them a while
    /// longer (asked again each time it is drawn), from the next [`Self::run`].
    pub fn follow_basic_assignments(&mut self) {
        self.basic_assignments = true;
    }

    /// The keys of a shortcut were pressed: its command, when it can run.
    pub fn press(&mut self, press: Press, target: &dyn CommandTarget) {
        let Press::Chord { chord, on_picture } = press else { return };
        let shortcuts = target.settings().map(|s| s.shortcuts.clone()).unwrap_or_default();
        let id = shortcuts.command(chord, on_picture);
        if let Some(id) = id.filter(|id| state(id, target).enabled) {
            self.push_id(id);
        }
    }

    /// The argument to ask, if a command needs one.
    pub fn prompt(&self) -> Option<&ArgPrompt> {
        self.prompt.as_ref()
    }

    pub fn take_prompt(&mut self) -> Option<ArgPrompt> {
        self.prompt.take()
    }

    /// The prompt answered: the command is queued again with its argument.
    pub fn answer(&mut self, arg: Arg) {
        if let Some(prompt) = self.prompt.take() {
            if let Ok(command) = Command::with_arg(prompt.id, arg) {
                self.push(command);
            }
        }
    }

    /// The commands run lately, the last first.
    pub fn recent(&self) -> impl Iterator<Item = &'static str> + '_ {
        self.recent.iter().copied()
    }

    /// What the commands reported since the last call.
    pub fn take_reports(&mut self) -> impl Iterator<Item = Report> + '_ {
        self.reports.drain(..)
    }

}

#[cfg(feature = "debug")]
/// The commands for the debugger's API ([`crate::debugger::CommandRunner`]): the command `id`
/// run on the debugger and the machine, without a window. Given to every debugger made
/// (`DebugServer::with_command_runner`).
pub fn run_for_debugger(
    server: &mut DebugServer,
    motherboard: &mut Motherboard,
    id: &str,
    arg: Option<crate::debugger::CommandArg>,
) -> Result<Option<String>, crate::debugger::CommandFailure> {
    use crate::debugger::{CommandArg, CommandFailure};
    let command = match arg {
        Some(CommandArg::Number(n)) => Command::with_arg(id, Arg::Number(n)),
        Some(CommandArg::Text(text)) => Command::with_arg(id, Arg::Text(text)),
        None => Command::new(id),
    }
    .map_err(|e| CommandFailure::Failed(e.to_string()))?;
    let mut target = ServerTarget {
        server,
        motherboard,
    };
    match command.execute(&mut target) {
        Ok(Outcome::Done(message)) => Ok(message),
        Ok(Outcome::NeedsArg(prompt)) => Err(CommandFailure::Failed(format!("{}: missing", prompt.title))),
        // (the debugger has no window, no settings, no recorder: a host's)
        Err(CommandError::Unsupported) => Err(CommandFailure::Host),
        Err(error) => Err(CommandFailure::Failed(error.to_string())),
    }
}

#[cfg(feature = "debug")]
/// The commands of the menus, for the debugger's API to list (`GET /api/command`).
pub fn list_for_debugger() -> Vec<crate::debugger::CommandInfo> {
    let info = |id: &str, spec: &CommandSpec, stop: Option<&str>| crate::debugger::CommandInfo {
        id: id.to_owned(),
        menu: spec.path.iter().map(|part| (*part).to_owned()).collect(),
        kind: match spec.kind {
            Kind::Action => "action",
            Kind::Toggle => "toggle",
            Kind::Radio => "radio",
            Kind::Input => "input",
            Kind::StartStop => "start_stop",
            Kind::Submenu => "submenu",
        }
        .to_owned(),
        aim: spec.aim.to_owned(),
        note: spec.note.to_owned(),
        stop: stop.map(str::to_owned),
    };
    COMMANDS
        .iter()
        .flat_map(|spec| {
            // (what stops a command is one too, with the same item)
            std::iter::once(info(spec.id, spec, spec.stop_id)).chain(spec.stop_id.map(|stop| info(stop, spec, None)))
        })
        .collect()
}

#[cfg(feature = "debug")]
/// A debugger with the commands of the menus for its API: what every frontend makes.
pub fn debugger() -> DebugServer {
    let debugger = DebugServer::offline().with_command_runner(run_for_debugger).with_command_lister(list_for_debugger).with_forms(form_for_debugger);
    // (the monitor's `a`)
    #[cfg(all(feature = "assembler", not(target_arch = "wasm32")))]
    let debugger = debugger.with_assembler(crate::assembler::assemble_at);
    debugger
}

/// The commands' receiver for the API: the machine and the debugger, no window.
#[cfg(feature = "debug")]
struct ServerTarget<'a> {
    server: &'a mut DebugServer,
    motherboard: &'a mut Motherboard,
}

#[cfg(feature = "debug")]
impl CommandTarget for ServerTarget<'_> {
    fn motherboard(&self) -> &Motherboard {
        self.motherboard
    }
    fn motherboard_mut(&mut self) -> &mut Motherboard {
        self.motherboard
    }
    fn debugger(&self) -> Option<&DebugServer> {
        Some(self.server)
    }
    fn debugger_mut(&mut self) -> Option<&mut DebugServer> {
        Some(self.server)
    }
    fn debugger_and_motherboard(&mut self) -> Option<(&mut DebugServer, &mut Motherboard)> {
        Some((self.server, self.motherboard))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A command whose file has to be downloaded stops, the bus goes on, and it runs again when the
    /// file is there, or could not be had.
    #[test]
    fn a_command_that_downloads_does_not_stop_the_bus() {
        use crate::background::{awaited, job, may_download, prepared};
        use std::sync::atomic::{AtomicBool, Ordering};
        use std::sync::{mpsc, Arc};
        let queued = |id: &str| Queued::new(Command::new(id).unwrap(), [false; 2]);
        let next = |bus: &mut CommandBus| {
            for _ in 0..500 {
                bus.follow_background();
                if let Some(queued) = bus.queue.pop_front() {
                    return queued;
                }
                std::thread::sleep(std::time::Duration::from_millis(10));
            }
            panic!("it does not come back");
        };
        for fails in [false, true] {
            let mut bus = CommandBus::default();
            bus.in_background();
            let (go, wait) = mpsc::channel::<()>();
            let wait = Arc::new(std::sync::Mutex::new(wait));
            let there = Arc::new(AtomicBool::new(false));
            let file = || {
                let (wait, there) = (wait.clone(), there.clone());
                move || {
                    if there.load(Ordering::Relaxed) {
                        return Ok("the file");
                    }
                    may_download()?;
                    wait.lock().unwrap().recv().unwrap();
                    there.store(!fails, Ordering::Relaxed);
                    if fails { Err("no network".to_owned()) } else { Ok("the file") }
                }
            };
            let command = |_: Command| {
                let got = prepared("a file", file()).map_err(CommandError::Failed);
                assert_eq!(awaited(), got == Err(CommandError::Failed("a file: being downloaded".into())));
                Ok(Outcome::Done(Some(got?.to_owned())))
            };
            // asked twice: got once
            for _ in 0..2 {
                assert_eq!(bus.execute(&queued("tools-disc-catalog"), command), None);
            }
            assert_eq!((bus.waiting.len(), bus.take_reports().count()), (1, 2));
            bus.follow_background();
            assert_eq!(bus.queued(), 0);
            go.send(()).unwrap();
            let again = next(&mut bus);
            let end = bus.execute(&again, command);
            if fails {
                assert_eq!(end, Some(Err(CommandError::Failed("no network".into()))));
            } else {
                assert_eq!(end, Some(Ok(Outcome::Done(Some("the file".into())))));
            }
            assert!(bus.waiting.is_empty() && !awaited());
        }

        // what goes on after its command is told at its end; where nothing goes on, it is done at once
        let mut bus = CommandBus::default();
        bus.in_background();
        let command = |_: Command| {
            assert!(job("a job", || Ok("done".into())).is_none());
            Ok(Outcome::Done(None))
        };
        assert_eq!(bus.execute(&queued("tools-disc-catalog"), command), Some(Ok(Outcome::Done(None))));
        while bus.reports.is_empty() {
            bus.follow_background();
            std::thread::yield_now();
        }
        let report = bus.take_reports().next().unwrap();
        assert_eq!((report.name(), report.result), ("tools-disc-catalog", Ok(Some("done".into()))));
        assert_eq!(job("a job", || Ok("done".into())), Some(Ok("done".into())));
        assert_eq!(prepared("a file", || may_download().map(|()| 1)), Ok(1));
    }

    /// The monitor's `a` has the assembler of the desktop program, with the labels of the
    /// debugger; a line run from the menus (`monitor-run`) is one of its lines.
    #[cfg(all(feature = "debug", feature = "assembler", not(target_arch = "wasm32")))]
    #[test]
    fn the_monitor_assembles_with_basm() {
        let mut motherboard = bemu_core::motherboard::MotherboardBuilder::default().build();
        let mut debugger = debugger();
        debugger.pause();
        let answer = debugger.monitor("al 4000 .start\nal bb5a .print\na 4000 ld a,65 : call print\njr start\n\nm 4000 4006", &mut motherboard);
        assert_eq!(answer.error, None);
        assert!(answer.output.contains("cd 5a bb     CALL 0xbb5a ; print") && answer.output.contains("; start"), "{}", answer.output);
        assert!(answer.output.contains("0x4000  3e 41 cd 5a bb 18 f9 "), "{}", answer.output);
        let answer = debugger.monitor("a 4000 ld a,nowhere", &mut motherboard);
        assert_eq!((answer.error.as_deref(), answer.prompt.as_str()), (Some("Unknown symbol: nowhere"), "(PC=0x0000) "));
    }

    #[test]
    fn the_registry_is_the_specification() {
        let csv = include_str!("../../menu-ui.csv");
        // every command of the specification is registered, once
        let rows = csv
            .lines()
            .filter(|line| line.contains(",drive-a-"))
            .count();
        assert!(rows >= 9, "{rows}");
        assert!(COMMANDS.len() > 200, "{}", COMMANDS.len());
        let mut ids: Vec<_> = COMMANDS.iter().map(|spec| spec.id).collect();
        ids.sort_unstable();
        ids.dedup();
        assert_eq!(ids.len(), COMMANDS.len());
        let crtc1 = spec("machine-crtc-1").unwrap();
        assert_eq!(crtc1.path, ["Machine", "CRTC", "CRTC 1A"]);
        assert_eq!(
            spec("machine-crtc-1b").unwrap().path,
            ["Machine", "CRTC", "CRTC 1B"]
        );
        assert_eq!(crtc1.kind, Kind::Radio);
        assert_eq!(
            spec("drive-b-flip-disc").unwrap().shortcut,
            Some("Emu+Shift+F1")
        );
        assert_eq!(spec("exit").unwrap().shortcut, Some("Emu+Q"));
        // a note is not a shortcut
        assert_eq!(spec("video-rendering-raw").unwrap().shortcut, None);
        assert_eq!(spec("wav-stop").unwrap().id, "wav-start");
    }

    /// Code is not left behind for a command that left the menu specification: every id an arm
    /// of the areas' `run` and `state` names is a command of the registry, the command a stop
    /// command stops, or a choice of a radio family.
    #[test]
    fn no_arm_is_left_for_a_command_that_is_gone() {
        const AREAS: [(&str, &str); 6] = [
            ("debug", include_str!("execute/debug.rs")),
            ("devices", include_str!("execute/devices.rs")),
            ("machine", include_str!("execute/machine.rs")),
            ("media", include_str!("execute/media.rs")),
            ("sound_video", include_str!("execute/sound_video.rs")),
            ("tools", include_str!("execute/tools.rs")),
        ];
        let stops: Vec<&str> = COMMANDS.iter().filter_map(|spec| spec.stop_id).collect();
        // a command of the specification this build leaves out (its feature off) keeps its arm
        let specification = include_str!("../../menu-ui.csv");
        // (an action of a drive is named without its drive)
        let specified = |id: &str| {
            specification.contains(&format!(",{id},")) || specification.contains(&format!(",drive-a-{id},"))
        };
        let mut orphans = Vec::new();
        for (area, source) in AREAS {
            for line in source.lines() {
                // the head of an arm: `"id" =>`, `"id" | "other"`, `| "id"` (8 spaces in)
                let head = line.strip_prefix("        ").unwrap_or("");
                let head = head.strip_prefix("| ").unwrap_or(head);
                if !head.starts_with('"') {
                    continue;
                }
                let names = head.split("=>").next().unwrap_or("");
                for id in names.split('"').skip(1).step_by(2) {
                    if spec(id).is_none() && !stops.contains(&id) && !specified(id) {
                        orphans.push(format!("{area}: {id}"));
                    }
                }
            }
        }
        assert!(
            orphans.is_empty(),
            "arms for commands that are not in crates/bemu-commands/menu-ui.csv: {orphans:?}"
        );
    }

    /// A build without a card does not show it: every item of Machine > Expansions names the
    /// feature it is of, but those of what every build has.
    #[test]
    fn every_card_of_the_menu_names_its_feature() {
        const IN_EVERY_BUILD: [&str; 3] =
            ["Expansions window", "Joysticks and mice >", "Printer and serial > Printer"];
        let mut without = Vec::new();
        for line in include_str!("../../menu-ui.csv").lines() {
            let Some(place) = line.strip_prefix("Machine,Expansions,") else {
                continue;
            };
            let separator = line.ends_with(",sep") || line.contains(",sep,");
            let named = line.rsplit(',').next().is_some_and(|feature| feature.starts_with("ext-"));
            if !separator && !named && !IN_EVERY_BUILD.iter().any(|always| place.starts_with(always)) {
                without.push(place.split(',').take(3).collect::<Vec<_>>().join(" "));
            }
        }
        assert!(without.is_empty(), "no Feature in crates/bemu-commands/menu-ui.csv: {without:?}");
    }

    /// Every command of the registry has its typed name, which reads back as it is written.
    #[test]
    fn every_command_has_its_typed_name() {
        for spec in COMMANDS {
            for id in std::iter::once(spec.id).chain(spec.stop_id) {
                assert_eq!(Id::parse(id).map(Id::as_str), Some(id));
                assert_eq!(Command::new(id).unwrap().id, id);
            }
        }
        assert_eq!(id!("basic-put").as_str(), "basic-put");
        assert_eq!(Id::parse("no-such-command"), None);
        assert!(Command::new("no-such-command").is_err());
    }

    #[test]
    fn every_command_has_a_behaviour() {
        let without: Vec<&str> = COMMANDS.iter().map(|spec| spec.id).filter(|id| !execute::is_known(id)).collect();
        assert!(
            without.is_empty(),
            "no behaviour (see src/commands/execute.rs), or no Feature in menu-ui.csv: {without:?}"
        );
    }

    #[test]
    fn numbers_in_every_base() {
        assert_eq!(Arg::Text("&BE00".into()).number(), Ok(0xbe00));
        assert_eq!(Arg::Text("#38".into()).number(), Ok(0x38));
        assert_eq!(Arg::Text("0x10".into()).number(), Ok(16));
        assert_eq!(Arg::Text("42".into()).number(), Ok(42));
        assert!(Arg::Text("x".into()).number().is_err());
    }
}
