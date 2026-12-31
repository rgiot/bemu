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
pub use monitor::{Files, MonitorAnswer, MonitorCompleter, MonitorCompletion, MonitorLine, MonitorLineKind, MonitorShown};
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
    Route { path: "/api/media", methods: &["POST"], summary: "load a .sna/.dsk/.cdt/.wav/.voc/.cpr/.xpr (by content) or .bin/.amsdos (?name=, ?drive=)", extension: false },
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

/// The beam: where the monitor draws, in its ticks (16 per NOP, 1024 for a
/// 64 NOP line) and lines since the frame started, with the origin of the
/// visible picture (what the screenshot shows).
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Beam {
    pub x: usize,
    pub line: usize,
    pub crop_x: isize,
    pub crop_y: usize,
}

impl Beam {
    /// Where `monitor`'s beam is, and the origin of its cropped picture.
    pub fn of(monitor: &dyn AnyMonitor) -> Self {
        let (x, line) = monitor.beam();
        let (crop_x, crop_y) = monitor.crop_origin();
        Self {
            x,
            line,
            crop_x,
            crop_y,
        }
    }
}

/// Ticks of the monitor in one NOP (1us), NOPs in a line and lines in a
/// standard frame: 64 NOPs a line, 19968 a frame.
pub(crate) const BEAM_TICKS_PER_NOP: usize = 16;
pub(crate) const NOPS_PER_LINE: usize = 64;
pub(crate) const LINES_PER_FRAME: usize = 312;
const BEAM_TICKS_PER_LINE: usize = BEAM_TICKS_PER_NOP * NOPS_PER_LINE;

impl Beam {
    /// Ticks since the frame started (lines counted as 1024 ticks).
    fn linear(&self) -> usize {
        self.line * BEAM_TICKS_PER_LINE + self.x
    }

    fn nop(&self) -> usize {
        self.x / BEAM_TICKS_PER_NOP
    }

    fn event_beam(&self) -> EventBeam {
        EventBeam {
            x: self.x as u64,
            y: self.line as u64,
            nop: self.nop() as u64,
            line: self.line as u64,
            frame_nop: (self.line * NOPS_PER_LINE + self.nop()) as u64,
        }
    }

    /// The beam, `x` and `y` relative to the visible picture with `crop`.
    fn state(&self, crop: bool) -> BeamState {
        let (x, y) = if crop {
            (self.x as i64 - self.crop_x as i64, self.line as i64 - self.crop_y as i64)
        } else {
            (self.x as i64, self.line as i64)
        };
        BeamState {
            x,
            y,
            nop: self.nop() as u64,
            line: self.line as u64,
            frame_nop: (self.line * NOPS_PER_LINE + self.nop()) as u64,
            cx: self.crop_x as i64,
            cy: self.crop_y as i64,
            cw: SCREENSHOT_SIZE.0 as u64,
            ch: SCREENSHOT_SIZE.1 as u64,
        }
    }
}

/// A beam breakpoint: a position in the frame, or (no line) a position in
/// every line.
#[derive(Clone, Debug)]
struct RasterBreakpoint {
    /// The line; `None`: every line.
    line: Option<usize>,
    /// In monitor ticks.
    x: usize,
    /// Shown in its stop event.
    name: Option<String>,
}

impl RasterBreakpoint {
    /// Whether the beam went past it between `before` and `after` (one
    /// instruction).
    fn passed(&self, before: Beam, after: Beam) -> bool {
        match self.line {
            Some(line) => {
                let target = line * BEAM_TICKS_PER_LINE + self.x;
                let (before, after) = (before.linear(), after.linear());
                if after >= before {
                    before < target && target <= after
                } else if before - after < BEAM_TICKS_PER_LINE {
                    // the monitor's oscillator pulled the picture back a little: nothing was crossed
                    false
                } else {
                    // A new frame started.
                    target > before || target <= after
                }
            }
            None if after.line == before.line && after.x >= before.x => {
                before.x < self.x && self.x <= after.x
            }
            // pulled back within the line by the monitor's oscillator
            None if after.line == before.line => false,
            None => self.x > before.x || self.x <= after.x,
        }
    }

    fn typed(&self, index: usize) -> api::RasterBreakpoint {
        api::RasterBreakpoint {
            index: index as u64,
            x: self.x as u64,
            nop: (self.x / BEAM_TICKS_PER_NOP) as u64,
            name: self.name.clone(),
            y: self.line.map(|line| line as u64),
            line: self.line.map(|line| line as u64),
            frame_nop: self
                .line
                .map(|line| (line * NOPS_PER_LINE + self.x / BEAM_TICKS_PER_NOP) as u64),
        }
    }
}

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
    symbols: bemu_base::symbols::SymbolTable,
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

/// One SSE client: the events waiting to be written to it.
struct SseClient {
    topics: Option<Vec<String>>,
    queue: Arc<(Mutex<SseQueue>, Condvar)>,
}

/// The events published to one subscriber ([`DebugServer::subscribe_events`]).
#[doc(hidden)]
pub struct EventSubscription(Arc<(Mutex<SseQueue>, Condvar)>);

impl EventSubscription {
    /// The events published since the previous call, as `/api/events` streams them.
    pub fn drain(&self) -> Vec<String> {
        self.0 .0.lock().unwrap().events.drain(..).collect()
    }
}

#[derive(Default)]
struct SseQueue {
    events: VecDeque<String>,
    closed: bool,
}

/// The Server-Sent Events clients, shared by the HTTP thread (which adds
/// them) and the emulation thread (which publishes).
#[derive(Clone, Default)]
pub(crate) struct EventHub {
    clients: Arc<Mutex<Vec<SseClient>>>,
}

/// AMSpiriT's limits: 8 clients, 32 queued events each (oldest dropped).
#[cfg_attr(target_arch = "wasm32", allow(dead_code))] // the HTTP server is the desktop's
const MAX_SSE_CLIENTS: usize = 8;
const MAX_SSE_QUEUE: usize = 32;
#[cfg_attr(target_arch = "wasm32", allow(dead_code))] // the HTTP server is the desktop's
const SSE_HEARTBEAT: Duration = Duration::from_secs(15);
/// `frame` events are sent every 10 frames (~5Hz).
const FRAME_EVENT_EVERY: u64 = 10;

impl EventHub {
    fn has_clients(&self) -> bool {
        !self.clients.lock().unwrap().is_empty()
    }

    fn publish<T: serde::Serialize>(&self, topic: &str, data: &T) {
        let mut clients = self.clients.lock().unwrap();
        clients.retain(|client| !client.queue.0.lock().unwrap().closed);
        let mut message = None;
        for client in clients.iter() {
            if client
                .topics
                .as_ref()
                .is_some_and(|topics| !topics.iter().any(|t| t == topic))
            {
                continue;
            }
            let message = message.get_or_insert_with(|| {
                let data = serde_json::to_string(data).expect("the events are JSON");
                format!("event: {topic}\ndata: {data}\n\n")
            });
            let (queue, ready) = &*client.queue;
            let mut queue = queue.lock().unwrap();
            queue.events.push_back(message.clone());
            if queue.events.len() > MAX_SSE_QUEUE {
                queue.events.pop_front();
            }
            ready.notify_one();
        }
    }

    fn subscribe(&self, topics: Option<Vec<String>>) -> Option<Arc<(Mutex<SseQueue>, Condvar)>> {
        let mut clients = self.clients.lock().unwrap();
        clients.retain(|client| !client.queue.0.lock().unwrap().closed);
        if clients.len() >= MAX_SSE_CLIENTS {
            return None;
        }
        let queue = Arc::new((Mutex::new(SseQueue::default()), Condvar::new()));
        clients.push(SseClient {
            topics,
            queue: Arc::clone(&queue),
        });
        Some(queue)
    }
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

    /// Whether some breakpoint needs the bus accesses.
    fn watches_bus(&self) -> bool {
        self.assignments.is_some()
            || self.follows_activity
            || self.tracing_bus
            || self
                .advanced
                .iter()
                .any(|b| matches!(b.kind, BreakpointKind::Memory | BreakpointKind::Io))
    }

    /// The motherboard logs its bus and follows its syncs only while something here asks for it.
    fn watch_what_is_needed(&mut self, motherboard: &mut Motherboard) {
        motherboard.watch_bus(self.watches_bus());
        self.watch_needed_syncs(motherboard);
        self.watch_needed_events(motherboard);
    }

    /// (a watch begun again forgets the syncs it saw: only when it changes)
    fn watch_needed_syncs(&self, motherboard: &mut Motherboard) {
        let watch = self.break_on_bad_vsync || self.break_on_bad_hsync;
        if watch != motherboard.watches_syncs() {
            motherboard.watch_syncs(watch);
        }
    }

    /// The counters that are read run, and the board looks for what the running ones and the
    /// breakpoints wait for. To call when either changed.
    fn watch_needed_events(&mut self, motherboard: &mut Motherboard) {
        let conditions = || {
            self.advanced
                .iter()
                .filter_map(|brk| brk.condition.as_ref())
        };
        let read: Vec<_> = conditions().flat_map(Condition::counters).collect();
        let variables: Vec<_> = conditions().flat_map(Condition::variables).collect();
        let events: Vec<_> = self
            .advanced
            .iter()
            .filter_map(|brk| brk.kind.event())
            .collect();
        // (from now on: what nobody counted is not theirs)
        self.counters.instruction(&[], motherboard);
        self.counters.need(&read, &variables, &events);
        self.counters.look_at_new_expressions(&MachineContext {
            motherboard,
            access: None,
            beam: self.beam,
            counters: None,
        });
        self.wanted_events = self.counters.wanted();
        events
            .into_iter()
            .for_each(|event| self.wanted_events.add(event));
        motherboard.watch_events(self.wanted_events);
    }

    /// Change the counters (or the variables): what `change` does applies from the instruction
    /// about to run.
    pub fn change_counters<T>(
        &mut self,
        motherboard: &mut Motherboard,
        change: impl FnOnce(&mut CounterBank) -> T,
    ) -> T {
        self.counters.instruction(&[], motherboard);
        let changed = change(&mut self.counters);
        self.watch_needed_events(motherboard);
        changed
    }

    /// The counters and the variables.
    pub fn counter_bank(&self) -> &CounterBank {
        &self.counters
    }

    /// The value of `expression` now, with what only the debugger knows (the beam, the counters).
    pub fn expression_value(&self, motherboard: &Motherboard, expression: &Condition) -> i64 {
        expression.value(&MachineContext {
            motherboard,
            access: None,
            beam: self.beam,
            counters: Some(&self.counters),
        })
    }

    /// The breakpoints on an event of the board, `(index, as the monitor lists them)`.
    pub fn event_breakpoints(&self) -> Vec<(usize, String)> {
        (0..self.advanced.len())
            .filter(|index| self.advanced[*index].kind.event().is_some())
            .map(|index| (index, self.monitor_checkpoint_line(index)))
            .collect()
    }

    /// Follow what the program does for a while: the next [`ASSIGNMENTS_LEASE`] T-states, as
    /// [`Self::watch_basic_assignments`].
    pub fn watch_activity(&mut self, motherboard: &mut Motherboard) {
        let until = motherboard.t_state_counter().value().saturating_add(ASSIGNMENTS_LEASE);
        let activity = self.activity.get_or_insert_default();
        activity.follow_until(until);
        if !std::mem::replace(&mut self.follows_activity, true) {
            activity.interrupted();
            motherboard.watch_bus(true);
        }
    }

    /// What the program did while it was followed.
    pub fn activity(&self) -> Option<&crate::activity::Activity> {
        self.activity.as_deref()
    }

    /// Forget what the program did.
    pub fn reset_activity(&mut self) {
        self.activity = None;
        // asked again by the window that shows it
        self.follows_activity = false;
    }

    /// The instruction just run at `pc`.
    fn follow_activity(
        &mut self,
        motherboard: &mut Motherboard,
        accesses: &[BusAccess],
        (pc, bytes): (u16, [u8; 4]),
    ) {
        let Some(activity) = &mut self.activity else { return };
        let now = motherboard.t_state_counter().value();
        if !activity.followed(now, ASSIGNMENTS_LEASE) {
            self.follows_activity = false;
            self.watch_what_is_needed(motherboard);
            return;
        }
        let sp = motherboard.sp();
        let ran = crate::activity::Ran {
            pc,
            bytes,
            start: self.fetched_at,
            end: now,
            next: motherboard.pc(),
            sp,
            top: motherboard.read_word(sp),
        };
        let beam = self.beam.map(|beam| (beam.line as u16, beam.nop() as u8));
        activity.instruction(ran, accesses, beam);
    }

    /// Follow the BASIC program's assignments for a while: the next [`ASSIGNMENTS_LEASE`]
    /// T-states (a window showing them asks again each time it is drawn, and they stop being
    /// followed, the bus no longer watched, once it is closed).
    pub fn watch_basic_assignments(&mut self, motherboard: &mut Motherboard) {
        let until = motherboard.t_state_counter().value().saturating_add(ASSIGNMENTS_LEASE);
        match &mut self.assignments {
            Some(watch) => watch.until = until,
            None => {
                let mut layout = bemu_basic::basic_assign::Layout::default();
                // what is there already is not assigned
                bemu_basic::basic_assign::assigned(motherboard, &[], &mut layout);
                let state = basic_program::state(motherboard);
                self.assignments = Some(AssignmentWatch {
                    until,
                    written: Vec::new(),
                    statement: (state.line, state.stmt_addr),
                    // on from those told before
                    statements: self.basic_assignments.front().map_or(0, |a| a.statement + 1),
                    layout,
                });
                motherboard.watch_bus(true);
            }
        }
    }

    /// The BASIC assignments seen while followed, the latest first.
    pub fn basic_assignments(&self) -> &std::collections::VecDeque<bemu_basic::basic_assign::Assignment> {
        &self.basic_assignments
    }

    /// The writes of the instruction just run; at the start of a statement, what the one before
    /// assigned.
    fn follow_assignments(&mut self, motherboard: &mut Motherboard, accesses: &[BusAccess], at_statement: bool) {
        let Some(watch) = &mut self.assignments else {
            return;
        };
        let now = motherboard.t_state_counter().value();
        // past its lease, or a reset (the clock restarted)
        if now > watch.until || watch.until - now > ASSIGNMENTS_LEASE {
            self.assignments = None;
            self.watch_what_is_needed(motherboard);
            return;
        }
        for access in accesses {
            if access.kind == BusAccessKind::MemoryWrite && watch.written.len() < ASSIGNMENT_WRITES {
                watch.written.push(access.address);
            }
        }
        if !at_statement {
            return;
        }
        let (line, stmt_addr) = watch.statement;
        if !watch.written.is_empty() {
            for (name, value) in bemu_basic::basic_assign::assigned(motherboard, &watch.written, &mut watch.layout) {
                self.basic_assignments.push_front(bemu_basic::basic_assign::Assignment {
                    line,
                    stmt_addr,
                    statement: watch.statements,
                    name,
                    value,
                });
            }
            self.basic_assignments.truncate(ASSIGNMENTS_KEPT);
            watch.written.clear();
        }
        let state = basic_program::state(motherboard);
        watch.statement = (state.line, state.stmt_addr);
        watch.statements += 1;
    }

    /// To call after each instruction the emulation executes.
    pub fn after_instruction(&mut self, motherboard: &mut Motherboard) {
        // a replay of the future kept: the checkpoint reached gives the machine what the host
        // gave it then
        if let Some(timeline) = self.rewind.as_mut().filter(|timeline| timeline.is_replaying()) {
            timeline.replayed(motherboard);
        }
        self.mark_applied();
        let stepped = std::mem::take(&mut self.stepping);
        // what happened meanwhile, first of all counted (a machine replaced, a snapshot or another
        // model, comes without the watch)
        motherboard.watch_events(self.wanted_events);
        let events = motherboard.take_events();
        self.counters.instruction(&events, motherboard);
        if self.counters.waits_for_expressions() {
            if motherboard.cpu().answered_interrupt() {
                self.counters
                    .interrupt_taken(motherboard.sp().wrapping_add(2));
            }
            // (the bank reads its own)
            self.counters.look_at_expressions(&MachineContext {
                motherboard,
                access: None,
                beam: self.beam,
                counters: None,
            });
        }
        // The instruction just executed: what made the accesses below.
        let executed_pc = self.fetched.as_ref().map(|(pc, _)| *pc);
        let executed = self.fetched;
        if let Some(executed) = self.fetched.take() {
            // the future kept, run again: it is history again; something else: it is gone
            let ran = (executed.0, self.fetched_at);
            if self.future.front().is_some_and(|next| (next.pc, next.start) == ran) {
                self.future.pop_front();
            } else {
                self.future.clear();
            }
            if self.history.len() >= self.history_size {
                self.history.pop_front();
                self.history_at.pop_front();
                self.history_bus.pop_front();
            }
            self.history.push_back(executed);
            self.history_at
                .push_back((self.fetched_at, motherboard.t_state_counter().value()));
        }
        // Data accesses of the instruction just executed.
        let accesses = motherboard.take_bus_accesses();
        if executed.is_some() {
            let kept: &[BusAccess] = if self.tracing_bus { &accesses } else { &[] };
            self.history_bus.push_back(kept.into());
        }
        if self.assignments.is_some() {
            let at_statement = basic_program::at_statement(motherboard);
            self.follow_assignments(motherboard, &accesses, at_statement);
        }
        if let Some(executed) = executed.filter(|_| self.follows_activity) {
            self.follow_activity(motherboard, &accesses, executed);
        }
        for access in accesses {
            for index in 0..self.advanced.len() {
                if self.advanced[index].hit_by_access(&access) {
                    self.hit(index, Some((access, executed_pc)), motherboard);
                }
            }
        }
        // The instruction about to be executed.
        let pc = motherboard.pc();
        if !self.exec_breakpoints.is_empty()
            && self
                .exec_breakpoints
                .contains(&motherboard.physical_address(pc))
        {
            self.stop(motherboard, StopInfo::of("exec"));
        }
        for index in 0..self.advanced.len() {
            if self.advanced[index].hit_by_execution(pc) {
                self.hit(index, None, motherboard);
            }
        }
        for (event, _) in events {
            for index in 0..self.advanced.len() {
                if self.advanced[index].kind == BreakpointKind::Event(event)
                    && !self.advanced[index].disabled
                {
                    self.hit(index, None, motherboard);
                }
            }
        }
        if (!self.basic_breakpoints.is_empty()
            || !self.basic_statement_breakpoints.is_empty()
            || self.basic_target.is_some())
            && basic_program::at_statement(motherboard)
        {
            self.basic_statement(motherboard);
        }
        if self
            .pending_basic
            .as_ref()
            .is_some_and(|p| motherboard.t_state_counter().value() >= p.at_t_states)
        {
            let pending = self.pending_basic.take().unwrap();
            // asked before the machine was ready: its error has no request left to answer
            if let Err(error) = self.load_basic(&pending.source, pending.run, motherboard) {
                self.events
                    .publish("basic_error", &BasicErrorEvent { error });
            }
        }
        if self.break_on_bad_vsync || self.break_on_bad_hsync {
            self.check_syncs(motherboard);
        }
        if self.break_on_interrupt && motherboard.cpu().answered_interrupt() {
            self.stop_on_interrupt(motherboard);
        }
        let previous_beam = self.previous_beam.take();
        if let (Some(before), Some(after)) = (previous_beam, self.beam) {
            if let Some(index) = self
                .raster_breakpoints
                .iter()
                .position(|brk| brk.passed(before, after))
            {
                let info = StopInfo {
                    index: Some(index as u64),
                    name: self.raster_breakpoints[index].name.clone(),
                    ..StopInfo::of("raster")
                };
                self.stop(motherboard, info);
            }
        }
        // the end of a single step, told unless something else stopped it first
        if stepped && !self.paused {
            self.stop(motherboard, StopInfo::of("step"));
        }
        if stepped {
            self.paused = true;
        }
        if self.run_to == Some(pc) {
            self.stop(motherboard, StopInfo::of("run_to"));
        }
        // the routine returned: the stack above where it was (SP may wrap past &FFFF)
        if self
            .step_out_sp
            .is_some_and(|sp| (motherboard.sp().wrapping_sub(sp) as i16) > 0 && !stepped)
        {
            self.stop(motherboard, StopInfo::of("step_out"));
        }
        if let (Some(target), Some(before), Some(after)) =
            (self.run_to_beam.as_ref(), previous_beam, self.beam)
        {
            if target.passed(before, after) {
                self.stop(motherboard, StopInfo::of("run_to_beam"));
            }
        }
        // (a `step` or a `next` of the monitor with a count: the next one)
        if self.paused {
            self.monitor_repeat(motherboard);
        }
        // (still stopped: it is for good, and the Monitor window's console tells it)
        if self.paused {
            self.monitor_console_stop(motherboard);
        }
        // the lines its checkpoints were given, and those of a command file that waited
        self.monitor_run_waiting(motherboard);
        self.fetched = Some((pc, instruction_bytes(motherboard, pc)));
        self.fetched_at = motherboard.t_state_counter().value();
        self.report_pause();
        let keys = self.rewind.is_some().then(|| motherboard.keyboard().lines());
        self.type_due_keys(motherboard);
        if let Some(typist) = &mut self.autostart {
            typist.update(motherboard);
            if typist.is_done() {
                self.autostart = None;
            }
        }
        // the host changed the machine in the middle of a run (a key typed, a trigger on the
        // PC): a replay cannot do it again, a checkpoint follows it
        if let Some(keys) = keys {
            if keys != motherboard.keyboard().lines()
                || motherboard.host_edits() != self.host_edits_seen
            {
                self.host_edits_seen = motherboard.host_edits();
                self.before_running(motherboard);
            }
        }
    }

