//! HTTP debug server compatible with the AMSpiriT-Lite web API
//! (<https://github.com/AMSpiriT-Emulator/amspirit-releases/blob/main/docs/lite/web_api.md>),
//! meant to be driven by debug front ends such as `cpclib-dap`.
//!
//! Same contract as AMSpiriT's: loopback only, port 6128 by default, JSON
//! bodies whose keys are looked up at any depth, `400 {"error","field"}` for
//! anything the endpoint cannot use, `405` with an `Allow` header for a
//! method the path does not document, and *commands* (anything changing the
//! machine) answered at once with a `cmd_seq` that `emu.applied_cmd_seq`
//! reaches once the command is applied and the emulation ran after it.
//!
//! The HTTP side runs on its own thread and only parses requests: every
//! request is answered by the emulation thread, from [`DebugServer::poll`],
//! between two instructions - so a reply always describes a consistent
//! machine. The emulation loop drives the server with [`DebugServer::poll`],
//! [`DebugServer::after_instruction`] and [`DebugServer::frame_completed`],
//! and stops running while [`DebugServer::paused`].
//!
//! Every request is parsed into the types of [`bemu_api`] (the `cpclib-bemu-api` crate, shared
//! with clients) and every reply and event built from them; the OpenAPI description
//! (`/api/doc?format=openapi`) is generated from the same types (`http.rs`, `api_doc.rs`).
//!
//! The routes ([`ROUTES`]): `ping`, `state`, `z80`, `ram` (every 16K bank, or as the CPU sees
//! it), `exec`, `step` (in, over, out, a frame), `run_to`, `config` (pause/resume, resets, the
//! history's size), `z80_bp` (CPU addresses resolved to the RAM bank or ROM holding them,
//! `Bnn:hhhh` physical locations), `keytype`, `events` (Server-Sent Events), `history`,
//! `screenshot`, `media`, `snapshot`, the chips (`memmap`, `crtc`, `ga`, `psg`, `fdc`, `drive`),
//! BASIC (`basic`, `basic_state`, `basic_listing`, `basic_export`, `basic_bp`, `basic_step`,
//! `basic_runto`, see [`bemu_basic::basic_program`]), the beam (`beam`, `raster_bp`, in AMSpiriT's
//! video buffer coordinates or in NOPs: 64 a line, 19968 a frame) and `doc`.
//!
//! Extensions to the AMSpiriT API - listed in `/api/doc` with `"extension":true`, and in
//! `/api/ping`'s `features` - add what debuggers of rasm/basm/ACE programs need:
//! `/api/breakpoints` for advanced breakpoints (memory/IO watchpoints, ranges and masks, stop or
//! watch, conditions, see [`bemu_debug::breakpoints`]), the `watch` event for watch hits,
//! `reason`/`kind`/`name`/`access`/`beam`/`counters`/`cmd_seq` in `z80_bp` events, `/api/counters`
//! (named counters, of the NOPs run when made there), `/api/run_to`, the step modes, the symbols. Replies identify
//! this emulator with `"frontend":"bemu"`.

mod api_doc;
#[cfg(not(target_arch = "wasm32"))]
mod http;
mod mcp;
mod monitor;
mod back;
mod basic;
mod beam;
mod breakpoints;
mod expressions;
mod hub;
mod parse;
mod requests;
mod stops;
mod types;
mod views;
pub use back::*;
use basic::*;
pub use beam::*;
// (not the API's of that name)
use beam::RasterBreakpoint;
pub use breakpoints::location_name;
use breakpoints::*;
pub use expressions::*;
pub use hub::*;
pub use parse::*;
use stops::*;
pub use types::*;
use views::*;
pub use monitor::{expression_in, ExpressionPlace, Files, MonitorAnswer, MonitorCompleter, MonitorCompletion, MonitorLine, MonitorLineKind, MonitorShown};
pub use bemu_debug::counters::{CounterBank, Laps};
#[cfg(not(target_arch = "wasm32"))]
pub use http::Access;

use std::collections::{HashSet, VecDeque};
use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::{Arc, Condvar, Mutex};
use std::time::Duration;
#[cfg(not(target_arch = "wasm32"))]
use std::time::Instant;
#[cfg(target_arch = "wasm32")]
use web_time::Instant;

use bemu_api::*;
use bemu_api as api;
use serde_json::{json, Value};

use bemu_basic::basic_program;
use bemu_debug::breakpoints::{
    AdvancedBreakpoint, BreakpointAccess, BreakpointKind, Condition, ConditionContext, Constant,
    CounterAction, RunMode,
};
use bemu_debug::counters::{CounterId, VariableId};
use bemu_debug::vocabulary;
use bemu_input::keyboard::CpcKey;
use bemu_chips::memory::PhysicalAddress;
use bemu_core::monitor::AnyMonitor;
use bemu_core::motherboard::{
    AccessMaps, BoardEvent, BoardEvents, BusAccess, BusAccessKind, InterruptSource, Motherboard, SyncKind,
    NOPS_PER_FRAME,
};
use bemu_chips::z80::{HasValue, InterruptMode, Reg16, Reg8};

/// AMSpiriT's port, the CPC 6128's name.
pub const DEFAULT_PORT: u16 = 6128;

/// The argument of a command of the menus the API runs: a number or a text.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum CommandArg {
    Number(i64),
    Text(String),
}

/// What runs a command of the menus for the API, by its id, on the debugger and the machine: the
/// API and the menus do the same thing the same way. The commands are above the debugger (they
/// drive it), so they are given to it: see [`DebugServer::with_command_runner`].
pub type CommandRunner =
    fn(&mut DebugServer, &mut Motherboard, &str, Option<CommandArg>) -> Result<Option<String>, CommandFailure>;

/// Why a command of the menus did not run for the API.
#[derive(Debug, PartialEq)]
pub enum CommandFailure {
    /// The debugger and the machine are not enough: it is a host's (its settings, its window,
    /// its recorders). The host takes it when there is one ([`DebugServer::host_takes_commands`]).
    Host,
    /// It failed, or it is no command: why.
    Failed(String),
}

/// What reads (`None`) or sets a form of the API, a set of settings that go together
/// (`/api/machine`, `/api/expansions`): its name, the fields to set; the form as it then is. The
/// forms are made of commands of the menus, so they are given as the runner is.
pub type FormRunner = fn(&mut DebugServer, &mut Motherboard, &str, Option<&Value>) -> Result<Value, FormRefusal>;

/// Why a form was not set: the field that is wrong, if it is one's fault.
#[derive(Debug, PartialEq)]
pub struct FormRefusal {
    pub field: Option<String>,
    pub error: String,
}

/// What lists the commands of the menus for `GET /api/command`: given as the runner is.
pub type CommandLister = fn() -> Vec<CommandInfo>;

/// What assembles the instructions of the monitor's `a`: the address they go at and their text
/// (`:` between two, the labels already replaced by their values); the bytes. The assembler is
/// above the debugger, as the commands are: see [`DebugServer::with_assembler`].
pub type LineAssembler = fn(u16, &str) -> Result<Vec<u8>, String>;

/// T-states in one emulated microsecond (AMSpiriT's "ticks" are NOPs).
const T_STATES_PER_NOP: usize = 4;
/// A frame of the machine (312 lines), in T-states.
const FRAME_T_STATES: usize = NOPS_PER_FRAME * T_STATES_PER_NOP;
/// A typed key is held 2 frames then released 2 frames (40ms each).
const KEY_T_STATES: usize = 4_000_000 / 25;

/// One HTTP request, handed to the emulation thread.
#[derive(Debug)]
pub struct ApiRequest {
    pub method: String,
    pub path: String,
    pub query: Vec<(String, String)>,
    /// The raw body (media uploads are binary).
    pub body: Vec<u8>,
}

impl ApiRequest {
    /// The body as text (JSON, breakpoint lists).
    pub fn text(&self) -> String {
        String::from_utf8_lossy(&self.body).into_owned()
    }
}

/// The answer to an [`ApiRequest`].
#[derive(Debug, PartialEq)]
pub struct ApiResponse {
    pub status: u16,
    pub content_type: &'static str,
    pub body: Vec<u8>,
    /// Extra headers (`Allow` of a 405, screenshot geometry).
    pub headers: Vec<(String, String)>,
}

impl ApiResponse {
    fn json(status: u16, value: Value) -> Self {
        Self {
            status,
            content_type: "application/json",
            body: value.to_string().into_bytes(),
            headers: Vec::new(),
        }
    }

    pub fn header(&self, name: &str) -> Option<&str> {
        self.headers
            .iter()
            .find(|(k, _)| k.eq_ignore_ascii_case(name))
            .map(|(_, v)| v.as_str())
    }

    fn ok(value: Value) -> Self {
        Self::json(200, value)
    }
}

/// A request the endpoint cannot use: `400 {"error", "field"}`.
#[derive(Debug)]
struct ApiError {
    error: String,
    field: Option<String>,
}

impl ApiError {
    fn new(error: impl Into<String>) -> Self {
        Self {
            error: error.into(),
            field: None,
        }
    }

    fn field(field: &str, error: impl Into<String>) -> Self {
        Self {
            error: error.into(),
            field: Some(field.to_owned()),
        }
    }

    fn response(self) -> ApiResponse {
        let mut body = json!({ "error": self.error });
        if let Some(field) = self.field {
            body["field"] = json!(field);
        }
        ApiResponse::json(400, body)
    }
}

type ApiResult = Result<ApiResponse, ApiError>;

/// One documented path: its methods and summary, for routing, `405` and
/// `GET /api/doc`.
struct Route {
    path: &'static str,
    methods: &'static [&'static str],
    summary: &'static str,
    /// Not part of the AMSpiriT API.
    extension: bool,
}

