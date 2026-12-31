//! The queries and the answers that are bemu's own (the others are [`bemu_api`]'s).

use super::*;

/// An instruction of the history: its address, its bytes as fetched, the T-states it started and
/// ended at.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct RanInstruction {
    pub pc: u16,
    pub bytes: [u8; 4],
    pub start: usize,
    pub end: usize,
}

/// The query as `T` (see [`bemu_api`]): each parameter a string, [`Int`] reads numbers from them.
/// `POST /api/step_back`'s query.
#[derive(serde::Deserialize, Default)]
#[cfg_attr(not(target_arch = "wasm32"), derive(schemars::JsonSchema))]
pub struct StepBackQuery {
    /// instruction (the default), line (64 NOPs), frame (19968 NOPs), breakpoint (back to
    /// the last stop of a breakpoint: run backwards), or write (back to the last write to the
    /// RAM byte `at`).
    pub grain: Option<String>,
    /// For grain=write: the RAM byte, Bnn:hhhh or a CPU address.
    pub at: Option<String>,
}

/// `/api/disc`'s query.
#[derive(serde::Deserialize)]
#[cfg_attr(not(target_arch = "wasm32"), derive(schemars::JsonSchema))]
pub struct DiscQuery {
    /// The drive: 0 (A, the default) or 1 (B).
    pub drive: Option<Int>,
    /// POST: `data` puts a blank disc in the drive (the data format, 178K), with no file.
    pub new: Option<String>,
    /// POST: 1 exchanges the discs of the two drives.
    pub swap: Option<Flag>,
}

/// `POST /api/keys`'s body. A key is named as `GET /api/keys` names it (`a`, `digit1`,
/// `space`, `shift`, `cursor_up`, `joy0_fire1`...), however it is written; a digit is the key
/// of the top row, `f0`-`f9` the keypad's.
#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
#[cfg_attr(not(target_arch = "wasm32"), derive(schemars::JsonSchema))]
pub struct SetKeys {
    /// Keys to hold down, with the ones held already.
    pub down: Option<Vec<String>>,
    /// Keys to let go.
    pub up: Option<Vec<String>>,
    /// The keys held down, all of them: the others held are let go (`[]`: none is held).
    pub held: Option<Vec<String>>,
    /// The keys of `down` (or `held`) are let go by themselves after this many frames of the
    /// machine (50 a second): a key struck, a joystick pushed for a while, in one request.
    pub frames: Option<Int>,
}

/// `GET`/`POST /api/keys`: the keyboard and the joysticks.
#[derive(serde::Serialize)]
#[cfg_attr(not(target_arch = "wasm32"), derive(schemars::JsonSchema))]
pub struct KeysState {
    /// The keys held down at the API's word, in the order they were asked.
    pub held: Vec<HeldKey>,
    /// Every key down in the machine now: these, the host keyboard's and joysticks', the ones
    /// being typed.
    pub down: Vec<String>,
    /// The ten lines of the keyboard as the machine scans them, hexadecimal: a bit at 0 is a
    /// key down (`ff`: none on the line).
    pub matrix: Vec<String>,
    /// GET: the name of every key and joystick switch.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub keys: Option<Vec<String>>,
}

/// A key held down at the API's word.
#[derive(serde::Serialize)]
#[cfg_attr(not(target_arch = "wasm32"), derive(schemars::JsonSchema))]
pub struct HeldKey {
    /// Its name.
    pub key: String,
    /// The frames left before it is let go (`null`: held until told otherwise).
    pub frames: Option<u64>,
}

/// `POST`/`DELETE /api/branch`'s query.
#[derive(serde::Deserialize)]
#[cfg_attr(not(target_arch = "wasm32"), derive(schemars::JsonSchema))]
pub struct BranchQuery {
    /// The branch (its id in GET /api/rewind's branches).
    pub id: Int,
    /// Where on it to go, a T-state (POST only; default: its end).
    pub at: Option<Int>,
}