    /// Stop on the first sync (of the kinds watched) that started an unusual time after the
    /// previous one during the instruction just executed.
    fn check_syncs(&mut self, motherboard: &mut Motherboard) {
        // a machine replaced (a snapshot, another model) comes without the watch
        if !motherboard.watches_syncs() {
            motherboard.watch_syncs(true);
        }
        // taken even when skipped: none is left to stop a later run
        let irregular = motherboard.take_irregular_syncs();
        if self.skip_sync_stops {
            return;
        }
        let Some(sync) = irregular.into_iter().find(|sync| match sync.kind {
            SyncKind::Vsync => self.break_on_bad_vsync,
            SyncKind::Hsync => self.break_on_bad_hsync,
        }) else {
            return;
        };
        let (kind, name, note) = match sync.kind {
            SyncKind::Vsync => (
                "bad_vsync",
                "VSYNC",
                format!(
                    "VSYNC {} NOPs after the previous one ({} lines {} NOPs; a frame is 312 lines, {NOPS_PER_FRAME} NOPs)",
                    sync.nops,
                    sync.nops / NOPS_PER_LINE,
                    sync.nops % NOPS_PER_LINE,
                ),
            ),
            SyncKind::Hsync => (
                "bad_hsync",
                "HSYNC",
                format!(
                    "HSYNC {} NOPs after the previous one (a line is {NOPS_PER_LINE} NOPs)",
                    sync.nops
                ),
            ),
        };
        self.stop(
            motherboard,
            StopInfo {
                name: Some(format!("{name} after {} NOPs", sync.nops)),
                ..StopInfo::of(kind)
            },
        );
        self.stop_note = Some(note);
    }

    /// An interrupt was just taken: stop on the first instruction of its handler, and tell where
    /// the program was.
    fn stop_on_interrupt(&mut self, motherboard: &mut Motherboard) {
        const NMI: u16 = 0x0066;
        let (handler, sp) = (motherboard.pc(), motherboard.sp());
        let from = u16::from_le_bytes([
            motherboard.read_byte(sp),
            motherboard.read_byte(sp.wrapping_add(1)),
        ]);
        // (the answer to an NMI calls &0066 whatever the mode; in mode 2 a vector may too)
        let source = if handler == NMI && motherboard.cpu().im() != InterruptMode::Mode2 {
            "the NMI"
        } else {
            match motherboard.interrupts_now().taken {
                InterruptSource::GateArray => "the Gate Array's",
                InterruptSource::Raster => "the raster's of the CPC+",
                InterruptSource::Dma => "a sound channel's of the CPC+",
            }
        };
        self.stop(
            motherboard,
            StopInfo {
                name: Some(format!("interrupt at 0x{from:04X}")),
                ..StopInfo::of("interrupt")
            },
        );
        self.stop_note = Some(format!(
            "interrupt ({source}) taken before 0x{from:04X}, its handler at 0x{handler:04X}"
        ));
    }

    /// Stop (`true`) or not on the first instruction of the handler of each interrupt taken
    /// (maskable or not), whatever the mode and wherever the handler is.
    pub fn set_break_on_interrupt(&mut self, on: bool) {
        self.break_on_interrupt = on;
        self.command();
    }

    pub fn breaks_on_interrupt(&self) -> bool {
        self.break_on_interrupt
    }

    /// Stop (`true`) or not when a VSYNC does not start 312 lines (19968 NOPs) after the previous
    /// one.
    pub fn set_break_on_bad_vsync(&mut self, on: bool, motherboard: &mut Motherboard) {
        self.break_on_bad_vsync = on;
        self.update_sync_watch(motherboard);
    }

    /// Stop (`true`) or not when an HSYNC does not start 64 NOPs after the previous one.
    pub fn set_break_on_bad_hsync(&mut self, on: bool, motherboard: &mut Motherboard) {
        self.break_on_bad_hsync = on;
        self.update_sync_watch(motherboard);
    }

    pub fn breaks_on_bad_vsync(&self) -> bool {
        self.break_on_bad_vsync
    }

    pub fn breaks_on_bad_hsync(&self) -> bool {
        self.break_on_bad_hsync
    }

    /// The motherboard follows the syncs only while one of those breakpoints is set.
    fn update_sync_watch(&mut self, motherboard: &mut Motherboard) {
        self.watch_needed_syncs(motherboard);
        self.command();
    }

    /// Why the last stop happened, when there is more to say than where (a sync breakpoint: how
    /// far the sync was from the previous one); taken once.
    pub fn take_stop_note(&mut self) -> Option<String> {
        self.stop_note.take()
    }

    /// An advanced breakpoint hit, if its condition holds: counted, and
    /// past its pass count, acting on its counters then stopping, reporting
    /// (watch) or nothing more (count).
    /// `access`: the access, and the instruction that made it when known.
    fn hit(
        &mut self,
        index: usize,
        access: Option<(BusAccess, Option<u16>)>,
        motherboard: &mut Motherboard,
    ) {
        let (access, by) = match access {
            Some((access, by)) => (Some(access), by),
            None => (None, None),
        };
        let brk = &mut self.advanced[index];
        if let Some(condition) = &brk.condition {
            if !condition.holds(&MachineContext {
                motherboard,
                access,
                beam: self.beam,
                counters: Some(&self.counters),
            }) {
                return;
            }
        }
        brk.hits += 1;
        if brk.hits <= brk.after {
            return;
        }
        let brk = brk.clone();
        for (action, name) in &brk.counters {
            self.act_on_counter(*action, name);
        }
        if !brk.counters.is_empty() {
            // (a counter started may wait for something nobody did)
            self.watch_needed_events(motherboard);
        }
        let access = access.map(|access| EventAccess {
            access_type: match access.kind {
                BusAccessKind::MemoryRead | BusAccessKind::IoRead => "read",
                BusAccessKind::MemoryWrite | BusAccessKind::IoWrite => "write",
            }
            .to_owned(),
            addr: hex16(access.address),
            value: access.value,
            by: by.map(hex16),
        });
        match brk.run {
            RunMode::Stop => self.stop(
                motherboard,
                StopInfo {
                    index: Some(index as u64),
                    name: brk.name.clone(),
                    hits: Some(brk.hits),
                    access,
                    ..StopInfo::of(kind_name(brk.kind))
                },
            ),
            RunMode::Watch => {
                let event = WatchEvent {
                    registers: registers_event(motherboard),
                    kind: kind_name(brk.kind).to_owned(),
                    index: index as u64,
                    hits: brk.hits,
                    name: brk.name.clone(),
                    access,
                    counters: self.counters_map(),
                };
                self.monitor_note_trace(motherboard, index, &event.kind, event.access.as_ref());
                self.events.publish("watch", &event);
            }
            RunMode::Count => {}
        }
        if let (RunMode::Stop, Some(event)) = (brk.run, brk.kind.event()) {
            self.stop_note = Some(self.event_told(event));
        }
        // (the line the monitor gave it: run once this instruction is over)
        if let (Some(command), RunMode::Stop | RunMode::Watch) = (&brk.command, brk.run) {
            self.monitor_note_command(command);
        }
    }

    /// A breakpoint's counter action (the instruction just executed is
    /// already counted).
    fn act_on_counter(&mut self, action: CounterAction, name: &str) {
        let id = match (action, self.counters.counter(name)) {
            (_, Some(id)) => id,
            (CounterAction::Stop, None) => return,
            (_, None) => match self.counters.define(name, Default::default(), false) {
                Ok(id) => id,
                Err(_) => return,
            },
        };
        match action {
            CounterAction::Start => self.counters.start(id),
            CounterAction::Stop => self.counters.stop(id),
            // (what it measured before is kept: a breakpoint resets it at each lap)
            CounterAction::Reset => self.counters.reset(id),
        }
    }

    /// `vsync: VSYNC_NOPS_ELAPSED 19968, VSYNC_LINES_ELAPSED 312`: an event, with what the
    /// counters it resets had.
    fn event_told(&self, event: BoardEvent) -> String {
        match self.counters.told_at(event).as_str() {
            "" => event.name().to_owned(),
            told => format!("{}: {told}", event.name()),
        }
    }

    fn stop(&mut self, motherboard: &Motherboard, info: StopInfo) {
        self.paused = true;
        self.monitor_note_stop(motherboard, &info);
        if matches!(stop_reason(info.kind), StopReason::Breakpoint | StopReason::Raster) {
            self.mark_stop(motherboard);
        }
        self.cancel_run_targets();
        self.last_stop = Some(motherboard.pc());
        let event = StopEvent {
            registers: registers_event(motherboard),
            reason: stop_reason(info.kind),
            kind: info.kind.to_owned(),
            cmd_seq: self.cmd_seq,
            ticks: (motherboard.t_state_counter().value() / T_STATES_PER_NOP) as u64,
            beam: self.beam.map(|beam| beam.event_beam()),
            index: info.index,
            name: info.name,
            hits: info.hits,
            access: info.access,
            counters: self.counters_map(),
        };
        self.events.publish("z80_bp", &event);
    }