const ROUTES: &[Route] = &[
    Route { path: "/api/ping", methods: &["GET"], summary: "connectivity probe, with the emu object", extension: false },
    Route { path: "/api/state", methods: &["GET"], summary: "z80, ga, crtc, psg and emu state", extension: false },
    Route { path: "/api/z80", methods: &["GET", "POST"], summary: "read / write the Z80 registers", extension: false },
    Route { path: "/api/ram", methods: &["GET", "POST"], summary: "read / write RAM (bank, view=raw|cpu), optional jump", extension: false },
    Route { path: "/api/exec", methods: &["POST"], summary: "set PC", extension: false },
    Route { path: "/api/step", methods: &["POST"], summary: "execute one instruction and pause (?mode=over|out|frame: step over, out, a frame)", extension: false },
    Route { path: "/api/step_back", methods: &["POST"], summary: "go back an instruction, a raster line, a frame or to the last breakpoint stop, and pause (?grain=instruction|line|frame|breakpoint; needs the past kept: POST /api/rewind)", extension: true },
    Route { path: "/api/rewind", methods: &["GET", "POST"], summary: "whether the machine's past is kept, how far back; POST {\"on\":true} keeps it", extension: true },
    Route { path: "/api/bookmark", methods: &["POST", "DELETE"], summary: "a bookmark of the machine's past: pin where the machine is (?name=), go to one (?go=), forget one (DELETE ?index=)", extension: true },
    Route { path: "/api/branch", methods: &["POST", "DELETE"], summary: "a branch of the machine's past (?id=, see GET /api/rewind): go there (?at= a T-state on it), or forget it", extension: true },
    Route { path: "/api/run_to", methods: &["POST"], summary: "run to an address or symbol (addr), or a beam position (line, nop), once", extension: true },
    Route { path: "/api/config", methods: &["GET", "POST"], summary: "pause/resume, soft/hard reset", extension: false },
    Route { path: "/api/z80_bp", methods: &["POST", "DELETE"], summary: "replace the PC breakpoints (?add=1: add them): CPU addresses, symbols (label, label+n) or Bnn:hhhh, comma-separated; DELETE removes those listed", extension: false },
    Route { path: "/api/symbols", methods: &["GET"], summary: "the symbols (snapshot SYMB/REMU labels, --sym files), by address", extension: true },
    Route { path: "/api/keytype", methods: &["POST"], summary: "type text on the CPC keyboard (\\r = RETURN)", extension: false },
    Route { path: "/api/keys", methods: &["GET", "POST"], summary: "the keys and joystick switches held down: POST {down, up, held, frames} holds them until told otherwise, or for some frames", extension: true },
    Route { path: "/api/autorun", methods: &["POST"], summary: "start the disc or tape inserted, as --autorun", extension: true },
    Route { path: "/api/events", methods: &["GET"], summary: "Server-Sent Events: frame, z80_bp, basic_bp, basic_error, pause, reset, watch (?topics=)", extension: false },
    Route { path: "/api/breakpoints", methods: &["GET", "POST", "DELETE"], summary: "advanced breakpoints: list, add (JSON or REMU acebreak text), remove (?index=)", extension: true },
    Route { path: "/api/quit", methods: &["POST"], summary: "leave the emulator", extension: false },
    Route { path: "/api/monitor", methods: &["POST"], summary: "run lines of monitor commands (VICE's: m, d, r, z, break...), their text answered", extension: true },
    Route { path: "/api/monitor_complete", methods: &["POST"], summary: "what may be typed next on a line of the monitor: commands, keywords, registers, labels, files", extension: true },
    Route { path: "/api/history", methods: &["GET"], summary: "last executed instructions (?n=), bytes as fetched and as now", extension: false },
    Route { path: "/api/screenshot", methods: &["GET"], summary: "frame as PNG: crop=1 visible 768x272 | crop=0 whole 1024x350; live=1 the frame being drawn; full=0 over the previous one", extension: false },
    Route { path: "/api/machine", methods: &["GET", "POST"], summary: "the machine as a whole: model, CRTC, Gate Array, RAM, disc interface, language, brand, precision; POST sets several together, with a reset", extension: true },
    Route { path: "/api/expansions", methods: &["GET", "POST"], summary: "the expansion cards plugged; POST plugs and unplugs several together, with a reset", extension: true },
    Route { path: "/api/command", methods: &["GET", "POST"], summary: "the commands of the menus (?q= the ones that hold these words); POST {id, arg} runs one, {commands:[{id, arg}...]} several in order", extension: true },
    Route { path: "/api/record", methods: &["GET", "POST"], summary: "record the sound (wav), the sound chip's registers (ym), a video or a series of screenshots to a file of the host: what runs; POST {kind, on, path} starts or stops one", extension: true },
    Route { path: "/api/snapshot", methods: &["GET"], summary: "the machine's state as a version 3 .sna file (save it, load it back with /api/media)", extension: true },
    Route { path: "/api/media", methods: &["POST"], summary: "load a .sna/.dsk/.cdt/.wav/.voc/.cpr/.xpr/.cro (by content) or .bin/.amsdos (?name=, ?drive=)", extension: false },
    Route { path: "/api/memmap", methods: &["GET"], summary: "what is mapped in each 16K region (ROM, absolute RAM bank), RMR, MMR", extension: false },
    Route { path: "/api/crtc", methods: &["GET"], summary: "CRTC registers, selected register and counters", extension: false },
    Route { path: "/api/ga", methods: &["GET"], summary: "Gate Array: mode, pens, inks, RMR and banking", extension: false },
    Route { path: "/api/psg", methods: &["GET"], summary: "PSG registers, decoded", extension: false },
    Route { path: "/api/fdc", methods: &["GET"], summary: "FDC status registers, phase, motor and heads; the discs as the head sees them", extension: false },
    Route { path: "/api/asic", methods: &["GET"], summary: "CPC+ ASIC: lock, palette, registers, DMA channels, sprites", extension: true },
    Route { path: "/api/drive", methods: &["POST"], summary: "a drive (?drive=0|1): its kind (kind=3|3.5), turn its disc over (flip=1, 3\" drive)", extension: true },
    Route { path: "/api/disc", methods: &["GET", "POST", "DELETE"], summary: "the disc of a drive (?drive=0|1): GET its image as the machine has it now (a .dsk), DELETE takes it out, POST new=data puts a blank one in, swap=1 exchanges the two drives' discs", extension: true },
    Route { path: "/api/beam", methods: &["GET"], summary: "beam position (?crop=1: relative to the screenshot), also in NOPs: nop, line, frame_nop", extension: false },
    Route { path: "/api/raster_bp", methods: &["GET", "POST"], summary: "beam breakpoint: ?x=&y= (or line=, nop=, frame_nop=), enable=0 clears, add=1 keeps the others", extension: false },
    Route { path: "/api/counters", methods: &["GET", "POST", "DELETE"], summary: "named counters: list, {name, action: create|reset|start|stop}, delete (?name=)", extension: true },
    Route { path: "/api/basic", methods: &["POST"], summary: "load a BASIC program (text body) in place of the one in RAM (?reset=1, ?run=1)", extension: false },
    Route { path: "/api/basic_state", methods: &["GET"], summary: "BASIC program and variable areas, line and statement being run", extension: false },
    Route { path: "/api/basic_export", methods: &["GET"], summary: "the BASIC program in RAM as text", extension: false },
    Route { path: "/api/basic_listing", methods: &["GET"], summary: "the BASIC program as lines of statements, with their addresses", extension: false },
    Route { path: "/api/basic_step", methods: &["POST"], summary: "run to the next BASIC statement (?mode=line: line, over: over a GOSUB, out: out of the GOSUB)", extension: false },
    Route { path: "/api/basic_pause", methods: &["POST"], summary: "stop the BASIC program at its next statement", extension: true },
    Route { path: "/api/basic_program", methods: &["GET"], summary: "the BASIC program's summary: lines (hidden ones), size, line run, the interpreter's areas and its GOSUB/FOR/WHILE stack", extension: true },
    Route { path: "/api/basic_vars", methods: &["GET"], summary: "the BASIC variables, DEF FNs and arrays, decoded (?limit= elements of an array)", extension: true },
    Route { path: "/api/basic_bp", methods: &["GET", "POST"], summary: "BASIC breakpoints: comma-separated line numbers and statement addresses (0xHHHH), empty clears", extension: false },
    Route { path: "/api/basic_runto", methods: &["POST"], summary: "run to a BASIC line (?line=) or statement (?addr=), once", extension: false },
    Route { path: "/api/doc", methods: &["GET"], summary: "this documentation: ?endpoint= one in detail, ?format=openapi|html", extension: false }
];

/// Where a BASIC step or run-to stops.
#[derive(Clone, Copy, Debug, PartialEq)]
enum BasicTarget {
    /// The next statement run.
    Statement,
    /// The next line, or the same line run again from its start: from
    /// (line, statement).
    LineAfter(Option<u16>),
    /// The start of a line.
    Line(u16),
    /// A statement, by its address in `/api/basic_listing`.
    Address(u16),
    /// The next statement run (a pause of the BASIC program).
    Pause,
    /// The next statement in this many `GOSUB`s or fewer (step over).
    Over(usize),
    /// The next statement in fewer `GOSUB`s than this (step out).
    Out(usize),
}

/// A program to load once the firmware booted after a reset.
struct PendingBasic {
    source: String,
    run: bool,
    at_t_states: usize,
}

/// T-states the firmware takes, after a reset, before BASIC is ready.
pub const BASIC_BOOT_T_STATES: usize = 4_000_000 * 3 / 2;

