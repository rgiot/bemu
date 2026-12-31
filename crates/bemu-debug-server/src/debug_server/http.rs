//! The debug API over HTTP (the desktop's; the web page has none): axum, on a tokio runtime of
//! its own thread.
//!
//! Every request goes to the emulation thread as an [`ApiRequest`], which
//! [`super::DebugServer::handle`] answers: the same answers as in process (the window's
//! commands, the tests), parsed into and built from [`bemu_api`]'s types there. What this module
//! adds is the description: each route names the types of its query, its body and its reply
//! ([`DocQuery`], [`DocJson`], [`TextBody`], [`Reply`]...), and aide generates the OpenAPI
//! description from them ([`openapi`]). An unknown path, or a method a path does not take, goes
//! to the emulation thread too, for AMSpiriT's 404 and 405.
//!
//! `/api/events` (Server-Sent Events) is served here, from the [`EventHub`] the emulation
//! publishes to, and `/api/doc/ui` is a page to read the description in (Scalar, built in).

use std::convert::Infallible;
use std::marker::PhantomData;
use std::sync::mpsc::{self, Sender};
use std::sync::Arc;
use std::sync::OnceLock;
use std::time::Duration;

use aide::axum::routing::{get_with, post_with};
use aide::axum::ApiRouter;
use aide::generate::GenContext;
use aide::openapi::{Info, OpenApi, Operation};
use aide::{OperationInput, OperationOutput};
use axum::body::Body;
use axum::extract::{FromRequest, FromRequestParts, Request, State};
use axum::http::request::Parts;
use axum::http::{HeaderName, HeaderValue, StatusCode};
use axum::response::{Html, IntoResponse, Response};
use axum::Router;
use bemu_api as api;
use bemu_api::*;
use schemars::JsonSchema;
use serde_json::{json, Value};

use super::{query_pairs, ApiRequest, ApiResponse, EventHub, MAX_SSE_CLIENTS, SSE_HEARTBEAT};

/// The largest request body (a disc image, a snapshot).
const MAX_BODY: usize = 64 << 20;
/// How long the emulation is given to answer.
const ANSWER_TIMEOUT: Duration = Duration::from_secs(5);

/// The HTTP server, while it runs: stopped when dropped.
pub(super) struct Listener {
    pub port: u16,
    stop: Option<tokio::sync::oneshot::Sender<()>>,
}

impl Drop for Listener {
    fn drop(&mut self) {
        if let Some(stop) = self.stop.take() {
            let _ = stop.send(());
        }
    }
}

/// Who the server answers: this computer alone unless said otherwise.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Access {
    /// The address listened on (`127.0.0.1`: this computer's programs only).
    pub bind: std::net::IpAddr,
    /// Names the server is also asked under, and sites whose pages are also answered: a host
    /// (`cpc.local`), an origin (`https://ide.example`), or `*` for any.
    pub allowed: Vec<String>,
    /// What every request must then carry, as `Authorization: Bearer TOKEN` or `?token=TOKEN`.
    pub token: Option<String>,
}

impl Default for Access {
    fn default() -> Self {
        Self { bind: std::net::Ipv4Addr::LOCALHOST.into(), allowed: Vec::new(), token: None }
    }
}

impl Access {
    fn allows(&self, name: &str) -> bool {
        self.allowed.iter().any(|allowed| allowed == "*" || allowed.eq_ignore_ascii_case(name))
    }

    /// Whether `host` (a Host header) is a name of this server: `localhost`, an address written in
    /// numbers, or a name allowed (a name that resolves here by a trick of its DNS is not).
    fn host_allowed(&self, host: &str) -> bool {
        let name = host_name(host);
        name.eq_ignore_ascii_case("localhost") || name.parse::<std::net::IpAddr>().is_ok() || self.allows(name)
    }

    /// Whether a page of `origin` may call the API: one served by this computer, an editor's
    /// panel, or a site allowed.
    fn origin_allowed(&self, origin: &str) -> bool {
        match origin.split_once("://") {
            Some(("http" | "https", host)) => is_local(host) || self.allows(origin) || self.allows(host_name(host)),
            Some(("vscode-webview" | "vscode-file", _)) => true,
            _ => self.allows(origin),
        }
    }

    /// Whether the request carries the token, when one is asked.
    fn token_given(&self, bearer: Option<&str>, query: &str) -> bool {
        // (an empty token is none asked for: `--debug-token "$UNSET"` is refused where it is read)
        let Some(token) = self.token.as_deref().filter(|token| !token.is_empty()) else { return self.token.is_none() };
        bearer.is_some_and(|given| same(given, token))
            || query_pairs(query).iter().any(|(name, value)| name == "token" && same(value, token))
    }

    /// What is wrong with these rules, for who starts the server to read: nothing stops then.
    pub fn warnings(&self) -> Vec<String> {
        let mut warnings = Vec::new();
        let open = self.token.as_deref().is_none_or(str::is_empty);
        if !self.bind.is_loopback() && open {
            warnings.push(format!("anyone who reaches {} can drive this machine (--debug-token asks for a token)", self.bind));
        }
        if self.allowed.iter().any(|allowed| allowed == "*") && open {
            warnings.push("--debug-allow *: the pages of any site can drive this machine from a browser of this computer (--debug-token asks for a token)".to_owned());
        }
        warnings
    }
}

/// The name of a Host header, or of an origin's host: without its port.
fn host_name(host: &str) -> &str {
    match host.strip_prefix('[') {
        Some(v6) => v6.split(']').next().unwrap_or(""),
        None => host.rsplit_once(':').map_or(host, |(name, port)| {
            if port.bytes().all(|b| b.is_ascii_digit()) { name } else { host }
        }),
    }
}

/// Whether `host` is this computer: `localhost` or a loopback address.
fn is_local(host: &str) -> bool {
    let name = host_name(host);
    name.eq_ignore_ascii_case("localhost") || name.parse::<std::net::IpAddr>().is_ok_and(|ip| ip.is_loopback())
}

/// What every handler needs: the way to the emulation thread, and the events.
#[derive(Clone)]
struct Shared {
    requests: Sender<(ApiRequest, Sender<ApiResponse>)>,
    events: EventHub,
}

/// Serve the API on `port` for those `access` says, the requests going to `requests`.
pub(super) fn listen(
    access: &Access,
    port: u16,
    requests: Sender<(ApiRequest, Sender<ApiResponse>)>,
    events: EventHub,
) -> Result<Listener, String> {
    // the server just stopped may hold the port a moment
    let mut tries = 0;
    let socket = loop {
        match std::net::TcpListener::bind((access.bind, port)) {
            Ok(socket) => break socket,
            Err(_) if tries < 20 => {
                tries += 1;
                std::thread::sleep(Duration::from_millis(25));
            }
            Err(e) => return Err(format!("debug server on {}, port {port}: {e}", access.bind)),
        }
    };
    let port = socket.local_addr().map_err(|e| e.to_string())?.port();
    socket.set_nonblocking(true).map_err(|e| e.to_string())?;
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_io()
        .build()
        .map_err(|e| format!("debug server: {e}"))?;
    // Handed to tokio here, in its runtime, for a failure to be told rather than leave a server
    // that says it listens and serves nothing.
    let socket = {
        let _runtime = runtime.enter();
        tokio::net::TcpListener::from_std(socket).map_err(|e| format!("debug server: {e}"))?
    };
    let (stop, stopped) = tokio::sync::oneshot::channel::<()>();
    let app = router(Shared { requests, events }, Arc::new(access.clone()));
    std::thread::Builder::new()
        .name("debug-server".to_owned())
        .spawn(move || {
            runtime.block_on(async move {
                // Not a graceful shutdown: an event stream never ends by itself.
                tokio::select! {
                    _ = axum::serve(socket, app) => {}
                    _ = stopped => {}
                }
            });
            // the event streams' threads end with their clients
            runtime.shutdown_background();
        })
        .map_err(|e| e.to_string())?;
    Ok(Listener {
        port,
        stop: Some(stop),
    })
}