/// `POST /api/machine`'s body: the fields to change, together. A value is one of the form's
/// `choices` for its field.
#[derive(Default, serde::Serialize, serde::Deserialize)]
#[cfg_attr(not(target_arch = "wasm32"), derive(schemars::JsonSchema))]
pub struct MachineForm {
    /// The model: `cpc464`, `cpc664`, `cpc6128`, `cpc464plus`, `cpc6128plus`, `gx4000`.
    pub model: Option<String>,
    /// The Gate Array of a CPC: `40007`, `40010`.
    pub ga: Option<String>,
    /// The CRTC: `0`, `1` (the 1A), `1b`, `2`, `3`, `4`.
    pub crtc: Option<String>,
    /// The memory in K (`64`, `128`, ... `4160`); `POST` also takes `default`: the model's.
    pub ram: Option<String>,
    /// The disc interface: `default` (the model's), `ddi1`, `none`.
    pub disc_interface: Option<String>,
    /// The firmware's language: `en`, `fr`, `es`, `dk`.
    pub language: Option<String>,
    /// The brand the firmware shows: `amstrad`, `schneider`...
    pub brand: Option<String>,
    /// How finely the machine is stepped: `auto`, `ga`, `nop`.
    pub precision: Option<String>,
    /// `POST`: once the fields are set, press the reset button (`soft`) or switch off and on (`hard`).
    pub reset: Option<String>,
}

/// `GET` and `POST /api/machine`: the machine as it is.
#[derive(serde::Serialize)]
#[cfg_attr(not(target_arch = "wasm32"), derive(schemars::JsonSchema))]
pub struct MachineState {
    #[serde(flatten)]
    pub form: MachineForm,
    /// What each field can be.
    pub choices: std::collections::BTreeMap<String, Vec<String>>,
    /// `POST`: what the changes said, in the order they were made.
    pub said: Vec<String>,
}

/// `GET` and `POST /api/expansions`: each expansion card, plugged or not.
#[derive(serde::Serialize)]
#[cfg_attr(not(target_arch = "wasm32"), derive(schemars::JsonSchema))]
pub struct ExpansionsState {
    /// The cards by name (`m4`, `playcity`, `multiface`...): `true` when plugged. `POST` takes
    /// the same names at the top of its body, with `reset` (`soft` or `hard`). A card that keeps
    /// a file (its ROM, its folder) is the host's to plug: done within a frame, as `said` tells.
    pub cards: std::collections::BTreeMap<String, bool>,
    /// `POST`: what the changes said, in the order they were made.
    pub said: Vec<String>,
}

/// `GET /api/command`'s query.
#[derive(serde::Deserialize)]
#[cfg_attr(not(target_arch = "wasm32"), derive(schemars::JsonSchema))]
pub struct CommandQuery {
    /// Only the commands whose name, menu or aim hold each of these words.
    pub q: Option<String>,
}

/// A command of the menus.
#[derive(Clone, Debug, serde::Serialize)]
#[cfg_attr(not(target_arch = "wasm32"), derive(schemars::JsonSchema))]
pub struct CommandInfo {
    /// Its name: what `POST /api/command` runs.
    pub id: String,
    /// Where it is in the menus, its label last (none: a command with no item).
    pub menu: Vec<String>,
    /// `action`, `toggle` (on or off), `radio` (one of the choices of its submenu), `input` (it
    /// asks an argument), `start_stop` (it runs until its `stop`) or `submenu` (filled as bemu
    /// runs: the recent discs).
    pub kind: String,
    /// What it is for.
    pub aim: String,
    /// When it is available, and what it asks: its `arg`.
    pub note: String,
    /// The command that stops what it starts.
    pub stop: Option<String>,
}

/// `GET /api/command`.
#[derive(serde::Serialize)]
#[cfg_attr(not(target_arch = "wasm32"), derive(schemars::JsonSchema))]
pub struct CommandList {
    pub commands: Vec<CommandInfo>,
    /// A host takes the commands the debugger cannot run itself (not all of them, without a
    /// window).
    pub host: bool,
    /// What the host said lately, the last last: of the commands handed to it, of its recordings.
    pub notes: Vec<String>,
}