/// The server: owned by the emulation thread.
pub struct DebugServer {
    requests: Receiver<(ApiRequest, Sender<ApiResponse>)>,
    /// The commands of the menus, for the API's requests that run one (stepping, run to, the
    /// drives...); none: those requests fail.
    commands: Option<CommandRunner>,
    command_list: Option<CommandLister>,
    forms: Option<FormRunner>,
    /// The commands the host runs itself when the debugger cannot ([`Self::host_takes_commands`]).
    host_takes: Option<fn(&str) -> bool>,
    assembler: Option<LineAssembler>,
    /// The call of the monitor's tool just answered made the machine step (`POST /mcp`): its
    /// id and what it printed, for the answer to wait for the stop.
    mcp_stepping: Option<(Value, String)>,
    /// What the host records at the API's word ([`Self::host_records`]): nothing, with no host
    /// that takes its commands.
    recordable: Vec<RecordKind>,
    /// What is recorded, as the host last told ([`Self::set_recording`]) and as asked since.
    recording: Vec<RecordingNow>,
    /// Commands of the menus only the host can run (a recording is its own), for it to take
    /// ([`Self::take_host_commands`]).
    host_commands: Vec<(String, Option<CommandArg>)>,
    /// What the host said of its recordings lately (a file written, a failure), the last last.
    record_notes: VecDeque<String>,
    paused: bool,
    /// The monitor's own state (`POST /api/monitor`, the terminal's).
    monitor: monitor::MonitorState,
    /// Last `cmd_seq` given, and the last one applied.
    cmd_seq: u64,
    applied_cmd_seq: u64,
    /// Commands given but waiting for the emulation to run (resume) or
    /// for the instruction to be executed (step).
    unapplied: bool,
    stepping: bool,
    ram_seq: u64,
    /// `z80_bp`: execution breakpoints on physical locations.
    exec_breakpoints: HashSet<PhysicalAddress>,
    /// `/api/breakpoints` (extension).
    advanced: Vec<AdvancedBreakpoint>,
    events: EventHub,
    /// The events for a client in the same process (the web page's debugger), see
    /// [`Self::local_events`]; subscribed on its first call.
    local_events: Option<Arc<(Mutex<SseQueue>, Condvar)>>,
    /// Pause state last reported by a `pause` event.
    reported_paused: bool,
    frames: u64,
    fps: f64,
    fps_window: (Instant, u64),
    typing: VecDeque<Vec<CpcKey>>,
    /// The keys held down at the API's word (`/api/keys`), each until this T-state when it has
    /// one: pressed again at every turn, after the host's keyboard, which would let them go.
    held_keys: Vec<(CpcKey, Option<usize>)>,
    typed_pressed: Option<Vec<CpcKey>>,
    /// The modifiers of the next keys typed are down already, a frame ahead of the others (see
    /// `type_due_keys`).
    typed_ahead: bool,
    /// What starts a disc or a tape by itself (see [`Self::autorun`]): typed once BASIC is ready.
    autostart: Option<bemu_basic::typist::Typist>,
    typing_next_at: usize,
    /// Stops reported (breakpoint hits), for the emulation loop to show.
    last_stop: Option<u16>,
    quit: bool,
    /// Executed instructions, oldest first: (PC, 4 bytes as fetched).
    history: VecDeque<(u16, [u8; 4])>,
    /// The T-states each instruction of the history started and ended at (a step back forgets
    /// those run after the machine's new present; a run unseen leaves a gap between two).
    history_at: VecDeque<(usize, usize)>,
    /// The instructions of the future a step back left (the machine runs them again when it
    /// replays): as the history, the nearest first. A run that does something else forgets them.
    future: VecDeque<RanInstruction>,
    /// What each instruction of the history did on the bus (its data reads and writes, its
    /// I/O), while [`Self::set_tracing_bus`] is on; nothing for the others. As long as the
    /// history.
    history_bus: VecDeque<Box<[BusAccess]>>,
    /// Keep what each instruction of the history does on the bus.
    tracing_bus: bool,
    /// The machine's past, kept while Debug > History > Keep the past is on: a checkpoint each time the machine
    /// runs again ([`Self::before_running`]).
    rewind: Option<crate::rewind::Timeline>,
    /// The machine's host edits ([`Motherboard::host_edits`]) a checkpoint was taken after.
    host_edits_seen: u64,
    /// A step back asked, for the frontend to make (it replays the machine on its monitor, see
    /// [`Self::take_step_back`]).
    step_back: Option<Back>,
    /// See [`Self::set_back_picture`].
    back_picture: Option<image::RgbImage>,
    /// The step back under way is a BASIC one: its stop is a BASIC stop.
    basic_back: Option<Back>,
    /// A run back under way, searched a slice at a time by the frontend.
    back_run: Option<BackRun>,
    /// The run back under way was given up.
    back_cancelled: bool,
    history_size: usize,
    /// Record the history even with nothing else to do after each instruction (the History
    /// window's Record): the emulation then runs through the debugger.
    recording_history: bool,
    /// What the program does, while a window shows it (see [`Self::watch_activity`]), and whether
    /// it is followed now.
    activity: Option<Box<crate::activity::Activity>>,
    follows_activity: bool,
    /// The BASIC assignments followed (see [`Self::watch_basic_assignments`]).
    assignments: Option<AssignmentWatch>,
    /// The assignments seen, the latest first.
    basic_assignments: std::collections::VecDeque<bemu_basic::basic_assign::Assignment>,
    /// The instruction about to be executed, recorded once it has been.
    fetched: Option<(u16, [u8; 4])>,
    /// The T-state it starts at.
    fetched_at: usize,
    /// The last complete frame, for `GET /api/screenshot`.
    last_frame: Option<image::RgbImage>,
    /// The beam now and after the previous instruction.
    beam: Option<Beam>,
    previous_beam: Option<Beam>,
    raster_breakpoints: Vec<RasterBreakpoint>,
    /// The counters and the variables, the system's and the user's.
    counters: CounterBank,
    /// What the board is to look for: what the counters that run and the breakpoints wait for.
    wanted_events: BoardEvents,
    basic_breakpoints: std::collections::BTreeSet<u16>,
    /// BASIC statement breakpoints, by the statements' addresses (`/api/basic_listing`'s).
    basic_statement_breakpoints: std::collections::BTreeSet<u16>,
    /// Where the CPU was when a BASIC stop paused the emulation.
    basic_stop_pc: Option<u16>,
    /// A BASIC step (until the next statement or line) or run-to.
    basic_target: Option<BasicTarget>,
    pending_basic: Option<PendingBasic>,
    /// Names of addresses, for the breakpoints and the history.
    symbols: std::sync::Arc<bemu_base::symbols::SymbolTable>,
    /// The comments on addresses and the operands kept as numbers.
    notes: bemu_base::notes::Notes,
    /// The project file: the names and the notes are written there each time they change.
    project: Option<String>,
    /// See [`Self::name_firmware`].
    names_firmware: bool,
    /// The source lines of the program in memory.
    source_lines: std::sync::Arc<bemu_base::source_lines::SourceLines>,
    /// Run until the CPU reaches this address (step over, run to), then pause.
    run_to: Option<u16>,
    /// A step over a `HALT` or an instruction that repeats itself is running: the bad syncs met
    /// before its end do not stop it.
    skip_sync_stops: bool,
    /// The beam kept is from before the debugger was idle (see `forget_beam`).
    beam_stale: bool,
    /// A typed key is held this long, then released this long (T-states).
    key_press_t_states: usize,
    key_gap_t_states: usize,
    /// Run until the beam passes this position, once (Debug > Run to > Beam position).
    run_to_beam: Option<RasterBreakpoint>,
    /// Step out: pause once the stack is above this SP (the routine returned).
    step_out_sp: Option<u16>,
    /// Pause at the end of the frame.
    step_frame: bool,
    /// Stop when a VSYNC does not start 312 lines after the previous one, an HSYNC 64 NOPs after
    /// the previous one (ACE's BadVBL and BadHBL breakpoints).
    break_on_bad_vsync: bool,
    /// Stop at the first instruction of the handler of each interrupt taken.
    break_on_interrupt: bool,
    break_on_bad_hsync: bool,
    /// Why the last stop happened, when the breakpoint has more to say than its address.
    stop_note: Option<String>,
    /// The HTTP server, when the API is served.
    #[cfg(not(target_arch = "wasm32"))]
    listener: Option<http::Listener>,
    #[cfg(not(target_arch = "wasm32"))]
    access: Access,
}

/// AMSpiriT's default depth of `GET /api/history`.
const DEFAULT_HISTORY_SIZE: usize = 20;

/// How long the BASIC assignments are followed once asked (four seconds of the machine: a
/// window drawn less often than the machine's frames, at full speed, keeps them followed).
const ASSIGNMENTS_LEASE: usize = 4_000_000 * 4;
/// The writes of a statement kept to be matched with its variables (a statement moving
/// many bytes, `DIM`, the garbage collector, has the rest left out).
const ASSIGNMENT_WRITES: usize = 8192;
/// The BASIC assignments kept.
const ASSIGNMENTS_KEPT: usize = 500;

/// The BASIC assignments followed.
struct AssignmentWatch {
    /// The end of the lease (the machine's T-states).
    until: usize,
    /// The addresses written since the statement started.
    written: Vec<u16>,
    /// The statement running: its line and its address.
    statement: (Option<u16>, u16),
    /// The statements started.
    statements: u64,
    layout: bemu_basic::basic_assign::Layout,
}

impl DebugServer {
    /// The debugger without a server: breakpoints, stepping, counters and history for the
    /// window's menus (see [`bemu_commands::commands`]); [`Self::listen`] serves it later.
    pub fn offline() -> Self {
        Self::with_requests(mpsc::channel().1)
    }

    /// Who the server answers, from the next [`Self::listen`]: this computer alone by default.
    #[cfg(not(target_arch = "wasm32"))]
    pub fn set_access(&mut self, access: Access) {
        self.access = access;
    }