/// The API: every route typed by [`bemu_api`], served, and described from its types.
fn typed_routes() -> ApiRouter<Shared> {
    use aide::axum::routing::delete_with;
    // The query, the body and the reply of each route: what describes it.
    macro_rules! api {
        ($router:expr; $($method:ident $path:literal ($query:ty, $body:ty) -> $reply:ty: $summary:literal, $description:literal;)*) => {{
            let router = $router;
            $(
                let router = router.api_route(
                    $path,
                    $method(typed::<$query, $body, $reply>, |op| op.summary($summary).description($description)),
                );
            )*
            router
        }};
    }
    api! { ApiRouter::new();
        get_with "/api/ping" (NoInput, NoInput) -> axum::Json<Ping>:
            "connectivity probe, with the emu object",
            "Is the server there; the emulator's state, and what this server offers beyond the AMSpiriT API (features).";
        get_with "/api/state" (NoInput, NoInput) -> axum::Json<api::State>:
            "z80, ga, crtc, psg, fdc, beam and emu state",
            "Everything at once: the Z80's registers, the Gate Array, the CRTC, the PSG, the FDC, the beam and the emulator.";
        get_with "/api/z80" (NoInput, NoInput) -> axum::Json<Z80Registers>:
            "the Z80 registers", "The Z80's registers; the alternate set is A2..L2.";
        post_with "/api/z80" (NoInput, DocJson<SetZ80>) -> axum::Json<CommandAck>:
            "set Z80 registers", "Set registers by name; all are checked before any changes. A pair sets its two halves.";
        get_with "/api/ram" (DocQuery<ReadRam>, NoInput) -> axum::Json<Ram>:
            "read memory: the CPU's, a RAM bank, a ROM, a cartridge page",
            "Read memory, as hex. at= names where: a CPU address, read through paging= (default the CPU's \
             paging now: C4, U7, -L... see Paging), or an offset in a space: Bnn (a RAM bank), LOWER, UPPERnn, \
             CARTnn (a CPC+ cartridge page), ASIC (its registers). The older form: the RAM banks (view=raw, \
             default: addr an offset in bank) or the CPU's addresses (view=cpu).";
        post_with "/api/ram" (NoInput, DocJson<WriteRam>) -> axum::Json<MemoryAck>:
            "write RAM, and/or jump",
            "Write bytes to RAM, and/or set PC (exec). at names where: a CPU address (the RAM a write there \
             reaches, through paging) or an offset in a RAM bank (Bnn:hhhh); a ROM, a cartridge page, the \
             registers are refused. The older form: addr an offset in bank.";
        post_with "/api/exec" (NoInput, DocJson<SetPc>) -> axum::Json<MemoryAck>:
            "set PC", "Set PC.";
        post_with "/api/step" (DocQuery<StepQuery>, NoInput) -> axum::Json<CommandAck>:
            "step: one instruction, over it, out of the routine, or a frame",
            "Run one instruction, then pause (a z80_bp event, reason step); or step over it (a CALL, RST, DJNZ or block \
             loop run whole: reason run_to), out of the routine (reason step_out), or to the end of the frame (a pause event).";
        post_with "/api/step_back" (DocQuery<super::StepBackQuery>, NoInput) -> axum::Json<CommandAck>:
            "step back: an instruction, a raster line or a frame",
            "Go back to the start of the instruction before (grain=instruction), a raster line back (line) or a frame back \
             (frame), then pause (a z80_bp event, reason step); breakpoint runs back to the last stop of a breakpoint, \
             write (with at=Bnn:hhhh or an address) to the last write to that RAM byte. The machine is run again \
             from its checkpoint before: the past must be kept (POST /api/rewind).";
        get_with "/api/rewind" (NoInput, NoInput) -> axum::Json<super::RewindState>:
            "the machine's past kept", "Whether the past is kept, its checkpoints, the memory they take, how far back.";
        post_with "/api/rewind" (NoInput, DocJson<super::SetRewind>) -> axum::Json<super::RewindState>:
            "keep the machine's past, or forget it", "Keep a checkpoint at every frame and step (on), or forget them.";
        get_with "/api/machine" (NoInput, NoInput) -> axum::Json<super::MachineState>:
            "the machine as a whole", "The model, the Gate Array, the CRTC, the memory, the disc interface, the firmware's \
             language and brand, the precision of the emulation, with what each can be (choices).";
        post_with "/api/machine" (NoInput, DocJson<super::MachineForm>) -> axum::Json<super::MachineState>:
            "set several of the machine's settings together",
            "One request for what Machine's submenus do one by one: the fields given are checked first (none is set when \
             one is wrong), set in an order that suits them (the model first, which brings its own chips and memory), \
             then the machine is reset if reset says so. A field that already has the value given is left alone. The \
             answer is the machine as it then is, with what the changes said.";
        get_with "/api/expansions" (NoInput, NoInput) -> axum::Json<super::ExpansionsState>:
            "the expansion cards", "Each expansion card bemu has, plugged or not.";
        post_with "/api/expansions" (NoInput, DocJson<std::collections::BTreeMap<String, serde_json::Value>>) -> axum::Json<super::ExpansionsState>:
            "plug and unplug several expansion cards together",
            "The cards named are plugged (true) or unplugged (false) in one request, {\"m4\": true, \"playcity\": false, \
             \"reset\": \"hard\"}: the names are checked first, then each card that is not as asked is changed, then the \
             machine is reset if reset says so. The files a card needs (its ROM, its folder) are commands of their \
             own: POST /api/command.";
        get_with "/api/command" (DocQuery<super::CommandQuery>, NoInput) -> axum::Json<super::CommandList>:
            "the commands of the menus", "Every command of the menus with its place there, what it is for and what it asks \
             (q keeps the ones whose name, menu or aim hold each of its words: q=crtc, q=tape), and what the host said \
             lately of the ones handed to it.";
        post_with "/api/command" (NoInput, DocJson<super::RunCommands>) -> axum::Json<super::CommandResults>:
            "run commands of the menus",
            "Run a command of the menus as a click does ({id, arg}), or several in order in one request ({commands: [{id, \
             arg}...]}): the machine's model, CRTC and memory, the drives and the tape, the ROMs and the expansions, the \
             debugger. A command that asks something takes it as arg (a file of the computer bemu runs on, a value); \
             with none it is refused, the question told. The first command that fails ends the request: a 400 with \
             the error and the results of the ones before it, which stay done. A command that is the host's (the \
             speed, the sound, the display, a recording) is handed to it and runs within a frame: with the window \
             any of them, without one the speed and the recordings.";
        get_with "/api/record" (NoInput, NoInput) -> axum::Json<super::RecordState>:
            "what is recorded", "What this bemu can record to a file of its computer, what it records now, and what it said \
             of its recordings lately (a file written, a failure).";
        post_with "/api/record" (NoInput, DocJson<super::SetRecord>) -> axum::Json<super::RecordState>:
            "start or stop a recording",
            "Record the sound (wav), the registers of the sound chip (ym), a video (video: ffmpeg must be installed) or \
             screenshots now and then (screenshots), as Audio > Record and Video > Record do, or stop one. The host does it \
             at its next turn, within a frame: the answer lists it as pending, and GET tells whether it runs (what could \
             not start is gone, with a note). A recording is of the emulated time: nothing is added while the machine is \
             paused. A video is encoded once stopped, which takes a while: a note tells when its file is written.";
        post_with "/api/branch" (DocQuery<super::BranchQuery>, NoInput) -> axum::Json<CommandAck>:
            "go to a branch of the machine's past",
            "A change made in the past keeps the future it left as a branch (GET /api/rewind's branches). Go to \
             branch id, at T-state at on it (default its end), then pause.";
        delete_with "/api/branch" (DocQuery<super::BranchQuery>, NoInput) -> axum::Json<CommandAck>:
            "forget a branch of the machine's past", "Forget a branch off the machine's path, and the branches from it.";
        post_with "/api/bookmark" (DocQuery<super::BookmarkQuery>, NoInput) -> axum::Json<CommandAck>:
            "pin where the machine is in its past, or go to a bookmark",
            "Pin the machine's T-state (named name, default the next free Bn), or go to bookmark go (GET /api/rewind's \
             bookmarks), on whichever branch it is, then pause.";
        delete_with "/api/bookmark" (DocQuery<super::ForgetBookmark>, NoInput) -> axum::Json<CommandAck>:
            "forget a bookmark of the machine's past", "Forget bookmark index (those after it move down one).";
        post_with "/api/run_to" (NoInput, DocJson<RunTo>) -> axum::Json<CommandAck>:
            "run to an address or a beam position, once",
            "Run to an address or symbol (a z80_bp event, reason run_to), or to a beam position (reason run_to_beam), once, then pause.";
        get_with "/api/config" (NoInput, NoInput) -> axum::Json<Config>:
            "the emulator's settings", "The CRTC type, whether paused, the history's size.";
        post_with "/api/config" (NoInput, DocJson<SetConfig>) -> axum::Json<CommandAck>:
            "pause, resume, reset, size the history", "Pause or resume, reset (soft: RAM kept; hard: power off and on), size the instruction history.";
        post_with "/api/z80_bp" (DocQuery<ExecBreakpointsQuery>, TextBody) -> axum::Json<ExecBreakpointsSet>:
            "replace (or add to) the execution breakpoints",
            "The body: comma-separated CPU addresses or symbols (label, label+n: the snapshot's and --sym files' labels), \
             resolved against the current mapping to the RAM bank or ROM they reach, or Bnn:hhhh (hex bank, hex offset); \
             empty clears. ?add=1 adds them to the others.";
        delete_with "/api/z80_bp" (NoInput, TextBody) -> axum::Json<ExecBreakpointsRemoved>:
            "remove execution breakpoints", "The body: the breakpoints to remove, as POST takes them; empty removes them all.";
        get_with "/api/symbols" (NoInput, NoInput) -> axum::Json<Vec<Symbol>>:
            "the symbols, by address", "The symbols known: the loaded snapshot's (SYMB chunk, REMU labels) and the --sym files'.";
        get_with "/api/breakpoints" (NoInput, NoInput) -> axum::Json<Breakpoints>:
            "the execution and advanced breakpoints", "The execution breakpoints' locations, and the advanced ones with their hits.";
        post_with "/api/breakpoints" (NoInput, DocJson<NewBreakpoint>) -> axum::Json<BreakpointAdded>:
            "add an advanced breakpoint", "Add a memory, I/O or execution breakpoint that stops, reports (watch) or counts.";
        delete_with "/api/breakpoints" (DocQuery<RemoveBreakpoint>, NoInput) -> axum::Json<CommandAck>:
            "remove an advanced breakpoint, or all", "Remove one advanced breakpoint (the others are renumbered), or all of them.";
        post_with "/api/keytype" (NoInput, DocJson<KeyType>) -> axum::Json<CommandAck>:
            "type text on the CPC keyboard", "Type text on the CPC keyboard, a key at a time (\\r or \\n is RETURN).";
        get_with "/api/keys" (NoInput, NoInput) -> axum::Json<super::KeysState>:
            "the keys held down, the keyboard as the machine scans it",
            "The keys and joystick switches held down at the API's word (held), every key down in the machine now \
             (down), the ten lines of the keyboard (matrix) and the name of every key (keys).";
        post_with "/api/keys" (NoInput, DocJson<super::SetKeys>) -> axum::Json<super::KeysState>:
            "hold keys and joystick switches down, let them go",
            "down holds keys with the ones held already, up lets keys go, held gives all the keys held ([] lets all go). \
             They stay down until told otherwise, whatever the host's keyboard does, or with frames for that many \
             frames of the machine (a key struck, a joystick pushed for a while, in one request). The joysticks' \
             switches are keys: joy0_up, joy0_fire1, joy1_left... The names are checked first: nothing is pressed \
             when one is wrong. /api/keytype types a text instead.";
        post_with "/api/autorun" (NoInput, NoInput) -> axum::Json<AutorunStarted>:
            "start the disc or tape inserted",
            "What --autorun does, for a machine already up: powered off and on, then the disc in drive A's program \
             (its menu or loader, else its biggest file), else the tape's, typed once BASIC waits for a key. \
             400 when there is nothing to run.";
        post_with "/api/monitor" (NoInput, TextBody) -> axum::Json<super::MonitorAnswer>:
            "run lines of monitor commands",
            "The body: lines of the monitor's commands, VICE's (help lists them: m, d, r, z, n, break, watch, hunt...), run one \
             after the other until one makes the machine run or is wrong. A command that reaches a place (a step, return, \
             until) is answered once the machine has stopped, with what it ran and where it is; after 2 s, as running. What a \
             free run (g, x) met, the lines of its traces and the checkpoint that stopped it, heads the next answer: an \
             empty body asks for that alone.";
        post_with "/api/monitor_complete" (NoInput, TextBody) -> axum::Json<super::MonitorCompletion>:
            "complete a line of the monitor",
            "The body: a line of the monitor up to its cursor. Answered: where the word being typed starts, and what it \
             may be. The first word is a command (a short form gives its word: z is step); after it, what the command \
             takes there: its keywords, the registers, the labels (the firmware's once a letter is typed), the files \
             of a folder of this computer.";
        post_with "/api/quit" (NoInput, NoInput) -> axum::Json<CommandAck>:
            "leave the emulator", "Leave the emulator.";
        get_with "/api/history" (DocQuery<HistoryQuery>, NoInput) -> axum::Json<Vec<HistoryEntry>>:
            "the last instructions run, oldest first", "Each one's bytes as fetched and as in memory now, and the symbol it is at.";
        get_with "/api/screenshot" (DocQuery<ScreenshotQuery>, NoInput) -> Png:
            "the screen as a PNG",
            "Headers: X-Crop-X/Y/W/H (where the picture is in the beam's 1024x350 raster), X-Beam-X/Y (the beam, in the \
             picture) when known. 503 while there is no frame yet, or for crop=0 when whole frames are not kept.";
        post_with "/api/media" (DocQuery<MediaQuery>, BinaryBody) -> axum::Json<MediaLoaded>:
            "load a snapshot, a disc, a tape, a cartridge or a binary",
            "The body: the file. A .sna (its breakpoints and symbols set), .dsk/.hfe (or an archive holding one), .cdt or a \
             recording of a cassette, .wav or .voc (PLAY down) and .cpr, .xpr or .cro (a CPC+ cartridge, the group of a CRO by ?name=games.cro#3; the machine restarts) are recognised by their content; a .bin/.amsdos by ?name=.";
        get_with "/api/snapshot" (NoInput, NoInput) -> Binary:
            "the machine as a .sna",
            "The machine's state as a version 3 .sna file: CPU, RAM, CRTC with its counters, Gate Array, PSG, PPI, ROM and \
             RAM banking. POST it to /api/media to go back to it.";
        get_with "/api/memmap" (DocQuery<MemMapQuery>, NoInput) -> axum::Json<MemMap>:
            "what is mapped in each 16K region",
            "Each 16K region of the CPU: what is read there (source: a space, as at= names it; rom_bank or \
             ram_bank), the bank written; RMR and MMR. paging= describes another paging than the CPU's.";
        get_with "/api/crtc" (NoInput, NoInput) -> axum::Json<Crtc>:
            "the CRTC", "The CRTC's registers, the selected one and its counters.";
        get_with "/api/ga" (NoInput, NoInput) -> axum::Json<GateArray>:
            "the Gate Array", "The Gate Array: the mode, the pen, the inks, RMR and banking.";
        get_with "/api/psg" (NoInput, NoInput) -> axum::Json<Psg>:
            "the PSG, decoded", "The PSG's registers, decoded, and each channel as a musician reads it: its frequency, \
             note, volume; the noise's and the envelope's frequencies.";
        get_with "/api/fdc" (NoInput, NoInput) -> axum::Json<Fdc>:
            "the FDC", "The FDC: its status registers, phase, motor and heads; each disc as the head sees it (its format, \
             the track map, the sectors under the head, the AMSDOS catalogue).";
        get_with "/api/asic" (NoInput, NoInput) -> axum::Json<Option<Asic>>:
            "a CPC+'s ASIC", "A CPC+'s ASIC (null on a CPC): the lock, the palette, the registers, the DMA channels, \
             the sprites.";
        post_with "/api/drive" (DocQuery<DriveCommand>, NoInput) -> axum::Json<Fdc>:
            "set a drive up, turn its disc over",
            "A 3\" drive (one head: the side read is the side put up), a double-sided 3.5\" one or a Gotek; turn the disc \
             of a 3\" drive over. Answers the FDC.";
        get_with "/api/disc" (DocQuery<super::DiscQuery>, NoInput) -> Binary:
            "the disc of a drive as a .dsk",
            "The disc of the drive as the machine has it now, with what the CPC wrote on it, as an extended DSK: to keep \
             what a program saved, without a file of the computer bemu runs on. POST it to /api/media to put it back. \
             400 when the drive is empty.";
        post_with "/api/disc" (DocQuery<super::DiscQuery>, NoInput) -> axum::Json<Fdc>:
            "a blank disc in a drive, or the two drives' discs exchanged",
            "new=data puts a blank disc of the data format in the drive, with no file (the one there is saved first when \
             it has one); swap=1 exchanges the discs of drives A and B. A disc image is inserted with /api/media. \
             Answers the FDC.";
        delete_with "/api/disc" (DocQuery<super::DiscQuery>, NoInput) -> axum::Json<Fdc>:
            "take the disc out of a drive",
            "The disc of the drive is taken out (saved first when it has a file and was written to). 400 when the drive \
             is empty. Answers the FDC.";
        get_with "/api/beam" (DocQuery<BeamQuery>, NoInput) -> axum::Json<BeamPosition>:
            "the beam's position", "Where the beam is, in the 1024x350 raster and in NOPs. 400 without a monitor.";
        get_with "/api/raster_bp" (NoInput, NoInput) -> axum::Json<RasterBreakpoints>:
            "the beam breakpoints", "The beam breakpoints.";
        post_with "/api/raster_bp" (DocQuery<SetRasterBreakpoint>, NoInput) -> axum::Json<RasterBreakpointsSet>:
            "set a beam breakpoint",
            "Stop when the beam reaches a position: x/y (or with crop=1, in the picture), or nop in line, or frame_nop. \
             nop alone stops in every line, line alone at its start. enable=0 clears them all.";
        get_with "/api/counters" (NoInput, NoInput) -> axum::Json<Counters>:
            "the NOP counters", "The named counters of the NOPs run.";
        post_with "/api/counters" (NoInput, DocJson<CounterCommand>) -> axum::Json<CountersChanged>:
            "create, reset, start or stop a counter", "Create, reset, start or stop a counter of the NOPs run.";
        delete_with "/api/counters" (DocQuery<RemoveCounter>, NoInput) -> axum::Json<CountersChanged>:
            "delete a counter, or all", "Delete a counter, or all of them.";
        post_with "/api/basic" (DocQuery<BasicLoad>, TextBody) -> axum::Json<CommandAck>:
            "load a BASIC program", "The body: the program, as typed (numbered lines), loaded in place of the one in RAM (variables cleared).";
        get_with "/api/basic_state" (NoInput, NoInput) -> axum::Json<api::BasicState>:
            "where the BASIC program is, what is run", "Where the BASIC program and its variables are, the line and statement being run.";
        get_with "/api/basic_export" (NoInput, NoInput) -> Text:
            "the BASIC program as text", "The BASIC program in RAM, as text.";
        get_with "/api/basic_listing" (NoInput, NoInput) -> axum::Json<BasicListing>:
            "the BASIC program as statements", "The BASIC program as lines of statements with their addresses.";
        post_with "/api/basic_step" (DocQuery<BasicStep>, NoInput) -> axum::Json<CommandAck>:
            "run to the next BASIC statement or line", "Run to the next statement (or line), then stop (a basic_bp event, reason step).";
        post_with "/api/basic_pause" (NoInput, NoInput) -> axum::Json<CommandAck>:
            "stop the BASIC program", "Stop the BASIC program at its next statement (a basic_bp event, reason pause).";
        get_with "/api/basic_program" (NoInput, NoInput) -> axum::Json<BasicProgramInfo>:
            "the BASIC program's summary",
            "Its lines (hidden ones counted), size, the line run, the interpreter's areas and pointers, its GOSUB/FOR/WHILE stack.";
        get_with "/api/basic_vars" (DocQuery<BasicVarsQuery>, NoInput) -> axum::Json<BasicVariables>:
            "the BASIC variables and arrays", "The variables, DEF FNs and arrays, decoded for the machine's BASIC (1.0 or 1.1).";
        get_with "/api/basic_bp" (NoInput, NoInput) -> axum::Json<BasicBreakpoints>:
            "the BASIC breakpoints", "The BASIC line and statement breakpoints.";
        post_with "/api/basic_bp" (NoInput, TextBody) -> axum::Json<BasicBreakpointsSet>:
            "replace the BASIC breakpoints",
            "The body: comma-separated line numbers and statement addresses (0xHHHH, as /api/basic_listing gives them); empty clears.";
        post_with "/api/basic_runto" (DocQuery<BasicRunTo>, NoInput) -> axum::Json<CommandAck>:
            "run to a BASIC line or statement, once", "Run to a line or a statement, once, then stop (a basic_bp event, reason runto).";
        get_with "/api/doc" (DocQuery<api::DocQuery>, NoInput) -> axum::Json<Value>:
            "this documentation",
            "The endpoints (default), one in detail (?endpoint=), the whole API as OpenAPI 3.1 (format=openapi) or a page \
             (format=html); /api/doc/ui is an interactive reference.";
    }
    .api_route(
        "/api/events",
        get_with(events, |op| {
            op.summary("Server-Sent Events")
                .description(
                    "The events, as they come: z80_bp (the machine stopped: StopEvent), watch (WatchEvent), frame (every 10 \
                     frames while running: FrameEvent), pause (PauseEvent), reset (ResetEvent), basic_bp (BasicStopEvent), \
                     basic_error (BasicErrorEvent). Each event's data is JSON, of the schema named.",
                )
        }),
    )
}