/// `POST /api/command`'s body: one command, or several.
#[derive(serde::Deserialize)]
#[cfg_attr(not(target_arch = "wasm32"), derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct RunCommands {
    /// The command to run (`GET /api/command` lists them).
    pub id: Option<String>,
    /// What it asks: a text (a file of the computer bemu runs on, an address, a value) or a number.
    pub arg: Option<Value>,
    /// Instead of `id`: commands run in order. The first that fails ends them.
    pub commands: Option<Vec<OneCommand>>,
}

/// A command and its argument.
#[derive(serde::Deserialize)]
#[cfg_attr(not(target_arch = "wasm32"), derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct OneCommand {
    pub id: String,
    pub arg: Option<Value>,
}

/// `POST /api/command`: what each command did, in order.
#[derive(serde::Serialize)]
#[cfg_attr(not(target_arch = "wasm32"), derive(schemars::JsonSchema))]
pub struct CommandResults {
    pub results: Vec<CommandRan>,
}

/// A command run.
#[derive(Debug, serde::Serialize)]
#[cfg_attr(not(target_arch = "wasm32"), derive(schemars::JsonSchema))]
pub struct CommandRan {
    pub id: String,
    /// What it said, if anything.
    pub message: Option<String>,
    /// It is the host's (its speed, its sound, its window): handed to it, run at its next turn,
    /// within a frame. What it says of it is in `GET /api/command`'s notes.
    pub handed: bool,
}

/// What a host records at the API's word (`/api/record`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[cfg_attr(not(target_arch = "wasm32"), derive(schemars::JsonSchema))]
#[serde(rename_all = "lowercase")]
pub enum RecordKind {
    /// The sound, in a WAV file.
    Wav,
    /// The registers of the sound chip a frame at a time, in a YM file (written when it stops).
    Ym,
    /// The picture and the sound, in a video made by ffmpeg (.mp4, .mkv, .webm, .gif), encoded
    /// once it stops.
    Video,
    /// A PNG of the screen now and then, in a folder.
    Screenshots,
}

impl RecordKind {
    pub const ALL: [Self; 4] = [Self::Wav, Self::Ym, Self::Video, Self::Screenshots];

    pub fn name(self) -> &'static str {
        match self {
            Self::Wav => "wav",
            Self::Ym => "ym",
            Self::Video => "video",
            Self::Screenshots => "screenshots",
        }
    }

    /// The command of the menus that starts it, or stops it.
    pub fn command(self, on: bool) -> String {
        let what = match self {
            Self::Screenshots => "screenshot-series",
            other => other.name(),
        };
        format!("{what}-{}", if on { "start" } else { "stop" })
    }

    /// The recording a command of the menus starts (`true`) or stops.
    pub fn of_command(id: &str) -> Option<(Self, bool)> {
        Self::ALL.into_iter().find_map(|kind| {
            [true, false].into_iter().find(|on| kind.command(*on) == id).map(|on| (kind, on))
        })
    }
}

/// `POST /api/record`'s body.
#[derive(serde::Deserialize)]
#[cfg_attr(not(target_arch = "wasm32"), derive(schemars::JsonSchema))]
pub struct SetRecord {
    /// What to record.
    pub kind: RecordKind,
    /// Start it, or stop it.
    pub on: bool,
    /// The file to write, on the computer bemu runs on (to start; a folder for the
    /// screenshots). A video's extension chooses its container.
    pub path: Option<String>,
    /// Screenshots: the seconds between two (`"2"`, the default; `"0.5"`), or the frames (`"50f"`).
    pub every: Option<String>,
}

/// `GET /api/record`: what the host records.
#[derive(serde::Serialize)]
#[cfg_attr(not(target_arch = "wasm32"), derive(schemars::JsonSchema))]
pub struct RecordState {
    /// What this bemu can record at the API's word (none: nothing).
    pub can: Vec<RecordKind>,
    /// What is recorded now.
    pub recording: Vec<RecordingNow>,
    /// What the host said of its recordings lately, the last last: a file written, a failure
    /// (ffmpeg not found, a file that cannot be made).
    pub notes: Vec<String>,
}