    #[cfg(not(target_arch = "wasm32"))]
    pub fn access(&self) -> &Access {
        &self.access
    }

    /// Serve the API on `port` for those [`Self::access`] says, in place of the requests served so far.
    #[cfg(not(target_arch = "wasm32"))]
    pub fn listen(&mut self, port: u16) -> Result<(), String> {
        self.stop_listening();
        let (sender, requests) = mpsc::channel();
        self.listener = Some(http::listen(&self.access, port, sender, self.events.clone())?);
        self.requests = requests;
        Ok(())
    }

    /// Speak the Model Context Protocol on a pair of streams (its "stdio" transport: the standard
    /// input and output of `--mcp`), in place of the requests served so far: a message a line.
    /// `ended` is called when `input` ends: the program that drove the debugger is gone.
    #[cfg(not(target_arch = "wasm32"))]
    pub fn serve_mcp(
        &mut self,
        input: impl std::io::BufRead + Send + 'static,
        output: impl std::io::Write + Send + 'static,
        ended: impl FnOnce() + Send + 'static,
    ) -> Result<(), String> {
        self.stop_listening();
        let (sender, requests) = mpsc::channel();
        self.requests = requests;
        std::thread::Builder::new()
            .name("mcp".to_owned())
            .spawn(move || {
                mcp::serve(&sender, input, output);
                ended();
            })
            .map(drop)
            .map_err(|e| e.to_string())
    }

    /// Stop serving the API (the debugger stays, breakpoints and all).
    #[cfg(not(target_arch = "wasm32"))]
    pub fn stop_listening(&mut self) {
        // dropped: stopped
        self.listener = None;
        self.requests = mpsc::channel().1;
    }

    /// The port the API is served on, if it is.
    pub fn listening_port(&self) -> Option<u16> {
        #[cfg(not(target_arch = "wasm32"))]
        return self.listener.as_ref().map(|listener| listener.port);
        #[cfg(target_arch = "wasm32")]
        None
    }

    /// A server fed by `requests` instead of a socket (tests, embedding).
    pub fn with_requests(requests: Receiver<(ApiRequest, Sender<ApiResponse>)>) -> Self {
        Self {
            requests,
            commands: None,
            command_list: None,
            forms: None,
            host_takes: None,
            assembler: None,
            mcp_stepping: None,
            recordable: Vec::new(),
            recording: Vec::new(),
            host_commands: Vec::new(),
            record_notes: VecDeque::new(),
            paused: false,
            monitor: Default::default(),
            cmd_seq: 0,
            applied_cmd_seq: 0,
            unapplied: false,
            stepping: false,
            ram_seq: 0,
            exec_breakpoints: HashSet::new(),
            advanced: Vec::new(),
            events: EventHub::default(),
            local_events: None,
            reported_paused: false,
            frames: 0,
            fps: 0.0,
            fps_window: (Instant::now(), 0),
            typing: VecDeque::new(),
            held_keys: Vec::new(),
            typed_pressed: None,
            typed_ahead: false,
            autostart: None,
            typing_next_at: 0,
            last_stop: None,
            quit: false,
            history: VecDeque::new(),
            history_bus: VecDeque::new(),
            tracing_bus: false,
            history_at: VecDeque::new(),
            future: VecDeque::new(),
            rewind: None,
            host_edits_seen: 0,
            step_back: None,
            back_picture: None,
            basic_back: None,
            back_run: None,
            back_cancelled: false,
            history_size: DEFAULT_HISTORY_SIZE,
            recording_history: false,
            activity: None,
            follows_activity: false,
            assignments: None,
            basic_assignments: Default::default(),
            fetched: None,
            fetched_at: 0,
            last_frame: None,
            beam: None,
            previous_beam: None,
            raster_breakpoints: Vec::new(),
            counters: Default::default(),
            wanted_events: Default::default(),
            basic_breakpoints: Default::default(),
            basic_statement_breakpoints: Default::default(),
            basic_stop_pc: None,
            basic_target: None,
            pending_basic: None,
            symbols: Default::default(),
            notes: Default::default(),
            project: None,
            names_firmware: true,
            source_lines: Default::default(),
            run_to: None,
            skip_sync_stops: false,
            run_to_beam: None,
            key_press_t_states: KEY_T_STATES,
            key_gap_t_states: KEY_T_STATES,
            beam_stale: false,
            step_out_sp: None,
            step_frame: false,
            break_on_bad_vsync: false,
            break_on_interrupt: false,
            break_on_bad_hsync: false,
            stop_note: None,
            #[cfg(not(target_arch = "wasm32"))]
            listener: None,
            #[cfg(not(target_arch = "wasm32"))]
            access: Access::default(),
        }
    }

    /// The commands of the menus the API's requests run (see [`CommandRunner`]).
    pub fn with_command_runner(mut self, runner: CommandRunner) -> Self {
        self.commands = Some(runner);
        self
    }

    /// The forms of the API (see [`FormRunner`]).
    pub fn with_forms(mut self, forms: FormRunner) -> Self {
        self.forms = Some(forms);
        self
    }

    /// The commands of the menus `GET /api/command` lists (see [`CommandLister`]).
    pub fn with_command_lister(mut self, lister: CommandLister) -> Self {
        self.command_list = Some(lister);
        self
    }

    /// The assembler of the monitor's `a` (see [`LineAssembler`]): without one, it has none.
    pub fn with_assembler(mut self, assembler: LineAssembler) -> Self {
        self.assembler = Some(assembler);
        self
    }

    /// The examples of the API's documentation: method, path, query, body. For the test that
    /// runs them all, above the server (they run commands of the menus).
    #[doc(hidden)]
    pub fn api_examples() -> Vec<(&'static str, &'static str, &'static str, &'static str)> {
        api_doc::EXAMPLES.iter().map(|e| (e.method, e.path, e.query, e.body)).collect()
    }

    /// The events the server publishes from now on (of `topics`, or all), as a queue: for the
    /// tests of the API above the server.
    #[doc(hidden)]
    pub fn subscribe_events(&self, topics: Option<Vec<String>>) -> EventSubscription {
        EventSubscription(self.events.subscribe(topics).expect("a subscription"))
    }

    /// Whether no execution breakpoint is set: for the tests of the API above the server.
    #[doc(hidden)]
    pub fn has_no_exec_breakpoint(&self) -> bool {
        self.exec_breakpoints.is_empty()
    }

    /// The events published since the previous call, as `/api/events` streams them (`event:
    /// NAME\ndata: JSON\n\n` each), for a client in the same process: the web page, which has no
    /// HTTP server. The first call subscribes (nothing before it is kept); at most 32 are kept
    /// between two calls, the oldest dropped, as for an HTTP client.
    pub fn local_events(&mut self) -> Vec<String> {
        let events = self.events.clone();
        let queue = self.local_events.get_or_insert_with(|| {
            events
                .subscribe(None)
                .unwrap_or_else(|| Arc::new((Mutex::new(SseQueue::default()), Condvar::new())))
        });
        let mut queue = queue.0.lock().unwrap();
        queue.events.drain(..).collect()
    }

    /// Whether the emulation must stay stopped.
    pub fn paused(&self) -> bool {
        self.paused
    }

    pub fn pause(&mut self) {
        self.paused = true;
    }

    /// Pause or resume from the emulator's side (the window's F8): the clients get the `pause`
    /// event, as for a breakpoint.
    pub fn set_paused(&mut self, paused: bool) {
        self.paused = paused;
        if paused {
            self.cancel_run_targets();
            self.monitor_cancel();
        }
        self.report_pause();
    }

    /// A stop (a breakpoint, a pause) ends a step over / out, a run to an address or a beam
    /// position, a step of a frame: a later Run runs.
    fn cancel_run_targets(&mut self) {
        self.run_to = None;
        self.skip_sync_stops = false;
        self.run_to_beam = None;
        self.step_out_sp = None;
        self.step_frame = false;
    }

    /// Whether `POST /api/quit` asked the emulator to leave.
    pub fn quit_requested(&self) -> bool {
        self.quit
    }

    /// Hand the last complete frame over, for `GET /api/screenshot`.
    pub fn set_frame(&mut self, frame: &image::RgbImage) {
        match &mut self.last_frame {
            Some(last) if last.dimensions() == frame.dimensions() => last.copy_from_slice(frame),
            last => *last = Some(frame.clone()),
        }
    }

    /// Where the monitor's beam is: to call before
    /// [`Self::after_instruction`] for `/api/beam` and the raster
    /// breakpoints.
    pub fn set_beam(&mut self, beam: Beam) {
        self.previous_beam = self.beam.replace(beam);
        if std::mem::take(&mut self.beam_stale) {
            self.previous_beam = None;
        }
    }

    /// The breakpoint the CPU stopped on since the last call, if any.
    pub fn take_stop(&mut self) -> Option<u16> {
        self.last_stop.take()
    }

    /// Answer every pending request.
    pub fn poll(&mut self, motherboard: &mut Motherboard) {
        self.poll_with(motherboard, None);
    }

    /// [`Self::poll`], with the monitor drawing the picture: a screenshot
    /// can then show the frame being drawn (`live=1`) and the whole frame
    /// (`crop=0`, see [`bemu_core::monitor::ExactMonitor`]).
    pub fn poll_with(&mut self, motherboard: &mut Motherboard, monitor: Option<&dyn AnyMonitor>) {
        while let Ok((request, reply)) = self.requests.try_recv() {
            let response = self.handle_with(&request, motherboard, monitor);
            if request.path == "/api/monitor" {
                self.monitor_send(reply, response, motherboard, None);
                continue;
            }
            if request.path == "/mcp" {
                // (the monitor's tool: a step is answered once made, as the route's)
                match self.mcp_stepping.take() {
                    Some(call) => self.monitor_send(reply, response, motherboard, Some(call)),
                    None => drop(reply.send(response)),
                }
                continue;
            }
            let _ = reply.send(response);
        }
        self.hold_keys(motherboard);
        // (a stop that no instruction ended: the lines of a command file that waited for it)
        self.monitor_run_waiting(motherboard);
        self.monitor_answer_waiting(motherboard, false);
        // Paused: nothing will run after the commands, they are applied.
        if self.paused && !self.stepping {
            self.mark_applied();
        }
        self.report_pause();
    }