/// The OpenAPI description generated from the routes' types, and the events' (`x-events`):
/// generated once, as the types do not change.
pub(super) fn openapi() -> Value {
    static OPENAPI: OnceLock<Value> = OnceLock::new();
    OPENAPI.get_or_init(generate_openapi).clone()
}

fn generate_openapi() -> Value {
    let mut api = OpenApi {
        info: Info {
            title: "bemu debug API".to_owned(),
            version: env!("CARGO_PKG_VERSION").to_owned(),
            ..Info::default()
        },
        ..OpenApi::default()
    };
    let _ = typed_routes().finish_api(&mut api);
    let mut value = serde_json::to_value(&api).unwrap_or(Value::Null);
    // The events' data: not a reply of any route, but described all the same.
    let mut generator = schemars::generate::SchemaSettings::draft2020_12()
        .for_serialize()
        .into_generator();
    let events = bemu_api::event_schemas(&mut generator);
    if let Some(schemas) = value["components"]["schemas"].as_object_mut() {
        for (name, schema) in generator.take_definitions(true) {
            schemas.entry(name).or_insert(schema);
        }
        for (name, schema) in events {
            schemas.entry(name.to_owned()).or_insert(schema.to_value());
        }
    }
    value["x-events"] = serde_json::to_value(
        bemu_api::EVENTS
            .iter()
            .map(|(event, schema)| (event.to_string(), json!({ "$ref": format!("#/components/schemas/{schema}") })))
            .collect::<serde_json::Map<_, _>>(),
    )
    .unwrap_or(Value::Null);
    value
}