/// A recording under way.
#[derive(Clone, serde::Serialize)]
#[cfg_attr(not(target_arch = "wasm32"), derive(schemars::JsonSchema))]
pub struct RecordingNow {
    pub kind: RecordKind,
    /// Its file, when the API started it (the menus' and the command line's are not told).
    pub path: Option<String>,
    /// The host has not yet done what was last asked: started it, or stopped it. It does at
    /// its next turn, within a frame; what could not start is then gone, with a note.
    pub pending: bool,
}

/// `POST /api/rewind`'s body.
#[derive(serde::Deserialize)]
#[cfg_attr(not(target_arch = "wasm32"), derive(schemars::JsonSchema))]
pub struct SetRewind {
    /// Keep the machine's past (from now on), or forget it.
    pub on: bool,
}

/// `GET /api/rewind`: the machine's past kept.
#[derive(serde::Serialize)]
#[cfg_attr(not(target_arch = "wasm32"), derive(schemars::JsonSchema))]
pub struct RewindState {
    pub on: bool,
    /// Checkpoints kept (one a frame, one a step).
    pub checkpoints: usize,
    /// Memory they take, and may take.
    pub bytes: usize,
    pub budget: usize,
    /// How far back the machine can go.
    pub nops_back: u64,
    /// Why a replay could differ from what the machine did (a card keeping no state, files
    /// open on the host), if it could.
    pub replayable: Option<String>,
    /// The machine runs in its past, replaying the future kept.
    pub replaying: bool,
    /// The tree of the past: a change made in the past keeps the future it left as a branch.
    pub branches: Vec<BranchState>,
    /// What happened on the machine's path, oldest first.
    pub marks: Vec<MarkState>,
    /// The points of the past pinned (`POST /api/bookmark`).
    pub bookmarks: Vec<BookmarkState>,
}

/// What happened at a T-state of the machine's path (`GET /api/rewind`).
#[derive(serde::Serialize)]
#[cfg_attr(not(target_arch = "wasm32"), derive(schemars::JsonSchema))]
pub struct MarkState {
    pub t_state: u64,
    pub nop: u64,
    /// stop (a breakpoint stopped the machine), edit (the host changed it: a key, a poke, a
    /// register), disc (the FDC wrote on a disc).
    pub kinds: Vec<&'static str>,
}

/// A point of the past pinned (`GET /api/rewind`).
#[derive(serde::Serialize)]
#[cfg_attr(not(target_arch = "wasm32"), derive(schemars::JsonSchema))]
pub struct BookmarkState {
    /// Its number, for `POST /api/bookmark?go=` and `DELETE /api/bookmark?index=`.
    pub index: usize,
    pub name: String,
    pub t_state: u64,
    pub nop: u64,
    /// The branch it is on, when not on the machine's path.
    pub branch: Option<u32>,
}

/// `POST /api/bookmark`'s query.
#[derive(serde::Deserialize, Default)]
#[cfg_attr(not(target_arch = "wasm32"), derive(schemars::JsonSchema))]
pub struct BookmarkQuery {
    /// Go to the bookmark of this number (else: pin where the machine is).
    pub go: Option<Int>,
    /// The name of the bookmark pinned (default: the next free Bn).
    pub name: Option<String>,
}

/// `DELETE /api/bookmark`'s query.
#[derive(serde::Deserialize)]
#[cfg_attr(not(target_arch = "wasm32"), derive(schemars::JsonSchema))]
pub struct ForgetBookmark {
    /// The bookmark's number.
    pub index: Int,
}

/// A branch of the tree of the past (`GET /api/rewind`).
#[derive(serde::Serialize)]
#[cfg_attr(not(target_arch = "wasm32"), derive(schemars::JsonSchema))]
pub struct BranchState {
    pub id: u32,
    /// The branch it goes on from (none: a root).
    pub parent: Option<u32>,
    /// Where it runs, in T-states and in NOPs.
    pub start: u64,
    pub end: u64,
    pub start_nop: u64,
    pub end_nop: u64,
    /// The machine is on it (or on one going on from it).
    pub on_path: bool,
    /// The memory it takes, off the path.
    pub bytes: usize,
}