    fn report_pause(&mut self) {
        // A step resumes for one instruction only: not a transition.
        if self.paused != self.reported_paused && !self.stepping {
            self.reported_paused = self.paused;
            self.events.publish(
                "pause",
                &PauseEvent {
                    paused: self.paused,
                    cmd_seq: self.cmd_seq,
                },
            );
        }
    }

    /// The counters and the variables written, by name, for the events; `None` without any. (The
    /// API's numbers have no sign: a negative variable is left out.)
    fn counters_map(&self) -> Option<std::collections::BTreeMap<String, u64>> {
        let bank = &self.counters;
        let counters = bank.listed().map(|id| (bank.name(id), bank.value(id)));
        let variables = bank.variables().into_iter().map(|id| {
            let value = bank
                .variable_value(id)
                .and_then(|value| u64::try_from(value).ok());
            (bank.variable_name(id), value)
        });
        let map: std::collections::BTreeMap<_, _> = counters
            .chain(variables)
            .filter_map(|(name, value)| Some((name.to_owned(), value?)))
            .collect();
        (!map.is_empty()).then_some(map)
    }

    /// Whether the firmware's entries are named (`TXT_OUTPUT` for &BB5A) where the program has no
    /// symbol of its own: see [`Self::name_firmware`].
    pub fn names_firmware(&self) -> bool {
        self.names_firmware
    }

    /// Name the firmware's entries, or not. They are named while the firmware's jumpblock is in
    /// the RAM (a restart of the firmware at &BB00): a program that took the machine over has its
    /// own code there.
    pub fn name_firmware(&mut self, on: bool, motherboard: &Motherboard) {
        self.names_firmware = on;
        self.sync_firmware_names(motherboard);
    }

    /// The firmware's names of the machine as it is now.
    fn sync_firmware_names(&mut self, motherboard: &Motherboard) {
        /// RST 1, what each entry of the jumpblock starts with.
        const RST_1: u8 = 0xcf;
        let names = bemu_base::symbols::firmware_names(motherboard.model())
            .filter(|_| self.names_firmware && motherboard.read_bank_byte(2, 0x3b00) == Some(RST_1));
        if self.symbols.firmware().map(std::ptr::from_ref) != names.map(std::ptr::from_ref) {
            self.change_symbols(|symbols| symbols.set_firmware(names));
        }
    }

    /// To call once per completed video frame.
    pub fn frame_completed(&mut self, motherboard: &Motherboard) {
        self.frames += 1;
        self.sync_firmware_names(motherboard);
        if let Some(activity) = self.activity.as_mut().filter(|_| self.follows_activity) {
            activity.frame_completed();
        }
        if std::mem::take(&mut self.step_frame) {
            self.paused = true;
            self.report_pause();
        }
        if self.frames.is_multiple_of(FRAME_EVENT_EVERY) && self.events.has_clients() {
            let event = FrameEvent {
                registers: registers_event(motherboard),
                fps: self.fps,
                frame: self.frames,
                paused: self.paused,
            };
            self.events.publish("frame", &event);
        }
        let elapsed = self.fps_window.0.elapsed();
        if elapsed >= Duration::from_secs(1) {
            self.fps = (self.frames - self.fps_window.1) as f64 / elapsed.as_secs_f64();
            self.fps_window = (Instant::now(), self.frames);
        }
    }

    fn mark_applied(&mut self) {
        if self.unapplied {
            self.applied_cmd_seq = self.cmd_seq;
            self.unapplied = false;
        }
    }

    fn command(&mut self) -> u64 {
        self.cmd_seq += 1;
        self.unapplied = true;
        self.cmd_seq
    }

    // ------------------------------------------------- run control (commands)

    /// Run one instruction, then pause (`POST /api/step`, Debug > Step-in).
    pub fn step(&mut self) {
        self.paused = false;
        self.stepping = true;
        self.command();
    }

    /// Run one instruction, a `CALL`, `RST`, `HALT` or a `DJNZ` / block loop as a whole: a
    /// temporary breakpoint after it (Debug > Step over). A `HALT`, a block instruction and a
    /// `DJNZ` on itself only repeat until they are done: a stop on a bad sync, met on the way,
    /// would leave the step inside them, so none is made before their end.
    pub fn step_over(&mut self, motherboard: &Motherboard) {
        let pc = motherboard.pc();
        let next = motherboard.disassemble_next_instruction();
        let opcode = motherboard.read_byte(pc);
        let ed = motherboard.read_byte(pc.wrapping_add(1));
        // the firmware's RST &08 (LOW JUMP), &10 (SIDE CALL) and &18 (FAR CALL) are followed by
        // a 2-byte address and return after it; RST &00 (reset) and &28 (FIRM JUMP) don't return
        let rst = (opcode & 0b1100_0111 == 0b1100_0111).then_some(opcode & 0x38);
        let block = opcode == 0xED && matches!(ed, 0xB0..=0xB3 | 0xB8..=0xBB); // LDIR...
        let repeats = opcode == 0x76 || block || (opcode == 0x10 && ed == 0xFE);
        let after = match rst {
            Some(0x08 | 0x10 | 0x18) => Some(pc.wrapping_add(3)),
            Some(0x00 | 0x28) => None,
            Some(_) => Some(pc.wrapping_add(1)),
            None => {
                let runs_whole = opcode == 0xCD                     // CALL nn
                    || opcode & 0b1100_0111 == 0b1100_0100          // CALL cc,nn
                    || opcode == 0x10                               // DJNZ
                    || opcode == 0x76                               // HALT: until its interrupt
                    || block;
                runs_whole.then(|| pc.wrapping_add(next.len() as u16))
            }
        };
        match after {
            Some(address) => self.run_to(address),
            None => self.step(),
        }
        self.skip_sync_stops = repeats;
    }

    /// Run until the current routine returns: the stack goes above where it is now (Debug >
    /// Step-out).
    pub fn step_out(&mut self, motherboard: &Motherboard) {
        self.step_out_sp = Some(motherboard.sp());
        self.paused = false;
        self.command();
    }

    /// Run until the CPU reaches `address`, then pause.
    pub fn run_to(&mut self, address: u16) {
        self.run_to = Some(address);
        self.skip_sync_stops = false;
        self.paused = false;
        self.command();
    }

    /// Run until the beam reaches `line` (of the frame, as the monitor counts them) and NOP
    /// `nop` of it, once, then pause.
    pub fn run_to_beam(&mut self, line: usize, nop: usize) {
        self.run_to_beam = Some(RasterBreakpoint {
            line: Some(line),
            x: nop.min(NOPS_PER_LINE - 1) * BEAM_TICKS_PER_NOP,
            name: None,
        });
        self.forget_beam();
        self.paused = false;
        self.command();
    }

    /// The beam seen long ago is not the one before the next instruction (the debugger was
    /// idle meanwhile): no raster stop compares against it.
    fn forget_beam(&mut self) {
        // the current one stays: positions in the picture are cropped against it; it is not
        // the one before the next instruction
        self.previous_beam = None;
        self.beam_stale = true;
    }

    /// Run to the end of the frame, then pause.
    pub fn step_frame(&mut self) {
        self.step_frame = true;
        self.paused = false;
        self.command();
    }

    /// The number of instructions the history keeps (resizing empties it, as in AMSpiriT).
    pub fn set_history_size(&mut self, size: usize) {
        self.history_size = size.clamp(1, 100_000);
        self.history.clear();
        self.history_at.clear();
        self.history_bus.clear();
        self.future.clear();
    }

    pub fn history_size(&self) -> usize {
        self.history_size
    }

    /// The executed instructions, oldest first: (PC, the bytes as fetched).
    pub fn history(&self) -> impl Iterator<Item = &(u16, [u8; 4])> {
        self.history.iter()
    }