/// Every path served.
fn router(shared: Shared, access: Arc<Access>) -> Router {
    let mut api = OpenApi::default();
    typed_routes()
        .finish_api(&mut api)
        .route("/api/doc/ui", axum::routing::get(doc_page))
        .route("/mcp", axum::routing::any(mcp))
        // the AMSpiriT answers (a JSON 405 with its Allow), not axum's
        .method_not_allowed_fallback(untyped)
        .fallback(untyped)
        .layer(axum::middleware::from_fn_with_state(access, callers_allowed))
        .with_state(shared)
}

/// The server answers those [`Access`] says: a request a web page of another site makes (its Origin),
/// one sent to a name that is not the server's (its Host), or one without the token asked, is
/// refused. The page allowed is named in the answer, for the browser to give it.
async fn callers_allowed(State(access): State<Arc<Access>>, request: Request, next: axum::middleware::Next) -> Response {
    let (origin, host, bearer) = {
        let header = |name: &str| request.headers().get(name).and_then(|value| value.to_str().ok()).map(str::to_owned);
        (header("origin"), header("host"), header("authorization"))
    };
    let refused = |status: u16, why: String| to_response(ApiResponse::json(status, json!({ "error": why })));
    if let Some(host) = host.filter(|host| !access.host_allowed(host)) {
        return refused(403, format!("the debug server is not asked as {host} (--debug-allow)"));
    }
    if let Some(origin) = origin.as_deref().filter(|origin| !access.origin_allowed(origin)) {
        return refused(403, format!("the debug server does not answer the pages of {origin} (--debug-allow)"));
    }
    // (the scheme's name in any case, as HTTP has it)
    let bearer = bearer.as_deref().and_then(|value| {
        let (scheme, token) = value.split_once(' ')?;
        scheme.eq_ignore_ascii_case("bearer").then(|| token.trim_start())
    });
    // a browser's preflight carries no token (the request it announces does): it is answered
    // here, its body never read
    let preflight_asked = request.method() == "OPTIONS";
    if !preflight_asked && !access.token_given(bearer, request.uri().query().unwrap_or("")) {
        let mut response = refused(401, "the debug server asks for its token (--debug-token)".to_owned());
        if let Some(origin) = origin.and_then(|origin| HeaderValue::try_from(origin).ok()) {
            response.headers_mut().insert("access-control-allow-origin", origin);
        }
        return response;
    }
    let mut response = if preflight_asked { preflight() } else { next.run(request).await };
    let headers = response.headers_mut();
    headers.insert("vary", HeaderValue::from_static("origin"));
    // (what the screenshots say of themselves, for a page to read)
    headers.insert(
        "access-control-expose-headers",
        HeaderValue::from_static("x-crop-w, x-crop-h, x-crop-x, x-crop-y, x-beam-x, x-beam-y"),
    );
    if let Some(origin) = origin.and_then(|origin| HeaderValue::try_from(origin).ok()) {
        headers.insert("access-control-allow-origin", origin);
    }
    response
}