    /// At the start of a BASIC statement: stop on a line breakpoint, at the
    /// end of a step, at a run-to target.
    fn basic_statement(&mut self, motherboard: &Motherboard) {
        let state = basic_program::state(motherboard);
        let Some(line) = state.line else {
            return; // direct mode
        };
        let reason = match self.basic_target {
            Some(BasicTarget::Statement) => Some(BasicStopReason::Step),
            Some(BasicTarget::LineAfter(from)) if from != Some(line) || state.first_statement => {
                Some(BasicStopReason::Step)
            }
            Some(BasicTarget::Line(target)) if target == line && state.first_statement => {
                Some(BasicStopReason::RunTo)
            }
            Some(BasicTarget::Address(target)) if target == state.stmt_addr => {
                Some(BasicStopReason::RunTo)
            }
            Some(BasicTarget::Pause) => Some(BasicStopReason::Pause),
            Some(BasicTarget::Over(depth))
                if bemu_basic::basic_info::gosub_depth(motherboard) <= depth =>
            {
                Some(BasicStopReason::Step)
            }
            Some(BasicTarget::Out(depth))
                if bemu_basic::basic_info::gosub_depth(motherboard) < depth =>
            {
                Some(BasicStopReason::Step)
            }
            _ if (state.first_statement && self.basic_breakpoints.contains(&line))
                || self.basic_statement_breakpoints.contains(&state.stmt_addr) =>
            {
                Some(BasicStopReason::Breakpoint)
            }
            _ => None,
        };
        if let Some(reason) = reason {
            if matches!(reason, BasicStopReason::Breakpoint) {
                self.mark_stop(motherboard);
            }
            self.basic_target = None;
            self.paused = true;
            self.cancel_run_targets();
            self.last_stop = Some(motherboard.pc());
            self.basic_stop_pc = Some(motherboard.pc());
            let event = BasicStopEvent {
                line,
                addr: hex16(state.stmt_addr),
                reason,
                counters: self.counters_map(),
            };
            self.events.publish("basic_bp", &event);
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
            self.symbols.set_firmware(names);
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

    /// Keep the machine's past (`true`: from now on), to step back in it; or forget it.
    pub fn set_rewind(&mut self, on: bool) {
        #[cfg(not(feature = "rewind"))]
        let _ = on;
        #[cfg(feature = "rewind")]
        if on != self.rewind.is_some() {
            self.future.clear();
            self.rewind = on.then(|| {
                let mut timeline = crate::rewind::Timeline::default();
                // two frames before the time gone to: the monitor takes the first VSYNC it meets
                // as a frame's start (`AnyMonitor::resync`), so one whole frame is drawn before
                // the one the machine stops in, which is what shows under the beam
                timeline.set_lead_in(2 * crate::rewind::FRAME_T_STATES);
                timeline
            });
        }
    }

    /// The machine's past, when kept.
    pub fn rewind(&self) -> Option<&crate::rewind::Timeline> {
        self.rewind.as_ref()
    }

    pub fn rewind_mut(&mut self) -> Option<&mut crate::rewind::Timeline> {
        self.rewind.as_mut()
    }

    /// The machine is about to run (a frame, a step): its checkpoint, when the past is kept.
    /// In the past, the run replays the future kept (see [`crate::rewind::Timeline::begin_run`]).
    pub fn before_running(&mut self, motherboard: &mut Motherboard) {
        match &mut self.rewind {
            Some(timeline) => {
                timeline.begin_run(motherboard);
                // not a replay: another future than the one the history kept
                if !timeline.is_replaying() {
                    self.future.clear();
                }
            }
            // the addresses used are kept for the past's searches only
            None => motherboard.keep_access_maps(false),
        }
        // not active, the debugger does not see the instructions of this run
        if !self.is_active() {
            self.fetched = None;
        }
    }

    /// Go back by `grain` (the machine pauses there): `Err` without the past kept.
    pub fn step_back(&mut self, grain: crate::rewind::Grain) -> Result<(), String> {
        self.go_back(Back::By(grain))
    }

    /// Go back as `back` says (the machine pauses there): `Err` without the past kept.
    pub fn go_back(&mut self, back: Back) -> Result<(), String> {
        if self.rewind.as_ref().is_none_or(|timeline| timeline.is_empty()) {
            return Err("the machine's past is not kept (Debug > History > Keep the past)".to_owned());
        }
        self.cancel_run_targets();
        self.paused = true;
        self.step_back = Some(back);
        self.basic_back = back.is_basic().then_some(back);
        self.command();
        Ok(())
    }

    /// Whether a BASIC program run backwards stops at `motherboard` as it is (at a statement):
    /// a breakpoint on its line (at the line's first statement) or on the statement.
    pub fn basic_stops_backward(&self, motherboard: &Motherboard) -> bool {
        if !basic_program::at_statement(motherboard) {
            return false;
        }
        let state = basic_program::state(motherboard);
        state.line.is_some_and(|line| {
            (state.first_statement && self.basic_breakpoints.contains(&line))
                || self.basic_statement_breakpoints.contains(&state.stmt_addr)
        })
    }

    /// Whether a BASIC program run backwards has anything to stop at.
    pub fn has_basic_breakpoints(&self) -> bool {
        !self.basic_breakpoints.is_empty() || !self.basic_statement_breakpoints.is_empty()
    }

    /// The monitor showed `frame`: the past kept keeps it, small (see
    /// [`crate::rewind::Timeline::keep_picture`]).
    pub fn keep_picture(&mut self, frame: &image::RgbImage, motherboard: &Motherboard) {
        if let Some(timeline) = &mut self.rewind {
            let t_state = motherboard.t_state_counter().value();
            timeline.keep_picture(t_state, frame.as_raw(), frame.width() as usize, frame.height() as usize);
        }
    }

    /// A breakpoint stopped the machine: the past kept marks it there.
    fn mark_stop(&mut self, motherboard: &Motherboard) {
        if let Some(timeline) = &mut self.rewind {
            timeline.mark_stop(motherboard.t_state_counter().value());
        }
    }

    /// The machine ended a run (a frame, a step, a run unseen): the past kept notes it, to
    /// tell what the host changes before the next run (see [`crate::rewind::Timeline::ran`]).
    pub fn after_running(&mut self, motherboard: &Motherboard) {
        if let Some(timeline) = &mut self.rewind {
            timeline.ran(motherboard);
        }
    }

    /// Whether a run backwards stops at `motherboard` as it is, about to run its next
    /// instruction, `accesses` the bus accesses of the instruction just run: an execution
    /// breakpoint there, or an advanced one stopping (not a watch) hit and its condition
    /// holding. Their pass counts and counters are left out: the past ran them already.
    pub fn stops_backward(
        &self,
        motherboard: &Motherboard,
        accesses: &[BusAccess],
        beam: Option<Beam>,
    ) -> bool {
        let pc = motherboard.pc();
        if self.exec_breakpoints.contains(&motherboard.physical_address(pc)) {
            return true;
        }
        let holds = |brk: &AdvancedBreakpoint, access: Option<BusAccess>| {
            brk.condition.as_ref().is_none_or(|condition| {
                condition.holds(&MachineContext {
                    motherboard,
                    access,
                    beam,
                    // (they are of the present: a run back does not know them)
                    counters: None,
                })
            })
        };
        self.advanced
            .iter()
            .filter(|brk| brk.run == RunMode::Stop)
            .any(|brk| {
                (brk.hit_by_execution(pc) && holds(brk, None))
                    || accesses
                        .iter()
                        .any(|access| brk.hit_by_access(access) && holds(brk, Some(*access)))
            })
    }

    /// The addresses a run back to the last write to `address` looks for: the RAM bank may be
    /// paged in any 16K of the Z80's space.
    pub fn write_maps(address: bemu_chips::memory::PhysicalAddress) -> AccessMaps {
        let mut wanted = AccessMaps::default();
        if let bemu_chips::memory::PhysicalAddress::Ram { offset, .. } = address {
            for slot in 0..4u16 {
                wanted.written.set(slot << 14 | offset);
            }
        }
        wanted
    }

    /// Whether the instruction just run (its bus `accesses`) wrote to `address`.
    pub fn wrote(motherboard: &Motherboard, accesses: &[BusAccess], address: bemu_chips::memory::PhysicalAddress) -> bool {
        accesses.iter().any(|access| {
            access.kind == BusAccessKind::MemoryWrite && motherboard.physical_address_for_write(access.address) == address
        })
    }

    /// Whether a run backwards has anything to stop at (a breakpoint stopping the machine).
    pub fn has_backward_stops(&self) -> bool {
        !self.exec_breakpoints.is_empty() || self.advanced.iter().any(|brk| brk.run == RunMode::Stop)
    }

    /// Whether the bus is watched for the breakpoints (the accesses of [`Self::stops_backward`]).
    pub fn watches_the_bus(&self) -> bool {
        self.watches_bus()
    }

    /// Where the last instruction of the history started, when it ended at `now` (the start a
    /// step back of an instruction goes to).
    pub fn previous_instruction_at(&self, now: usize) -> Option<usize> {
        self.history_at
            .back()
            .filter(|&&(_, end)| end == now)
            .map(|&(start, _)| start)
    }

    /// Whether a step back waits for the frontend (see [`Self::take_step_back`]), or a run back
    /// is under way.
    pub fn has_step_back(&self) -> bool {
        self.step_back.is_some() || self.back_run.is_some()
    }

    /// The run back under way, for the frontend to search on ([`Self::set_back_run`] gives it
    /// back while not over).
    pub fn take_back_run(&mut self) -> Option<BackRun> {
        self.back_run.take()
    }

    pub fn set_back_run(&mut self, run: BackRun) {
        self.back_run = Some(run);
    }

    /// How far the run back under way searched, from 0 to 1 (the past kept searched whole).
    pub fn back_progress(&self) -> Option<f32> {
        let run = self.back_run.as_ref()?;
        let oldest = self.rewind.as_ref()?.oldest_t_state()?;
        let (before, reached) = (run.search.before(), run.search.reached());
        let span = before.saturating_sub(oldest).max(1);
        Some((before.saturating_sub(reached) as f32 / span as f32).clamp(0.0, 1.0))
    }

    /// Give up the run back under way: the machine goes back where it was.
    pub fn cancel_back_run(&mut self) {
        if self.back_run.is_some() {
            self.back_cancelled = true;
            self.command();
        }
    }

    /// Whether the run back under way was given up (told once).
    pub fn take_back_cancelled(&mut self) -> bool {
        std::mem::take(&mut self.back_cancelled)
    }

    /// The addresses where a run backwards may stop (see [`Self::stops_backward`]): a stretch of
    /// the past whose access maps meet none is left out of the search. The conditions and the
    /// values are left out: they are tested where an address is met.
    pub fn backward_stop_maps(&self) -> AccessMaps {
        use bemu_chips::memory::PhysicalAddress;
        let mut wanted = AccessMaps::default();
        for address in &self.exec_breakpoints {
            match *address {
                // a RAM bank may be paged in any 16K of the Z80's space
                PhysicalAddress::Ram { offset, .. } => {
                    for slot in 0..4u16 {
                        wanted.executed.set(slot << 14 | offset);
                    }
                }
                PhysicalAddress::LowerRom { offset } => wanted.executed.set(offset),
                PhysicalAddress::UpperRom { offset, .. } => wanted.executed.set(0xc000 | offset),
            }
        }
        for brk in self.advanced.iter().filter(|brk| brk.run == RunMode::Stop) {
            for address in (0..=u16::MAX).filter(|&address| brk.covers(address)) {
                match brk.kind {
                    BreakpointKind::Event(_) => {}
                    BreakpointKind::Exec => wanted.executed.set(address),
                    BreakpointKind::Memory => {
                        if brk.access != BreakpointAccess::Write {
                            wanted.read.set(address);
                        }
                        if brk.access != BreakpointAccess::Read {
                            wanted.written.set(address);
                        }
                    }
                    BreakpointKind::Io => {
                        if brk.access != BreakpointAccess::Write {
                            wanted.io_read.set(address);
                        }
                        if brk.access != BreakpointAccess::Read {
                            wanted.io_written.set(address);
                        }
                    }
                }
            }
        }
        wanted
    }

    /// The addresses a BASIC run backwards may stop at: the interpreter's, where each statement
    /// starts (a stretch where BASIC did not run is left out).
    pub fn basic_stop_maps(motherboard: &Motherboard) -> AccessMaps {
        let mut wanted = AccessMaps::default();
        wanted.executed.set(basic_program::statement_hook(motherboard));
        wanted
    }

    /// The last whole frame a step back's replay drew, for the window: what was on the screen
    /// under the beam at the time gone to (`None`: the replay ended no frame).
    pub fn set_back_picture(&mut self, picture: Option<image::RgbImage>) {
        self.back_picture = picture;
    }

    /// See [`Self::set_back_picture`]: taken, once.
    pub fn take_back_picture(&mut self) -> Option<image::RgbImage> {
        self.back_picture.take()
    }

    /// The step back asked, for the frontend: it replays the machine with
    /// [`crate::rewind::Timeline::step_back`], then tells [`Self::stepped_back`].
    pub fn take_step_back(&mut self) -> Option<Back> {
        self.step_back.take()
    }

    /// The machine went back (or could not: `result`): the history forgets the instructions of
    /// the future left, and the clients are told of the stop.
    pub fn stepped_back(&mut self, motherboard: &Motherboard, result: Result<(), String>) {
        let now = motherboard.t_state_counter().value();
        // the history reaches the present only if an instruction of it ended where the machine
        // is (see `previous_instruction_at`)
        // (they are the future now, as long as the run kept goes on from here)
        while let Some(&(start, end)) = self.history_at.back().filter(|&&(start, _)| start >= now) {
            self.history_at.pop_back();
            self.history_bus.pop_back();
            let (pc, bytes) = self.history.pop_back().expect("as long as history_at");
            if self.future.len() >= self.history_size {
                self.future.pop_back();
            }
            self.future.push_front(RanInstruction { pc, bytes, start, end });
        }
        // a future that does not go on from here (a branch gone to, a run back far away)
        if self.future.front().is_some_and(|next| next.start != now) {
            self.future.clear();
        }
        let pc = motherboard.pc();
        self.fetched = Some((pc, instruction_bytes(motherboard, pc)));
        self.fetched_at = now;
        self.counters.time_moved(motherboard);
        self.counters.look_at_new_expressions(&MachineContext {
            motherboard,
            access: None,
            beam: self.beam,
            counters: None,
        });
        self.previous_beam = None;
        self.mark_applied();
        // why the machine may not be where it was: told with the stop
        let note = match &result {
            Err(error) => Some(error.clone()),
            Ok(()) => motherboard.replayable().err().or_else(|| {
                self.rewind
                    .as_ref()
                    .and_then(|timeline| timeline.replay_note(motherboard, now))
            }),
        };
        self.stop(motherboard, StopInfo::of("step_back"));
        self.stop_note = note;
        // a BASIC step back stops as the BASIC steps do: the BASIC debugger shows the statement
        let basic_back = self.basic_back.take();
        if let (Some(back), Ok(())) = (basic_back, &result) {
            let state = basic_program::state(motherboard);
            if let Some(line) = state.line.filter(|_| basic_program::at_statement(motherboard)) {
                self.basic_stop_pc = Some(pc);
                self.events.publish(
                    "basic_bp",
                    &BasicStopEvent {
                        line,
                        addr: hex16(state.stmt_addr),
                        reason: if back == Back::BasicBreakpoint {
                            BasicStopReason::Breakpoint
                        } else {
                            BasicStopReason::Step
                        },
                        counters: self.counters_map(),
                    },
                );
            }
        }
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
        if let Some(old) = self.symbols.own_name_at(address).map(str::to_owned) {
            self.symbols.remove(&old);
        }
        self.symbols.insert(name, address);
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
        self.symbols.extend(&symbols);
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

    // ------------------------------------------------------------ state

    fn emu(&self, motherboard: &Motherboard) -> EmuState {
        EmuState {
            fps: self.fps,
            frames: self.frames,
            ticks: (motherboard.t_state_counter().value() / T_STATES_PER_NOP) as u64,
            paused: self.paused,
            cpc_model: motherboard.model().name().to_string(),
            crtc_type: motherboard.crtc_type().number(),
            autotyping: !self.typing.is_empty() || self.typed_pressed.is_some(),
            autotype_remaining: self.typing.len() as u64,
            ram_apply_seq: self.ram_seq,
            applied_cmd_seq: self.applied_cmd_seq,
        }
    }

    fn state(&self, motherboard: &Motherboard) -> Value {
        to_json(&self.state_typed(motherboard))
    }

    fn state_typed(&self, motherboard: &Motherboard) -> State {
        State {
            z80: z80_registers(motherboard),
            ga: ga_state(motherboard),
            crtc: self.crtc_state(motherboard),
            psg: psg_state(motherboard),
            fdc: fdc_state(motherboard),
            beam: self.beam.map(|beam| beam.state(false)),
            emu: self.emu(motherboard),
        }
    }

    fn crtc(&self, motherboard: &Motherboard) -> Value {
        to_json(&self.crtc_state(motherboard))
    }

    fn crtc_state(&self, motherboard: &Motherboard) -> Crtc {
        let c = motherboard.crtc_counters();
        Crtc {
            crtc_type: motherboard.crtc_type().number(),
            regs: (0..14).map(|r| motherboard.crtc_do_read_register(r)).collect(),
            selected_reg: motherboard.crtc_selected_register(),
            // Extension: the counters (C0, C4, C9, VSYNC, R5 adjust) and
            // the address the CRTC outputs.
            hcc: c.hcc,
            vcc: c.vcc,
            vlc: c.vlc,
            vsc: c.vsc,
            vtac: c.vtac,
            ma: motherboard.crtc_vma(),
            rasterline: self.beam.map(|beam| beam.line as u64),
        }
    }

    // ------------------------------------------------------------- beam

    fn beam_position(&self, request: &ApiRequest) -> ApiResult {
        let query: BeamQuery = query_as(request)?;
        let beam = self.beam.ok_or_else(|| {
            ApiError::new("no beam position: the emulation is not driving a monitor")
        })?;
        Ok(reply(&BeamPosition {
            beam: beam.state(flag(query.crop, false)),
            nops_per_line: NOPS_PER_LINE as u64,
            nops_per_frame: (NOPS_PER_LINE * LINES_PER_FRAME) as u64,
        }))
    }

    fn list_raster_breakpoints(&self) -> Vec<api::RasterBreakpoint> {
        self.raster_breakpoints
            .iter()
            .enumerate()
            .map(|(i, b)| b.typed(i))
            .collect()
    }

    /// `POST /api/raster_bp`: AMSpiriT's `x`/`y` (beam ticks and lines,
    /// `crop=1` for picture coordinates), or the position in NOPs: `nop`
    /// (0-63) in `line` (0-311), `frame_nop` (0-19967); `nop` alone stops
    /// in every line, `line` alone at its start.
    fn set_raster_breakpoint(&mut self, request: &ApiRequest) -> ApiResult {
        self.forget_beam();
        let set: SetRasterBreakpoint = query_as(request)?;
        let param = |name: &str, value: Option<Int>, max: usize| -> Result<Option<usize>, ApiError> {
            Ok(ranged(name, value, 0, max as i64)?.map(|v| v as usize))
        };
        let enable = flag(set.enable, true);
        let add = flag(set.add, false);
        let crop = flag(set.crop, false);
        let x = param("x", set.x, 0xffff)?;
        let y = param("y", set.y, 0xffff)?;
        let nop = param("nop", set.nop, NOPS_PER_LINE - 1)?;
        let line = param("line", set.line, 0xffff)?;
        let frame_nop = param("frame_nop", set.frame_nop, NOPS_PER_LINE * LINES_PER_FRAME - 1)?;
        let name = set.name.filter(|n| !n.is_empty());

        let breakpoint = if let Some(frame_nop) = frame_nop {
            Some(RasterBreakpoint {
                line: Some(frame_nop / NOPS_PER_LINE),
                x: frame_nop % NOPS_PER_LINE * BEAM_TICKS_PER_NOP,
                name,
            })
        } else if nop.is_some() || line.is_some() {
            Some(RasterBreakpoint {
                line,
                x: nop.unwrap_or(0) * BEAM_TICKS_PER_NOP,
                name,
            })
        } else if x.is_some() || y.is_some() {
            let (dx, dy) = match (crop, self.beam) {
                (true, Some(beam)) => (beam.crop_x, beam.crop_y as isize),
                (true, None) => {
                    return Err(ApiError::field(
                        "crop",
                        "no beam position to crop against yet",
                    ))
                }
                (false, _) => (0, 0),
            };
            let x = (x.unwrap_or(0) as isize + dx).max(0) as usize;
            Some(RasterBreakpoint {
                line: y.map(|y| (y as isize + dy).max(0) as usize),
                x,
                name,
            })
        } else {
            None
        };
        if !add || !enable {
            self.raster_breakpoints.clear();
        }
        match (enable, breakpoint) {
            (true, Some(breakpoint)) => self.raster_breakpoints.push(breakpoint),
            (true, None) if !add => {}
            (true, None) => {
                return Err(ApiError::new(
                    "add=1 needs a position: x/y, line/nop or frame_nop",
                ))
            }
            (false, _) => {}
        }
        Ok(reply(&RasterBreakpointsSet {
            ok: true,
            cmd_seq: self.command(),
            breakpoints: self.list_raster_breakpoints(),
        }))
    }

    // ------------------------------------------------------------ BASIC

    fn run_basic_to(&mut self, target: BasicTarget) -> ApiResponse {
        self.basic_target = Some(target);
        self.paused = false;
        reply(&CommandAck::new(self.command()))
    }

    fn set_basic_breakpoints(&mut self, request: &ApiRequest) -> ApiResult {
        let mut lines = std::collections::BTreeSet::new();
        let mut statements = std::collections::BTreeSet::new();
        for entry in request
            .text()
            .split(',')
            .map(str::trim)
            .filter(|e| !e.is_empty())
        {
            // a statement: its address, &HHHH, 0xHHHH or @decimal
            let number = |text: &str, what: &str| {
                bemu_base::numbers::parse(text)
                    .and_then(|number| u16::try_from(number).ok())
                    .ok_or_else(|| ApiError::new(format!("{entry}: expected {what}")))
            };
            if let Some(decimal) = entry.strip_prefix('@') {
                statements.insert(number(decimal, "a statement's address (@n)")?);
            } else if entry.bytes().all(|c| c.is_ascii_digit()) {
                lines.insert(number(entry, "a BASIC line number (0-65535)")?);
            } else {
                statements.insert(number(entry, "a BASIC line number, or a statement's address (0xHHHH)")?);
            }
        }
        Ok(reply(&self.set_basic_breakpoints_to(lines, statements)))
    }

    /// Stop at the BASIC `lines` and at the `statements` (their addresses), in place of the
    /// BASIC breakpoints set so far (`POST /api/basic_bp`).
    pub fn set_basic_breakpoints_to(
        &mut self,
        lines: std::collections::BTreeSet<u16>,
        statements: std::collections::BTreeSet<u16>,
    ) -> BasicBreakpointsSet {
        self.basic_breakpoints = lines;
        self.basic_statement_breakpoints = statements;
        BasicBreakpointsSet {
            ok: true,
            lines: self.basic_breakpoints.iter().copied().collect(),
            statements: self.basic_statement_breakpoints.iter().copied().collect(),
            cmd_seq: self.command(),
        }
    }

    /// `GET /api/basic_bp`'s body.
    fn basic_breakpoints_reply(&self) -> BasicBreakpoints {
        BasicBreakpoints {
            lines: self.basic_breakpoints.iter().copied().collect(),
            statements: self.basic_statement_breakpoints.iter().copied().collect(),
        }
    }

    /// `POST /api/basic_step`.
    fn basic_step(&mut self, request: &ApiRequest, motherboard: &Motherboard) -> ApiResult {
        let query: BasicStep = query_as(request)?;
        let target = match query.mode.unwrap_or(BasicStepMode::Statement) {
            BasicStepMode::Line => BasicTarget::LineAfter(basic_program::state(motherboard).line),
            BasicStepMode::Statement => BasicTarget::Statement,
            BasicStepMode::Over => {
                BasicTarget::Over(bemu_basic::basic_info::gosub_depth(motherboard))
            }
            BasicStepMode::Out => {
                BasicTarget::Out(bemu_basic::basic_info::gosub_depth(motherboard))
            }
        };
        Ok(self.run_basic_to(target))
    }

    /// `POST /api/basic_runto`.
    fn basic_run_to(&mut self, request: &ApiRequest) -> ApiResult {
        let query: BasicRunTo = query_as(request)?;
        match (
            ranged("line", query.line, 0, 0xffff)?,
            ranged("addr", query.addr, 0, 0xffff)?,
        ) {
            (Some(line), _) => Ok(self.run_basic_to(BasicTarget::Line(line as u16))),
            (None, Some(addr)) => Ok(self.run_basic_to(BasicTarget::Address(addr as u16))),
            (None, None) => Err(ApiError::new("missing ?line= or ?addr=")),
        }
    }

    /// `POST /api/basic[?reset=1][&run=1]`: after a reset, the program is
    /// loaded once the firmware booted.
    fn basic_load_request(
        &mut self,
        request: &ApiRequest,
        motherboard: &mut Motherboard,
    ) -> ApiResult {
        let query: BasicLoad = query_as(request)?;
        let (reset, run) = (flag(query.reset, false), flag(query.run, false));
        let source = request.text();
        // Checked now, to answer 400 rather than fail later.
        basic_program::typed(&source)
            .map_err(|e| ApiError::new(format!("BASIC inject failed: {e:?}")))?;
        if reset {
            motherboard.restart();
            // what was being typed was for the machine before
            self.typing.clear();
            self.events.publish("reset", &ResetEvent { hard: true });
            self.pending_basic = Some(PendingBasic {
                source,
                run,
                at_t_states: motherboard.t_state_counter().value() + BASIC_BOOT_T_STATES,
            });
        } else if motherboard.t_state_counter().value() < BASIC_BOOT_T_STATES {
            // Just powered on, the firmware still booting: BASIC would clear
            // the program as it starts. Loaded once it is up, like after a
            // reset (a debugger that starts the emulator injects at once).
            self.pending_basic = Some(PendingBasic {
                source,
                run,
                at_t_states: BASIC_BOOT_T_STATES,
            });
        } else {
            self.load_basic(&source, run, motherboard)
                .map_err(|e| ApiError::new(format!("BASIC inject failed: {e}")))?;
        }
        Ok(reply(&CommandAck::new(self.command())))
    }

    fn load_basic(
        &mut self,
        source: &str,
        run: bool,
        motherboard: &mut Motherboard,
    ) -> Result<usize, String> {
        let size = basic_program::load(motherboard, source)?;
        self.ram_seq += 1;
        if run {
            let layout = motherboard.keyboard_layout();
            self.typing
                .extend("RUN\n".chars().filter_map(|c| layout.keys_of_char(c)));
        }
        Ok(size)
    }

    // --------------------------------------------------------- counters

    /// (`nops`: what it counted, the API's name for it whatever its trigger)
    fn list_counters(&self) -> Vec<Counter> {
        let counters = self.counters().into_iter();
        counters
            .map(|(name, nops, running)| Counter {
                name,
                nops,
                running,
            })
            .collect()
    }

    /// `POST /api/counters {"name", "action": create|reset|start|stop}`:
    /// a counter counts the NOPs the emulation runs while it is running
    /// (from its creation unless created with `"running": false`).
    fn counter_command(
        &mut self,
        request: &ApiRequest,
        motherboard: &mut Motherboard,
    ) -> ApiResult {
        let command: CounterCommand = body_as(request)?;
        let name = command
            .name
            .filter(|name| !name.is_empty())
            .ok_or_else(|| ApiError::field("name", "missing field \"name\": the counter's name"))?;
        let running = command.running.unwrap_or(true);
        let done = self.change_counters(motherboard, |bank| {
            let action = command.action.unwrap_or(api::CounterAction::Create);
            if matches!(action, api::CounterAction::Create) {
                return bank.define(&name, Default::default(), running).map(|_| ());
            }
            let id = bank
                .counter(&name)
                .ok_or_else(|| format!("no counter \"{name}\""))?;
            match action {
                api::CounterAction::Reset => bank.forget(id),
                api::CounterAction::Start => bank.start(id),
                _ => bank.stop(id),
            }
            Ok(())
        });
        done.map_err(|error: String| ApiError::field("name", error))?;
        Ok(reply(&CountersChanged {
            ok: true,
            counters: self.list_counters(),
        }))
    }

    fn delete_counters(
        &mut self,
        request: &ApiRequest,
        motherboard: &mut Motherboard,
    ) -> ApiResult {
        refuse_empty(request, "name", "the counter to delete (none: all)")?;
        let query: RemoveCounter = query_as(request)?;
        let done = self.change_counters(motherboard, |bank| match query.name {
            None => {
                bank.delete_all();
                Ok(())
            }
            Some(name) => {
                let id = bank
                    .counter(&name)
                    .ok_or_else(|| format!("no counter \"{name}\""))?;
                bank.delete(id)
            }
        });
        done.map_err(|error| ApiError::field("name", error))?;
        Ok(reply(&CountersChanged {
            ok: true,
            counters: self.list_counters(),
        }))
    }

    // --------------------------------------------------------- commands

    /// `POST /api/z80`.
    fn set_z80(&mut self, request: &ApiRequest, motherboard: &mut Motherboard) -> ApiResult {
        let set: SetZ80 = body_as(request)?;
        let ack = self.apply_z80(&set, motherboard)?;
        Ok(reply(&ack))
    }

    /// Set the registers `set` names; all are checked before any changes.
    fn apply_z80(&mut self, set: &SetZ80, motherboard: &mut Motherboard) -> Result<CommandAck, ApiError> {
        let check = |name: &str, value: Option<Int>, max: i64| ranged(name, value, 0, max);
        let words = [
            ("PC", set.PC, Reg16::Pc),
            ("SP", set.SP, Reg16::Sp),
            ("IX", set.IX, Reg16::Ix),
            ("IY", set.IY, Reg16::Iy),
        ];
        // the pairs, set by their halves
        let pairs = [
            ("AF", set.AF, Reg8::A, Reg8::F),
            ("BC", set.BC, Reg8::B, Reg8::C),
            ("DE", set.DE, Reg8::D, Reg8::E),
            ("HL", set.HL, Reg8::H, Reg8::L),
            ("AF2", set.AF2, Reg8::A2, Reg8::F2),
            ("BC2", set.BC2, Reg8::B2, Reg8::C2),
            ("DE2", set.DE2, Reg8::D2, Reg8::E2),
            ("HL2", set.HL2, Reg8::H2, Reg8::L2),
        ];
        let bytes = [
            ("A", set.A, Reg8::A),
            ("F", set.F, Reg8::F),
            ("B", set.B, Reg8::B),
            ("C", set.C, Reg8::C),
            ("D", set.D, Reg8::D),
            ("E", set.E, Reg8::E),
            ("H", set.H, Reg8::H),
            ("L", set.L, Reg8::L),
            ("A2", set.A2, Reg8::A2),
            ("F2", set.F2, Reg8::F2),
            ("B2", set.B2, Reg8::B2),
            ("C2", set.C2, Reg8::C2),
            ("D2", set.D2, Reg8::D2),
            ("E2", set.E2, Reg8::E2),
            ("H2", set.H2, Reg8::H2),
            ("L2", set.L2, Reg8::L2),
            ("I", set.I, Reg8::I),
            ("R", set.R, Reg8::R),
        ];
        // Validate everything before changing anything.
        let mut word_values = Vec::new();
        for (name, value, reg) in words {
            if let Some(v) = check(name, value, 0xffff)? {
                word_values.push((reg, v as u16));
            }
        }
        let mut byte_values = Vec::new();
        for (name, value, high, low) in pairs {
            if let Some(v) = check(name, value, 0xffff)? {
                byte_values.push((high, (v >> 8) as u8));
                byte_values.push((low, v as u8));
            }
        }
        for (name, value, reg) in bytes {
            if let Some(v) = check(name, value, 0xff)? {
                byte_values.push((reg, v as u8));
            }
        }
        let iff1 = check("IFF1", set.IFF1, 1)?;
        let iff2 = check("IFF2", set.IFF2, 1)?;
        let im = check("IM", set.IM, 2)?;
        if word_values.is_empty()
            && byte_values.is_empty()
            && iff1.is_none()
            && iff2.is_none()
            && im.is_none()
        {
            return Err(ApiError::new(
                "no recognised field: expected Z80 register names (PC, A, IFF1, IM...)",
            ));
        }

        let cpu = motherboard.cpu_mut();
        for (reg, v) in word_values {
            cpu.reg16_mut(reg).set(v);
        }
        for (reg, v) in byte_values {
            cpu.reg8_mut(reg).set(v);
        }
        if iff1.is_some() || iff2.is_some() {
            let (current1, current2) = (cpu.iff1(), cpu.iff2());
            cpu.set_iffs(
                iff1.map_or(current1, |v| v == 1),
                iff2.map_or(current2, |v| v == 1),
            );
        }
        if let Some(im) = im {
            cpu.set_im(
                [
                    InterruptMode::Mode0,
                    InterruptMode::Mode1,
                    InterruptMode::Mode2,
                ][im as usize],
            );
        }
        Ok(CommandAck::new(self.command()))
    }

    /// `POST /api/step`.
    fn step_request(&mut self, request: &ApiRequest, motherboard: &mut Motherboard) -> ApiResult {
        let query: StepQuery = query_as(request)?;
        let ack = self.step_by(query.mode.unwrap_or_default(), motherboard)?;
        Ok(reply(&ack))
    }

    /// `POST /api/step_back`.
    fn step_back_request(&mut self, request: &ApiRequest, motherboard: &mut Motherboard) -> ApiResult {
        let query: StepBackQuery = query_as(request)?;
        if query.grain.as_deref() == Some("write") {
            let at = query.at.ok_or_else(|| ApiError::field("at", "the RAM byte: Bnn:hhhh, or an address"))?;
            self.run_command("history-who-wrote", Some(CommandArg::Text(at)), motherboard)?;
            return Ok(reply(&CommandAck::new(self.cmd_seq)));
        }
        let command = match query.grain.as_deref().unwrap_or("instruction") {
            "instruction" => "debug-back-instruction",
            "line" => "debug-back-line",
            "frame" => "debug-back-frame",
            "breakpoint" => "debug-back-breakpoint",
            other => {
                return Err(ApiError::field("grain", format!(
                    "grain {other}: instruction, line, frame, breakpoint or write"
                )))
            }
        };
        self.run_command(command, None, motherboard)?;
        Ok(reply(&CommandAck::new(self.cmd_seq)))
    }

    /// `POST /api/bookmark`: pin where the machine is, or go to a bookmark.
    fn bookmark_request(&mut self, request: &ApiRequest, motherboard: &mut Motherboard) -> ApiResult {
        let query: BookmarkQuery = query_as(request)?;
        match ranged("go", query.go, 0, i64::MAX)? {
            Some(index) => self.run_command("history-bookmark-go", Some(CommandArg::Number(index)), motherboard)?,
            None => self.run_command("history-bookmark-add", query.name.map(CommandArg::Text), motherboard)?,
        }
        Ok(reply(&CommandAck::new(self.cmd_seq)))
    }

    /// `DELETE /api/bookmark`: forget a bookmark.
    fn forget_bookmark_request(&mut self, request: &ApiRequest, motherboard: &mut Motherboard) -> ApiResult {
        let query: ForgetBookmark = query_as(request)?;
        let index = ranged("index", Some(query.index), 0, i64::MAX)?.unwrap_or_default();
        self.run_command("history-bookmark-forget", Some(CommandArg::Number(index)), motherboard)?;
        Ok(reply(&CommandAck::new(self.cmd_seq)))
    }

    /// `POST`/`DELETE /api/branch`: go to a branch of the past, or forget it.
    fn branch_request(&mut self, command: &str, request: &ApiRequest, motherboard: &mut Motherboard) -> ApiResult {
        let query: BranchQuery = query_as(request)?;
        let id = ranged("id", Some(query.id), 0, u32::MAX as i64)?.unwrap_or_default();
        // (the command does nothing with a branch that is not: the API tells it)
        if self.rewind().is_some_and(|timeline| !timeline.branches().iter().any(|branch| i64::from(branch.id) == id)) {
            return Err(ApiError::field("id", format!("no branch {id} of the past (GET /api/rewind lists them)")));
        }
        let arg = match ranged("at", query.at, 0, i64::MAX)? {
            Some(at) => format!("{id}@{at}"),
            None => id.to_string(),
        };
        self.run_command(command, Some(CommandArg::Text(arg)), motherboard)?;
        Ok(reply(&CommandAck::new(self.cmd_seq)))
    }

    /// `GET /api/keys`: the keys held at the API's word, and the keyboard as the machine has it.
    fn keys_state(&self, motherboard: &Motherboard, with_names: bool) -> KeysState {
        let matrix = motherboard.keyboard();
        let lines = matrix.lines();
        let now = motherboard.t_state_counter().value();
        KeysState {
            held: self
                .held_keys
                .iter()
                .map(|(key, until)| HeldKey {
                    key: key.name(),
                    frames: until.map(|until| until.saturating_sub(now).div_ceil(FRAME_T_STATES) as u64),
                })
                .collect(),
            down: bemu_input::keyboard::all_keys()
                .iter()
                .filter(|key| {
                    let (line, bit) = key.matrix_position();
                    lines[usize::from(line)] & (1 << bit) == 0
                })
                .map(|key| key.name())
                .collect(),
            matrix: lines.iter().map(|line| format!("{line:02x}")).collect(),
            keys: with_names.then(|| bemu_input::keyboard::all_keys().iter().map(|key| key.name()).collect()),
        }
    }

    /// `POST /api/keys`: keys held down, let go, or held for some frames.
    fn keys_request(&mut self, request: &ApiRequest, motherboard: &mut Motherboard) -> ApiResult {
        // (not `body_as`: the lists are the fields' own)
        let set: SetKeys = serde_path_to_error::deserialize(parse_body(&request.text())?).map_err(typed_error)?;
        if set.down.is_none() && set.up.is_none() && set.held.is_none() {
            return Err(ApiError::new("one of down (keys to hold), up (keys to let go) or held (the keys held, all of them)"));
        }
        // every name first: nothing is pressed when one is wrong
        let keys = |field: &str, names: &Option<Vec<String>>| -> Result<Vec<CpcKey>, ApiError> {
            names.iter().flatten().map(|name| CpcKey::named(name).ok_or_else(|| ApiError::field(field, format!("{name}: no such key (GET /api/keys names them)")))).collect()
        };
        let (down, up, held) = (keys("down", &set.down)?, keys("up", &set.up)?, keys("held", &set.held)?);
        let frames = ranged("frames", set.frames, 1, 50 * 60 * 60)?;
        if frames.is_some() && down.is_empty() && held.is_empty() {
            return Err(ApiError::field("frames", "for the keys of down or held"));
        }
        let until = frames.map(|frames| motherboard.t_state_counter().value() + frames as usize * FRAME_T_STATES);
        let mut now = match set.held {
            Some(_) => held.iter().map(|key| (*key, until)).collect(),
            None => self.held_keys.clone(),
        };
        for key in down {
            now.retain(|(held, _)| *held != key);
            now.push((key, until));
        }
        now.retain(|(key, _)| !up.contains(key));
        // the ones let go are up now; the ones held go down, and again at every turn
        for (key, _) in &self.held_keys {
            if !now.iter().any(|(held, _)| held == key) {
                motherboard.keyboard_mut().set_pressed(*key, false);
            }
        }
        // (a key let go that the API did not hold: typed, or the host's until its next frame)
        for key in up {
            motherboard.keyboard_mut().set_pressed(key, false);
        }
        self.held_keys = now;
        self.hold_keys(motherboard);
        Ok(reply(&self.keys_state(motherboard, false)))
    }

    /// The keys held at the API's word are down, the ones whose time is over are let go: at each
    /// turn, after the host's keyboard and what is typed, which let them go.
    fn hold_keys(&mut self, motherboard: &mut Motherboard) {
        if self.held_keys.is_empty() {
            return;
        }
        let now = motherboard.t_state_counter().value();
        let lines = motherboard.keyboard().lines();
        let is_down = |key: CpcKey| {
            let (line, bit) = key.matrix_position();
            lines[usize::from(line)] & (1 << bit) == 0
        };
        let matrix = motherboard.keyboard_mut();
        self.held_keys.retain(|(key, until)| {
            let over = until.is_some_and(|until| now >= until);
            if over {
                matrix.set_pressed(*key, false);
            } else if !is_down(*key) {
                matrix.set_pressed(*key, true);
            }
            !over
        });
    }

    /// `POST`/`DELETE /api/disc`: a blank disc put in a drive, the discs of the two drives
    /// exchanged, the disc of a drive taken out.
    fn disc_request(&mut self, request: &ApiRequest, motherboard: &mut Motherboard) -> ApiResult {
        let query: DiscQuery = query_as(request)?;
        let drive = disc_drive(&query)?;
        let letter = if drive == bemu_chips::fdc::FdcDrive::A { 'a' } else { 'b' };
        if request.method == "DELETE" {
            if query.new.is_some() || query.swap.is_some() {
                return Err(ApiError::new("DELETE takes the disc out: no new, no swap"));
            }
            if !motherboard.fdc().has_disk(drive) {
                return Err(ApiError::field("drive", format!("drive {}: no disc", letter.to_ascii_uppercase())));
            }
            self.run_command(&format!("drive-{letter}-remove-disc"), None, motherboard)?;
            return Ok(reply(&fdc_state(motherboard)));
        }
        match (query.new.as_deref(), flag(query.swap, false)) {
            (Some(_), true) => return Err(ApiError::new("either new or swap")),
            (Some("data"), false) => {
                // (a disc with no file: GET /api/disc reads it back)
                motherboard.insert_disc(drive, Some(bemu_media::disc_image::DiscImage::blank_data()));
                self.command();
            }
            (Some(other), false) => return Err(ApiError::field("new", format!("{other}: data (a blank disc in the data format, 178K)"))),
            (None, true) => {
                self.run_command("drives-swap", None, motherboard)?;
            }
            (None, false) => return Err(ApiError::new("new=data (a blank disc in the drive) or swap=1 (the discs of the two drives exchanged)")),
        }
        Ok(reply(&fdc_state(motherboard)))
    }

    /// The host records these at the API's word (`/api/record`): it takes the commands asked
    /// of it ([`Self::take_host_commands`]) at each of its turns, and tells what runs
    /// ([`Self::set_recording`]).
    pub fn host_records(&mut self, kinds: &[RecordKind]) {
        self.recordable = kinds.to_vec();
    }

    /// The commands of the menus the API asked of the host since the last call (`wav-start`
    /// with its file, `video-stop`...): the debugger has no window and no recorder of its own.
    pub fn take_host_commands(&mut self) -> Vec<(String, Option<CommandArg>)> {
        std::mem::take(&mut self.host_commands)
    }

    /// The host tells what it records now, once it has run the commands taken: what was asked
    /// and does not run has failed (see [`Self::record_note`]).
    pub fn set_recording(&mut self, running: &[RecordKind]) {
        if self.recording.len() == running.len() && self.recording.iter().zip(running).all(|(now, kind)| now.kind == *kind && !now.pending) {
            return;
        }
        // (the file is known for the ones the API started)
        let asked = std::mem::take(&mut self.recording);
        self.recording = running
            .iter()
            .map(|kind| RecordingNow {
                kind: *kind,
                path: asked.iter().find(|now| now.kind == *kind).and_then(|now| now.path.clone()),
                pending: false,
            })
            .collect();
    }

    /// What the host has to say of a recording: its file written, why it stopped.
    pub fn record_note(&mut self, note: String) {
        if self.record_notes.len() == RECORD_NOTES {
            self.record_notes.pop_front();
        }
        self.record_notes.push_back(note);
    }

    /// `GET /api/record`.
    fn record_state(&self) -> RecordState {
        RecordState {
            can: self.recordable.clone(),
            recording: self.recording.clone(),
            notes: self.record_notes.iter().cloned().collect(),
        }
    }

    /// `POST /api/record`: the command of the menus, handed to the host.
    fn record_request(&mut self, request: &ApiRequest) -> ApiResult {
        let set: SetRecord = body_as(request)?;
        let name = set.kind.name();
        if !self.recordable.contains(&set.kind) {
            return Err(ApiError::field("kind", match self.recordable.is_empty() {
                true => "this bemu records nothing at the API's word".to_owned(),
                false => format!("this bemu records no {name}"),
            }));
        }
        let now = self.recording.iter().position(|now| now.kind == set.kind);
        let command = match (set.on, now) {
            (true, Some(_)) => return Err(ApiError::field("on", format!("{name}: already recorded (stop it first)"))),
            (false, None) => return Err(ApiError::field("on", format!("{name}: not recorded"))),
            (false, Some(now)) => {
                self.recording[now].pending = true;
                (set.kind.command(false), None)
            }
            (true, None) => {
                let path = set.path.filter(|path| !path.trim().is_empty()).ok_or_else(|| {
                    ApiError::field("path", "the file to write (a folder for the screenshots), on the computer bemu runs on")
                })?;
                let mut text = path.clone();
                if set.kind == RecordKind::Screenshots {
                    // (the command's text is "FOLDER every N": words)
                    if path.contains(char::is_whitespace) {
                        return Err(ApiError::field("path", "a folder for the screenshots with no space in its name"));
                    }
                    if let Some(every) = set.every.as_deref().map(str::trim) {
                        let number = every.strip_suffix('f').unwrap_or(every);
                        if !number.parse::<f64>().is_ok_and(|every| every > 0.0) {
                            return Err(ApiError::field("every", "seconds between two screenshots (2, 0.5), or frames (50f)"));
                        }
                        text = format!("{path} every {every}");
                    }
                } else if set.every.is_some() {
                    return Err(ApiError::field("every", "for the screenshots only"));
                }
                self.recording.push(RecordingNow { kind: set.kind, path: Some(path), pending: true });
                (set.kind.command(true), Some(CommandArg::Text(text)))
            }
        };
        self.host_commands.push(command);
        Ok(reply(&self.record_state()))
    }

    /// `GET /api/rewind`.
    fn rewind_state(&self, motherboard: &Motherboard) -> RewindState {
        let timeline = self.rewind.as_ref();
        let now = motherboard.t_state_counter().value();
        RewindState {
            on: timeline.is_some(),
            checkpoints: timeline.map_or(0, |t| t.len()),
            bytes: timeline.map_or(0, |t| t.bytes()),
            budget: timeline.map_or(0, |t| t.budget()),
            nops_back: timeline
                .and_then(|t| t.oldest_t_state())
                .map_or(0, |oldest| (now.saturating_sub(oldest) / T_STATES_PER_NOP) as u64),
            replayable: motherboard.replayable().err(),
            replaying: timeline.is_some_and(|t| t.is_replaying()),
            branches: timeline.map_or_else(Vec::new, |t| {
                t.branches()
                    .into_iter()
                    .map(|branch| BranchState {
                        id: branch.id,
                        parent: branch.parent,
                        start_nop: (branch.start / T_STATES_PER_NOP) as u64,
                        end_nop: (branch.end / T_STATES_PER_NOP) as u64,
                        start: branch.start as u64,
                        end: branch.end as u64,
                        on_path: branch.on_path,
                        bytes: branch.bytes,
                    })
                    .collect()
            }),
            marks: timeline.map_or_else(Vec::new, |t| {
                use crate::rewind::marks::{DISC, EDIT, STOP};
                t.marks()
                    .into_iter()
                    .map(|mark| MarkState {
                        t_state: mark.t_state as u64,
                        nop: (mark.t_state / T_STATES_PER_NOP) as u64,
                        kinds: [(STOP, "stop"), (EDIT, "edit"), (DISC, "disc")]
                            .into_iter()
                            .filter(|(bit, _)| mark.kinds & bit != 0)
                            .map(|(_, name)| name)
                            .collect(),
                    })
                    .collect()
            }),
            bookmarks: timeline.map_or_else(Vec::new, |t| {
                t.bookmarks()
                    .into_iter()
                    .map(|bookmark| BookmarkState {
                        index: bookmark.index,
                        name: bookmark.name,
                        t_state: bookmark.t_state as u64,
                        nop: (bookmark.t_state / T_STATES_PER_NOP) as u64,
                        branch: bookmark.branch,
                    })
                    .collect()
            }),
        }
    }

    /// Run as far as `mode` says, then pause.
    fn step_by(&mut self, mode: StepMode, motherboard: &mut Motherboard) -> Result<CommandAck, ApiError> {
        let command = match mode {
            StepMode::In => "debug-step-in",
            StepMode::Over => "debug-step-over",
            StepMode::Out => "debug-step-out",
            StepMode::Frame => "debug-step-frame",
        };
        self.run_command(command, None, motherboard)?;
        Ok(CommandAck::new(self.cmd_seq))
    }

    /// `GET /api/ping`.
    fn ping(&self, motherboard: &Motherboard) -> Ping {
        Ping {
            ok: true,
            emu: self.emu(motherboard),
            frontend: "bemu".to_owned(),
            version: env!("CARGO_PKG_VERSION").to_owned(),
            features: FEATURES.iter().map(|f| (*f).to_owned()).collect(),
        }
    }

    fn write_ram(&mut self, request: &ApiRequest, motherboard: &mut Motherboard) -> ApiResult {
        let write: WriteRam = body_as(request)?;
        if write.at.is_some() {
            return self.write_at(&write, motherboard);
        }
        if write.paging.is_some() {
            return Err(ApiError::field("paging", "a paging is for a CPU address: give it in \"at\""));
        }
        let addr = ranged("addr", write.addr, 0, 0xffff)?;
        let bank_count = motherboard.physical_bank_count() as i64;
        let bank = ranged("bank", write.bank, 0, bank_count - 1)?.unwrap_or(0) as usize;
        let data = match &write.data {
            None => Vec::new(),
            Some(text) => parse_hex(text)
                .ok_or_else(|| ApiError::field("data", "field \"data\" must be a hex string"))?,
        };
        let exec = write.exec.unwrap_or(false);
        let entry = ranged("entry", write.entry, 0, 0xffff)?;
        if data.is_empty() && !exec {
            return Err(ApiError::new(
                "nothing to do: no \"data\" to write and no \"exec\"",
            ));
        }
        let addr = match (addr, data.is_empty()) {
            (Some(addr), _) => addr as usize,
            (None, true) => 0,
            (None, false) => {
                return Err(ApiError::field(
                    "addr",
                    "missing field \"addr\": where to write \"data\"",
                ))
            }
        };
        for (i, &byte) in data.iter().enumerate() {
            // An offset past 0x3FFF carries into the next banks.
            let linear = bank * 0x4000 + addr + i;
            if !motherboard.write_bank_byte(
                (linear / 0x4000) as u16,
                (linear % 0x4000) as u16,
                byte,
            ) {
                return Err(ApiError::field(
                    "data",
                    format!(
                        "the write runs past the last RAM bank (B{:02X})",
                        bank_count - 1
                    ),
                ));
            }
        }
        if exec {
            let target = entry.unwrap_or(addr as i64) as u16;
            motherboard.cpu_mut().reg16_mut(Reg16::Pc).set(target);
        }
        self.ram_seq += 1;
        Ok(reply(&MemoryAck {
            ok: true,
            seq: self.ram_seq,
            cmd_seq: self.command(),
        }))
    }

    /// `POST /api/ram` with `at`: a CPU address (the RAM a write there reaches, through
    /// `paging`) or an offset in a RAM bank; a ROM, a cartridge page, the registers refused.
    fn write_at(&mut self, write: &WriteRam, motherboard: &mut Motherboard) -> ApiResult {
        if write.addr.is_some() || write.bank.is_some() {
            return Err(ApiError::field("at", "\"at\" replaces addr and bank: give one or the other"));
        }
        let at = write.at.expect("write_at is for an \"at\"");
        let data = match &write.data {
            None => Vec::new(),
            Some(text) => parse_hex(text)
                .ok_or_else(|| ApiError::field("data", "field \"data\" must be a hex string"))?,
        };
        let exec = write.exec.unwrap_or(false);
        let entry = ranged("entry", write.entry, 0, 0xffff)?;
        if data.is_empty() && !exec {
            return Err(ApiError::new("nothing to do: no \"data\" to write and no \"exec\""));
        }
        // where each byte goes: a RAM bank and an offset in it
        let places: Vec<(u16, u16)> = match at {
            Location::Cpu(address) => {
                let through = bemu_debug::paging::Paging::from_api(&write.paging.unwrap_or_default(), motherboard);
                (0..data.len())
                    .map(|i| through.write_location(motherboard, address.wrapping_add(i as u16)))
                    .collect()
            }
            Location::In { space: Space::Ram(bank), offset } => {
                if write.paging.is_some() {
                    return Err(ApiError::field("paging", "a paging is for a CPU address, not a RAM bank"));
                }
                let start = u32::from(bank) * 0x4000 + offset;
                (0..data.len() as u32)
                    .map(|i| (((start + i) / 0x4000) as u16, ((start + i) % 0x4000) as u16))
                    .collect()
            }
            Location::In { space, .. } => {
                return Err(ApiError::field(
                    "at",
                    format!("{} is not written: a ROM, a cartridge page or the ASIC's registers", space.name()),
                ))
            }
        };
        for (&(bank, offset), &byte) in places.iter().zip(&data) {
            if !motherboard.write_bank_byte(bank, offset, byte) {
                return Err(ApiError::field(
                    "data",
                    format!(
                        "the write runs past the last RAM bank (B{:02X})",
                        motherboard.physical_bank_count() - 1
                    ),
                ));
            }
        }
        if exec {
            let target = match (entry, at) {
                (Some(entry), _) => entry as u16,
                (None, Location::Cpu(address)) => address,
                (None, _) => {
                    return Err(ApiError::field("entry", "exec at a RAM bank's offset needs the \"entry\" PC"))
                }
            };
            motherboard.cpu_mut().reg16_mut(Reg16::Pc).set(target);
        }
        self.ram_seq += 1;
        Ok(reply(&MemoryAck {
            ok: true,
            seq: self.ram_seq,
            cmd_seq: self.command(),
        }))
    }

    fn exec(&mut self, request: &ApiRequest, motherboard: &mut Motherboard) -> ApiResult {
        let set: SetPc = body_as(request)?;
        let addr = ranged("addr", set.addr, 0, 0xffff)?
            .ok_or_else(|| ApiError::field("addr", "missing field \"addr\": the new PC"))?;
        self.run_command("debug-set-pc", Some(CommandArg::Number(addr)), motherboard)?;
        self.ram_seq += 1;
        Ok(reply(&MemoryAck {
            ok: true,
            seq: self.ram_seq,
            cmd_seq: self.command(),
        }))
    }

    fn config(&mut self, request: &ApiRequest, motherboard: &mut Motherboard) -> ApiResult {
        let set: SetConfig = body_as(request)?;
        let soft = set.do_soft_reset.unwrap_or(false);
        let hard = set.do_hard_reset.unwrap_or(false);
        let history_size = ranged("history_size", set.history_size, 1, 100_000)?;
        if set.paused.is_none() && !soft && !hard && history_size.is_none() {
            return Err(ApiError::new(
                "no recognised field: supported are paused, do_soft_reset, do_hard_reset, history_size"
            ));
        }
        // The same commands as the menus.
        if let Some(size) = history_size {
            // Resizing empties the history, as in AMSpiriT.
            self.run_command("history-set-size", Some(CommandArg::Number(size)), motherboard)?;
        }
        if soft || hard {
            // Soft: the reset button (RAM kept). Hard: power off and on.
            let reset = if hard {
                "machine-reset-hard"
            } else {
                "machine-reset-soft"
            };
            self.run_command(reset, None, motherboard)?;
        }
        if let Some(paused) = set.paused {
            let id = if paused { "debug-pause" } else { "debug-run" };
            self.run_command(id, None, motherboard)?;
        }
        Ok(reply(&CommandAck::new(self.command())))
    }

    /// `GET /api/config`.
    fn get_config(&self, motherboard: &Motherboard) -> Config {
        Config {
            crtc_type: motherboard.crtc_type().number(),
            paused: self.paused,
            history_size: self.history_size as u64,
        }
    }

    /// `POST /api/z80_bp`: CPU addresses are resolved against the live
    /// mapping, `Bnn:hhhh` (hex 16K bank, hex offset carrying into the next
    /// banks) and the deprecated `Cnn:hhhh` (decimal bank) name a RAM byte.
    fn set_breakpoints(&mut self, request: &ApiRequest, motherboard: &Motherboard) -> ApiResult {
        let query: ExecBreakpointsQuery = query_as(request)?;
        let (breakpoints, resolved, warnings) = self.parse_exec_breakpoints(request, motherboard)?;
        if flag(query.add, false) {
            self.exec_breakpoints.extend(breakpoints);
        } else {
            self.exec_breakpoints = breakpoints;
        }
        Ok(reply(&ExecBreakpointsSet {
            ok: true,
            cmd_seq: self.command(),
            resolved,
            warnings: (!warnings.is_empty()).then_some(warnings),
        }))
    }

    /// `DELETE /api/z80_bp`: the breakpoints listed in the body (as `POST` takes them) removed,
    /// the others kept; an empty body removes them all.
    fn remove_exec_breakpoints(&mut self, request: &ApiRequest, motherboard: &Motherboard) -> ApiResult {
        let (breakpoints, resolved, warnings) = self.parse_exec_breakpoints(request, motherboard)?;
        if request.text().trim().is_empty() {
            self.exec_breakpoints.clear();
        } else {
            self.exec_breakpoints.retain(|location| !breakpoints.contains(location));
        }
        Ok(reply(&ExecBreakpointsRemoved {
            ok: true,
            cmd_seq: self.command(),
            removed: resolved,
            warnings: (!warnings.is_empty()).then_some(warnings),
        }))
    }

    /// `POST /api/run_to`: run to `addr` (a CPU address or a symbol), or to the beam at `line`
    /// and `nop`, once, then pause (a z80_bp event, reason run_to or run_to_beam).
    fn run_to_request(&mut self, request: &ApiRequest, motherboard: &mut Motherboard) -> ApiResult {
        let run_to: RunTo = body_as(request)?;
        if let Some(AddressOrSymbol(text)) = run_to.addr {
            self.run_command("debug-run-to-address", Some(CommandArg::Text(text)), motherboard)?;
            return Ok(reply(&CommandAck::new(self.cmd_seq)));
        }
        let line = ranged("line", run_to.line, 0, 0xffff)?;
        let nop = ranged("nop", run_to.nop, 0, NOPS_PER_LINE as i64 - 1)?;
        match line {
            Some(line) => {
                self.run_to_beam(line as usize, nop.unwrap_or(0) as usize);
                Ok(reply(&CommandAck::new(self.cmd_seq)))
            }
            None => Err(ApiError::new("expected addr, or line (and nop)")),
        }
    }

    /// The breakpoint list of `/api/z80_bp`'s body, resolved.
    #[allow(clippy::type_complexity)]
    fn parse_exec_breakpoints(
        &self,
        request: &ApiRequest,
        motherboard: &Motherboard,
    ) -> Result<(HashSet<PhysicalAddress>, Vec<ResolvedBreakpoint>, Vec<String>), ApiError> {
        let mut breakpoints = HashSet::new();
        let mut resolved = Vec::new();
        let mut warnings = Vec::new();
        let text = request.text();
        for entry in text.split(',').map(str::trim).filter(|e| !e.is_empty()) {
            let location = match entry.split_once(':') {
                Some((bank, offset)) if bank.starts_with(['B', 'b', 'C', 'c']) => {
                    let decimal = bank.starts_with(['C', 'c']);
                    if decimal {
                        warnings.push(format!(
                            "{entry}: the Cnn: form is deprecated, use Bnn: (hex bank)"
                        ));
                    }
                    let bank = bemu_base::numbers::parse_in(&bank[1..], if decimal { 10 } else { 16 });
                    let offset = bemu_base::numbers::parse_in(offset, 16);
                    let (Some(bank), Some(offset)) = (bank, offset) else {
                        return Err(ApiError::new(format!(
                            "{entry}: expected Bnn:hhhh (hex bank, hex offset)"
                        )));
                    };
                    let linear = bank as u64 * 0x4000 + offset as u64;
                    let bank = linear / 0x4000;
                    if bank >= motherboard.physical_bank_count() as u64 {
                        return Err(ApiError::new(format!(
                            "{entry}: no such RAM bank (B00-B{:02X} exist)",
                            motherboard.physical_bank_count() - 1
                        )));
                    }
                    PhysicalAddress::Ram {
                        bank: bank as u16,
                        offset: (linear % 0x4000) as u16,
                    }
                }
                _ => {
                    let address = parse_int(entry)
                        .filter(|v| (0..=0xffff).contains(v))
                        .map(|v| v as u16)
                        .or_else(|| self.symbols.resolve(entry))
                        .ok_or_else(|| {
                            ApiError::new(format!(
                                "{entry}: expected a CPU address (decimal or 0x hex, 0-65535), a symbol (label, label+n) or Bnn:hhhh"
                            ))
                        })?;
                    motherboard.physical_address(address)
                }
            };
            resolved.push(ResolvedBreakpoint {
                entry: entry.to_owned(),
                location: location_name(location),
            });
            breakpoints.insert(location);
        }
        Ok((breakpoints, resolved, warnings))
    }

    /// `GET /api/breakpoints` (extension).
    /// The index of the memory / I/O breakpoint named `name`, if there is one.
    pub fn advanced_named(&self, name: &str) -> Option<usize> {
        self.advanced
            .iter()
            .position(|b| b.name.as_deref() == Some(name))
    }

    fn list_breakpoints(&self) -> Breakpoints {
        let mut exec: Vec<String> = self
            .exec_breakpoints
            .iter()
            .map(|l| location_name(*l))
            .collect();
        exec.sort();
        Breakpoints {
            z80_bp: exec,
            advanced: self
                .advanced
                .iter()
                .enumerate()
                .filter_map(|(index, b)| breakpoint_typed(index, b))
                .collect(),
        }
    }

    /// `POST /api/breakpoints` (extension): one advanced breakpoint, as a
    /// JSON object (`kind` exec|mem|io, `access` r|w|rw, `run` stop|watch,
    /// `addr`, `mask`, `size`, `value`, `valmask`, `name`) or as the text of
    /// a REMU `acebreak` entry in `remu`.
    fn add_breakpoint(&mut self, request: &ApiRequest, motherboard: &mut Motherboard) -> ApiResult {
        let new: NewBreakpoint = body_as(request)?;
        let brk = match &new.remu {
            Some(text) => AdvancedBreakpoint::parse_remu_with(text, &self.counters)
                .map_err(|e| ApiError::field("remu", e))?,
            None => breakpoint_of(&new, &mut self.counters)?,
        };
        self.advanced.push(brk);
        self.watch_what_is_needed(motherboard);
        Ok(reply(&BreakpointAdded {
            ok: true,
            index: self.advanced.len() as u64 - 1,
            cmd_seq: self.command(),
        }))
    }

    /// `DELETE /api/breakpoints[?index=N]` (extension): one, or all.
    fn remove_breakpoints(
        &mut self,
        request: &ApiRequest,
        motherboard: &mut Motherboard,
    ) -> ApiResult {
        refuse_empty(request, "index", "the breakpoint to remove (none: all)")?;
        let query: RemoveBreakpoint = query_as(request)?;
        match query.index {
            Some(index) => {
                let index = index
                    .within(0, self.advanced.len() as i64 - 1)
                    .ok_or_else(|| {
                        ApiError::field(
                            "index",
                            "parameter \"index\" must name an existing breakpoint",
                        )
                    })?;
                self.advanced.remove(index as usize);
            }
            None => self.advanced.clear(),
        }
        self.watch_what_is_needed(motherboard);
        Ok(reply(&CommandAck::new(self.command())))
    }

    /// Breakpoints read from elsewhere (e.g. a snapshot's chunks).
    pub fn add_advanced_breakpoint(
        &mut self,
        brk: AdvancedBreakpoint,
        motherboard: &mut Motherboard,
    ) {
        self.advanced.push(brk);
        self.watch_what_is_needed(motherboard);
    }

    /// The source lines of the program in memory (none: it is not known); another `Arc`, another
    /// program.
    pub fn source_lines(&self) -> &std::sync::Arc<bemu_base::source_lines::SourceLines> {
        &self.source_lines
    }

    pub fn set_source_lines(&mut self, lines: bemu_base::source_lines::SourceLines) {
        self.source_lines = lines.into();
    }

    /// Names for addresses (a snapshot's labels, symbol files), added to those known.
    pub fn add_symbols(&mut self, symbols: &bemu_base::symbols::SymbolTable) {
        self.symbols.extend(symbols);
    }

    /// `GET /api/symbols` (extension): `[{name, address}]`, by address.
    fn list_symbols(&self) -> Vec<Symbol> {
        self.symbols
            .iter()
            .map(|(name, address)| Symbol {
                name: name.to_string(),
                address,
            })
            .collect()
    }

    /// Whether an execution breakpoint is on the CPU address `address` (as mapped now).
    pub fn has_exec_breakpoint(&self, address: u16, motherboard: &Motherboard) -> bool {
        self.exec_breakpoints
            .contains(&motherboard.physical_address(address))
    }

    /// Remove the execution breakpoint on the CPU address `address` (as mapped now): whether
    /// there was one.
    pub fn remove_exec_breakpoint(&mut self, address: u16, motherboard: &Motherboard) -> bool {
        self.exec_breakpoints
            .remove(&motherboard.physical_address(address))
    }

    /// The execution breakpoints, as CPU addresses where they are mapped now (the others,
    /// in a bank or a ROM not paged in, are left out).
    pub fn exec_breakpoints_mapped(&self, motherboard: &Motherboard) -> Vec<u16> {
        let offset = |location: &PhysicalAddress| match *location {
            PhysicalAddress::Ram { offset, .. }
            | PhysicalAddress::LowerRom { offset }
            | PhysicalAddress::UpperRom { offset, .. } => offset,
        };
        let mut found: Vec<u16> = self
            .exec_breakpoints
            .iter()
            .flat_map(|location| {
                // where in the CPU's 64K the location is paged now: one of the 4 regions
                (0..4u16)
                    .map(move |region| region * 0x4000 + offset(location))
                    .filter(|&address| motherboard.physical_address(address) == *location)
            })
            .collect();
        found.sort_unstable();
        found.dedup();
        found
    }

    /// How many execution breakpoints there are, mapped or not.
    pub fn exec_breakpoint_count(&self) -> usize {
        self.exec_breakpoints.len()
    }

    /// An execution breakpoint on a CPU address, resolved now.
    pub fn add_exec_breakpoint(&mut self, address: u16, motherboard: &Motherboard) {
        self.exec_breakpoints
            .insert(motherboard.physical_address(address));
    }

    /// `GET /api/history[?n=N]`: oldest first.
    fn history_list(&self, request: &ApiRequest, motherboard: &Motherboard) -> ApiResult {
        let query: HistoryQuery = query_as(request)?;
        let n = ranged("n", query.n, 1, 100_000)?.map_or(self.history.len(), |n| n as usize);
        let hex = |bytes: [u8; 4]| bytes.iter().map(|b| format!("{b:02X}")).collect::<String>();
        let entries: Vec<HistoryEntry> = self
            .history
            .iter()
            .skip(self.history.len().saturating_sub(n))
            .map(|&(pc, bytes)| HistoryEntry {
                pc,
                hex: hex(bytes),
                current_hex: hex(instruction_bytes(motherboard, pc)),
                label: self.symbols.describe(pc),
            })
            .collect();
        Ok(reply(&entries))
    }

    /// `GET /api/screenshot[?crop=][&live=][&full=]`, as AMSpiriT:
    /// - `crop=1` (default) the visible area (768x272), `crop=0` the whole
    ///   frame (1024x350, sync and borders included, the beam's coordinates);
    /// - `live=1` (default while paused) the frame being drawn, `live=0` the
    ///   last complete one;
    /// - `full=1` (default) the frame alone (black where the beam has not
    ///   been), `full=0` the frame being drawn over the previous one.
    ///
    /// `crop=0` and `live=1` need the monitor (the emulator's loop, not a
    /// bare `handle`).
    fn screenshot(&self, request: &ApiRequest, monitor: Option<&dyn AnyMonitor>) -> ApiResult {
        let query: ScreenshotQuery = query_as(request)?;
        // (the raster as it is, a row a line: AMSpiriT's picture, which its clients place the beam in)
        self.screenshot_of(flag(query.crop, true), flag(query.live, self.paused), flag(query.full, true), false, monitor)
    }

    /// The picture of `GET /api/screenshot`. `shaped`: each line of the raster twice, for the
    /// picture to have the shape a monitor gives it (a pixel of the raster is half as wide as a
    /// line is high); the headers still tell of the raster, its lines counted once.
    fn screenshot_of(&self, crop: bool, live: bool, alone: bool, shaped: bool, monitor: Option<&dyn AnyMonitor>) -> ApiResult {
        let no_frame = || {
            Ok(ApiResponse::json(
                503,
                json!({ "error": "no frame available" }),
            ))
        };

        let settled = if crop {
            self.last_frame.as_ref()
        } else {
            monitor.and_then(|monitor| monitor.full_frame())
        };
        let drawing = match (live, monitor) {
            (true, Some(monitor)) if crop => Some(monitor.image_in_progress()),
            (true, Some(monitor)) => monitor.full_frame_in_progress(),
            _ => None,
        };
        if !crop && monitor.and_then(|monitor| monitor.full_frame_in_progress()).is_none() {
            return Ok(ApiResponse::json(
                503,
                json!({ "error": "whole frames are not kept here (crop=0 needs the emulator's monitor)" }),
            ));
        }
        // Where the beam is in the returned picture: what is drawn so far.
        let (origin_x, origin_y) = match (crop, self.beam) {
            (true, Some(beam)) => (beam.crop_x, beam.crop_y as isize),
            _ => (0, 0),
        };
        let image = match drawing {
            Some(drawing) if alone || settled.is_none() => drawing.clone(),
            Some(drawing) => {
                let beam = self.beam.unwrap_or_default();
                composite(
                    drawing,
                    settled.unwrap(),
                    beam.line as isize - origin_y,
                    beam.x as isize - origin_x,
                )
            }
            None => match settled {
                Some(settled) => settled.clone(),
                None => return no_frame(),
            },
        };

        let mut png = std::io::Cursor::new(Vec::new());
        let (width, height) = image.dimensions();
        let image = if shaped { lines_twice(&image) } else { image };
        image::DynamicImage::ImageRgb8(image)
            .write_to(&mut png, image::ImageOutputFormat::Png)
            .map_err(|e| ApiError::new(format!("PNG encoding failed: {e}")))?;
        let mut headers = vec![
            ("X-Crop-W", width.to_string()),
            ("X-Crop-H", height.to_string()),
            ("X-Crop-X", origin_x.to_string()),
            ("X-Crop-Y", origin_y.to_string()),
        ];
        if let Some(beam) = self.beam {
            headers.push(("X-Beam-X", beam.x.to_string()));
            headers.push(("X-Beam-Y", beam.line.to_string()));
        }
        Ok(ApiResponse {
            status: 200,
            content_type: "image/png",
            body: png.into_inner(),
            headers: headers
                .into_iter()
                .map(|(name, value)| (name.to_owned(), value))
                .collect(),
        })
    }

    /// `POST /api/media?name=&drive=&crtc=`: the raw file as the body. A
    /// snapshot or a disc image is recognised by its content, a binary by
    /// its name (`.bin`/`.amsdos`): with an AMSDOS header it loads at the
    /// header's address, headerless it needs `name@LOAD[@ENTRY].bin` (hex).
    /// The CPU jumps only to an `@ENTRY` given in the name; the reply gives
    /// the header's entry otherwise. A snapshot's breakpoints and symbols are set.
    /// `crtc` is accepted for compatibility: the CRTC is always kept.
    fn media(&mut self, request: &ApiRequest, motherboard: &mut Motherboard) -> ApiResult {
        let bytes = &request.body;
        if bytes.is_empty() {
            return Err(ApiError::new(
                "empty body: expected the raw media file bytes",
            ));
        }
        let query: MediaQuery = query_as(request)?;
        let name = query.name.as_deref().unwrap_or("");
        let drive = match ranged("drive", query.drive, 0, 1)? {
            None | Some(0) => bemu_chips::fdc::FdcDrive::A,
            _ => bemu_chips::fdc::FdcDrive::B,
        };
        let lower_name = name.to_ascii_lowercase();
        let mut loaded = MediaLoaded {
            ok: true,
            ..MediaLoaded::default()
        };
        if bytes.starts_with(b"MV - SNA") {
            let breakpoints =
                bemu_snapshot::snapshot::load_sna_bytes(motherboard, bytes).map_err(ApiError::new)?;
            for brk in &breakpoints.exec {
                self.add_exec_breakpoint(brk.address, motherboard);
            }
            for brk in &breakpoints.advanced {
                self.add_advanced_breakpoint(brk.clone(), motherboard);
            }
            self.add_symbols(&breakpoints.symbols);
            loaded.media = "sna".to_owned();
            loaded.breakpoints = Some(breakpoints.len() as u64);
            loaded.symbols = Some(breakpoints.symbols.len() as u64);
            if !breakpoints.ignored.is_empty() {
                loaded.warnings = Some(breakpoints.ignored.iter().map(ToString::to_string).collect());
            }
        } else if matches!(bytes.get(8..12), Some(b"AMS!" | b"CXME"))
            || {
                // (its name, or its entry's in an archive)
                let (file, entry) = bemu_media::disc_image::split_disc_spec(name);
                [Some(file), entry]
                    .into_iter()
                    .flatten()
                    .any(|name| bemu_media::card_folder::has_extension(name, &["cpr", "xpr"]))
            }
        {
            // a CPC+ cartridge (a .cpr or an .xpr, recognised by its RIFF header, or named by ?name=; a zip
            // holding one by `games.zip#game.cpr`): the machine restarts to boot it
            // (the same rule as the `cartridge-insert` command of the menus)
            if !motherboard.model().is_plus() {
                return Err(ApiError::new("a cartridge goes in a CPC+"));
            }
            let (file, entry) = bemu_media::disc_image::split_disc_spec(name);
            let cartridge = bemu_chips::asic::Cartridge::from_bytes(bytes, file, entry)
                .map_err(ApiError::new)?;
            // its labels and breakpoints (REMU, BRKC... chunks), as a snapshot's
            let breakpoints = bemu_snapshot::snapshot::breakpoints_of_cartridge(&cartridge);
            motherboard.insert_cartridge(Some(cartridge));
            motherboard.restart();
            for brk in &breakpoints.exec {
                self.add_exec_breakpoint(brk.address, motherboard);
            }
            for brk in &breakpoints.advanced {
                self.add_advanced_breakpoint(brk.clone(), motherboard);
            }
            self.add_symbols(&breakpoints.symbols);
            loaded.media = "cpr".to_owned();
            loaded.breakpoints = Some(breakpoints.len() as u64);
            loaded.symbols = Some(breakpoints.symbols.len() as u64);
            if !breakpoints.ignored.is_empty() {
                loaded.warnings = Some(breakpoints.ignored.iter().map(ToString::to_string).collect());
            }
        } else if bytes.starts_with(b"MV - CPC")
            || bytes.starts_with(b"EXTENDED CPC DSK")
            || bytes.starts_with(b"HXCPICFE")
            || bytes.starts_with(b"HXCHFEV3")
            || (bemu_media::disc_image::is_archive(bytes)
                && [".zip", ".7z", ".rar", ".gz", ".tgz"].iter().any(|ext| {
                    bemu_media::disc_image::split_disc_spec(name)
                        .0
                        .to_ascii_lowercase()
                        .ends_with(ext)
                }))
        {
            // a DSK, an HFE, or a zip archive holding one (`name` may be `games.zip#side b.dsk`)
            let (file, entry) = bemu_media::disc_image::split_disc_spec(name);
            let image =
                bemu_media::disc_image::load_disc_bytes(bytes, file, entry).map_err(ApiError::new)?;
            motherboard.insert_disc(drive, Some(image));
            loaded.media = "dsk".to_owned();
        } else if bemu_media::tape::Tape::is_tape(bytes) {
            let tape = bemu_media::tape::Tape::from_bytes(bytes).map_err(ApiError::new)?;
            if !tape.notes.is_empty() {
                loaded.warnings = Some(tape.notes.iter().map(ToString::to_string).collect());
            }
            motherboard.insert_tape(Some(tape));
            loaded.media = "cdt".to_owned();
        } else if lower_name.ends_with(".bin") || lower_name.ends_with(".amsdos") {
            let binary = parse_binary(name, bytes).map_err(|e| ApiError::field("name", e))?;
            motherboard.write_buffer(binary.load, binary.data);
            if let Some(entry) = binary.jump {
                motherboard.cpu_mut().reg16_mut(Reg16::Pc).set(entry);
            }
            loaded.media = "bin".to_owned();
            loaded.load = Some(binary.load);
            loaded.len = Some(binary.data.len() as u64);
            loaded.entry = binary.entry;
        } else {
            return Err(ApiError::new(
                "unsupported media: a .sna, .dsk, .cdt, .wav, .voc, .cpr or .xpr (recognised by its content), or a .bin/.amsdos named by ?name="
            ));
        }
        loaded.cmd_seq = self.command();
        Ok(reply(&loaded))
    }

    /// `POST /api/autorun`: what `--autorun` does, for a machine already up -
    /// the disc in drive A (its menu or loader, else its biggest file), else the
    /// tape, started as a user would once the machine is powered off and on.
    fn autorun_request(&mut self, motherboard: &mut Motherboard) -> ApiResult {
        let text = match motherboard.fdc().image(bemu_chips::fdc::FdcDrive::A) {
            Some(disc) => bemu_basic::autorun::disc_command_on(disc, motherboard)
                .ok_or_else(|| ApiError::new("nothing to run on the disc in drive A"))?,
            None if motherboard.tape_deck().is_some() => {
                bemu_basic::autorun::tape_command(motherboard.has_disc_interface())
            }
            None => {
                return Err(ApiError::new(
                    "nothing to run: no disc in drive A, nor a tape in the deck",
                ))
            }
        };
        self.autorun(motherboard, &text);
        Ok(reply(&AutorunStarted {
            ok: true,
            cmd_seq: self.command(),
            typed: text,
        }))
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

/// AMSpiriT's `beam` object: the beam in the video buffer (1024 ticks by
/// 350 lines) and the visible area, plus the position in NOPs.
fn beam_json(beam: Beam) -> Value {
    to_json(&beam.state(false))
}



fn basic_state(motherboard: &Motherboard) -> Value {
    to_json(&basic_state_typed(motherboard))
}

fn basic_state_typed(motherboard: &Motherboard) -> api::BasicState {
    let state = basic_program::state(motherboard);
    let rom = basic_program::BasicRom::of(motherboard.model());
    api::BasicState {
        basic_ver: rom.version,
        prog_start: state.prog_start,
        txttop: state.txttop,
        vartop: state.vartop,
        arrend: state.arrend,
        prog_size: state.txttop.wrapping_sub(state.prog_start),
        var_size: state.vartop.wrapping_sub(state.txttop),
        chain_heads_addr: rom.variable_chain_heads,
        cur_linenum: state.line.unwrap_or(0xffff),
        stmt_addr: state.stmt_addr,
    }
}

/// `GET /api/basic_program`.
fn basic_program_info(motherboard: &Motherboard) -> ApiResult {
    let lines = basic_program::listing(motherboard).unwrap_or_default();
    Ok(reply(&bemu_basic::basic_info::program_info(motherboard, &lines)))
}

/// `GET /api/basic_vars`.
fn basic_vars(request: &ApiRequest, motherboard: &Motherboard) -> ApiResult {
    let query: BasicVarsQuery = query_as(request)?;
    let limit = ranged("limit", query.limit, 0, 1 << 16)?.unwrap_or(1000) as usize;
    Ok(reply(&bemu_basic::basic_vars::all(motherboard, limit)))
}

fn basic_listing(motherboard: &Motherboard) -> ApiResult {
    let lines = basic_program::listing(motherboard)
        .map_err(|e| ApiError::new(format!("cannot decode the program: {e}")))?;
    Ok(reply(&BasicListing {
        lines: lines
            .iter()
            .map(|line| BasicLine {
                addr: line.addr,
                num: line.number,
                hidden: line.hidden.map(|h| match h {
                    basic_program::Hidden::Length => BasicHiddenBy::Length,
                    basic_program::Hidden::LineZero => BasicHiddenBy::LineZero,
                }),
                stmts: line
                    .statements
                    .iter()
                    .map(|s| BasicStatement {
                        addr: s.addr,
                        end: s.end,
                        colon: s.colon,
                        text: s.text.clone(),
                        vars: s.vars.clone(),
                    })
                    .collect(),
            })
            .collect(),
    }))
}

/// The visible picture (what `GET /api/screenshot` returns).
const SCREENSHOT_SIZE: (usize, usize) = (768, 272);

/// The frame being drawn over the previous one: `drawing` where the beam
/// has been (the rows before `row`, and `row` up to `column`), `previous`
/// elsewhere.
fn composite(
    drawing: &image::RgbImage,
    previous: &image::RgbImage,
    row: isize,
    column: isize,
) -> image::RgbImage {
    let mut out = previous.clone();
    if out.dimensions() != drawing.dimensions() {
        return drawing.clone();
    }
    for (x, y, pixel) in drawing.enumerate_pixels() {
        let (x, y) = (x as isize, y as isize);
        if y < row || (y == row && x < column) {
            out.put_pixel(x as u32, y as u32, *pixel);
        }
    }
    out
}

/// `0xRRGGBB` of a GA colour.
fn rgb(levels: bemu_chips::ga::RgbLevels) -> u32 {
    let to_u8 = |v: f32| (v * 255.0 / 100.0).round().clamp(0.0, 255.0) as u32;
    to_u8(levels.r()) << 16 | to_u8(levels.g()) << 8 | to_u8(levels.b())
}

fn ga(motherboard: &Motherboard) -> Value {
    to_json(&ga_state(motherboard))
}

fn ga_state(motherboard: &Motherboard) -> GateArray {
    let palette = motherboard.ga_inks();
    let mmr = motherboard.mmr();
    let (lower_rom, upper_rom) = motherboard.ga_roms_paged();
    GateArray {
        mode: motherboard.ga_mode(),
        pen: motherboard.ga_selected_pen(),
        // The hardware colour numbers (0x40 | n is the INKR write).
        border_idx: palette[16].hardware_number(),
        border_rgb: rgb(palette[16].into()),
        ink_idx: palette[..16].iter().map(|ink| ink.hardware_number()).collect(),
        ink_rgb: palette[..16].iter().map(|&ink| rgb(ink.into())).collect(),
        rmr: motherboard.ga_rmr(),
        ram_mode: mmr & 7,
        ram_page: (mmr >> 3) & 7,
        // Extension: firmware ink numbers, ROM enables, interrupt counter.
        ink_firmware: palette.iter().map(|ink| ink.number()).collect(),
        lower_rom,
        upper_rom,
        r52: motherboard.ga_r52(),
    }
}

fn psg(motherboard: &Motherboard) -> Value {
    to_json(&psg_state(motherboard))
}

fn psg_state(motherboard: &Motherboard) -> Psg {
    bemu_core::state::psg(motherboard)
}

fn fdc(motherboard: &Motherboard) -> Value {
    to_json(&fdc_state(motherboard))
}

fn fdc_state(motherboard: &Motherboard) -> Fdc {
    bemu_core::state::fdc(motherboard)
}

/// `GET /api/asic`: a CPC+'s ASIC (`null` on a CPC).
fn asic(motherboard: &Motherboard) -> Value {
    to_json(&bemu_core::state::asic(motherboard))
}

/// `POST /api/drive?drive=0|1[&kind=3|3.5][&flip=1]`: make a drive a 3" or a 3.5" one, turn the
/// disc of a 3" drive over. Replies with the FDC state.
impl DebugServer {
    /// `POST /api/drive`, through the commands of File > Drive A / B.
    fn drive_command(
        &mut self,
        request: &ApiRequest,
        motherboard: &mut Motherboard,
    ) -> Result<ApiResponse, ApiError> {
        use bemu_chips::fdc::DriveKind;
        let command: DriveCommand = query_as(request)?;
        let drive = match ranged("drive", command.drive, 0, 1)? {
            None | Some(0) => "drive-a",
            _ => "drive-b",
        };
        if let Some(kind) = command.kind {
            let kind: DriveKind = kind
                .parse()
                .map_err(|e: String| ApiError::field("kind", e))?;
            let id = match kind {
                DriveKind::ThreeInch => format!("{drive}-original"),
                DriveKind::ThreeAndHalfInch => format!("{drive}-pc"),
                DriveKind::Gotek => format!("{drive}-gotek"),
            };
            self.run_command(&id, None, motherboard)?;
        }
        if flag(command.flip, false)
            && self
                .run_command(&format!("{drive}-flip-disc"), None, motherboard)
                .is_err()
        {
            return Err(ApiError::field(
                "flip",
                "only the disc of a 3\" drive with a disc in it can be turned over",
            ));
        }
        Ok(reply(&fdc_state(motherboard)))
    }

    /// Run the command `id` of the menus (see [`CommandRunner`]): the API and the menus do
    /// the same thing the same way.
    fn run_command(
        &mut self,
        id: &str,
        arg: Option<CommandArg>,
        motherboard: &mut Motherboard,
    ) -> Result<(), ApiError> {
        self.run_command_told(id, arg, motherboard).map(|_| ())
    }

    /// The same, with what the command said. One the debugger cannot run (a host's: its speed,
    /// its sound, its recorders) is handed to the host when it takes it: run at its next turn.
    fn run_command_told(
        &mut self,
        id: &str,
        arg: Option<CommandArg>,
        motherboard: &mut Motherboard,
    ) -> Result<CommandRan, ApiError> {
        let Some(runner) = self.commands else {
            return Err(ApiError::new(format!("{id}: the commands of the menus are not available")));
        };
        if id == "exit" && self.in_tool_call() {
            return Err(ApiError::new("exit: not through this tool (the emulator is its user's to close)"));
        }
        match runner(self, motherboard, id, arg.clone()) {
            Ok(message) => Ok(CommandRan { id: id.to_owned(), message, handed: false }),
            Err(CommandFailure::Host) if self.hand_to_host(id, arg) => {
                Ok(CommandRan { id: id.to_owned(), message: None, handed: true })
            }
            Err(CommandFailure::Host) => Err(ApiError::new("not available here")),
            Err(CommandFailure::Failed(why)) => Err(ApiError::new(why)),
        }
    }

    /// `GET` (the form read) or `POST` (some of its fields set, together) `/api/machine` and
    /// `/api/expansions`.
    fn form_request(&mut self, name: &str, request: &ApiRequest, motherboard: &mut Motherboard) -> ApiResult {
        let Some(forms) = self.forms else {
            return Err(ApiError::new("the commands of the menus are not available"));
        };
        // (not `body_as`: the fields are the form's, known where it is made)
        let set = if request.method == "POST" { Some(parse_body(&request.text())?) } else { None };
        match forms(self, motherboard, name, set.as_ref()) {
            Ok(form) => Ok(reply(&form)),
            Err(FormRefusal { field: Some(field), error }) => Err(ApiError::field(&field, error)),
            Err(FormRefusal { field: None, error }) => Err(ApiError::new(error)),
        }
    }

    /// `GET /api/command[?q=]`: the commands of the menus, the ones that hold `q`.
    fn command_list(&self, request: &ApiRequest) -> ApiResult {
        let query: CommandQuery = query_as(request)?;
        let Some(lister) = self.command_list else {
            return Err(ApiError::new("the commands of the menus are not available"));
        };
        let words: Vec<String> = query.q.unwrap_or_default().split_whitespace().map(str::to_lowercase).collect();
        let commands = lister()
            .into_iter()
            .filter(|command| {
                let text = format!("{} {} {}", command.id, command.menu.join(" "), command.aim).to_lowercase();
                words.iter().all(|word| text.contains(word))
            })
            .collect();
        Ok(reply(&CommandList { commands, host: self.host_takes.is_some(), notes: self.record_notes.iter().cloned().collect() }))
    }

    /// `POST /api/command`: one command, or several in order; the first that fails ends them.
    fn command_request(&mut self, request: &ApiRequest, motherboard: &mut Motherboard) -> Result<ApiResponse, ApiError> {
        // (not `body_as`: it looks for a field at any depth, and each command has an `id`)
        let set: RunCommands = serde_json::from_value(parse_body(&request.text())?).map_err(|e| ApiError::new(e.to_string()))?;
        let commands = match (set.id, set.commands) {
            (Some(id), None) => vec![OneCommand { id, arg: set.arg }],
            (None, Some(commands)) if set.arg.is_none() => commands,
            _ => return Err(ApiError::new("either id (with its arg), or commands: a list of {id, arg}")),
        };
        let mut results = Vec::new();
        for command in commands {
            let arg = match command.arg {
                None | Some(Value::Null) => Ok(None),
                Some(Value::String(text)) => Ok(Some(CommandArg::Text(text))),
                Some(Value::Number(number)) => match number.as_i64() {
                    Some(number) => Ok(Some(CommandArg::Number(number))),
                    None => Ok(Some(CommandArg::Text(number.to_string()))),
                },
                Some(_) => Err(ApiError::field("arg", "a text or a number")),
            };
            match arg.and_then(|arg| self.run_command_told(&command.id, arg, motherboard)) {
                Ok(ran) => results.push(ran),
                Err(refused) => {
                    // (what ran before it stays run: it is told)
                    let mut body = json!({ "error": format!("{}: {}", command.id, refused.error), "results": results });
                    if let Some(field) = refused.field {
                        body["field"] = json!(field);
                    }
                    return Ok(ApiResponse::json(400, body));
                }
            }
        }
        Ok(reply(&CommandResults { results }))
    }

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

/// `GET /api/memmap`: each 16K region of the CPU's view, with the ROM
/// read there if any and the absolute RAM bank (written there in any case).
fn memmap(motherboard: &Motherboard) -> Value {
    let paging = bemu_debug::paging::Paging::from_api(&bemu_api::Paging::default(), motherboard);
    to_json(&memmap_state(motherboard, &paging))
}

/// `GET /api/memmap[?paging=]`.
fn memmap_request(request: &ApiRequest, motherboard: &Motherboard) -> ApiResult {
    let query: MemMapQuery = query_as(request)?;
    let paging = bemu_debug::paging::Paging::from_api(&query.paging.unwrap_or_default(), motherboard);
    Ok(reply(&memmap_state(motherboard, &paging)))
}

/// The map of `paging`: what each region reads (the ROM, or which RAM bank), the bank written,
/// and the registers' values that make it.
fn memmap_state(motherboard: &Motherboard, paging: &bemu_debug::paging::Paging) -> MemMap {
    use bemu_debug::paging::Source;
    let regions = (0..4u16)
        .map(|region| {
            let base = region * 0x4000;
            let source = paging.source(motherboard, region);
            let mut value = MemRegion {
                base,
                name: format!("{base:04X}"),
                rom: true,
                rom_bank: None,
                ram_bank: None,
                ext: None,
                write_bank: paging.write_location(motherboard, base).0,
                source: Some(paging.space(motherboard, region).name()),
            };
            match source {
                // AMSpiriT's numbers: 255 the lower ROM, else the upper ROM's
                Source::LowerRom => value.rom_bank = Some(255),
                Source::UpperRom(slot) => value.rom_bank = Some(u16::from(slot)),
                Source::Cartridge(_) if region == 3 => value.rom_bank = Some(u16::from(paging.upper_number)),
                Source::Cartridge(_) => value.rom_bank = Some(255),
                Source::Registers => value.rom = false,
                Source::Ram(bank) => {
                    value.rom = false;
                    value.ram_bank = Some(bank);
                    value.ext = Some(bank >= 4);
                }
            }
            value
        })
        .collect();
    let (mmr, rmr) = if paging.follow {
        (motherboard.mmr(), motherboard.ga_rmr())
    } else {
        // the values that would page it: the RAM's, and RMR's ROM bits (set: disabled)
        let mmr = 0xc0 | ((paging.page & 7) << 3) | paging.ram_config;
        let rmr = (motherboard.ga_rmr() & !0x0c)
            | if paging.lower_rom { 0 } else { 0x04 }
            | if paging.upper_rom { 0 } else { 0x08 };
        (mmr, rmr)
    };
    MemMap {
        regions,
        rmr,
        ram_mode: mmr & 7,
        ram_page: (mmr >> 3) & 7,
        mmr,
        ram_banks: motherboard.physical_bank_count() as u32,
    }
}

fn z80(motherboard: &Motherboard) -> Value {
    to_json(&z80_registers(motherboard))
}

fn z80_registers(motherboard: &Motherboard) -> Z80Registers {
    bemu_core::state::z80(motherboard)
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

/// A query string's pairs, decoded: what [`ApiRequest::query`] holds (the desktop's HTTP
/// server and the web page's API decode a query the same way).
pub fn query_pairs(query: &str) -> Vec<(String, String)> {
    query
        .split('&')
        .filter(|pair| !pair.is_empty())
        .map(|pair| {
            let (k, v) = pair.split_once('=').unwrap_or((pair, ""));
            (percent_decode(k), percent_decode(v))
        })
        .collect()
}

/// Decode `%XX` and `+` in a query value.
fn percent_decode(text: &str) -> String {
    let bytes = text.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        match bytes[i] {
            b'+' => out.push(b' '),
            b'%' if let Some(byte) = text
                .get(i + 1..i + 3)
                .and_then(|hex| u8::from_str_radix(hex, 16).ok()) =>
            {
                out.push(byte);
                i += 2;
            }
            b => out.push(b),
        }
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// The value of `expression` on `motherboard` now (the registers, `(address)`, the variables a
/// breakpoint condition names): what the watch window shows.
pub fn expression_value(motherboard: &Motherboard, expression: &Condition) -> i64 {
    expression.value(&MachineContext {
        motherboard,
        access: None,
        beam: None,
        counters: None,
    })
}

/// What a breakpoint condition reads: the machine, and the access that hit.
struct MachineContext<'m> {
    motherboard: &'m Motherboard,
    access: Option<BusAccess>,
    /// For `LineCount`/`LineCycle`: the beam, when a monitor drives it.
    beam: Option<Beam>,
    /// The debugger's own, when it is the debugger that asks.
    counters: Option<&'m CounterBank>,
}

impl ConditionContext for MachineContext<'_> {
    fn constant(&self, constant: Constant) -> Option<i64> {
        let motherboard = self.motherboard;
        let cpu = motherboard.cpu();
        let r8 = |reg: Reg8| Some(cpu.reg8(reg).get() as i64);
        let r16 = |reg: Reg16| Some(cpu.reg16(reg).get() as i64);
        let flag =
            |bit: u8, set: bool| Some(((cpu.reg8(Reg8::F).get() >> bit & 1 == 1) == set) as i64);
        let c = || motherboard.crtc_counters();
        let mmr = || motherboard.mmr();
        let rmr2 = || motherboard.ga_plus().map(|plus| plus.rmr2());
        let asic_page = || rmr2().is_some_and(|rmr2| (rmr2 >> 3) & 3 == 3);
        match constant {
            Constant::A => r8(Reg8::A),
            Constant::F => r8(Reg8::F),
            Constant::B => r8(Reg8::B),
            Constant::C => r8(Reg8::C),
            Constant::D => r8(Reg8::D),
            Constant::E => r8(Reg8::E),
            Constant::H => r8(Reg8::H),
            Constant::L => r8(Reg8::L),
            Constant::I => r8(Reg8::I),
            Constant::R => r8(Reg8::R),
            Constant::Ixh => r8(Reg8::Ixh),
            Constant::Ixl => r8(Reg8::Ixl),
            Constant::Iyh => r8(Reg8::Iyh),
            Constant::Iyl => r8(Reg8::Iyl),
            Constant::Af => r16(Reg16::Af),
            Constant::Bc => r16(Reg16::Bc),
            Constant::De => r16(Reg16::De),
            Constant::Hl => r16(Reg16::Hl),
            Constant::Ix => r16(Reg16::Ix),
            Constant::Iy => r16(Reg16::Iy),
            Constant::Sp => r16(Reg16::Sp),
            Constant::Pc => r16(Reg16::Pc),
            Constant::A2 => r8(Reg8::A2),
            Constant::F2 => r8(Reg8::F2),
            Constant::B2 => r8(Reg8::B2),
            Constant::C2 => r8(Reg8::C2),
            Constant::D2 => r8(Reg8::D2),
            Constant::E2 => r8(Reg8::E2),
            Constant::H2 => r8(Reg8::H2),
            Constant::L2 => r8(Reg8::L2),
            Constant::Af2 => r16(Reg16::Af2),
            Constant::Bc2 => r16(Reg16::Bc2),
            Constant::De2 => r16(Reg16::De2),
            Constant::Hl2 => r16(Reg16::Hl2),
            Constant::Iff1 => Some(cpu.iff1() as i64),
            Constant::Iff2 => Some(cpu.iff2() as i64),
            Constant::Im => Some(match cpu.im() {
                InterruptMode::Mode0 => 0,
                InterruptMode::Mode1 => 1,
                InterruptMode::Mode2 => 2,
            }),
            Constant::Address => self.access.map(|a| a.address as i64),
            Constant::Value => self.access.map(|a| a.value as i64),
            Constant::OldValue => self.access.map(|a| a.previous as i64),
            Constant::FlagZ => flag(6, true),
            Constant::FlagNz => flag(6, false),
            Constant::FlagC => flag(0, true),
            Constant::FlagNc => flag(0, false),
            Constant::FlagM => flag(7, true),
            Constant::FlagP => flag(7, false),
            Constant::FlagPe => flag(2, true),
            Constant::FlagPo => flag(2, false),
            Constant::C0 => Some(c().hcc as i64),
            Constant::C3h => Some(c().hsc as i64),
            Constant::C3v => Some(c().vsc as i64),
            Constant::C4 => Some(c().vcc as i64),
            Constant::C5 => Some(c().vtac as i64),
            Constant::C9 => Some(c().vlc as i64),
            Constant::CrtcR(number) => Some(motherboard.crtc_register_value(number) as i64),
            Constant::CrtcSel => Some(motherboard.crtc_selected_register() as i64),
            Constant::LineCount => self.beam.map(|beam| beam.line as i64),
            Constant::LineCycle => self.beam.map(|beam| beam.nop() as i64),
            Constant::MemPage => Some((mmr() >> 3 & 7) as i64),
            Constant::MemBankMode => Some((mmr() & 7) as i64),
            Constant::LowerRomOn => Some(motherboard.ga_roms_paged().0 as i64),
            Constant::UpperRomOn => Some(motherboard.ga_roms_paged().1 as i64),
            Constant::UpperRomNum => Some(motherboard.upper_rom_number() as i64),
            // A Plus's RMR2 (on a CPC, none: the lower ROM is the firmware at 0):
            // the cartridge page the lower ROM is, where, or the ASIC's
            // registers at &4000 instead.
            Constant::LowerRomNum => Some(rmr2().map_or(0, |rmr2| rmr2 & 7) as i64),
            Constant::LowerRomAdr => Some(match rmr2().map_or(0, |rmr2| (rmr2 >> 3) & 3) {
                1 => 0x4000,
                2 => 0x8000,
                _ => 0,
            }),
            Constant::AsicPageOn => Some(asic_page() as i64),
            Constant::AsicPageOff => Some(!asic_page() as i64),
        }
    }

    #[inline]
    fn counter(&self, id: CounterId) -> Option<i64> {
        self.counters?.value(id).map(|value| value as i64)
    }

    #[inline]
    fn variable(&self, id: VariableId) -> Option<i64> {
        self.counters?.variable_value(id)
    }

    fn peek(&self, address: u16) -> u8 {
        self.motherboard.read_byte(address)
    }
}

/// The 4 bytes at `pc`, as the CPU sees them now.
fn instruction_bytes(motherboard: &Motherboard, pc: u16) -> [u8; 4] {
    std::array::from_fn(|i| motherboard.read_byte(pc.wrapping_add(i as u16)))
}

fn hex16(value: u16) -> String {
    format!("0x{value:04X}")
}

/// The registers part of the `frame`/`z80_bp`/`watch` events.
fn registers_event(motherboard: &Motherboard) -> EventRegisters {
    let cpu = motherboard.cpu();
    let r8 = |reg: Reg8| cpu.reg8(reg).get();
    let r16 = |reg: Reg16| hex16(cpu.reg16(reg).get());
    EventRegisters {
        pc: r16(Reg16::Pc),
        sp: r16(Reg16::Sp),
        a: r8(Reg8::A),
        f: r8(Reg8::F),
        b: r8(Reg8::B),
        c: r8(Reg8::C),
        d: r8(Reg8::D),
        e: r8(Reg8::E),
        h: r8(Reg8::H),
        l: r8(Reg8::L),
        ix: r16(Reg16::Ix),
        iy: r16(Reg16::Iy),
    }
}

/// What a stop event says beyond the machine's state.
struct StopInfo {
    /// See [`StopEvent::kind`].
    kind: &'static str,
    index: Option<u64>,
    name: Option<String>,
    hits: Option<u64>,
    access: Option<EventAccess>,
}

impl StopInfo {
    fn of(kind: &'static str) -> Self {
        StopInfo {
            kind,
            index: None,
            name: None,
            hits: None,
            access: None,
        }
    }
}

/// What a `z80_bp` event's `kind` means, in one word: `breakpoint` (an
/// execution, memory or I/O breakpoint), `raster`, `step`, `step_over`
/// (its run to the instruction after), `step_out`, `run_to`, `run_to_beam`; `bad_vsync` and
/// `bad_hsync` (a sync not 312 lines / 64 NOPs after the previous one) and `interrupt` (one
/// taken: the handler's first instruction) are breakpoints.
fn stop_reason(kind: &str) -> StopReason {
    match kind {
        "raster" => StopReason::Raster,
        // the API's reasons are cpclib's: a step back is a step
        "step" | "step_back" => StopReason::Step,
        "step_out" => StopReason::StepOut,
        "run_to" => StopReason::RunTo,
        "run_to_beam" => StopReason::RunToBeam,
        _ => StopReason::Breakpoint,
    }
}

fn kind_name(kind: BreakpointKind) -> &'static str {
    match kind {
        BreakpointKind::Exec => "exec",
        BreakpointKind::Memory => "mem",
        BreakpointKind::Io => "io",
        BreakpointKind::Event(event) => event.name(),
    }
}

/// `B04:0200`, `LOWER:0038`, `UPPER07:0006`.
fn location_name(location: PhysicalAddress) -> String {
    match location {
        PhysicalAddress::Ram { bank, offset } => format!("B{bank:02X}:{offset:04X}"),
        PhysicalAddress::LowerRom { offset } => format!("LOWER:{offset:04X}"),
        PhysicalAddress::UpperRom { rom, offset } => format!("UPPER{rom:02X}:{offset:04X}"),
    }
}

/// `None` for a breakpoint on an event: the API's types (cpclib's) have no such kind, the monitor
/// lists and removes it.
fn breakpoint_typed(index: usize, brk: &AdvancedBreakpoint) -> Option<api::AdvancedBreakpoint> {
    Some(api::AdvancedBreakpoint {
        index: index as u64,
        kind: match brk.kind {
            BreakpointKind::Exec => api::BreakpointKind::Exec,
            BreakpointKind::Memory => api::BreakpointKind::Mem,
            BreakpointKind::Io => api::BreakpointKind::Io,
            BreakpointKind::Event(_) => return None,
        },
        access: match brk.access {
            BreakpointAccess::Read => api::BreakpointAccess::Read,
            BreakpointAccess::Write => api::BreakpointAccess::Write,
            BreakpointAccess::ReadWrite => api::BreakpointAccess::ReadWrite,
        },
        run: match brk.run {
            RunMode::Stop => api::BreakpointRun::Stop,
            RunMode::Watch => api::BreakpointRun::Watch,
            RunMode::Count => api::BreakpointRun::Count,
        },
        addr: brk.address,
        mask: brk.mask,
        size: brk.size,
        value: brk.value,
        valmask: brk.value_mask,
        name: brk.name.clone(),
        condition: brk.condition.as_ref().map(|c| c.source().to_owned()),
        counters: brk
            .counters
            .iter()
            .map(|(action, name)| api::CounterLink {
                action: match action {
                    CounterAction::Reset => api::CounterAction::Reset,
                    CounterAction::Start => api::CounterAction::Start,
                    CounterAction::Stop => api::CounterAction::Stop,
                },
                name: name.clone(),
            })
            .collect(),
        after: brk.after,
        hits: brk.hits,
    })
}

/// The counters it acts on are made if there are none: its condition may read them.
fn breakpoint_of(
    new: &NewBreakpoint,
    bank: &mut CounterBank,
) -> Result<AdvancedBreakpoint, ApiError> {
    let mut brk = AdvancedBreakpoint::exec(0);
    brk.kind = match new.kind.unwrap_or(api::BreakpointKind::Exec) {
        api::BreakpointKind::Exec => BreakpointKind::Exec,
        api::BreakpointKind::Mem => BreakpointKind::Memory,
        api::BreakpointKind::Io => BreakpointKind::Io,
    };
    brk.access = match new.access.unwrap_or(api::BreakpointAccess::ReadWrite) {
        api::BreakpointAccess::Read => BreakpointAccess::Read,
        api::BreakpointAccess::Write => BreakpointAccess::Write,
        api::BreakpointAccess::ReadWrite => BreakpointAccess::ReadWrite,
    };
    brk.run = match new.run.unwrap_or(api::BreakpointRun::Stop) {
        api::BreakpointRun::Stop => RunMode::Stop,
        api::BreakpointRun::Watch => RunMode::Watch,
        api::BreakpointRun::Count => RunMode::Count,
    };
    brk.address = ranged("addr", new.addr, 0, 0xffff)?
        .ok_or_else(|| ApiError::field("addr", "missing field \"addr\""))? as u16;
    brk.mask = ranged("mask", new.mask, 0, 0xffff)?.unwrap_or(0xffff) as u16;
    brk.size = ranged("size", new.size, 1, 0xffff)?.unwrap_or(1) as u16;
    brk.value = ranged("value", new.value, 0, 0xff)?.unwrap_or(0) as u8;
    brk.value_mask = ranged("valmask", new.valmask, 0, 0xff)?.unwrap_or(0) as u8;
    brk.name = new.name.clone();
    // "start"/"stop"/"reset": a counter name or a list of them.
    for (action, names) in [
        (CounterAction::Reset, &new.reset),
        (CounterAction::Start, &new.start),
        (CounterAction::Stop, &new.stop),
    ] {
        let names = names.as_ref().map(|n| n.0.clone()).unwrap_or_default();
        if names.iter().any(String::is_empty) {
            return Err(ApiError::field(action.name(), "a counter name cannot be empty"));
        }
        brk.counters
            .extend(names.into_iter().map(|name| (action, name)));
    }
    brk.after = ranged("after", new.after, 0, u32::MAX as i64)?.unwrap_or(0) as u64;
    if brk.run == RunMode::Count && brk.counters.is_empty() {
        return Err(ApiError::field(
            "run",
            "run \"count\" needs counters to act on: start, stop or reset",
        ));
    }
    if let Some(text) = new
        .condition
        .as_deref()
        .map(str::trim)
        .filter(|text| !text.is_empty())
    {
        let mut with_its_own = bank.clone();
        for (_, name) in &brk.counters {
            if with_its_own.counter(name).is_none() {
                with_its_own
                    .define(name, Default::default(), false)
                    .map_err(ApiError::new)?;
            }
        }
        let condition = Condition::parse_with(text, &with_its_own);
        brk.condition = Some(condition.map_err(|e| ApiError::field("condition", e))?);
        *bank = with_its_own;
    }
    Ok(brk)
}

fn read_ram(request: &ApiRequest, motherboard: &Motherboard) -> ApiResult {
    let query: ReadRam = query_as(request)?;
    let len = ranged("len", query.len, 1, 0x10000)?.unwrap_or(256);
    if let Some(at) = query.at {
        if query.addr.is_some() || query.bank.is_some() || query.view.is_some() {
            return Err(ApiError::field("at", "\"at\" replaces addr, bank and view: give one or the other"));
        }
        let (addr, hex, paging) = match at {
            Location::Cpu(address) => {
                let paging = query.paging.unwrap_or_default();
                let through = bemu_debug::paging::Paging::from_api(&paging, motherboard);
                let hex = (0..len)
                    .map(|i| format!("{:02x}", through.read(motherboard, address.wrapping_add(i as u16))))
                    .collect();
                (u32::from(address), hex, (!paging.is_cpu()).then_some(paging))
            }
            Location::In { space, offset } => {
                if query.paging.is_some() {
                    return Err(ApiError::field("paging", "a paging is for a CPU address, not a space"));
                }
                let mut hex = String::with_capacity(2 * len as usize);
                for i in 0..len as u32 {
                    let byte = bemu_debug::paging::read_space(motherboard, space, offset + i).ok_or_else(|| {
                        ApiError::field("at", format!("no {} here (or it ends before {} bytes)", space.name(), len))
                    })?;
                    hex.push_str(&format!("{byte:02x}"));
                }
                (offset, hex, None)
            }
        };
        return Ok(reply(&Ram {
            addr,
            len: len as u32,
            hex,
            view: None,
            at: Some(at),
            paging,
        }));
    }
    let addr = ranged("addr", query.addr, 0, 0xffff)?.unwrap_or(0);
    let bank = ranged("bank", query.bank, 0, motherboard.physical_bank_count() as i64 - 1)?.unwrap_or(0);
    let view = query.view.unwrap_or(RamView::Raw);
    let paging = query.paging.filter(|paging| !paging.is_cpu());
    if paging.is_some() && view == RamView::Raw {
        return Err(ApiError::field("paging", "a paging is for the CPU's addresses: view=cpu, or at"));
    }
    let through = bemu_debug::paging::Paging::from_api(&paging.unwrap_or_default(), motherboard);
    // Past the last bank, the read wraps to the first one.
    let total = motherboard.physical_bank_count() as i64 * 0x4000;
    let byte_at = |i: i64| -> u8 {
        match view {
            RamView::Cpu => through.read(motherboard, (addr + i) as u16),
            RamView::Raw => {
                let linear = (bank * 0x4000 + addr + i) % total;
                motherboard
                    .read_bank_byte((linear / 0x4000) as u16, (linear % 0x4000) as u16)
                    .unwrap_or(0xff)
            }
        }
    };
    let hex: String = (0..len).map(|i| format!("{:02x}", byte_at(i))).collect();
    Ok(reply(&Ram {
        addr: addr as u32,
        len: len as u32,
        hex,
        view: (view == RamView::Cpu).then_some(RamView::Cpu),
        at: None,
        paging,
    }))
}

/// `GET /api/doc[?endpoint=][&format=json|openapi|html]`.
fn doc(request: &ApiRequest) -> ApiResult {
    let query: api::DocQuery = query_as(request)?;
    match (query.format.unwrap_or(DocFormat::Json), query.endpoint) {
        (DocFormat::Json, None) => Ok(ApiResponse::ok(api_doc::index())),
        (DocFormat::Json, Some(name)) => match api_doc::endpoint(&name) {
            Some(value) => Ok(ApiResponse::ok(value)),
            None => Err(ApiError::field(
                "endpoint",
                format!("no endpoint \"{name}\" (GET /api/doc lists them)"),
            )),
        },
        (DocFormat::Openapi, _) => Ok(ApiResponse::ok(api_doc::openapi())),
        (DocFormat::Html, _) => Ok(ApiResponse {
            status: 200,
            content_type: "text/html; charset=utf-8",
            body: api_doc::html().into_bytes(),
            headers: Vec::new(),
        }),
    }
}

/// A frame of the raster with each of its lines twice: the shape of the picture on a monitor,
/// where a pixel of the raster (768 a line) is half as wide as a line is high.
fn lines_twice(frame: &image::RgbImage) -> image::RgbImage {
    let row = frame.width() as usize * 3;
    let mut shaped = Vec::with_capacity(frame.as_raw().len() * 2);
    for line in frame.as_raw().chunks_exact(row.max(1)) {
        shaped.extend_from_slice(line);
        shaped.extend_from_slice(line);
    }
    image::RgbImage::from_raw(frame.width(), frame.height() * 2, shaped).unwrap_or_else(|| frame.clone())
}

// ------------------------------------------------------------- bodies

fn parse_body(body: &str) -> Result<Value, ApiError> {
    if body.trim().is_empty() {
        return Err(ApiError::new("empty body: expected a JSON object"));
    }
    match serde_json::from_str::<Value>(body) {
        Ok(value @ Value::Object(_)) => Ok(value),
        Ok(_) => Err(ApiError::new("expected a JSON object")),
        Err(e) => Err(ApiError::new(format!("expected a JSON object: {e}"))),
    }
}

/// A reply, as JSON.
fn to_json<T: serde::Serialize>(value: &T) -> Value {
    serde_json::to_value(value).expect("the API's replies are JSON")
}

/// A reply: 200, `value` as JSON.
fn reply<T: serde::Serialize>(value: &T) -> ApiResponse {
    ApiResponse::ok(to_json(value))
}

/// A query flag, `default` when absent.
fn flag(value: Option<Flag>, default: bool) -> bool {
    value.map_or(default, |f| f.0)
}

/// An integer of a request, checked to be within `min..=max`.
fn ranged(name: &str, value: Option<Int>, min: i64, max: i64) -> Result<Option<i64>, ApiError> {
    value
        .map(|v| {
            v.within(min, max).ok_or_else(|| {
                ApiError::field(name, format!("\"{name}\" must be between {min} and {max}"))
            })
        })
        .transpose()
}

/// A run back under way (see [`DebugServer::take_back_run`]): what it looks for, its search,
/// where the machine was when it started (where it goes back to when it finds nothing).
#[derive(Clone, Debug)]
pub struct BackRun {
    pub back: Back,
    pub search: crate::rewind::BackSearch,
    pub from: usize,
}

/// An instruction of the history: its address, its bytes as fetched, the T-states it started and
/// ended at.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct RanInstruction {
    pub pc: u16,
    pub bytes: [u8; 4],
    pub start: usize,
    pub end: usize,
}

/// Where a step back goes ([`DebugServer::go_back`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Back {
    /// An instruction, a raster line, a frame back.
    By(crate::rewind::Grain),
    /// The last stop of a breakpoint before (execution, memory, I/O): a run backwards.
    Breakpoint,
    /// That T-state, back or forward in the past kept (the timeline's bar).
    To(usize),
    /// A branch of the tree of the past (see [`crate::rewind::Timeline::switch_to`]): the
    /// machine there, at that T-state (its start when `None`).
    Branch(u32, Option<usize>),
    /// The BASIC statement run before.
    BasicStatement,
    /// The start of the BASIC line run before (of this one, when in its middle).
    BasicLine,
    /// The last stop of a BASIC breakpoint before: the program run backwards.
    BasicBreakpoint,
    /// The last write to that RAM byte (a run backwards): the machine stops after the
    /// instruction that wrote it.
    Wrote(bemu_chips::memory::PhysicalAddress),
}

impl Back {
    /// A step back in the BASIC program's terms: it stops as a BASIC stop.
    pub fn is_basic(self) -> bool {
        matches!(self, Back::BasicStatement | Back::BasicLine | Back::BasicBreakpoint)
    }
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

/// The drive a request about a disc names (A when none).
fn disc_drive(query: &DiscQuery) -> Result<bemu_chips::fdc::FdcDrive, ApiError> {
    Ok(match ranged("drive", query.drive, 0, 1)? {
        None | Some(0) => bemu_chips::fdc::FdcDrive::A,
        _ => bemu_chips::fdc::FdcDrive::B,
    })
}

/// `GET /api/disc`: the disc of a drive as the machine has it now, what the CPC wrote on it
/// included, as an extended DSK.
fn disc_image(request: &ApiRequest, motherboard: &Motherboard) -> ApiResult {
    let query: DiscQuery = query_as(request)?;
    if query.new.is_some() || query.swap.is_some() {
        return Err(ApiError::new("GET reads the disc: new and swap are POST's"));
    }
    let drive = disc_drive(&query)?;
    let letter = if drive == bemu_chips::fdc::FdcDrive::A { 'a' } else { 'b' };
    let image = motherboard
        .fdc()
        .image(drive)
        .ok_or_else(|| ApiError::field("drive", format!("drive {}: no disc", letter.to_ascii_uppercase())))?;
    Ok(ApiResponse {
        status: 200,
        content_type: "application/octet-stream",
        body: image.to_bytes(),
        headers: vec![("Content-Disposition".into(), format!("attachment; filename=\"disc-{letter}.dsk\""))],
    })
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

/// How many of the host's words on its recordings `GET /api/record` keeps.
const RECORD_NOTES: usize = 16;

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

fn query_as<T: serde::de::DeserializeOwned>(request: &ApiRequest) -> Result<T, ApiError> {
    // An empty value (`?mode=`) is no value.
    let map: serde_json::Map<String, Value> = request
        .query
        .iter()
        .filter(|(_, v)| !v.is_empty())
        .map(|(k, v)| (k.clone(), Value::String(v.clone())))
        .collect();
    serde_path_to_error::deserialize(Value::Object(map)).map_err(typed_error)
}

/// `name` given empty (`?name=`): refused where no value means "all" and removes everything,
/// rather than taken for no value.
fn refuse_empty(request: &ApiRequest, name: &str, what: &str) -> Result<(), ApiError> {
    if request.query.iter().any(|(k, v)| k == name && v.is_empty()) {
        return Err(ApiError::field(
            name,
            format!("\"{name}\" is empty: give {what}, or leave it out"),
        ));
    }
    Ok(())
}

/// The JSON body as `T` (see [`bemu_api`]), its fields lifted from any depth first (the
/// AMSpiriT convention: `{"a":1}` and `{"x":{"a":1}}` both carry `a`).
fn body_as<T: serde::de::DeserializeOwned>(request: &ApiRequest) -> Result<T, ApiError> {
    let body = parse_body(&request.text())?;
    serde_path_to_error::deserialize(lift_fields(&body)).map_err(typed_error)
}

fn typed_error(error: serde_path_to_error::Error<serde_json::Error>) -> ApiError {
    let path = error.path().to_string();
    let message = error.into_inner().to_string();
    if path == "." {
        ApiError::new(message)
    } else {
        ApiError::field(&path, format!("field \"{path}\": {message}"))
    }
}

/// Every field of `value` at the top level, wherever it is nested: for each name, the one at
/// the top, else the first found depth first.
fn lift_fields(value: &Value) -> Value {
    fn walk(value: &Value, out: &mut serde_json::Map<String, Value>) {
        match value {
            Value::Object(map) => {
                for (key, v) in map {
                    out.entry(key.clone()).or_insert_with(|| v.clone());
                }
                for v in map.values() {
                    walk(v, out);
                }
            }
            Value::Array(items) => items.iter().for_each(|v| walk(v, out)),
            _ => {}
        }
    }
    let mut out = serde_json::Map::new();
    walk(value, &mut out);
    Value::Object(out)
}

fn parse_int(text: &str) -> Option<i64> {
    let text = text.trim();
    match text.strip_prefix('-') {
        Some(positive) => bemu_base::numbers::parse(positive).map(|value| -i64::from(value)),
        None => bemu_base::numbers::parse(text).map(i64::from),
    }
}

/// Hex bytes; spaces and ':' are ignored.
fn parse_hex(text: &str) -> Option<Vec<u8>> {
    let digits: Vec<char> = text
        .chars()
        .filter(|c| !c.is_whitespace() && *c != ':')
        .collect();
    if !digits.len().is_multiple_of(2) {
        return None;
    }
    digits
        .chunks(2)
        .map(|pair| u8::from_str_radix(&pair.iter().collect::<String>(), 16).ok())
        .collect()
}

#[cfg(test)]
mod test;