    /// The executed instructions with when they ran, oldest first.
    pub fn history_entries(&self) -> impl Iterator<Item = RanInstruction> + '_ {
        self.history
            .iter()
            .zip(&self.history_at)
            .map(|(&(pc, bytes), &(start, end))| RanInstruction { pc, bytes, start, end })
    }

    /// What each instruction of the history did on the bus, oldest first, as
    /// [`Self::history_entries`]: its data reads and writes and its I/O, in their order. Empty
    /// for those run while the bus was not traced. The bytes after an opcode are read as data.
    pub fn history_bus(&self) -> impl Iterator<Item = &[BusAccess]> + '_ {
        self.history_bus.iter().map(|accesses| &**accesses)
    }

    /// Keep (or not) what each instruction of the history does on the bus: every instruction
    /// is then followed ([`Self::is_active`], so the history is kept even when not recorded)
    /// and runs with its accesses logged, which is slower.
    pub fn set_tracing_bus(&mut self, on: bool, motherboard: &mut Motherboard) {
        self.tracing_bus = on;
        self.watch_what_is_needed(motherboard);
    }

    pub fn traces_bus(&self) -> bool {
        self.tracing_bus
    }

    /// The instructions of the future a step back left, the nearest first: a run replaying it
    /// runs them again.
    pub fn future(&self) -> impl Iterator<Item = &RanInstruction> {
        self.future.iter()
    }

    /// Forget what was being typed (the keys queued, the keys held down, an autorun waiting for BASIC):
    /// a reset starts a machine that was not told to type any of it.
    pub fn cancel_typing(&mut self, motherboard: &mut Motherboard) {
        // the modifiers pressed ahead of keys that will not be typed
        if std::mem::take(&mut self.typed_ahead) {
            for key in self.typing.front().into_iter().flatten() {
                if bemu_basic::typist::is_modifier(*key) {
                    motherboard.keyboard_mut().set_pressed(*key, false);
                }
            }
        }
        self.typing.clear();
        if let Some(keys) = self.typed_pressed.take() {
            for key in keys {
                motherboard.keyboard_mut().set_pressed(key, false);
            }
        }
        if let Some(typist) = self.autostart.take() {
            // the keys it held, and the address it watched
            for &key in typist.held() {
                motherboard.keyboard_mut().set_pressed(key, false);
            }
        }
        motherboard.watch_pc(None);
    }

    /// Tell the debugger's clients the machine was reset.
    pub fn reset_done(&mut self, hard: bool) {
        // a new run: the instructions and the past before it are of another
        self.history.clear();
        self.history_at.clear();
        self.history_bus.clear();
        self.future.clear();
        if let Some(timeline) = &mut self.rewind {
            timeline.clear();
        }
        self.events.publish("reset", &ResetEvent { hard });
        self.command();
    }

    /// The emulator is asked to leave (`POST /api/quit`, File > Exit).
    pub fn request_quit(&mut self) {
        self.quit = true;
        self.command();
    }

    /// The names known for addresses.
    pub fn symbols(&self) -> &bemu_base::symbols::SymbolTable {
        &self.symbols
    }

    /// Change the names: the expressions that hold some follow them.
    fn change_symbols<T>(&mut self, change: impl FnOnce(&mut bemu_base::symbols::SymbolTable) -> T) -> T {
        let changed = change(std::sync::Arc::make_mut(&mut self.symbols));
        self.counters.set_labels(self.symbols.clone());
        for condition in self.advanced.iter_mut().filter_map(|brk| brk.condition.as_mut()) {
            condition.relabel(&self.symbols);
        }
        changed
    }

    /// The comments on addresses and the operands kept as numbers.
    pub fn notes(&self) -> &bemu_base::notes::Notes {
        &self.notes
    }

    /// The project file, when there is one (see [`Self::open_project`]).
    pub fn project_file(&self) -> Option<&str> {
        self.project.as_deref()
    }

    /// Name `address`, in place of the name it had (an empty name: it has none any more).
    pub fn set_label(&mut self, address: u16, name: &str) -> Result<(), String> {
        let name = name.trim().trim_start_matches('.').trim_end_matches(':');
        if !name.is_empty() && !bemu_base::symbols::is_name(name) {
            return Err(format!("{name}: a name is made of letters, digits, _ . @ and does not start with a digit"));
        }
        self.change_symbols(|symbols| {
            if let Some(old) = symbols.own_name_at(address).map(str::to_owned) {
                symbols.remove(&old);
            }
            symbols.insert(name, address);
        });
        self.keep_project()
    }

    /// Comment `address` (an empty text: no comment any more).
    pub fn set_comment(&mut self, address: u16, text: &str) -> Result<(), String> {
        match self.notes.set_comment(address, text) {
            true => self.keep_project(),
            false => Ok(()),
        }
    }

    /// The operand of the instruction at `address` is kept as a number, or named again.
    pub fn set_operand_number(&mut self, address: u16, number: bool) -> Result<(), String> {
        match self.notes.set_number(address, number) {
            true => self.keep_project(),
            false => Ok(()),
        }
    }

    /// The names and the notes of a project file, as text (see [`bemu_base::notes`]).
    pub fn project_text(&self) -> String {
        self.notes.file_text(&self.symbols)
    }

    /// Add the names and the notes of a project file's text: how many of each.
    pub fn add_project_text(&mut self, text: &str) -> (usize, usize) {
        let (symbols, _) = bemu_base::symbols::SymbolTable::parse_file(text);
        let notes = bemu_base::notes::Notes::parse_file(text);
        self.change_symbols(|known| known.extend(&symbols));
        self.notes.extend(&notes);
        (symbols.len(), notes.comments().count() + notes.numbers().count())
    }

    /// `file` is the project file from now on: its names and notes are added to those known
    /// when it exists, and it is written each time a name or a note changes. What was read.
    pub fn open_project(&mut self, file: &str) -> Result<String, String> {
        let read = match std::fs::read_to_string(file) {
            Ok(text) => {
                let (names, notes) = self.add_project_text(&text);
                format!("{file}: {names} name(s), {notes} note(s)")
            }
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => format!("{file}: a new project"),
            Err(error) => return Err(format!("{file}: {error}")),
        };
        self.project = Some(file.to_owned());
        Ok(read)
    }

    /// Write the names and the notes to `file`, the project file from now on.
    pub fn save_project_as(&mut self, file: &str) -> Result<(), String> {
        self.project = Some(file.to_owned());
        self.keep_project()
    }

    /// No project file any more: the names and the notes stay, written nowhere.
    pub fn close_project(&mut self) {
        self.project = None;
    }

    /// The project file follows the names and the notes.
    fn keep_project(&self) -> Result<(), String> {
        match &self.project {
            Some(file) => bemu_base::file::write_whole(file, self.project_text()).map_err(|error| format!("{file}: {error}")),
            None => Ok(()),
        }
    }

    /// Every breakpoint gone: execution, memory / I/O, raster and BASIC ones.
    pub fn clear_breakpoints(&mut self, motherboard: &mut Motherboard) {
        self.exec_breakpoints.clear();
        self.advanced.clear();
        self.raster_breakpoints.clear();
        self.basic_breakpoints.clear();
        self.basic_statement_breakpoints.clear();
        self.break_on_bad_vsync = false;
        self.break_on_bad_hsync = false;
        self.break_on_interrupt = false;
        // (the bus is still watched for what is not a breakpoint: the Access map, a trace)
        self.watch_what_is_needed(motherboard);
        self.command();
    }

    /// Whether the debugger has something to do after each instruction (a server, a
    /// breakpoint, a step, keys to type, a counter): the window calls
    /// [`Self::after_instruction`] only then, the emulation running at full speed otherwise.
    pub fn is_active(&self) -> bool {
        // served, over HTTP or to the page
        self.listening_port().is_some()
            || self.local_events.is_some()
            || self.has_breakpoints()
            || self.stepping
            || self.run_to.is_some()
            || self.run_to_beam.is_some()
            || self.step_out_sp.is_some()
            || self.step_frame
            || self.is_typing()
            // the autorun waits for the firmware, and only `after_instruction` sees it come
            || self.autostart.is_some()
            || self.pending_basic.is_some()
            || self.basic_target.is_some()
            || self.counters.runs()
            || self.recording_history
            // the accesses the board logs are taken after each instruction, or pile up unread
            || self.tracing_bus
            || self.assignments.is_some()
            || self.follows_activity
            // a run in the past replays: the checkpoints it reaches are restored between two
            // instructions
            || self.rewind.as_ref().is_some_and(|timeline| timeline.replays())
    }

    /// Record the instructions run while nothing else makes the debugger active.
    pub fn set_recording_history(&mut self, record: bool) {
        self.recording_history = record;
    }

    pub fn records_history(&self) -> bool {
        self.recording_history
    }

    /// Whether some breakpoint is set.
    pub fn has_breakpoints(&self) -> bool {
        !self.exec_breakpoints.is_empty()
            || !self.advanced.is_empty()
            || !self.raster_breakpoints.is_empty()
            || !self.basic_breakpoints.is_empty()
            || !self.basic_statement_breakpoints.is_empty()
            || self.break_on_bad_vsync
            || self.break_on_bad_hsync
            || self.break_on_interrupt
    }

    /// The BASIC line breakpoints.
    pub fn basic_line_breakpoints(&self) -> &std::collections::BTreeSet<u16> {
        &self.basic_breakpoints
    }

    /// The BASIC statement breakpoints, by the statements' addresses.
    pub fn basic_statement_breakpoints(&self) -> &std::collections::BTreeSet<u16> {
        &self.basic_statement_breakpoints
    }

    /// Whether the emulation is paused by a BASIC stop (a BASIC breakpoint, step, run-to or
    /// pause), the CPU still where it stopped: what to show is the BASIC program.
    pub fn basic_stopped(&self, motherboard: &Motherboard) -> bool {
        self.paused && self.basic_stop_pc == Some(motherboard.pc())
    }

    /// Whether a BASIC step, run-to or pause is under way.
    pub fn basic_running_to(&self) -> bool {
        self.basic_target.is_some()
    }

    /// Type `text` on the CPC's keyboard, a key every 2 frames (`POST /api/keytype`).
    pub fn type_text(
        &mut self,
        text: &str,
        layout: bemu_input::keyboard::KeyboardLayout,
    ) -> Result<(), String> {
        self.typing.extend(keys_to_type(text, layout)?);
        self.command();
        Ok(())
    }

    /// Type the keys of `keys`, one combination after the other (see `csl_runner::keys_of_text`).
    pub fn type_keys(&mut self, keys: Vec<Vec<CpcKey>>) {
        self.typing.extend(keys);
        self.command();
    }

    /// How long a typed key is held and the pause after it, in microseconds (2 frames each by
    /// default, as AMSpiriT types).
    pub fn set_key_delays(&mut self, press_us: u64, after_key_us: u64) {
        self.key_press_t_states = (press_us as usize * T_STATES_PER_NOP).max(1);
        self.key_gap_t_states = (after_key_us as usize * T_STATES_PER_NOP).max(1);
    }

    /// How many key combinations are still to be typed (the one held down not counted).
    pub fn typing_left(&self) -> usize {
        self.typing.len()
    }

    /// Whether typed keys are still to come.
    pub fn is_typing(&self) -> bool {
        !self.typing.is_empty()
            || self.typed_pressed.is_some()
            || self.autostart.as_ref().is_some_and(|typist| typist.started())
    }

    /// Power the machine off and on and type `text` once BASIC waits for a key (File > Autorun: a disc or a
    /// tape just inserted starts by itself). The windows and the pages call it; a CSL script and
    /// the API do not (their timing is their own).
    pub fn autorun(&mut self, motherboard: &mut Motherboard, text: &str) {
        // a power cycle, not a reset: a program that reads the RAM it never wrote (Logon System's
        // Red Pill) needs the machine as it is at power on, not the previous program's leftovers
        motherboard.power_cycle();
        self.autostart = Some(bemu_basic::autorun::typist(text, motherboard));
    }

    /// Power the machine off and on, then once BASIC waits for a key run `inject` on it (a program put in
    /// memory, started) and type `text`: what `load-file` and `run-file` do on a machine that plays
    /// (a program in memory is a program of the BASIC that has just started).
    pub fn when_ready(
        &mut self,
        motherboard: &mut Motherboard,
        text: &str,
        inject: Option<bemu_core::motherboard::PcTrigger>,
    ) {
        motherboard.power_cycle();
        let mut typist = bemu_basic::autorun::typist(text, motherboard);
        if let Some(inject) = inject {
            typist = typist.with_inject(inject);
        }
        self.autostart = Some(typist);
    }

    /// The times the counter `name` ran, from a start to a stop.
    pub fn laps(&self, name: &str) -> Laps {
        self.counters
            .counter(name)
            .map(|id| self.counters.laps(id))
            .unwrap_or_default()
    }

    /// The counters' names and values, and whether each runs: the user's, and those of the system
    /// that run.
    pub fn counters(&self) -> Vec<(String, u64, bool)> {
        let bank = &self.counters;
        bank.listed()
            .map(|id| {
                (
                    bank.name(id).to_owned(),
                    bank.value(id).unwrap_or(0),
                    bank.is_running(id),
                )
            })
            .collect()
    }

    /// What a `GET` route of the API shows, for the debugger's windows (the same data): `z80`,
    /// `crtc`, `ga`, `psg`, `fdc`, `memmap`, `breakpoints`, `symbols`, `counters`, `raster_bp`,
    /// `beam`, `state`, `basic_state`.
    pub fn inspect(&self, what: &str, motherboard: &Motherboard) -> Value {
        match what {
            "z80" => z80(motherboard),
            "crtc" => self.crtc(motherboard),
            "ga" => ga(motherboard),
            "psg" => psg(motherboard),
            "fdc" => fdc(motherboard),
            "asic" => asic(motherboard),
            "memmap" => memmap(motherboard),
            "breakpoints" => to_json(&self.list_breakpoints()),
            "symbols" => to_json(&self.list_symbols()),
            "counters" => to_json(&Counters {
                counters: self.list_counters(),
            }),
            "raster_bp" => to_json(&RasterBreakpoints {
                breakpoints: self.list_raster_breakpoints(),
            }),
            "beam" => self.beam.map_or(Value::Null, beam_json),
            "state" => self.state(motherboard),
            "basic_state" => basic_state(motherboard),
            _ => Value::Null,
        }
    }

    /// The beam, while the debugger follows it (paused, stepping).
    pub fn beam(&self) -> Option<Beam> {
        self.beam
    }

    /// Answer an API call made from inside the emulator (the menus): the same code as the
    /// HTTP route, its JSON reply, or its error.
    pub fn api(
        &mut self,
        method: &str,
        path: &str,
        query: &[(&str, &str)],
        body: &str,
        motherboard: &mut Motherboard,
    ) -> Result<Value, String> {
        let request = ApiRequest {
            method: method.to_owned(),
            path: path.to_owned(),
            query: query
                .iter()
                .map(|(k, v)| ((*k).to_owned(), (*v).to_owned()))
                .collect(),
            body: body.as_bytes().to_vec(),
        };
        let response = self.handle(&request, motherboard);
        let text = String::from_utf8_lossy(&response.body).into_owned();
        let value: Value = if response.content_type == "application/json" {
            serde_json::from_str(&text).unwrap_or(Value::Null)
        } else {
            Value::String(text.clone())
        };
        if response.status == 200 {
            Ok(value)
        } else {
            Err(value
                .get("error")
                .and_then(Value::as_str)
                .map_or(text, str::to_owned))
        }
    }

    /// Route `request`.
    pub fn handle(&mut self, request: &ApiRequest, motherboard: &mut Motherboard) -> ApiResponse {
        self.handle_with(request, motherboard, None)
    }

    /// [`Self::handle`], with the monitor (see [`Self::poll_with`]).
    pub fn handle_with(
        &mut self,
        request: &ApiRequest,
        motherboard: &mut Motherboard,
        monitor: Option<&dyn AnyMonitor>,
    ) -> ApiResponse {
        // (the Model Context Protocol: not a route of the API, a way to call them)
        if request.path == "/mcp" {
            return self.mcp_request(request, motherboard, monitor);
        }
        let Some(route) = ROUTES.iter().find(|route| route.path == request.path) else {
            return ApiResponse::json(404, json!({ "error": "not found", "path": request.path }));
        };
        if !route.methods.contains(&request.method.as_str()) {
            let mut response = ApiResponse::json(
                405,
                json!({ "error": "method not allowed", "allow": route.methods }),
            );
            response
                .headers
                .push(("Allow".to_owned(), route.methods.join(", ")));
            return response;
        }
        // (where the beam is now: a machine stopped before the debugger followed an instruction
        // had none to tell, and one left to run told where it last followed one)
        if let Some(monitor) = monitor {
            self.beam = Some(Beam::of(monitor));
        }
        let result = match (request.method.as_str(), request.path.as_str()) {
            ("GET", "/api/ping") => Ok(reply(&self.ping(motherboard))),
            ("GET", "/api/state") => Ok(reply(&self.state_typed(motherboard))),
            ("GET", "/api/z80") => Ok(reply(&z80_registers(motherboard))),
            ("POST", "/api/z80") => self.set_z80(request, motherboard),
            ("GET", "/api/ram") => read_ram(request, motherboard),
            ("POST", "/api/ram") => self.write_ram(request, motherboard),
            ("POST", "/api/exec") => self.exec(request, motherboard),
            ("POST", "/api/step") => self.step_request(request, motherboard),
            ("POST", "/api/step_back") => self.step_back_request(request, motherboard),
            ("GET", "/api/rewind") => Ok(reply(&self.rewind_state(motherboard))),
            ("POST", "/api/rewind") => body_as::<SetRewind>(request).and_then(|set| {
                if set.on && !cfg!(feature = "rewind") {
                    return Err(ApiError::field("on", "this build keeps no past (no rewind feature)"));
                }
                self.set_rewind(set.on);
                Ok(reply(&self.rewind_state(motherboard)))
            }),
            ("GET" | "POST", "/api/machine") => self.form_request("machine", request, motherboard),
            ("GET" | "POST", "/api/expansions") => self.form_request("expansions", request, motherboard),
            ("GET", "/api/command") => self.command_list(request),
            ("POST", "/api/command") => self.command_request(request, motherboard),
            ("GET", "/api/record") => Ok(reply(&self.record_state())),
            ("POST", "/api/record") => self.record_request(request),
            ("POST", "/api/branch") => self.branch_request("history-branch-go", request, motherboard),
            ("DELETE", "/api/branch") => self.branch_request("history-branch-forget", request, motherboard),
            ("POST", "/api/bookmark") => self.bookmark_request(request, motherboard),
            ("DELETE", "/api/bookmark") => self.forget_bookmark_request(request, motherboard),
            ("POST", "/api/run_to") => self.run_to_request(request, motherboard),
            ("GET", "/api/config") => Ok(reply(&self.get_config(motherboard))),
            ("POST", "/api/config") => self.config(request, motherboard),
            ("POST", "/api/z80_bp") => self.set_breakpoints(request, motherboard),
            ("DELETE", "/api/z80_bp") => self.remove_exec_breakpoints(request, motherboard),
            ("GET", "/api/breakpoints") => Ok(reply(&self.list_breakpoints())),
            ("GET", "/api/symbols") => Ok(reply(&self.list_symbols())),
            ("POST", "/api/breakpoints") => self.add_breakpoint(request, motherboard),
            ("DELETE", "/api/breakpoints") => self.remove_breakpoints(request, motherboard),
            // Answered by the HTTP thread (see `serve`): only reached
            // through `handle` directly.
            ("GET", "/api/events") => Err(ApiError::new("events are streamed by the HTTP server")),
            ("POST", "/api/keytype") => self.keytype(request, motherboard.keyboard_layout()),
            ("GET", "/api/keys") => Ok(reply(&self.keys_state(motherboard, true))),
            ("POST", "/api/keys") => self.keys_request(request, motherboard),
            ("POST", "/api/monitor") => self.monitor_request(request, motherboard),
            ("POST", "/api/monitor_complete") => self.monitor_complete_request(request, motherboard),
            ("POST", "/api/autorun") => self.autorun_request(motherboard),
            ("GET", "/api/doc") => doc(request),
            ("POST", "/api/quit") => self
                .run_command("exit", None, motherboard)
                .map(|()| reply(&CommandAck::new(self.cmd_seq))),
            ("GET", "/api/history") => self.history_list(request, motherboard),
            ("GET", "/api/screenshot") => self.screenshot(request, monitor),
            ("POST", "/api/media") => self.media(request, motherboard),
            ("GET", "/api/snapshot") => bemu_snapshot::snapshot::save_sna_bytes(motherboard)
                .map_err(ApiError::new)
                .map(|body| ApiResponse {
                    status: 200,
                    content_type: "application/octet-stream",
                    body,
                    headers: vec![(
                        "Content-Disposition".into(),
                        "attachment; filename=\"bemu.sna\"".into(),
                    )],
                }),
            ("GET", "/api/memmap") => memmap_request(request, motherboard),
            ("GET", "/api/crtc") => Ok(reply(&self.crtc_state(motherboard))),
            ("GET", "/api/ga") => Ok(reply(&ga_state(motherboard))),
            ("GET", "/api/psg") => Ok(reply(&psg_state(motherboard))),
            ("GET", "/api/fdc") => Ok(reply(&fdc_state(motherboard))),
            ("GET", "/api/asic") => Ok(reply(&bemu_core::state::asic(motherboard))),
            ("POST", "/api/drive") => self.drive_command(request, motherboard),
            ("GET", "/api/disc") => disc_image(request, motherboard),
            ("POST", "/api/disc") | ("DELETE", "/api/disc") => self.disc_request(request, motherboard),
            ("GET", "/api/beam") => self.beam_position(request),
            ("GET", "/api/raster_bp") => Ok(reply(&RasterBreakpoints {
                breakpoints: self.list_raster_breakpoints(),
            })),
            ("POST", "/api/raster_bp") => self.set_raster_breakpoint(request),
            ("GET", "/api/counters") => Ok(reply(&Counters {
                counters: self.list_counters(),
            })),
            ("POST", "/api/counters") => self.counter_command(request, motherboard),
            ("POST", "/api/basic") => self.basic_load_request(request, motherboard),
            ("GET", "/api/basic_state") => Ok(reply(&basic_state_typed(motherboard))),
            ("GET", "/api/basic_export") => Ok(ApiResponse {
                status: 200,
                content_type: "text/plain; charset=utf-8",
                body: basic_program::program(motherboard)
                    .map(|p| p.to_string())
                    .unwrap_or_default()
                    .into_bytes(),
                headers: Vec::new(),
            }),
            ("GET", "/api/basic_listing") => basic_listing(motherboard),
            ("POST", "/api/basic_step") => self.basic_step(request, motherboard),
            ("GET", "/api/basic_bp") => Ok(reply(&self.basic_breakpoints_reply())),
            ("POST", "/api/basic_pause") => Ok(self.run_basic_to(BasicTarget::Pause)),
            ("GET", "/api/basic_program") => basic_program_info(motherboard),
            ("GET", "/api/basic_vars") => basic_vars(request, motherboard),
            ("POST", "/api/basic_bp") => self.set_basic_breakpoints(request),
            ("POST", "/api/basic_runto") => self.basic_run_to(request),
            ("DELETE", "/api/counters") => self.delete_counters(request, motherboard),
            _ => unreachable!("{} {}", request.method, request.path),
        };
        result.unwrap_or_else(ApiError::response)
    }

    fn keytype(
        &mut self,
        request: &ApiRequest,
        layout: bemu_input::keyboard::KeyboardLayout,
    ) -> ApiResult {
        let typed: KeyType = body_as(request)?;
        let text = typed.text.ok_or_else(|| {
            ApiError::field("text", "missing field \"text\": the characters to type")
        })?;
        self.typing.extend(keys_to_type(&text, layout).map_err(|e| ApiError::field("text", e))?);
        Ok(reply(&CommandAck::new(self.command())))
    }

    /// Press/release the typed keys that are due.
    fn type_due_keys(&mut self, motherboard: &mut Motherboard) {
        if self.typing.is_empty() && self.typed_pressed.is_none() {
            return;
        }
        // Keys typed for a program not loaded yet (`RUN`) wait for it.
        if self.pending_basic.is_some() && self.typed_pressed.is_none() {
            return;
        }
        let now = motherboard.t_state_counter().value();
        if now < self.typing_next_at {
            return;
        }
        if let Some(keys) = self.typed_pressed.take() {
            for key in keys {
                motherboard.keyboard_mut().set_pressed(key, false);
            }
        } else if let Some(keys) = self.typing.pop_front() {
            // SHIFT (or CONTROL) goes down a frame before the key it modifies. The firmware scans
            // the keyboard a line at a time, the modifiers' line (2) before most others, and takes
            // the modifiers of the scan that first sees a key: all pressed at once, at an
            // instruction that happened to be between its reads of line 2 and of the key's, the
            // key was seen without its SHIFT (`-` typed for `=`).
            if !self.typed_ahead && bemu_basic::typist::needs_modifier_ahead(&keys) {
                for &key in keys.iter().filter(|key| bemu_basic::typist::is_modifier(**key)) {
                    motherboard.keyboard_mut().set_pressed(key, true);
                }
                self.typing.push_front(keys);
                self.typed_ahead = true;
                self.typing_next_at = now + bemu_basic::typist::MODIFIER_AHEAD_T_STATES;
                return;
            }
            self.typed_ahead = false;
            for &key in &keys {
                motherboard.keyboard_mut().set_pressed(key, true);
            }
            self.typed_pressed = Some(keys);
        }
        self.typing_next_at = now
            + if self.typed_pressed.is_some() {
                self.key_press_t_states
            } else {
                self.key_gap_t_states
            };
    }
}