/// Whether `given` is `token`, in a time that does not tell how much of it is right.
fn same(given: &str, token: &str) -> bool {
    let (given, token) = (given.as_bytes(), token.as_bytes());
    let differing = given.iter().zip(token).fold(given.len() ^ token.len(), |differing, (a, b)| differing | usize::from(a ^ b));
    differing == 0
}

/// What a browser's preflight (`OPTIONS`) is answered: the request it announces is allowed.
fn preflight() -> Response {
    let mut response = to_response(ApiResponse {
        status: 204,
        content_type: "text/plain",
        body: Vec::new(),
        headers: vec![
            ("access-control-allow-methods".to_owned(), "GET, POST, DELETE".to_owned()),
            ("access-control-allow-headers".to_owned(), "content-type, authorization, mcp-protocol-version, mcp-session-id".to_owned()),
            ("access-control-max-age".to_owned(), "86400".to_owned()),
        ],
    });
    response.headers_mut().remove("content-type");
    response
}

// ------------------------------------------------------------------ forwarding

/// The request as the emulation thread takes it.
struct Forwarded(ApiRequest);

impl<S: Send + Sync> FromRequest<S> for Forwarded {
    type Rejection = Response;

    async fn from_request(request: Request, _: &S) -> Result<Self, Self::Rejection> {
        let (parts, body) = request.into_parts();
        let body = axum::body::to_bytes(body, MAX_BODY).await.map_err(|e| {
            to_response(ApiResponse::json(413, json!({ "error": format!("body: {e}") })))
        })?;
        Ok(Forwarded(ApiRequest {
            method: parts.method.as_str().to_uppercase(),
            path: parts.uri.path().to_owned(),
            query: query_pairs(parts.uri.query().unwrap_or("")),
            body: body.to_vec(),
        }))
    }
}

impl OperationInput for Forwarded {}

/// Ask the emulation thread.
async fn forward(shared: &Shared, Forwarded(request): Forwarded) -> ApiResponse {
    let requests = shared.requests.clone();
    tokio::task::spawn_blocking(move || {
        let (reply, answer) = mpsc::channel();
        if requests.send((request, reply)).is_err() {
            return ApiResponse::json(503, json!({ "error": "the emulation is gone" }));
        }
        answer
            .recv_timeout(ANSWER_TIMEOUT)
            .unwrap_or_else(|_| ApiResponse::json(503, json!({ "error": "the emulation did not answer" })))
    })
    .await
    .unwrap_or_else(|e| ApiResponse::json(503, json!({ "error": e.to_string() })))
}

fn to_response(answer: ApiResponse) -> Response {
    let mut response = Response::new(Body::from(answer.body));
    *response.status_mut() = StatusCode::from_u16(answer.status).unwrap_or(StatusCode::INTERNAL_SERVER_ERROR);
    let headers = response.headers_mut();
    let mut set = |name: &str, value: &str| {
        if let (Ok(name), Ok(value)) = (HeaderName::try_from(name), HeaderValue::try_from(value)) {
            headers.insert(name, value);
        }
    };
    set("content-type", answer.content_type);
    set("cache-control", "no-store");
    for (name, value) in &answer.headers {
        set(name, value);
    }
    response
}

// ------------------------------------------------------------------ what describes a route

/// A typed query, `T`: for the description only; the emulation thread parses it.
struct DocQuery<T>(PhantomData<fn() -> T>);

impl<T, S: Send + Sync> FromRequestParts<S> for DocQuery<T> {
    type Rejection = Infallible;

    async fn from_request_parts(_: &mut Parts, _: &S) -> Result<Self, Self::Rejection> {
        Ok(DocQuery(PhantomData))
    }
}

impl<T: JsonSchema> OperationInput for DocQuery<T> {
    fn operation_input(ctx: &mut GenContext, operation: &mut Operation) {
        <axum::extract::Query<T> as OperationInput>::operation_input(ctx, operation);
    }
}

/// A typed JSON body, `T`: for the description only; the emulation thread parses it.
struct DocJson<T>(PhantomData<fn() -> T>);

impl<T, S: Send + Sync> FromRequestParts<S> for DocJson<T> {
    type Rejection = Infallible;

    async fn from_request_parts(_: &mut Parts, _: &S) -> Result<Self, Self::Rejection> {
        Ok(DocJson(PhantomData))
    }
}

impl<T: JsonSchema> OperationInput for DocJson<T> {
    fn operation_input(ctx: &mut GenContext, operation: &mut Operation) {
        <axum::Json<T> as OperationInput>::operation_input(ctx, operation);
    }
}

/// No query, or no body.
struct NoInput;

impl<S: Send + Sync> FromRequestParts<S> for NoInput {
    type Rejection = Infallible;

    async fn from_request_parts(_: &mut Parts, _: &S) -> Result<Self, Self::Rejection> {
        Ok(NoInput)
    }
}

impl OperationInput for NoInput {}

/// A body that is not JSON: `text/plain` ([`TextBody`]) or a file ([`BinaryBody`]).
fn raw_body(operation: &mut Operation, content_type: &str, format: &str) {
    operation.request_body = Some(aide::openapi::ReferenceOr::Item(aide::openapi::RequestBody {
        content: [(
            content_type.to_owned(),
            aide::openapi::MediaType {
                schema: Some(aide::openapi::SchemaObject {
                    json_schema: schemars::json_schema!({ "type": "string", "format": format }),
                    example: None,
                    external_docs: None,
                }),
                ..Default::default()
            },
        )]
        .into_iter()
        .collect(),
        ..Default::default()
    }));
}

/// A `text/plain` body (described by the operation).
struct TextBody;

impl<S: Send + Sync> FromRequestParts<S> for TextBody {
    type Rejection = Infallible;

    async fn from_request_parts(_: &mut Parts, _: &S) -> Result<Self, Self::Rejection> {
        Ok(TextBody)
    }
}

impl OperationInput for TextBody {
    fn operation_input(_: &mut GenContext, operation: &mut Operation) {
        raw_body(operation, "text/plain", "text");
    }
}

/// A file as the body.
struct BinaryBody;

impl<S: Send + Sync> FromRequestParts<S> for BinaryBody {
    type Rejection = Infallible;

    async fn from_request_parts(_: &mut Parts, _: &S) -> Result<Self, Self::Rejection> {
        Ok(BinaryBody)
    }
}

impl OperationInput for BinaryBody {
    fn operation_input(_: &mut GenContext, operation: &mut Operation) {
        raw_body(operation, "application/octet-stream", "binary");
    }
}

/// What a reply is: JSON of a type (`axum::Json<T>`), text, a PNG, a file.
trait ReplyKind {
    fn response(ctx: &mut GenContext, operation: &mut Operation) -> Option<aide::openapi::Response>;
}

impl<T: JsonSchema> ReplyKind for axum::Json<T> {
    fn response(ctx: &mut GenContext, operation: &mut Operation) -> Option<aide::openapi::Response> {
        <axum::Json<T> as OperationOutput>::operation_response(ctx, operation)
    }
}

fn raw_response(description: &str, content_type: &str, format: &str) -> aide::openapi::Response {
    aide::openapi::Response {
        description: description.to_owned(),
        content: [(
            content_type.to_owned(),
            aide::openapi::MediaType {
                schema: Some(aide::openapi::SchemaObject {
                    json_schema: schemars::json_schema!({ "type": "string", "format": format }),
                    example: None,
                    external_docs: None,
                }),
                ..Default::default()
            },
        )]
        .into_iter()
        .collect(),
        ..Default::default()
    }
}

/// Plain text.
struct Text;

impl ReplyKind for Text {
    fn response(_: &mut GenContext, _: &mut Operation) -> Option<aide::openapi::Response> {
        Some(raw_response("text", "text/plain", "text"))
    }
}

/// A PNG image.
struct Png;

impl ReplyKind for Png {
    fn response(_: &mut GenContext, _: &mut Operation) -> Option<aide::openapi::Response> {
        Some(raw_response("a PNG image", "image/png", "binary"))
    }
}

/// A file.
struct Binary;

impl ReplyKind for Binary {
    fn response(_: &mut GenContext, _: &mut Operation) -> Option<aide::openapi::Response> {
        Some(raw_response("the file", "application/octet-stream", "binary"))
    }
}

/// The emulation thread's answer, described as `R` (and an [`ErrorReply`], 400).
struct Reply<R>(ApiResponse, PhantomData<fn() -> R>);

impl<R> Reply<R> {
    async fn of(shared: &Shared, request: Forwarded) -> Self {
        Reply(forward(shared, request).await, PhantomData)
    }
}

impl<R> IntoResponse for Reply<R> {
    fn into_response(self) -> Response {
        to_response(self.0)
    }
}

impl<R: ReplyKind> OperationOutput for Reply<R> {
    type Inner = R;

    fn operation_response(ctx: &mut GenContext, operation: &mut Operation) -> Option<aide::openapi::Response> {
        R::response(ctx, operation)
    }

    fn inferred_responses(
        ctx: &mut GenContext,
        operation: &mut Operation,
    ) -> Vec<(Option<u16>, aide::openapi::Response)> {
        let mut responses: Vec<_> = R::response(ctx, operation).map(|r| (Some(200), r)).into_iter().collect();
        if let Some(mut error) = <axum::Json<ErrorReply> as OperationOutput>::operation_response(ctx, operation) {
            error.description = "the request is wrong: what, and the field at fault".to_owned();
            responses.push((Some(400), error));
        }
        responses
    }
}