/// `POST /api/drive?drive=0|1[&kind=3|3.5][&flip=1]`: make a drive a 3" or a 3.5" one, turn the
/// disc of a 3" drive over. Replies with the FDC state.
impl DebugServer {
    /// Hand a command the debugger cannot run to the host: `false` when none takes it.
    pub fn hand_to_host(&mut self, id: &str, arg: Option<CommandArg>) -> bool {
        let taken = self.host_takes.is_some_and(|takes| takes(id));
        if taken {
            self.host_commands.push((id.to_owned(), arg));
        }
        taken
    }

    /// Hand a command to the host when it already has some to run, whoever could run it: what
    /// comes after a command handed over is done after it. `false`: the host has nothing to do.
    pub fn hand_to_host_after(&mut self, id: &str, arg: Option<CommandArg>) -> bool {
        let waiting = !self.host_commands.is_empty();
        if waiting {
            self.host_commands.push((id.to_owned(), arg));
        }
        waiting
    }

    /// The host runs these commands itself (its speed, its sound, its recorders): the ones the
    /// debugger cannot run are handed to it ([`Self::take_host_commands`]).
    pub fn host_takes_commands(&mut self, takes: fn(&str) -> bool) {
        self.host_takes = Some(takes);
    }
}

/// A binary to load: where, what, and where to start.
struct Binary<'b> {
    load: u16,
    data: &'b [u8],
    /// The program's entry (header or name).
    entry: Option<u16>,
    /// The entry to jump to: only one given in the name.
    jump: Option<u16>,
}