/// The event stream.
struct EventStream(Response);

impl IntoResponse for EventStream {
    fn into_response(self) -> Response {
        self.0
    }
}

impl OperationOutput for EventStream {
    type Inner = ();

    fn operation_response(_: &mut GenContext, _: &mut Operation) -> Option<aide::openapi::Response> {
        Some(raw_response("Server-Sent Events (see x-events)", "text/event-stream", "text"))
    }

    fn inferred_responses(
        ctx: &mut GenContext,
        operation: &mut Operation,
    ) -> Vec<(Option<u16>, aide::openapi::Response)> {
        Self::operation_response(ctx, operation).map(|r| (Some(200), r)).into_iter().collect()
    }
}

// ------------------------------------------------------------------ handlers

/// A typed route: `Q` and `B` describe its query and body, `R` its reply; the emulation
/// thread answers.
async fn typed<Q, B, R>(State(shared): State<Shared>, _: Q, _: B, request: Forwarded) -> Reply<R> {
    Reply::of(&shared, request).await
}

/// An unknown path, or a method a path does not take: the emulation thread answers (404, 405),
/// but for a browser's CORS preflight (`OPTIONS`), allowed.
async fn untyped(State(shared): State<Shared>, request: Forwarded) -> Response {
    if request.0.method == "OPTIONS" {
        return preflight();
    }
    to_response(forward(&shared, request).await)
}

/// The page to read the description in.
/// `/mcp`, the Model Context Protocol (see [`super::mcp`]): the emulation thread's to answer as
/// any request, once the revision of the protocol the client says it speaks is one answered.
async fn mcp(State(shared): State<Shared>, request: Request) -> Response {
    let version = request.headers().get("mcp-protocol-version").and_then(|value| value.to_str().ok());
    if let Some(version) = version.filter(|version| !super::mcp::VERSIONS.contains(version)) {
        let supported = super::mcp::VERSIONS.join(", ");
        return to_response(ApiResponse::json(400, json!({ "error": format!("MCP-Protocol-Version {version}: not one of {supported}") })));
    }
    match Forwarded::from_request(request, &()).await {
        Ok(forwarded) => untyped(State(shared), forwarded).await,
        Err(refused) => refused,
    }
}

async fn doc_page() -> Html<&'static str> {
    static PAGE: OnceLock<String> = OnceLock::new();
    Html(PAGE.get_or_init(|| {
        aide::scalar::Scalar::new("/api/doc?format=openapi")
            .with_title("bemu debug API")
            .html()
    }))
}

/// `GET /api/events`: Server-Sent Events, the ones in `?topics=` (default all), a `: ping`
/// comment after 15s of silence.
async fn events(
    State(shared): State<Shared>,
    _: DocQuery<EventsQuery>,
    Forwarded(request): Forwarded,
) -> EventStream {
    let query: EventsQuery = match super::query_as(&request) {
        Ok(query) => query,
        Err(error) => return EventStream(to_response(error.response())),
    };
    let topics = query
        .topics
        .map(|list| list.split(',').filter(|t| !t.is_empty()).map(str::to_owned).collect());
    let Some(queue) = shared.events.subscribe(topics) else {
        let error = format!("too many event clients (max {MAX_SSE_CLIENTS})");
        return EventStream(to_response(ApiResponse::json(503, json!({ "error": error }))));
    };
    // The queue is the emulation's (a mutex and a condition variable): a thread of its own waits
    // on it, and hands the events over until the client is gone.
    let (sender, receiver) = tokio::sync::mpsc::channel::<String>(64);
    let streamed = Arc::clone(&queue);
    let spawned = std::thread::Builder::new()
        .name("debug-server-events".to_owned())
        .spawn(move || {
            let queue = streamed;
            loop {
                let (lock, ready) = &*queue;
                let pending: Vec<String> = {
                    let guard = lock.lock().unwrap();
                    let (mut guard, _) = ready
                        .wait_timeout_while(guard, SSE_HEARTBEAT, |q| q.events.is_empty())
                        .unwrap();
                    guard.events.drain(..).collect()
                };
                let chunk = if pending.is_empty() {
                    ": ping\n\n".to_owned()
                } else {
                    pending.concat()
                };
                if sender.blocking_send(chunk).is_err() {
                    break;
                }
            }
            queue.0.lock().unwrap().closed = true;
        });
    if let Err(e) = spawned {
        // the client's place is given back
        queue.0.lock().unwrap().closed = true;
        let error = format!("cannot stream the events: {e}");
        return EventStream(to_response(ApiResponse::json(503, json!({ "error": error }))));
    }
    let stream = futures_util::stream::unfold(receiver, |mut receiver| async move {
        receiver
            .recv()
            .await
            .map(|chunk| (Ok::<_, Infallible>(chunk), receiver))
    });
    let mut response = Response::new(Body::from_stream(stream));
    let headers = response.headers_mut();
    headers.insert("content-type", HeaderValue::from_static("text/event-stream"));
    headers.insert("cache-control", HeaderValue::from_static("no-store"));
    EventStream(response)
}

#[cfg(test)]
mod test {
    use super::*;

    #[test]
    fn the_typed_routes_are_described_from_their_types() {
        let api = openapi();
        let paths = &api["paths"];
        assert!(paths["/api/ping"]["get"].is_object(), "{api}");
        assert!(paths["/api/z80"]["get"].is_object());
        let set = &paths["/api/z80"]["post"];
        assert!(set["requestBody"].is_object(), "{set}");
        let step = &paths["/api/step"]["post"];
        assert_eq!(step["parameters"][0]["name"], "mode", "{step}");
        assert!(step["responses"]["400"].is_object(), "{step}");
        let schemas = &api["components"]["schemas"];
        for name in ["Ping", "EmuState", "Z80Registers", "SetZ80", "CommandAck", "ErrorReply", "Int"] {
            assert!(schemas[name].is_object(), "{name}: {schemas}");
        }
        // A field's description is its doc comment.
        assert!(schemas["EmuState"]["properties"]["crtc_type"]["description"]
            .as_str()
            .is_some_and(|d| d.contains("CRTC")));
        // The events' data, by event.
        for (event, schema) in bemu_api::EVENTS {
            assert_eq!(api["x-events"][event]["$ref"], format!("#/components/schemas/{schema}"));
            assert!(schemas[schema].is_object(), "{schema}");
        }
        // Bodies that are not JSON, replies that are not JSON.
        assert!(paths["/api/z80_bp"]["post"]["requestBody"]["content"]["text/plain"].is_object());
        assert!(paths["/api/media"]["post"]["requestBody"]["content"]["application/octet-stream"].is_object());
        assert!(paths["/api/screenshot"]["get"]["responses"]["200"]["content"]["image/png"].is_object());
        assert!(paths["/api/events"]["get"]["responses"]["200"]["content"]["text/event-stream"].is_object());
    }

    /// A server on a free port: every request is answered by `answer`, standing for the
    /// emulation thread.
    fn serve(answer: impl Fn(ApiRequest) -> ApiResponse + Send + 'static) -> (Listener, u16) {
        serve_for(Access::default(), answer)
    }

    fn serve_for(access: Access, answer: impl Fn(ApiRequest) -> ApiResponse + Send + 'static) -> (Listener, u16) {
        let (requests, received) = mpsc::channel::<(ApiRequest, Sender<ApiResponse>)>();
        std::thread::spawn(move || {
            for (request, reply) in received {
                let _ = reply.send(answer(request));
            }
        });
        let listener = listen(&access, 0, requests, EventHub::default()).unwrap();
        let port = listener.port;
        (listener, port)
    }

    /// The raw HTTP answer to `request`.
    fn ask(port: u16, request: &str) -> String {
        use std::io::{Read, Write};
        let mut stream = std::net::TcpStream::connect(("127.0.0.1", port)).unwrap();
        stream.write_all(request.as_bytes()).unwrap();
        let mut answer = String::new();
        let _ = stream.read_to_string(&mut answer);
        answer
    }

    #[test]
    fn requests_reach_the_emulation_thread_decoded() {
        let (_listener, port) = serve(|request| {
            ApiResponse::json(
                200,
                json!({ "method": request.method, "path": request.path, "query": request.query,
                        "body": String::from_utf8_lossy(&request.body) }),
            )
        });
        let answer = ask(
            port,
            "POST /api/raster_bp?name=split%20screen&add=1 HTTP/1.1\r\nHost: 127.0.0.1\r\n\
             Origin: http://localhost:8080\r\nContent-Length: 3\r\nConnection: close\r\n\r\nabc",
        );
        assert!(answer.starts_with("HTTP/1.1 200"), "{answer}");
        assert!(answer.contains(r#"["name","split screen"]"#), "{answer}");
        assert!(answer.contains(r#""body":"abc""#), "{answer}");
        // a page of this computer is named in the answer
        assert!(answer.to_ascii_lowercase().contains("access-control-allow-origin: http://localhost:8080"), "{answer}");
    }

    /// A page of another site, or a name that is not this computer's, gets nothing of the machine.
    #[test]
    fn only_this_computer_is_answered() {
        let (_listener, port) = serve(|_| panic!("not for the emulation"));
        for head in [
            "Host: 127.0.0.1\r\nOrigin: https://example.com",
            "Host: example.com:6128",
            "Host: 127.0.0.1.example.com",
        ] {
            let answer = ask(port, &format!("POST /api/quit HTTP/1.1\r\n{head}\r\nConnection: close\r\n\r\n"));
            assert!(answer.starts_with("HTTP/1.1 403"), "{head}: {answer}");
            assert!(!answer.to_ascii_lowercase().contains("access-control-allow-origin"), "{answer}");
        }
        assert!(is_local("localhost:6128") && is_local("[::1]:6128") && is_local("127.0.0.1"));
        let access = Access::default();
        assert!(access.origin_allowed("vscode-webview://abc") && !access.origin_allowed("null"));
    }

    /// A remote debugger: the names and sites allowed are answered, with the token when one is asked.
    #[test]
    fn a_remote_debugger_is_let_in_by_name_and_token() {
        let access = Access {
            allowed: vec!["cpc.local".to_owned(), "https://ide.example".to_owned()],
            token: Some("s3cret".to_owned()),
            ..Access::default()
        };
        let (_listener, port) = serve_for(access, |_| ApiResponse::json(200, json!({ "ok": true })));
        let get = |head: &str, path: &str| ask(port, &format!("GET {path} HTTP/1.1\r\n{head}\r\nConnection: close\r\n\r\n"));
        let status = |answer: String| answer[9..12].to_owned();
        assert_eq!(status(get("Host: cpc.local:6128", "/api/ping")), "401", "no token");
        assert_eq!(status(get("Host: cpc.local:6128", "/api/ping?token=s3cret")), "200");
        assert_eq!(status(get("Host: 192.168.1.20:6128\r\nAuthorization: Bearer s3cret", "/api/ping")), "200");
        assert_eq!(status(get("Host: cpc.local\r\nAuthorization: Bearer wrong", "/api/ping")), "401");
        assert_eq!(status(get("Host: other.local\r\nAuthorization: Bearer s3cret", "/api/ping")), "403");
        let page = get("Host: cpc.local\r\nOrigin: https://ide.example\r\nAuthorization: Bearer s3cret", "/api/ping");
        assert!(page.to_ascii_lowercase().contains("access-control-allow-origin: https://ide.example"), "{page}");
        assert_eq!(status(get("Host: cpc.local\r\nOrigin: https://evil.example\r\nAuthorization: Bearer s3cret", "/api/ping")), "403");
        // the preflight of a page allowed, which cannot carry the token
        let preflight = ask(port, "OPTIONS /api/z80 HTTP/1.1\r\nHost: cpc.local\r\nOrigin: https://ide.example\r\nConnection: close\r\n\r\n");
        assert!(preflight.starts_with("HTTP/1.1 204"), "{preflight}");
        assert!(preflight.to_ascii_lowercase().contains("authorization"), "{preflight}");
    }

    #[test]
    fn a_browser_preflight_is_allowed() {
        let (_listener, port) = serve(|_| panic!("a preflight is not the emulation's"));
        let answer = ask(
            port,
            "OPTIONS /api/z80 HTTP/1.1\r\nHost: 127.0.0.1\r\nOrigin: http://localhost:3000\r\nConnection: close\r\n\r\n",
        );
        assert!(answer.starts_with("HTTP/1.1 204"), "{answer}");
        assert!(answer.to_ascii_lowercase().contains("access-control-allow-methods: get, post, delete"), "{answer}");
    }

    #[test]
    fn the_model_context_protocol_goes_to_the_emulation_thread_with_a_revision_it_speaks() {
        let (_listener, port) = serve(|request| ApiResponse::json(200, json!({ "path": request.path, "method": request.method, "body": request.text() })));
        let post = |headers: &str| {
            ask(port, &format!("POST /mcp HTTP/1.1\r\nHost: 127.0.0.1\r\n{headers}Content-Length: 2\r\nConnection: close\r\n\r\n{{}}"))
        };
        for headers in ["", "MCP-Protocol-Version: 2025-06-18\r\n", "Mcp-Protocol-Version: 2024-11-05\r\n"] {
            let answer = post(headers);
            assert!(answer.starts_with("HTTP/1.1 200") && answer.contains(r#""body":"{}","method":"POST","path":"/mcp""#), "{answer}");
        }
        let answer = post("MCP-Protocol-Version: 1999-01-01\r\n");
        assert!(answer.starts_with("HTTP/1.1 400") && answer.contains("2025-06-18"), "{answer}");
        // its GET (a stream of the server's messages) is the emulation thread's to refuse
        let answer = ask(port, "GET /mcp HTTP/1.1\r\nHost: 127.0.0.1\r\nConnection: close\r\n\r\n");
        assert!(answer.contains(r#""method":"GET","path":"/mcp""#), "{answer}");
        // a page of another site is not answered there either
        let answer = post("Origin: https://elsewhere.example\r\n");
        assert!(answer.starts_with("HTTP/1.1 403"), "{answer}");
    }

    #[test]
    fn an_unknown_path_is_the_emulation_threads_to_answer() {
        let (_listener, port) = serve(|request| ApiResponse::json(404, json!({ "path": request.path })));
        let answer = ask(port, "GET /api/nothing HTTP/1.1\r\nHost: 127.0.0.1\r\nConnection: close\r\n\r\n");
        assert!(answer.starts_with("HTTP/1.1 404"), "{answer}");
        assert!(answer.contains(r#""path":"/api/nothing""#), "{answer}");
    }
}