/// The keys that type `text`, a combination a character; refused whole when one is not on the
/// keyboard.
fn keys_to_type(text: &str, layout: bemu_input::keyboard::KeyboardLayout) -> Result<Vec<Vec<CpcKey>>, String> {
    text.chars()
        .map(|c| if c == '\r' { '\n' } else { c })
        .map(|c| layout.keys_of_char(c).ok_or_else(|| format!("cannot type {c:?}")))
        .collect()
}

/// An AMSDOS header (128 bytes, checksum of bytes 0-66 at 67-68) gives the
/// load address (21-22), the length (24-25) and the entry (26-27); a
/// headerless file needs `name@LOAD[@ENTRY].ext`, hex addresses.
fn parse_binary<'b>(name: &str, bytes: &'b [u8]) -> Result<Binary<'b>, String> {
    let stem = name.rsplit_once('.').map_or(name, |(stem, _)| stem);
    let mut parts = stem.split('@').skip(1);
    let hex = |text: &str| {
        bemu_base::numbers::parse_in(text, 16)
            .and_then(|address| u16::try_from(address).ok())
            .ok_or_else(|| format!("{text}: expected a hex address in the name"))
    };
    let named_load = parts.next().map(hex).transpose()?;
    let named_entry = parts.next().map(hex).transpose()?;

    let word = |at: usize| u16::from_le_bytes([bytes[at], bytes[at + 1]]);
    let has_header = bytes.len() >= 128 && {
        let sum: u16 = bytes[..67].iter().map(|&b| b as u16).sum();
        // (zeros are no header)
        sum != 0 && sum == word(67)
    };
    if has_header {
        let length = (word(24) as usize).min(bytes.len() - 128);
        return Ok(Binary {
            load: named_load.unwrap_or(word(21)),
            data: &bytes[128..128 + length],
            entry: named_entry.or(Some(word(26))),
            jump: named_entry,
        });
    }
    let load = named_load
        .ok_or("no AMSDOS header: give the load address in the name, e.g. game@4000.bin")?;
    Ok(Binary {
        load,
        data: bytes,
        entry: named_entry,
        jump: named_entry,
    })
}

/// The 4 bytes at `pc`, as the CPU sees them now.
fn instruction_bytes(motherboard: &Motherboard, pc: u16) -> [u8; 4] {
    std::array::from_fn(|i| motherboard.read_byte(pc.wrapping_add(i as u16)))
}

fn hex16(value: u16) -> String {
    format!("0x{value:04X}")
}

/// The drive a request about a disc names (A when none).
fn disc_drive(query: &DiscQuery) -> Result<bemu_chips::fdc::FdcDrive, ApiError> {
    Ok(match ranged("drive", query.drive, 0, 1)? {
        None | Some(0) => bemu_chips::fdc::FdcDrive::A,
        _ => bemu_chips::fdc::FdcDrive::B,
    })
}

/// How many of the host's words on its recordings `GET /api/record` keeps.
const RECORD_NOTES: usize = 16;

#[cfg(test)]
mod test;
