//! The monitor: a line of text in, text out, with the commands of
//! [VICE's monitor](https://vice-emu.sourceforge.io/vice_12.html), their names and their short
//! forms, for a Z80 and a CPC. The terminal (`--console`) and `POST /api/monitor` run the same
//! lines; a command does what the menus and the rest of the API do, through them where they can.
//!
//! As in VICE: a number is hexadecimal unless it says otherwise (`+10` decimal, `%1010` binary;
//! `$`, `&`, `#` and `0x` are accepted before hexadecimal digits), a label is written `.name`
//! (`name` alone where it cannot be read as a number), a register `.pc`, `.hl`... The conditions
//! of the checkpoints and `print` are in the language of bemu's breakpoints ([`Condition`]),
//! where a number is decimal unless written `&12` or `#12`.
//!
//! Not VICE's: its disk drives as memory spaces, the PETSCII displays, the user port. A
//! checkpoint's number is the one the Breakpoints window and `/api/breakpoints` give it.

use std::fmt::Write as _;
use std::ops::Range;
use std::sync::Arc;

use bemu_core::motherboard::{disassemble_bytes, CpcModel};

use super::*;

/// What `POST /api/monitor` answers.
#[derive(Debug, Default, Clone, PartialEq, Eq, serde::Serialize)]
#[cfg_attr(not(target_arch = "wasm32"), derive(schemars::JsonSchema))]
pub struct MonitorAnswer {
    /// What the commands printed.
    pub output: String,
    /// What was wrong with a line: the lines before it ran, those after it did not.
    pub error: Option<String>,
    /// The machine runs: a command resumed it and it has not stopped since.
    pub running: bool,
    /// The monitor's prompt: where the program counter is.
    pub prompt: String,
    pub cmd_seq: u64,
}

/// A step asked several times over.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Repeat {
    Step,
    Next,
}

/// What the monitor keeps from a line to the next.
#[derive(Default)]
pub(super) struct MonitorState {
    /// Where `mem`, `i` and `disass` go on from when they are given no address.
    dot: Option<u16>,
    /// The T-states at the last `stopwatch reset`.
    stopwatch: usize,
    /// The steps still to make, of a `step` or a `next` with a count.
    repeat: Option<(Repeat, u32)>,
    /// What the machine printed while it ran: each instruction of a counted step.
    log: String,
    /// Why the machine stopped last.
    stopped: Option<String>,
    /// A command of this request made the machine run: its answer may wait for the stop.
    resumed: bool,
    /// A request whose answer waits for the machine to stop: what it printed so far, and since
    /// when it waits.
    waiting: Option<(Sender<ApiResponse>, String, Instant, Option<Value>)>,
    /// The console of the Monitor window: the lines typed there and what was answered, the
    /// oldest first. Empty until a line is typed in it ([`DebugServer::monitor_typed`]).
    console: VecDeque<MonitorLine>,
    /// The lines the console was ever given.
    console_lines: u64,
    /// A line of the Monitor window is running: what it may draw is kept, with where its text
    /// is in the output.
    showing: bool,
    shown: Vec<(Range<usize>, MonitorShown)>,
    /// The base of a number with nothing before it (`radix`): 0, as at first, is 16.
    radix: u32,
    /// The lines the checkpoints just crossed are to run (`command`).
    hit_commands: Vec<String>,
    /// The lines of a command file still to run (`playback`): the ones after a line that made
    /// the machine run wait for it to stop.
    playback: VecDeque<String>,
    /// The lines typed since `record`, and the file `stop` writes them to.
    recording: Option<(String, Vec<String>)>,
    /// `a` was given: the lines are instructions, put from this address on, until an empty one.
    assembling: Option<u16>,
    /// Where the lines that are not typed at the keyboard may read and write files.
    files: Files,
    /// The lines being run are not the keyboard's: a request's, or lines one left to run.
    confined: bool,
    /// A request gave lines: the ones that run later on their own (a file played, a
    /// checkpoint's) may be its.
    asked: bool,
    /// A tool of an assistant is being answered: it does not close the emulator.
    tool_call: bool,
}

/// Where the monitor's lines that come from a request (the API, an assistant) may read and
/// write files on this computer: the lines typed at the keyboard go anywhere their user does.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Files {
    Anywhere,
    /// This folder and what is in it.
    Under(std::path::PathBuf),
}

impl Default for Files {
    /// The folder bemu was started in.
    fn default() -> Self {
        Files::Under(std::env::current_dir().unwrap_or_else(|_| ".".into()))
    }
}

impl Files {
    /// Whether the file `name` (there or to make) is one a request may name; why not otherwise.
    pub fn allows(&self, name: &str) -> Result<(), String> {
        let Files::Under(root) = self else { return Ok(()) };
        let refused = || format!("{name}: outside {} (the folder the debug server's callers have: --debug-files)", root.display());
        let root = root.canonicalize().map_err(|_| refused())?;
        let path = std::path::Path::new(name);
        // where it really is, its links followed; a file to make is in the folder it names
        let real = match path.canonicalize() {
            Ok(real) => real,
            Err(_) if path.symlink_metadata().is_ok() => return Err(refused()),
            Err(_) => {
                let folder = match path.parent() {
                    Some(folder) if !folder.as_os_str().is_empty() => folder,
                    _ => std::path::Path::new("."),
                };
                folder.canonicalize().map_err(|_| refused())?.join(path.file_name().ok_or_else(refused)?)
            }
        };
        if real.starts_with(&root) { Ok(()) } else { Err(refused()) }
    }
}

/// The most bytes of a text file read (labels, lines to play).
const TEXT_BYTES: u64 = 16 << 20;
/// The most bytes of a file loaded in memory: the 64K, and a header.
const LOADED_BYTES: u64 = 0x10000 + 128;

/// What a file named in a line is for.
#[derive(Clone, Copy)]
enum FileUse {
    /// Read, when it has no more bytes than these.
    Read(u64),
    Write,
}

impl MonitorState {
    fn radix(&self) -> u32 {
        if self.radix == 0 { 16 } else { self.radix }
    }
}

/// The most lines of command files waiting: a file that plays itself ends there.
const PLAYBACK_LINES: usize = 10_000;

/// The lines the console keeps.
const CONSOLE_LINES: usize = 2000;

/// What a line of the monitor's console is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MonitorLineKind {
    /// A line typed, after its prompt.
    Typed,
    /// What the monitor answered, or told of a machine that ran.
    Said,
    /// What was wrong with a line.
    Wrong,
}

/// A line of the monitor's console ([`DebugServer::monitor_console`]).
#[derive(Debug, Clone, PartialEq)]
pub struct MonitorLine {
    /// Its number among all the lines the console was given: it goes on when the oldest are
    /// forgotten.
    pub number: u64,
    pub kind: MonitorLineKind,
    pub text: String,
    /// What the window draws in place of the text, which then holds all its lines.
    pub shown: Option<Arc<MonitorShown>>,
}

/// An answer a window has better than text for, as the machine was when the line was run.
#[derive(Debug, PartialEq)]
pub enum MonitorShown {
    /// The instructions of `disass`: each address and its bytes, with the program counter and
    /// the flags of then.
    Listing { rows: Vec<(u16, Vec<u8>)>, pc: u16, f: u8 },
    /// A chip of `io`: the state of the whole board ([`Motherboard::save_state`]), for a
    /// machine of this model and RAM expansion to take, and where the beam was.
    Chip { chip: &'static str, model: CpcModel, ram_banks: Option<usize>, state: Vec<u8>, beam: Option<Beam> },
}

/// How long the answer of `POST /api/monitor` waits for a machine that runs to stop (the server
/// gives a request up after 5 s).
const ANSWER_WAIT: std::time::Duration = std::time::Duration::from_secs(2);

/// A command: its name, its short forms, what it takes and what it does.
struct Spec {
    name: &'static str,
    short: &'static [&'static str],
    takes: &'static str,
    about: &'static str,
}

const fn spec(name: &'static str, short: &'static [&'static str], takes: &'static str, about: &'static str) -> Spec {
    Spec {
        name,
        short,
        takes,
        about,
    }
}

const COMMANDS: &[Spec] = &[
    spec("help", &["?"], "[<command>]", "The commands, or one in detail."),
    spec("print", &["p"], "<expression>", "The value of an expression (bemu's condition language: HL, peek(HL), A + 0x10)."),
    spec("~", &["convert"], "<number>", "A number in hexadecimal, decimal, octal and binary."),
    spec("radix", &["rad"], "[h|d|o|b]", "The base of the numbers typed with nothing before them: hexadecimal (as at first), decimal, octal, binary; with nothing, the one chosen."),
    spec("exit", &["x"], "", "Leave the monitor: the machine runs."),
    spec("quit", &["q"], "", "Leave the emulator."),
    spec("goto", &["g"], "[<address>]", "Run from an address, or from where the machine is."),
    spec("step", &["z"], "[<count>]", "Run one instruction (or count), entering the calls."),
    spec("next", &["n"], "[<count>]", "Run one instruction (or count), a CALL, an RST or a block loop as a whole."),
    spec("return", &["ret"], "", "Run until the current routine returns."),
    spec("until", &["un"], "[<address>]", "Run to an address, once; with none, list the checkpoints."),
    spec("registers", &["r"], "[<register> = <number> [, <register> = <number>]*]", "The Z80's registers, or set some (pc sp ix iy af bc de hl af' bc' de' hl', a f b c d e h l i r, iff1 iff2 im)."),
    spec("reset", &[], "[0|1]", "Reset the machine, which then runs: 0 the reset button (the default), 1 off and on."),
    spec("a", &["assemble"], "<address> [<instruction> [: <instruction>]*]", "Assemble instructions into memory. The lines that follow are instructions too, each put after the one before, until an empty line."),
    spec("backtrace", &["bt"], "", "The calls the stack holds, the last one first: the routine called, where from, where it returns."),
    spec("stopwatch", &["sw"], "[reset]", "The time run since the last `stopwatch reset`, in NOPs (microseconds) and T-states."),
    spec("cpuhistory", &["chis"], "[<count>]", "The last instructions run (10 hexadecimal, 16, by default); the first look starts keeping them."),
    spec("io", &[], "[crtc|ga|psg|fdc|asic]", "The state of a chip."),
    spec("bank", &[], "", "What each 16K of the Z80's memory reads and writes."),
    spec("mem", &["m"], "[<address> [<address>]]", "Memory in hexadecimal and as text."),
    spec("i", &["text"], "[<address> [<address>]]", "Memory as text."),
    spec(">", &["write"], "[<address>] <data_list>", "Write bytes (numbers, \"texts\") at an address."),
    spec("fill", &["f"], "<address> <address> <data_list>", "Fill a range with bytes, repeated."),
    spec("hunt", &["h"], "<address> <address> <data_list>", "Look for bytes in a range (xx: any byte)."),
    spec("compare", &["c"], "<address> <address> <address>", "Compare a range with the memory at another address."),
    spec("move", &["t"], "<address> <address> <address>", "Copy a range to another address (they may overlap)."),
    spec("disass", &["d"], "[<address> [<address>]]", "Disassemble."),
    spec("break", &["bk"], "[load|store|exec|in|out] [<address> [<address>]] | vsync|hsync|sync|line|frame|interrupt [if <condition>]", "Stop when an address is run (the default), read, written, a port read or written, or at an event of the board (sync: the Gate Array's, line and frame: the beam's); with nothing, list the checkpoints."),
    spec("watch", &["w"], "[load|store|in|out] [<address> [<address>]] [if <condition>]", "Stop when an address is read or written (both by default)."),
    spec("trace", &["tr"], "[load|store|exec|in|out] [<address> [<address>]] | vsync|hsync|sync|line|frame|interrupt [if <condition>]", "Tell when an address is run (the default), read or written, or an event comes, without stopping."),
    spec("counter", &["cnt"], "[new <name> [on <trigger>] [reset <trigger>] [backup <variable>] | start|stop|reset|delete <name> | history <name> [<count>]]", "The counters; or define one: what it counts (nop, the default), what resets it, the variable that keeps what it had. A trigger: nop, line, frame, vsync, hsync, sync, interrupt, a variable (each time it is written), <variable>=<value>, or if <expression>, a breakpoint's condition: each time it begins to hold (counter new calls on if PC = &4000)."),
    spec("variable", &["var"], "[<name> [= <expression>]]", "The variables, or one, or write it."),
    spec("delete", &["del"], "[<checknum>]", "Remove a checkpoint, or all of them."),
    spec("condition", &["cond"], "<checknum> if <condition>", "Give a checkpoint a condition."),
    spec("ignore", &[], "<checknum> [<count>]", "Have a checkpoint let its next crossings (1 by default) pass."),
    spec("enable", &["en"], "[<checknum>]", "Have a checkpoint act again, or all of them."),
    spec("disable", &["dis"], "[<checknum>]", "Keep a checkpoint, or all of them, with nothing done when it is crossed."),
    spec("command", &[], "<checknum> \"<command>\"", "A line of the monitor run each time a checkpoint acts (\"\": none)."),
    spec("record", &["rec"], "\"<file>\"", "Keep the lines typed from now on, for `stop` to write them to a file."),
    spec("stop", &[], "", "End `record`: its lines are written."),
    spec("playback", &["pb"], "\"<file>\"", "Run the lines of a file; the ones after a line that runs the machine wait for it to stop."),
    spec("load", &["l"], "\"<file>\" [0] [<address>]", "Put a file in memory: where its AMSDOS header says, or at an address."),
    spec("bload", &["bl"], "\"<file>\" [0] <address>", "Put a file in memory at an address, whole (no header looked for)."),
    spec("save", &["s"], "\"<file>\" [0] <address> <address>", "Write a range to a file, with an AMSDOS header."),
    spec("bsave", &["bs"], "\"<file>\" [0] <address> <address>", "Write a range to a file, with no header."),
    spec("dump", &[], "\"<file>\"", "Save the machine's state in a snapshot (SNA)."),
    spec("undump", &[], "\"<file>\"", "Load a snapshot."),
    spec("attach", &[], "\"<file>\"", "Open a disc, a tape, a cartridge, a snapshot or a program, as File > Open does."),
    spec("autostart", &[], "\"<file>\"", "Open a file and start what it holds."),
    spec("screenshot", &["scrsh"], "\"<file>\"", "Save the last frame as a PNG."),
    spec("keybuf", &[], "<text>", "Type a text on the CPC's keyboard (\\n: RETURN)."),
    spec("add_label", &["al"], "<address> <label>", "Name an address."),
    spec("delete_label", &["dl"], "<label>", "Forget a name."),
    spec("comment", &["com"], "<address> [text]", "Comment an address (no text: forget its comment)."),
    spec("number", &["num"], "<address> [off]", "Keep the operand of the instruction there as a number, not a label (off: name it again)."),
    spec("load_labels", &["ll"], "\"<file>\"", "Read the names of a symbol file (name equ value...), the comments and numbers of a project file."),
    spec("save_labels", &["sl"], "\"<file>\"", "Write the names, the comments and the numbers to a file (a symbol file to other tools)."),
    spec("show_labels", &["shl"], "[text]", "The names given; with a text, the ones that hold it, the firmware's too."),
    spec("clear_labels", &["cl"], "", "Forget every name."),
    spec("warp", &[], "[on|off|toggle]", "Full speed, or real time."),
    spec("cartfreeze", &[], "", "Press the Multiface's stop button."),
    spec("tapectrl", &[], "<command>", "The cassette deck: 0 stop, 1 play, 3 rewind."),
];

/// The command named `word`: by its name, a short form, or the start of its word when no other
/// command's word starts so (`reg`, `back`).
fn command_named(word: &str) -> Option<&'static Spec> {
    let exact = COMMANDS
        .iter()
        .find(|spec| spec.name == word || spec.short.contains(&word));
    exact.or_else(|| {
        let mut starting = COMMANDS.iter().filter(|spec| word.len() > 1 && spec.word().starts_with(word));
        starting.next().filter(|_| starting.next().is_none())
    })
}

impl Spec {
    /// The command as a word: its name, or for the ones named by a sign or a letter (`>`, `~`,
    /// `i`) the word that stands for it.
    fn word(&self) -> &'static str {
        match self.short {
            [word, ..] if self.name.len() == 1 => word,
            _ => self.name,
        }
    }
}

/// What may be typed next on a line of the monitor (see [`MonitorCompleter::complete`]).
#[derive(Debug, Default, Clone, PartialEq, Eq, serde::Serialize)]
#[cfg_attr(not(target_arch = "wasm32"), derive(schemars::JsonSchema))]
pub struct MonitorCompletion {
    /// Where the word being typed starts in the line: what a candidate replaces, from there to
    /// the line's end.
    pub start: usize,
    /// What that word may be, in alphabetical order: commands, their keywords, registers,
    /// labels, files. One that is complete ends with a space.
    pub candidates: Vec<String>,
}

/// What a place of a line takes.
enum Taken {
    Nothing,
    Commands,
    /// The registers `registers` sets.
    Registers,
    /// Words of the command's own.
    Words(&'static [&'static str]),
    /// An address: a label, or a register after a dot.
    Address,
    /// An address, or one of the command's words.
    AddressOr(&'static [&'static str]),
    /// A label the user gave.
    Label,
    /// A variable of the debugger.
    Variable,
    File,
}

/// The words that start a part of a counter's definition.
const COUNTER_PARTS: &[&str] = &["backup", "on", "reset"];
const COUNTER_TRIGGERS: &[&str] = &[
    "frame",
    "hsync",
    "if",
    "interrupt",
    "line",
    "nop",
    "sync",
    "vsync",
];

fn is_counter_part(word: &str) -> bool {
    COUNTER_PARTS
        .iter()
        .any(|part| word.eq_ignore_ascii_case(part))
}

/// The expression that a line of the monitor ends with.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ExpressionPlace {
    /// Where it starts, in bytes.
    pub at: usize,
    /// It may name what a memory or I/O access has (`VALUE`).
    pub access: bool,
    /// It is a counter's: the other parts of its definition may follow.
    counter: bool,
}

/// Where the expression at the end of `line` starts, when there is one: what `print` and
/// `variable NAME =` take, a condition or a trigger after `if`.
pub fn expression_in(line: &str) -> Option<ExpressionPlace> {
    let indent = line.len() - line.trim_start().len();
    let end = indent + line[indent..].find(char::is_whitespace)?;
    let name = command_named(&line[indent..end].to_ascii_lowercase())?.name;
    let rest = &line[end..];
    let place = |at| {
        Some(ExpressionPlace {
            at,
            access: false,
            counter: false,
        })
    };
    match name {
        "print" => place(end),
        "variable" => place(end + rest.find('=')? + 1),
        "break" | "watch" | "trace" | "condition" => {
            let (_, condition) = condition_of(rest)?;
            Some(ExpressionPlace {
                at: line.len() - condition.len(),
                access: true,
                counter: false,
            })
        }
        "counter" => {
            // after the last word that starts a part of the definition
            let mut part = None;
            let (mut word_at, mut number) = (None, 0);
            for (at, c) in rest.char_indices() {
                if !c.is_whitespace() {
                    word_at.get_or_insert(at);
                    continue;
                }
                let Some(from) = word_at.take() else { continue };
                let word = &rest[from..at];
                match number {
                    0 if !word.eq_ignore_ascii_case("new") => return None,
                    0 | 1 => {}
                    _ if is_counter_part(word) => part = Some((at, None)),
                    _ => {
                        if let Some((_, first @ None)) = &mut part {
                            *first = Some((word.eq_ignore_ascii_case("if"), at));
                        }
                    }
                }
                number += 1;
            }
            match part? {
                (_, Some((true, at))) => Some(ExpressionPlace {
                    at: end + at,
                    access: false,
                    counter: true,
                }),
                _ => None,
            }
        }
        _ => None,
    }
}

/// The accesses `watch` stops at, and what starts its condition.
const WATCH_WORDS: &[&str] = &["load", "store", "in", "out", "if"];
/// The accesses and the events of a checkpoint, and what starts its condition.
const CHECKPOINT_WORDS: &[&str] = &[
    "load",
    "store",
    "exec",
    "in",
    "out",
    "vsync",
    "hsync",
    "sync",
    "line",
    "frame",
    "interrupt",
    "if",
];
/// The registers `registers` sets.
const REGISTERS: &[&str] = &[
    "pc", "sp", "ix", "iy", "af", "bc", "de", "hl", "af'", "bc'", "de'", "hl'", "a", "f", "b", "c", "d", "e", "h", "l", "i", "r", "iff1",
    "iff2", "im",
];
/// The registers that are addresses (`.pc`, `.hl`).
const ADDRESS_REGISTERS: &[&str] = &["pc", "sp", "ix", "iy", "af", "bc", "de", "hl"];

/// What the word after `before` words of `spec`'s line is, an expression aside
/// ([`expression_in`]).
fn taken(spec: &Spec, before: usize) -> Taken {
    match (spec.name, before) {
        ("help", 0) => Taken::Commands,
        // `hl = 1234, a = 0`: a name, the sign, the value
        ("registers", at) if at % 3 == 0 => Taken::Registers,
        ("watch", _) => Taken::AddressOr(WATCH_WORDS),
        ("break" | "trace", _) => Taken::AddressOr(CHECKPOINT_WORDS),
        ("io", 0) => Taken::Words(&["asic", "crtc", "fdc", "ga", "psg"]),
        ("warp", 0) => Taken::Words(&["off", "on", "toggle"]),
        ("counter", 0) => Taken::Words(&["delete", "history", "new", "reset", "start", "stop"]),
        ("variable", 0) => Taken::Variable,
        ("stopwatch", 0) => Taken::Words(&["reset"]),
        ("radix", 0) => Taken::Words(&["b", "d", "h", "o"]),
        ("number", 1) => Taken::Words(&["off", "on"]),
        ("delete_label", 0) => Taken::Label,
        (
            "load" | "bload" | "save" | "bsave" | "dump" | "undump" | "attach" | "autostart" | "screenshot" | "load_labels"
            | "save_labels" | "record" | "playback",
            0,
        ) => Taken::File,
        ("load" | "bload" | "save" | "bsave", _) => Taken::Address,
        ("goto" | "until" | "mem" | "i" | ">" | "fill" | "hunt" | "compare" | "move" | "disass", _) | ("add_label" | "comment" | "number", 0) => {
            Taken::Address
        }
        _ => Taken::Nothing,
    }
}

/// The files `typed` may be going to name, as texts in double quotes: the ones of its folder
/// that start as it does. A folder ends with its `/` and stays open, to go on in it.
#[cfg(not(target_arch = "wasm32"))]
fn files(typed: &str, allowed: Option<&Files>) -> Vec<String> {
    let path = typed.strip_prefix('"').unwrap_or(typed);
    let (folder, start) = path.rsplit_once('/').map_or(("", path), |(folder, start)| (&path[..=folder.len()], start));
    // (a folder a request may not name is not listed for it either)
    if allowed.is_some_and(|allowed| allowed.allows(&format!("{folder}.")).is_err()) {
        return Vec::new();
    }
    let Ok(entries) = std::fs::read_dir(if folder.is_empty() { "." } else { folder }) else {
        return Vec::new();
    };
    entries
        .flatten()
        .filter_map(|entry| {
            let name = entry.file_name().into_string().ok()?;
            // (the hidden ones only once their dot is typed)
            if !name.starts_with(start) || (name.starts_with('.') && !start.starts_with('.')) {
                return None;
            }
            Some(match entry.path().is_dir() {
                true => format!("\"{folder}{name}/"),
                false => format!("\"{folder}{name}\" "),
            })
        })
        .collect()
}

#[cfg(target_arch = "wasm32")]
fn files(_typed: &str, _allowed: Option<&Files>) -> Vec<String> {
    Vec::new()
}

/// What completes the lines of the monitor: its commands and what each takes, with the labels
/// known when it was made ([`DebugServer::monitor_completer`]). It owns what it needs, for a
/// prompt that completes while the debugger is elsewhere.
pub struct MonitorCompleter {
    /// The labels given, in alphabetical order.
    labels: Vec<String>,
    firmware: Option<&'static bemu_base::symbols::SymbolTable>,
    /// The lines are instructions (after `a`): what they name is a label.
    assembling: bool,
    /// The files proposed are those a request may name.
    files: Option<Files>,
    /// The counters and the variables the expressions may name.
    counters: CounterBank,
}

impl MonitorCompleter {
    /// What the last word of `line` (the text before the cursor) may be: the commands for the
    /// first word (a short form gives its word: `z` is `step`), then what the command takes
    /// there. The firmware's names are among the labels once a letter is typed.
    pub fn complete(&self, line: &str) -> MonitorCompletion {
        let none = MonitorCompletion {
            start: line.len(),
            candidates: Vec::new(),
        };
        if self.assembling {
            // the last name of an instruction, once it has its mnemonic
            let start = line
                .char_indices()
                .rev()
                .find(|(_, c)| !(c.is_alphanumeric() || *c == '_' || *c == '.'))
                .map_or(0, |(at, c)| at + c.len_utf8());
            let first = line[..start].rsplit(':').next().is_some_and(|before| before.trim().is_empty());
            return if first { none } else { self.candidates(Taken::Label, &line[start..], start) };
        }
        if let Some(place) = expression_in(line) {
            return self.in_expression(line, &place);
        }
        let indent = line.len() - line.trim_start().len();
        let body = &line[indent..];
        // the command: a sign needs no space after it
        let command_end = match body.chars().next() {
            Some('>' | '~') => 1,
            _ => match body.find(char::is_whitespace) {
                Some(end) => end,
                None => return self.candidates(Taken::Commands, body, indent),
            },
        };
        let Some(spec) = command_named(&body[..command_end].to_ascii_lowercase()) else {
            return none;
        };
        // the words after it: how many are whole, and where the one being typed starts
        let rest_at = indent + command_end;
        let (mut before, mut quoted) = (0, false);
        let mut word_at: Option<usize> = None;
        for (at, c) in line[rest_at..].char_indices() {
            let at = rest_at + at;
            if quoted {
                if c == '"' {
                    (quoted, word_at, before) = (false, None, before + 1);
                }
            } else if c.is_whitespace() || c == ',' {
                if word_at.take().is_some() {
                    before += 1;
                }
            } else if word_at.is_none() {
                (quoted, word_at) = (c == '"', Some(at));
            }
        }
        let start = word_at.unwrap_or(line.len());
        let taken = match (spec.name, line[rest_at..start].split_whitespace().last()) {
            // a counter's definition: a trigger, a variable, or the word that starts another part
            ("counter", Some(last)) if before >= 2 && !is_counter_part(last) => {
                Taken::Words(COUNTER_PARTS)
            }
            ("counter", Some(last)) if before >= 2 && last.eq_ignore_ascii_case("backup") => {
                Taken::Variable
            }
            ("counter", Some(_)) if before >= 2 => Taken::Words(COUNTER_TRIGGERS),
            _ => taken(spec, before),
        };
        self.candidates(taken, &line[start..], start)
    }

    /// What the end of `line` may be, in the expression at `place`.
    fn in_expression(&self, line: &str, place: &ExpressionPlace) -> MonitorCompletion {
        let text = &line[place.at..];
        let proposals = vocabulary::proposals(text, &self.counters, place.access);
        let start = place.at + proposals.start;
        let typed = line[start..].to_ascii_uppercase();
        let is_start = |word: &str| word.to_ascii_uppercase().starts_with(&typed);
        let mut candidates: Vec<String> = proposals
            .words
            .into_iter()
            .map(|word| word.text)
            .filter(|word| is_start(word))
            .collect();
        if place.counter && proposals.after_value {
            let parts = COUNTER_PARTS.iter().filter(|word| is_start(word));
            candidates.extend(parts.map(|word| format!("{word} ")));
        }
        candidates.sort();
        candidates.dedup();
        MonitorCompletion { start, candidates }
    }

    /// The candidates of a kind for the word `typed`, which starts at `start`.
    fn candidates(&self, taken: Taken, typed: &str, start: usize) -> MonitorCompletion {
        let lower = typed.to_ascii_lowercase();
        let among = |words: &[&str]| -> Vec<String> {
            words
                .iter()
                .filter(|word| word.starts_with(&lower))
                .map(|word| format!("{word} "))
                .collect()
        };
        let mut candidates = match taken {
            Taken::Nothing => Vec::new(),
            Taken::Commands => {
                let words: Vec<&str> = COMMANDS.iter().map(Spec::word).collect();
                let mut found = among(&words);
                // a short form is its command's word
                if let (true, Some(spec)) = (found.is_empty(), command_named(&lower)) {
                    found.push(format!("{} ", spec.word()));
                }
                found
            }
            Taken::Registers => REGISTERS
                .iter()
                .filter(|register| register.starts_with(&lower))
                .map(|register| format!("{register} = "))
                .collect(),
            Taken::Words(words) => among(words),
            Taken::Address => self.addresses(typed),
            Taken::AddressOr(words) => {
                let mut found = among(words);
                found.extend(self.addresses(typed));
                found
            }
            Taken::Label => self.labels(typed, false),
            Taken::Variable => {
                let names = self
                    .counters
                    .variables()
                    .into_iter()
                    .map(|id| self.counters.variable_name(id).to_owned());
                names
                    .filter(|name| name.to_ascii_lowercase().starts_with(&lower))
                    .collect()
            }
            Taken::File => files(typed, self.files.as_ref()),
        };
        candidates.sort();
        candidates.dedup();
        MonitorCompletion { start, candidates }
    }

    /// The labels that start as `typed` does, whatever the case, written as it is (after a dot
    /// or not); the firmware's too (`all`) once a letter is typed.
    fn labels(&self, typed: &str, all: bool) -> Vec<String> {
        let (dot, start) = typed.strip_prefix('.').map_or(("", typed), |start| (".", start));
        let starts = |label: &&str| label.len() >= start.len() && label.as_bytes()[..start.len()].eq_ignore_ascii_case(start.as_bytes());
        let own = self.labels.iter().map(String::as_str).filter(starts);
        let firmware = self.firmware.filter(|_| all && !start.is_empty());
        let firmware = firmware.into_iter().flat_map(|names| names.iter().map(|(label, _)| label).collect::<Vec<_>>());
        own.chain(firmware.filter(starts)).map(|label| format!("{dot}{label}")).collect()
    }

    /// The labels, and after a dot the registers that are addresses (`.pc`, `.hl`).
    fn addresses(&self, typed: &str) -> Vec<String> {
        let mut found = self.labels(typed, true);
        if let Some(start) = typed.strip_prefix('.') {
            let start = start.to_ascii_lowercase();
            found.extend(ADDRESS_REGISTERS.iter().filter(|register| register.starts_with(&start)).map(|register| format!(".{register}")));
        }
        found
    }
}

/// What a line that ran leaves the machine doing.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Flow {
    /// As it was.
    Stay,
    /// Running until something stops it: the lines after this one are not run.
    Run,
    /// Running to a place it is about to reach (a step, the end of a routine, an address): the
    /// lines after this one are not run, and the answer waits for it.
    Reach,
}

/// The words of a line: split at spaces and commas, a text in double quotes kept whole (with
/// its quotes).
fn words(text: &str) -> Vec<&str> {
    let mut words = Vec::new();
    let mut rest = text.trim_start();
    while !rest.is_empty() {
        let end = match rest.strip_prefix('"') {
            Some(inside) => inside.find('"').map_or(rest.len(), |end| end + 2),
            None => rest
                .find(|c: char| c.is_whitespace() || c == ',')
                .unwrap_or(rest.len()),
        };
        if end > 0 {
            words.push(&rest[..end]);
        }
        rest = rest[end..].trim_start_matches(|c: char| c.is_whitespace() || c == ',');
    }
    words
}

#[cfg(test)]
fn number(text: &str) -> Option<u32> {
    number_in(text, 16)
}

/// A number as VICE writes them: `+` leads a decimal one, `%` a binary one, `$`, `&`, `#` and
/// `0x` a hexadecimal one; with nothing before it, it is in the base `radix` (16 at first).
///
/// Read by the parser every number of bemu goes through ([`bemu_base::numbers`]): `+` is the
/// monitor's own mark.
fn number_in(text: &str, radix: u32) -> Option<u32> {
    match text.strip_prefix('+') {
        Some(decimal) => bemu_base::numbers::parse_in(decimal, 10).filter(|_| decimal.bytes().all(|c| c.is_ascii_digit())),
        None => bemu_base::numbers::parse_in(text, radix),
    }
}

/// `rest` cut at its `if` (a word of its own, in any case): what is before, and the condition.
fn condition_of(rest: &str) -> Option<(&str, &str)> {
    let mut from = 0;
    while let Some(at) = rest[from..].to_ascii_lowercase().find("if").map(|at| at + from) {
        let (before, after) = (&rest[..at], &rest[at + 2..]);
        let alone = before.chars().next_back().is_none_or(char::is_whitespace) && after.starts_with(char::is_whitespace);
        // (not in a text between quotes: a file's name)
        if alone && before.matches('"').count() % 2 == 0 {
            return Some((before, after));
        }
        from = at + 2;
    }
    None
}

/// The text between the double quotes of `word` (a file's name).
fn quoted(word: &str) -> Result<&str, String> {
    word.strip_prefix('"')
        .and_then(|rest| rest.strip_suffix('"'))
        .ok_or_else(|| format!("{word}: a name is written in double quotes"))
}

/// A list of bytes: numbers (one byte up to FF, two above, low byte first) and "texts". `xx` is
/// any byte, where `wildcards` are taken.
fn data_list(words: &[&str], wildcards: bool, radix: u32) -> Result<Vec<Option<u8>>, String> {
    let mut data = Vec::new();
    for word in words {
        if let Some(text) = word.strip_prefix('"') {
            let text = text.strip_suffix('"').unwrap_or(text);
            data.extend(text.bytes().map(Some));
        } else if wildcards && word.eq_ignore_ascii_case("xx") {
            data.push(None);
        } else {
            match number_in(word, radix) {
                Some(byte @ 0..=0xff) => data.push(Some(byte as u8)),
                Some(word @ 0x100..=0xffff) => {
                    data.push(Some(word as u8));
                    data.push(Some((word >> 8) as u8));
                }
                _ => return Err(format!("{word}: not a byte, a word or a \"text\"")),
            }
        }
    }
    if data.is_empty() {
        return Err("no data given".to_owned());
    }
    Ok(data)
}

/// A byte as a character of a text display.
fn shown(byte: u8) -> char {
    if (0x20..0x7f).contains(&byte) {
        byte as char
    } else {
        '.'
    }
}

/// An AMSDOS header for a binary file `name` of `length` bytes loaded at `load`.
fn amsdos_header(name: &str, load: u16, length: u16) -> [u8; 128] {
    let mut header = [0u8; 128];
    let file = std::path::Path::new(name);
    let part = |part: Option<&std::ffi::OsStr>| {
        part.and_then(|part| part.to_str())
            .unwrap_or("")
            .to_ascii_uppercase()
    };
    let (stem, extension) = (part(file.file_stem()), part(file.extension()));
    header[1..12].fill(b' ');
    for (to, from) in header[1..9].iter_mut().zip(stem.bytes()) {
        *to = from;
    }
    for (to, from) in header[9..12].iter_mut().zip(extension.bytes()) {
        *to = from;
    }
    // a binary file
    header[18] = 2;
    header[21..23].copy_from_slice(&load.to_le_bytes());
    header[24..26].copy_from_slice(&length.to_le_bytes());
    header[26..28].copy_from_slice(&load.to_le_bytes());
    header[64..66].copy_from_slice(&length.to_le_bytes());
    let sum: u16 = header[..67].iter().map(|byte| u16::from(*byte)).sum();
    header[67..69].copy_from_slice(&sum.to_le_bytes());
    header
}

impl DebugServer {
    /// Run the `lines` of monitor commands, one after the other, until one makes the machine
    /// run or is wrong (a line that starts with `;` is a comment).
    pub fn monitor(&mut self, lines: &str, motherboard: &mut Motherboard) -> MonitorAnswer {
        let mut answer = MonitorAnswer::default();
        self.monitor.resumed = false;
        // the names are otherwise looked at once a frame: none has ended on a machine started paused
        self.sync_firmware_names(motherboard);
        let mut typed = lines.lines();
        let (mut played, mut recorded);
        played = 0;
        // (the lines of a command file that wait for the machine to stop go on waiting)
        let waiting = std::mem::take(&mut self.monitor.playback);
        loop {
            // the lines given, each `playback` among them run where it is
            let line = match self.monitor.playback.pop_front() {
                Some(_) if played >= PLAYBACK_LINES => {
                    self.monitor.playback.clear();
                    answer.error = Some(format!("more than {PLAYBACK_LINES} lines played (a file that plays itself?)"));
                    break;
                }
                Some(line) => {
                    (played, recorded) = (played + 1, false);
                    line
                }
                None => match typed.next() {
                    Some(line) => {
                        recorded = true;
                        line.trim().to_owned()
                    }
                    None => break,
                },
            };
            let assembling = self.monitor.assembling.is_some();
            if line.starts_with(';') {
                self.monitor_record(&line, recorded, assembling);
                continue;
            }
            let ran = self.monitor_line(&line, motherboard, &mut answer.output);
            self.monitor_record(&line, recorded && ran.is_ok(), assembling);
            match ran {
                Ok(Flow::Stay) => {}
                Ok(Flow::Run) => break,
                Ok(Flow::Reach) => {
                    self.monitor.resumed = true;
                    break;
                }
                Err(error) => {
                    answer.error = Some(error);
                    self.monitor.playback.clear();
                    break;
                }
            }
        }
        self.monitor.playback.extend(waiting);
        answer.running = !self.paused;
        answer.prompt = self.monitor_prompt(motherboard);
        answer.cmd_seq = self.cmd_seq;
        answer
    }

    /// The monitor's prompt: `(PC=0x4000) `, the program counter.
    pub fn monitor_prompt(&self, motherboard: &Motherboard) -> String {
        match self.monitor.assembling {
            // (where the next instruction of `a` goes)
            Some(address) => format!("0x{address:04x}  "),
            None => format!("(PC=0x{:04x}) ", motherboard.pc()),
        }
    }

    /// What the machine did since the monitor made it run, once it has stopped: the instructions
    /// of a counted step, why it stopped, the registers and the instruction it is at.
    pub fn monitor_stop(&mut self, motherboard: &Motherboard) -> String {
        let mut text = std::mem::take(&mut self.monitor.log);
        if let Some(why) = self.monitor.stopped.take() {
            let _ = writeln!(text, "{why}");
        }
        text.push_str(&self.monitor_place(motherboard));
        self.monitor.dot = None;
        text
    }

    /// The instruction the machine is at, with the registers.
    fn monitor_place(&self, motherboard: &Motherboard) -> String {
        let registers = z80_registers(motherboard);
        format!(
            "{} - AF:0x{:02x}{:02x} BC:0x{:02x}{:02x} DE:0x{:02x}{:02x} HL:0x{:02x}{:02x} IX:0x{:04x} IY:0x{:04x} SP:0x{:04x} {}\n",
            beside(&self.monitor_instruction(motherboard, motherboard.pc()).0),
            registers.A,
            registers.F,
            registers.B,
            registers.C,
            registers.D,
            registers.E,
            registers.H,
            registers.L,
            registers.IX,
            registers.IY,
            registers.SP,
            flags(registers.F),
        )
    }

    /// The instruction at `address` as a line of a listing, and its length.
    fn monitor_instruction(&self, motherboard: &Motherboard, address: u16) -> (String, u16) {
        let instruction = motherboard.disassemble_instruction_at(address);
        (self.monitor_listed(&instruction), instruction.len() as u16)
    }

    /// `0x4000  21 00 c0     LD HL,...`, under the label of its address if it has one, with the
    /// label of the address it names.
    fn monitor_listed(&self, instruction: &bemu_chips::z80::DisassembledInstruction) -> String {
        let bytes: Vec<String> = instruction
            .memory
            .iter()
            .map(|byte| format!("{byte:02x}"))
            .collect();
        let mut line = format!(
            "0x{:04x}  {:<12} {}",
            instruction.address,
            bytes.join(" "),
            instruction.token
        );
        // (the operand kept as a number names no address)
        let named = instruction.target().filter(|_| !self.notes.keeps_number(instruction.address));
        if let Some(target) = named.and_then(|target| self.symbols.describe(target)) {
            let _ = write!(line, " ; {target}");
        }
        if let Some(comment) = self.notes.comment_at(instruction.address) {
            let _ = write!(line, " ; {comment}");
        }
        match self.symbols.name_at(instruction.address) {
            Some(name) => format!("{name}:\n{line}"),
            None => line,
        }
    }

    /// A stop of the machine, for the monitor to tell: why, as VICE does (`#3 (Stop on exec
    /// 4000)`).
    pub(super) fn monitor_note_stop(&mut self, motherboard: &Motherboard, info: &StopInfo) {
        let pc = motherboard.pc();
        let what = match (info.kind, &info.access) {
            (kind, Some(access)) => accessed(kind, access),
            ("step" | "run_to" | "step_out", None) => {
                self.monitor.stopped = None;
                return;
            }
            (kind, None) if BoardEvent::named(kind).is_some() => {
                format!("{} at 0x{pc:04x}", self.monitor_event(kind))
            }
            (kind, None) => format!("{kind} 0x{pc:04x}"),
        };
        self.monitor.stopped = Some(match info.index {
            Some(index) if info.kind != "raster" => format!("#{index} (Stop on {what})"),
            _ => format!("(Stop on {what})"),
        });
    }

    /// An event that just came, with what the counters it resets had.
    fn monitor_event(&self, kind: &str) -> String {
        BoardEvent::named(kind).map_or_else(|| kind.to_owned(), |event| self.event_told(event))
    }

    /// A checkpoint that tells and does not stop was crossed: told as VICE does (`#2 (Trace
    /// exec 4000)`).
    pub(super) fn monitor_note_trace(&mut self, motherboard: &Motherboard, index: usize, kind: &str, access: Option<&EventAccess>) {
        // (only for a monitor that will read it: a machine left to run for hours fills nothing)
        if self.monitor.log.len() > 64 * 1024 {
            return;
        }
        let what = match access {
            Some(access) => accessed(kind, access),
            None if BoardEvent::named(kind).is_some() => self.monitor_event(kind),
            None => format!("{kind} 0x{:04x}", motherboard.pc()),
        };
        let told = format!("#{index} (Trace {what})");
        self.monitor_console_say(MonitorLineKind::Said, &told);
        let _ = writeln!(self.monitor.log, "{told}");
    }

    /// The machine stopped at the end of a step: the next one of a counted `step` or `next`, if
    /// there is one left and nothing else stopped the machine.
    pub(super) fn monitor_repeat(&mut self, motherboard: &Motherboard) {
        let Some((repeat, left)) = self.monitor.repeat else {
            return;
        };
        if self.monitor.stopped.is_some() || left == 0 {
            self.monitor.repeat = None;
            return;
        }
        let line = self.monitor_instruction(motherboard, motherboard.pc()).0;
        self.monitor_console_say(MonitorLineKind::Said, &line);
        let _ = writeln!(self.monitor.log, "{line}");
        self.monitor.repeat = Some((repeat, left - 1));
        match repeat {
            Repeat::Step => self.step(),
            Repeat::Next => self.step_over(motherboard),
        }
    }

    /// One line typed at a prompt, run as [`Self::monitor`] runs it. An empty one is a line too:
    /// the one that ends the instructions of an `a` (no line at all, for `monitor`, asks for
    /// nothing).
    pub fn monitor_entered(&mut self, line: &str, motherboard: &mut Motherboard) -> MonitorAnswer {
        self.monitor(if line.trim().is_empty() { "\n" } else { line }, motherboard)
    }

    /// A line typed in the Monitor window: run as [`Self::monitor`] runs it, and kept in the
    /// console with its answer. What the machine does next (the instructions of a counted step,
    /// the traces, why and where it stops) is told there too.
    pub fn monitor_typed(&mut self, line: &str, motherboard: &mut Motherboard) -> MonitorAnswer {
        let typed = format!("{}{line}", self.monitor_prompt(motherboard));
        self.monitor_console_push(MonitorLineKind::Typed, &typed);
        self.monitor.showing = true;
        let answer = self.monitor_entered(line, motherboard);
        self.monitor.showing = false;
        let mut told = 0;
        for (range, shown) in std::mem::take(&mut self.monitor.shown) {
            self.monitor_console_push(MonitorLineKind::Said, &answer.output[told..range.start]);
            told = range.end;
            self.monitor_console_add(MonitorLineKind::Said, answer.output[range].trim_end(), Some(Arc::new(shown)));
        }
        self.monitor_console_push(MonitorLineKind::Said, &answer.output[told..]);
        if let Some(error) = &answer.error {
            self.monitor_console_push(MonitorLineKind::Wrong, error);
        }
        answer
    }

    /// The console of the Monitor window, the oldest line first.
    pub fn monitor_console(&self) -> impl ExactSizeIterator<Item = &MonitorLine> + '_ {
        self.monitor.console.iter()
    }

    /// The lines of `text` at the end of the console.
    fn monitor_console_push(&mut self, kind: MonitorLineKind, text: &str) {
        for line in text.lines() {
            self.monitor_console_add(kind, line, None);
        }
    }

    /// One more line of the console, the oldest one leaving a full console.
    fn monitor_console_add(&mut self, kind: MonitorLineKind, text: &str, shown: Option<Arc<MonitorShown>>) {
        if self.monitor.console.len() >= CONSOLE_LINES {
            self.monitor.console.pop_front();
        }
        self.monitor.console.push_back(MonitorLine {
            number: self.monitor.console_lines,
            kind,
            text: text.to_owned(),
            shown,
        });
        self.monitor.console_lines += 1;
    }

    /// What a machine that runs tells: in the console once a line was typed there (a machine
    /// that traces for hours with no Monitor window fills nothing).
    fn monitor_console_say(&mut self, kind: MonitorLineKind, text: &str) {
        if self.monitor.console_lines > 0 {
            self.monitor_console_push(kind, text);
        }
    }

    /// The machine has stopped, after an instruction: the console is told why and where.
    pub(super) fn monitor_console_stop(&mut self, motherboard: &Motherboard) {
        if self.monitor.console_lines == 0 {
            return;
        }
        if let Some(why) = self.monitor.stopped.clone() {
            self.monitor_console_push(MonitorLineKind::Said, &why);
        }
        let place = self.monitor_place(motherboard);
        self.monitor_console_push(MonitorLineKind::Said, &place);
    }

    /// The instruction the history takes as the next to run is the one the machine is at: after
    /// the monitor moved the program counter, or (`start`) when it starts keeping the history.
    fn monitor_history_from_here(&mut self, motherboard: &Motherboard, start: bool) {
        if start || self.fetched.is_some() {
            let pc = motherboard.pc();
            self.fetched = Some((pc, instruction_bytes(motherboard, pc)));
            self.fetched_at = motherboard.t_state_counter().value();
        }
    }

    /// A pause asked from outside ends a counted step.
    pub(super) fn monitor_cancel(&mut self) {
        // (the step it had just asked for is not to be made either)
        if self.monitor.repeat.take().is_some() {
            self.stepping = false;
        }
        // and the rest of a command file is given up
        self.monitor.playback.clear();
    }

    /// A number typed, in the base `radix` chose.
    fn monitor_number(&self, text: &str) -> Option<u32> {
        number_in(text, self.monitor.radix())
    }

    /// A line typed that was run (`typed`), while `record` keeps them: not the `record` that
    /// started it nor the `stop` that ends it.
    fn monitor_record(&mut self, line: &str, typed: bool, assembling: bool) {
        let Some((_, lines)) = &mut self.monitor.recording else {
            return;
        };
        let word = line.split_whitespace().next().unwrap_or_default().to_ascii_lowercase();
        let its_own = command_named(&word).is_some_and(|spec| matches!(spec.name, "record" | "stop"));
        // (an empty one is kept where it ends the instructions of an `a`)
        if typed && (assembling || !(its_own || line.is_empty())) {
            lines.push(line.to_owned());
        }
    }

    /// A checkpoint that has a `command` acted: its line is run once the instruction is over.
    pub(super) fn monitor_note_command(&mut self, command: &str) {
        self.monitor.hit_commands.push(command.to_owned());
    }

    /// The lines the checkpoints just crossed were given, run where the machine is; then, on a
    /// machine that has stopped, the lines of a command file that waited for it. What they
    /// print is told as what a run tells: at the next stop in the terminal, with the next
    /// answer of the API, in the console.
    pub(super) fn monitor_run_waiting(&mut self, motherboard: &mut Motherboard) {
        let stopped = |server: &Self| server.paused && !server.stepping && server.monitor.repeat.is_none();
        if self.monitor.hit_commands.is_empty() && !(stopped(self) && !self.monitor.playback.is_empty()) {
            return;
        }
        // why the machine stopped comes before what its lines print (the console has it)
        if let Some(why) = self.monitor.stopped.take() {
            let _ = writeln!(self.monitor.log, "{why}");
        }
        // (they are commands, whatever is being typed: the instructions of an `a` wait)
        let typing = self.monitor.assembling.take();
        // lines nobody types now: a request's, if one ever gave lines
        let was = std::mem::replace(&mut self.monitor.confined, self.monitor.asked);
        for line in std::mem::take(&mut self.monitor.hit_commands) {
            let waiting = self.monitor.playback.len();
            if self.monitor_run_told(&line, motherboard) {
                // a file it plays is run with it, on a machine that goes on running too
                self.monitor_play(motherboard, self.monitor.playback.len().saturating_sub(waiting));
            }
            self.monitor.assembling = None;
        }
        if stopped(self) {
            self.monitor_play(motherboard, self.monitor.playback.len());
        }
        if typing.is_some() {
            self.monitor.assembling = typing;
        }
        self.monitor.confined = was;
    }

    /// The first `lines` lines of the command files that wait are run, and the ones they add
    /// (a file that plays a file): up to a line that makes a stopped machine run, which leaves
    /// the rest for its next stop, or to a wrong one, which gives up the rest.
    fn monitor_play(&mut self, motherboard: &mut Motherboard, mut lines: usize) {
        let mut played = 0;
        while lines > 0 {
            let Some(line) = self.monitor.playback.pop_front() else {
                return;
            };
            lines -= 1;
            played += 1;
            let (waiting, was_stopped) = (self.monitor.playback.len(), self.paused);
            let ran = line.starts_with(';') || self.monitor_run_told(&line, motherboard);
            if !ran || played > PLAYBACK_LINES {
                self.monitor.playback.clear();
                return;
            }
            lines += self.monitor.playback.len().saturating_sub(waiting);
            if was_stopped && !self.paused {
                return;
            }
        }
    }

    /// What a machine left to run has told so far (the lines of its traces, what the commands
    /// of its checkpoints printed): for a terminal to print as it goes.
    pub fn monitor_news(&mut self) -> String {
        std::mem::take(&mut self.monitor.log)
    }

    /// A line run with nobody waiting for its answer: what it prints, or what is wrong with it
    /// (`false` then), goes where a run's news go.
    fn monitor_run_told(&mut self, line: &str, motherboard: &mut Motherboard) -> bool {
        let mut out = String::new();
        let ran = self.monitor_line(line.trim(), motherboard, &mut out);
        if let Err(error) = &ran {
            let _ = writeln!(out, "{line}: {error}");
        }
        self.monitor_console_say(MonitorLineKind::Said, &out);
        self.monitor.log.push_str(&out);
        ran.is_ok()
    }

    /// What completes the monitor's lines, with the labels as they are now.
    pub fn monitor_completer(&self) -> MonitorCompleter {
        MonitorCompleter {
            labels: self.symbols.iter().map(|(label, _)| label.to_owned()).collect::<std::collections::BTreeSet<_>>().into_iter().collect(),
            firmware: self.symbols.firmware(),
            assembling: self.monitor.assembling.is_some(),
            files: None,
            counters: self.counters.clone(),
        }
    }

    /// A tool of an assistant is being answered, or no more.
    pub(super) fn set_tool_call(&mut self, on: bool) {
        self.monitor.tool_call = on;
    }

    pub(super) fn in_tool_call(&self) -> bool {
        self.monitor.tool_call
    }

    /// The lines of `a` are over: a request that left them open does not make instructions of
    /// the next one's lines.
    pub(super) fn monitor_end_assembling(&mut self) {
        self.monitor.assembling = None;
    }

    /// What `help` prints, whatever the monitor is doing.
    pub(super) fn monitor_help_text(&self) -> String {
        let mut out = String::new();
        let _ = self.monitor_help(None, &mut out);
        out
    }

    /// Where the lines of a request may read and write files (`--debug-files`).
    pub fn set_remote_files(&mut self, files: Files) {
        self.monitor.files = files;
    }

    /// The file a line names between double quotes, for `used`: one the line may name (those
    /// of a request stay in their folder), and for reading a real file of a size that is read.
    fn monitor_file<'w>(&self, word: &'w str, used: FileUse) -> Result<&'w str, String> {
        let name = quoted(word)?;
        if self.monitor.confined {
            self.monitor.files.allows(name)?;
        }
        if let FileUse::Read(most) = used {
            let about = std::fs::metadata(name).map_err(|error| format!("{name}: {error}"))?;
            if !about.is_file() {
                return Err(format!("{name}: not a file"));
            }
            if about.len() > most {
                return Err(format!("{name}: {} bytes, more than the {most} that are read", about.len()));
            }
        }
        Ok(name)
    }

    /// Where the next instruction goes while the lines are the ones of `a`: an empty line ends
    /// it, and is not there to repeat the line before.
    pub fn monitor_assembling(&self) -> Option<u16> {
        self.monitor.assembling
    }

    /// The instructions of an `a` with the labels they name (the firmware's too) replaced by
    /// their values, for an assembler that knows none of them, and has words of its own a label
    /// may be named as. What begins an instruction is not a label, nor a register, a condition,
    /// what is in quotes, or the digits of a number (`&BEEF`).
    fn monitor_valued(&self, text: &str) -> String {
        const KEPT: &[&str] = &[
            "a", "b", "c", "d", "e", "h", "l", "i", "r", "af", "bc", "de", "hl", "sp", "ix", "iy", "ixh", "ixl", "iyh", "iyl", "nz", "z", "nc",
            "po", "pe", "p", "m",
        ];
        let named = |c: char| c.is_alphanumeric() || c == '_' || c == '.';
        let mut valued = String::with_capacity(text.len());
        let (mut first, mut quote, mut before) = (true, None, ' ');
        let mut rest = text;
        while let Some(c) = rest.chars().next() {
            let word = match quote {
                None if named(c) => rest.find(|c: char| !named(c)).unwrap_or(rest.len()),
                _ => 0,
            };
            if word == 0 {
                match quote {
                    Some(end) if c == end => quote = None,
                    Some(_) => {}
                    // (`af'` is no text)
                    None if c == '"' || (c == '\'' && !named(before)) => quote = Some(c),
                    None if c == ':' => first = true,
                    None => {}
                }
                valued.push(c);
                (before, rest) = (c, &rest[c.len_utf8()..]);
                continue;
            }
            let name = &rest[..word];
            let kept = first || c.is_ascii_digit() || matches!(before, '&' | '#' | '$' | '%') || KEPT.contains(&name.to_ascii_lowercase().as_str());
            match self.symbols.address_of(name).filter(|_| !kept) {
                Some(value) => {
                    let _ = write!(valued, "&{value:04X}");
                }
                None => valued.push_str(name),
            }
            (first, before, rest) = (false, 'a', &rest[word..]);
        }
        valued
    }

    /// The instructions of `a` put at `address`, and listed as they are read back.
    fn monitor_assemble(&mut self, address: u16, text: &str, motherboard: &mut Motherboard, out: &mut String) -> Result<(), String> {
        let assembler = self.assembler.ok_or("this bemu has no assembler (the desktop program has one)")?;
        let bytes = assembler(address, &self.monitor_valued(text))?;
        for (i, byte) in bytes.iter().enumerate() {
            self.monitor_write(motherboard, address.wrapping_add(i as u16), *byte)?;
        }
        self.monitor_wrote();
        let end = u32::from(address) + bytes.len() as u32;
        let mut at = address;
        while u32::from(at) < end {
            let (line, length) = self.monitor_instruction(motherboard, at);
            let _ = writeln!(out, "{line}");
            if u32::from(at) + u32::from(length) > 0xffff {
                break;
            }
            at += length;
        }
        self.monitor.assembling = Some(end as u16);
        self.monitor.dot = Some(end as u16);
        Ok(())
    }

    /// `POST /api/monitor_complete`: the body is a line up to its cursor.
    pub(super) fn monitor_complete_request(&mut self, request: &ApiRequest, motherboard: &Motherboard) -> ApiResult {
        self.sync_firmware_names(motherboard);
        let completer = MonitorCompleter { files: Some(self.monitor.files.clone()), ..self.monitor_completer() };
        Ok(reply(&completer.complete(&request.text())))
    }

    /// `POST /api/monitor`.
    pub(super) fn monitor_request(&mut self, request: &ApiRequest, motherboard: &mut Motherboard) -> ApiResult {
        Ok(reply(&self.monitor_asked(&request.text(), motherboard)))
    }

    /// Whether the lines just run made the machine step: their answer waits for it to stop.
    pub(super) fn monitor_resumed(&self) -> bool {
        self.monitor.resumed
    }

    /// The lines of a request run, their answer headed by the news of the machine.
    pub(super) fn monitor_asked(&mut self, lines: &str, motherboard: &mut Motherboard) -> MonitorAnswer {
        // what happened since the last answer on a machine the monitor left to run comes first:
        // the lines of its traces, and why and where it stopped if it has (an empty request asks
        // for nothing else)
        let stopped = self.paused && !self.stepping && self.monitor.repeat.is_none();
        let news = if stopped && (self.monitor.stopped.is_some() || !self.monitor.log.is_empty()) {
            self.monitor_stop(motherboard)
        } else {
            std::mem::take(&mut self.monitor.log)
        };
        // (the lines of a request: their files stay in the folder requests have)
        self.monitor.asked = true;
        let was = std::mem::replace(&mut self.monitor.confined, true);
        let mut answer = self.monitor(lines, motherboard);
        self.monitor.confined = was;
        answer.output.insert_str(0, &news);
        answer
    }

    /// The answer to a `POST /api/monitor` just handled: sent now, or kept until the machine
    /// its commands made run has stopped (the instructions stepped and the place reached are
    /// then part of it). `call`: the answer is a tool's of the Model Context Protocol, the
    /// request's id and what the lines printed.
    pub(super) fn monitor_send(&mut self, reply: Sender<ApiResponse>, response: ApiResponse, motherboard: &Motherboard, call: Option<(Value, String)>) {
        // one waits at a time: the one before is answered as it stands
        self.monitor_answer_waiting(motherboard, true);
        if !std::mem::take(&mut self.monitor.resumed) || response.status != 200 {
            let _ = reply.send(response);
            return;
        }
        let (id, output) = match call {
            Some((id, output)) => (Some(id), output),
            None => {
                let answer = serde_json::from_slice::<Value>(&response.body).ok();
                (None, answer.and_then(|answer| answer["output"].as_str().map(str::to_owned)).unwrap_or_default())
            }
        };
        self.monitor.waiting = Some((reply, output, Instant::now(), id));
    }

    /// Answer the request that waits for the machine to stop, once it has, or after
    /// [`ANSWER_WAIT`] (`now`: at once) as a machine that runs.
    pub(super) fn monitor_answer_waiting(&mut self, motherboard: &Motherboard, now: bool) {
        let stopped = self.paused && !self.stepping && self.monitor.repeat.is_none();
        let late = self
            .monitor
            .waiting
            .as_ref()
            .is_some_and(|(_, _, since, _)| since.elapsed() > ANSWER_WAIT);
        if !(stopped || late || now) {
            return;
        }
        let Some((reply, mut output, _, id)) = self.monitor.waiting.take() else {
            return;
        };
        if stopped {
            output.push_str(&self.monitor_stop(motherboard));
        } else {
            output.push_str(&std::mem::take(&mut self.monitor.log));
        }
        let answer = MonitorAnswer {
            output,
            error: None,
            running: !stopped,
            prompt: self.monitor_prompt(motherboard),
            cmd_seq: self.cmd_seq,
        };
        let _ = reply.send(match id {
            Some(id) => super::mcp::answered(&id, super::mcp::monitor_said(&answer)),
            None => super::reply(&answer),
        });
    }

    /// One line of the monitor: what it prints goes to `out`.
    fn monitor_line(&mut self, line: &str, motherboard: &mut Motherboard, out: &mut String) -> Result<Flow, String> {
        // `>c000 1 2` and `~ff`: the command is the sign
        let (word, rest) = match line.chars().next() {
            Some(sign @ ('>' | '~')) => (&line[..sign.len_utf8()], &line[sign.len_utf8()..]),
            _ => line.split_once(char::is_whitespace).unwrap_or((line, "")),
        };
        let word = word.to_ascii_lowercase();
        let rest = rest.trim();
        if let Some(address) = self.monitor.assembling {
            // the lines after `a`: instructions, until an empty one
            match line.trim() {
                "" => self.monitor.assembling = None,
                text => self.monitor_assemble(address, text, motherboard, out)?,
            }
            return Ok(Flow::Stay);
        }
        if word.is_empty() {
            return Ok(Flow::Stay);
        }
        let spec = command_named(&word).ok_or_else(|| format!("{word}: no such command (help lists them)"))?;
        let args = words(rest);
        let wrong = || format!("{} {}", spec.name, spec.takes);
        match spec.name {
            "help" => self.monitor_help(args.first().copied(), out)?,
            "print" => {
                let expression = Condition::parse_with(rest, &self.counters)?;
                let value = self.expression_value(motherboard, &expression);
                let _ = writeln!(out, "{value} (0x{value:x})");
            }
            "~" => {
                let value = args.first().and_then(|word| self.monitor_number(word)).ok_or_else(wrong)?;
                let _ = writeln!(out, "0x{value:x} +{value} 0{value:o} %{value:b}");
            }
            "radix" => {
                match args.first().map(|word| word.to_ascii_lowercase()).as_deref() {
                    None => {}
                    Some("h" | "hex") => self.monitor.radix = 16,
                    Some("d" | "dec") => self.monitor.radix = 10,
                    Some("o" | "oct") => self.monitor.radix = 8,
                    Some("b" | "bin") => self.monitor.radix = 2,
                    Some(_) => return Err(wrong()),
                }
                let name = match self.monitor.radix() {
                    10 => "decimal",
                    8 => "octal",
                    2 => "binary",
                    _ => "hexadecimal",
                };
                let _ = writeln!(out, "Numbers are {name} (0x hexadecimal, + decimal, % binary whatever the radix).");
            }
            "exit" => {
                self.set_paused(false);
                return Ok(Flow::Run);
            }
            "quit" if self.monitor.tool_call => return Err("quit: not through this tool (the emulator is its user's to close)".to_owned()),
            "quit" => {
                if self.run_command("exit", None, motherboard).is_err() {
                    self.request_quit();
                }
            }
            "goto" => {
                if let Some(word) = args.first() {
                    let address = self.monitor_address(word, motherboard)?;
                    self.run_command("debug-set-pc", Some(CommandArg::Number(i64::from(address))), motherboard)
                        .map_err(|error| error.error)?;
                    self.monitor_history_from_here(motherboard, false);
                }
                self.set_paused(false);
                return Ok(Flow::Run);
            }
            "step" | "next" => {
                let count = match args.first() {
                    Some(word) => self.monitor_number(word).filter(|count| *count > 0).ok_or_else(wrong)?,
                    None => 1,
                };
                let repeat = if spec.name == "step" { Repeat::Step } else { Repeat::Next };
                self.monitor.repeat = (count > 1).then_some((repeat, count - 1));
                self.monitor.stopped = None;
                match repeat {
                    Repeat::Step => self.step(),
                    Repeat::Next => self.step_over(motherboard),
                }
                return Ok(Flow::Reach);
            }
            "return" => {
                self.monitor.stopped = None;
                self.step_out(motherboard);
                return Ok(Flow::Reach);
            }
            "until" => match args.first() {
                Some(word) => {
                    let address = self.monitor_address(word, motherboard)?;
                    self.monitor.stopped = None;
                    self.run_to(address);
                    return Ok(Flow::Reach);
                }
                None => self.monitor_checkpoints(out),
            },
            "registers" => self.monitor_registers(rest, motherboard, out)?,
            "reset" => {
                let command = match args.first().copied() {
                    None | Some("0") => "machine-reset-soft",
                    Some("1") => "machine-reset-hard",
                    Some(_) => return Err(wrong()),
                };
                self.run_command(command, None, motherboard).map_err(|error| error.error)?;
                // as in VICE, a machine reset is a machine that runs: the lines after it wait
                if !self.paused {
                    self.monitor.stopped = None;
                    return Ok(Flow::Run);
                }
            }
            "a" => {
                let (address, text) = rest.split_once(char::is_whitespace).unwrap_or((rest, ""));
                let address = self.monitor_address(address, motherboard).map_err(|error| if address.is_empty() { wrong() } else { error })?;
                self.monitor.assembling = Some(address);
                if !text.trim().is_empty() {
                    // (one that is wrong leaves the lines to the commands)
                    self.monitor_assemble(address, text.trim(), motherboard, out).inspect_err(|_| self.monitor.assembling = None)?;
                }
            }
            "backtrace" => {
                // the words of the stack that follow a CALL, as the Stack window finds them
                let sp = motherboard.sp();
                let mut depth = 0;
                for slot in 0..128u16 {
                    let Some(at) = sp.checked_add(slot * 2) else {
                        break;
                    };
                    let returns = motherboard.read_word(at);
                    let site = returns.wrapping_sub(3);
                    let opcode = motherboard.read_byte(site);
                    if opcode != 0xcd && opcode & 0b1100_0111 != 0b1100_0100 {
                        continue;
                    }
                    let called = motherboard.read_word(site.wrapping_add(1));
                    // (its own name: not the one before it and an offset)
                    let name = self.symbols.describe(called).filter(|name| !name.contains('+'));
                    let name = name.map(|name| format!(" {name}")).unwrap_or_default();
                    let _ = writeln!(out, "({depth}) 0x{called:04x}{name}, called at 0x{site:04x}, returns to 0x{returns:04x}");
                    depth += 1;
                }
                if depth == 0 {
                    let _ = writeln!(out, "No call found on the stack.");
                }
            }
            "stopwatch" => {
                let now = motherboard.t_state_counter().value();
                match args.first().copied() {
                    None => {}
                    Some("reset") => self.monitor.stopwatch = now,
                    Some(_) => return Err(wrong()),
                }
                let run = now.saturating_sub(self.monitor.stopwatch);
                let _ = writeln!(out, "{} NOPs ({run} T-states)", run / T_STATES_PER_NOP);
            }
            "counter" => self
                .monitor_counter(&args, rest, motherboard, out)
                .map_err(|error| if error.is_empty() { wrong() } else { error })?,
            "variable" => {
                if let Some((name, value)) = rest.split_once('=') {
                    let expression = Condition::parse_with(value, &self.counters)?;
                    let value = self.expression_value(motherboard, &expression);
                    self.change_counters(motherboard, |bank| bank.set(name.trim(), value))?;
                }
                let bank = &self.counters;
                let which = match rest.split('=').next().map(str::trim) {
                    None | Some("") => bank.variables(),
                    Some(name) => vec![bank
                        .variable(name)
                        .ok_or_else(|| format!("no variable {name} (variable lists them)"))?],
                };
                for id in which {
                    let value = bank
                        .variable_value(id)
                        .map_or("not written yet".to_owned(), |value| {
                            format!("{value} (0x{value:x})")
                        });
                    let _ = writeln!(out, "{:<24} {value}", bank.variable_name(id));
                }
            }
            "cpuhistory" => {
                let count = match args.first() {
                    Some(word) => self.monitor_number(word).ok_or_else(wrong)? as usize,
                    None => 16,
                };
                let all: Vec<RanInstruction> = self.history_entries().collect();
                if all.is_empty() {
                    let _ = writeln!(out, "No instruction kept yet.");
                }
                // (kept only while something asks for it: the monitor does from its first look)
                if !self.records_history() {
                    self.set_recording_history(true);
                    self.monitor_history_from_here(motherboard, true);
                    let _ = writeln!(out, "The instructions run are kept from now on (Debug > History > Record the history).");
                }
                for ran in &all[all.len().saturating_sub(count)..] {
                    let instruction = disassemble_bytes(ran.pc, &ran.bytes);
                    let line = self.monitor_listed(&instruction);
                    let _ = writeln!(out, "{} - {} NOPs", beside(&line), ran.start / T_STATES_PER_NOP);
                }
            }
            "io" => match args.first().copied() {
                Some(name @ ("crtc" | "ga" | "psg" | "fdc" | "asic")) => {
                    let from = out.len();
                    plain(&self.inspect(name, motherboard), 0, out);
                    // (a CPC has no ASIC to draw)
                    let drawn = name != "asic" || motherboard.model().is_plus();
                    if self.monitor.showing && drawn {
                        let chip = ["crtc", "ga", "psg", "fdc", "asic"].into_iter().find(|chip| *chip == name);
                        let shown = MonitorShown::Chip {
                            chip: chip.expect("one of them"),
                            model: motherboard.model(),
                            ram_banks: motherboard.large_ram_expansion_bank_count(),
                            state: motherboard.save_state(),
                            beam: self.beam(),
                        };
                        self.monitor.shown.push((from..out.len(), shown));
                    }
                }
                _ => return Err(wrong()),
            },
            "bank" => {
                let paging = bemu_debug::paging::Paging::from_api(&bemu_api::Paging::default(), motherboard);
                let map = memmap_state(motherboard, &paging);
                for region in &map.regions {
                    let _ = writeln!(
                        out,
                        "0x{:04x}-0x{:04x}  reads {:<8} {}  writes RAM bank {}",
                        region.base,
                        region.base + 0x3fff,
                        region.source.as_deref().unwrap_or("?"),
                        if region.rom { "(ROM)" } else { "(RAM)" },
                        region.write_bank,
                    );
                }
                let _ = writeln!(out, "MMR:0x{:02x} RMR:0x{:02x}", map.mmr, map.rmr);
            }
            "mem" | "i" => {
                let (from, to) = self.monitor_span(&args, if spec.name == "mem" { 0x80 } else { 0x100 }, motherboard)?;
                let width: u32 = if spec.name == "mem" { 16 } else { 32 };
                let mut at = from;
                while at <= to {
                    let row: Vec<u8> = (at..=to.min(at + width - 1))
                        .map(|address| motherboard.read_byte(address as u16))
                        .collect();
                    let text: String = row.iter().map(|byte| shown(*byte)).collect();
                    if spec.name == "mem" {
                        let hex: Vec<String> = row.iter().map(|byte| format!("{byte:02x}")).collect();
                        let _ = writeln!(out, "0x{:04x}  {:<47}   {text}", at as u16, hex.join(" "));
                    } else {
                        let _ = writeln!(out, "0x{:04x}  {text}", at as u16);
                    }
                    at += width;
                }
                self.monitor.dot = Some((to + 1) as u16);
            }
            ">" => {
                // the address may be left out: the bytes go where the last display stopped
                let (address, data) = match args.split_first() {
                    Some((first, data)) if !data.is_empty() && !first.starts_with('"') => {
                        (self.monitor_address(first, motherboard)?, data)
                    }
                    _ => (self.monitor.dot.unwrap_or_else(|| motherboard.pc()), &args[..]),
                };
                let data = data_list(data, false, self.monitor.radix())?;
                for (i, byte) in data.iter().enumerate() {
                    self.monitor_write(motherboard, address.wrapping_add(i as u16), byte.unwrap_or(0))?;
                }
                self.monitor.dot = Some(address.wrapping_add(data.len() as u16));
                self.monitor_wrote();
            }
            "fill" => {
                let [from, to, data @ ..] = &args[..] else {
                    return Err(wrong());
                };
                let (from, to) = self.monitor_range(from, to, motherboard)?;
                let data = data_list(data, false, self.monitor.radix())?;
                for (address, byte) in (from..=to).zip(data.iter().cycle()) {
                    self.monitor_write(motherboard, address as u16, byte.unwrap_or(0))?;
                }
                self.monitor_wrote();
            }
            "hunt" => {
                let [from, to, data @ ..] = &args[..] else {
                    return Err(wrong());
                };
                let (from, to) = self.monitor_range(from, to, motherboard)?;
                let data = data_list(data, true, self.monitor.radix())?;
                let mut found = 0;
                for start in from..=to {
                    if start + data.len() as u32 - 1 > to {
                        break;
                    }
                    let matches = data.iter().enumerate().all(|(i, wanted)| {
                        wanted.is_none_or(|byte| motherboard.read_byte((start + i as u32) as u16) == byte)
                    });
                    if matches {
                        found += 1;
                        if found <= 256 {
                            let _ = writeln!(out, "0x{start:04x}");
                        }
                    }
                }
                if found > 256 {
                    let _ = writeln!(out, "... {found} places in all");
                } else if found == 0 {
                    let _ = writeln!(out, "Not found");
                }
            }
            "compare" | "move" => {
                let [from, to, target] = &args[..] else {
                    return Err(wrong());
                };
                let (from, to) = self.monitor_range(from, to, motherboard)?;
                let target = self.monitor_address(target, motherboard)?;
                let source: Vec<u8> = (from..=to).map(|address| motherboard.read_byte(address as u16)).collect();
                if spec.name == "move" {
                    for (i, byte) in source.iter().enumerate() {
                        self.monitor_write(motherboard, target.wrapping_add(i as u16), *byte)?;
                    }
                    self.monitor_wrote();
                } else {
                    let mut differ = 0;
                    for (i, byte) in source.iter().enumerate() {
                        let there = target.wrapping_add(i as u16);
                        let other = motherboard.read_byte(there);
                        if other != *byte {
                            differ += 1;
                            if differ <= 256 {
                                let _ = writeln!(out, "0x{:04x} 0x{there:04x}: {byte:02x} {other:02x}", from as usize + i);
                            }
                        }
                    }
                    if differ > 256 {
                        let _ = writeln!(out, "... {differ} bytes differ in all");
                    } else if differ == 0 {
                        let _ = writeln!(out, "The same");
                    }
                }
            }
            "disass" => {
                let (mut at, end) = match &args[..] {
                    [] => (self.monitor.dot.unwrap_or_else(|| motherboard.pc()), None),
                    [from] => (self.monitor_address(from, motherboard)?, None),
                    [from, to] => {
                        let (from, to) = self.monitor_range(from, to, motherboard)?;
                        (from as u16, Some(to))
                    }
                    _ => return Err(wrong()),
                };
                let mut listed = 0;
                let (from, mut rows) = (out.len(), Vec::new());
                loop {
                    let (line, length) = self.monitor_instruction(motherboard, at);
                    rows.push((at, (0..length).map(|i| motherboard.read_byte(at.wrapping_add(i))).collect()));
                    let _ = writeln!(out, "{line}");
                    listed += 1;
                    let next = u32::from(at) + u32::from(length);
                    at = at.wrapping_add(length);
                    let done = match end {
                        Some(end) => next > end,
                        None => listed >= 16,
                    };
                    if done || next > 0xffff {
                        break;
                    }
                }
                self.monitor.dot = Some(at);
                if self.monitor.showing {
                    let shown = MonitorShown::Listing { rows, pc: motherboard.pc(), f: z80_registers(motherboard).F };
                    self.monitor.shown.push((from..out.len(), shown));
                }
            }
            "break" | "watch" | "trace" => self.monitor_checkpoint(spec.name, rest, motherboard, out)?,
            "delete" => {
                match args.first() {
                    Some(word) => {
                        let index = self.monitor_checknum(word)?;
                        self.advanced.remove(index);
                    }
                    None => self.clear_breakpoints(motherboard),
                }
                self.watch_what_is_needed(motherboard);
                self.command();
            }
            "enable" | "disable" => {
                let which = match args.first() {
                    Some(word) => {
                        let index = self.monitor_checknum(word)?;
                        index..index + 1
                    }
                    None => 0..self.advanced.len(),
                };
                for brk in &mut self.advanced[which] {
                    brk.disabled = spec.name == "disable";
                }
                self.command();
            }
            "command" => {
                // (the line may itself hold a name in quotes: `command 1 "playback "seen.mon""`)
                let (number, line) = rest.split_once(char::is_whitespace).ok_or_else(wrong)?;
                let index = self.monitor_checknum(number)?;
                let line = quoted(line.trim())?.trim();
                self.advanced[index].command = (!line.is_empty()).then(|| line.to_owned());
                self.command();
                let _ = writeln!(out, "{}", self.monitor_checkpoint_line(index));
            }
            "record" => {
                let name = self.monitor_file(args.first().ok_or_else(wrong)?, FileUse::Write)?;
                if let Some((already, _)) = &self.monitor.recording {
                    return Err(format!("already recording to {already}: stop ends it"));
                }
                self.monitor.recording = Some((name.to_owned(), Vec::new()));
            }
            "stop" => {
                let (name, lines) = self.monitor.recording.take().ok_or("nothing is recorded: record \"<file>\" starts")?;
                let text: String = lines.iter().map(|line| format!("{line}\n")).collect();
                bemu_base::file::write_whole(&name, text).map_err(|error| format!("{name}: {error}"))?;
                let _ = writeln!(out, "{} line(s) written to {name}", lines.len());
            }
            "playback" => {
                let name = self.monitor_file(args.first().ok_or_else(wrong)?, FileUse::Read(TEXT_BYTES))?;
                let text = std::fs::read_to_string(name).map_err(|error| format!("{name}: {error}"))?;
                // (the empty ones too: one ends the instructions of an `a`)
                let lines: Vec<&str> = text.lines().map(str::trim).collect();
                if self.monitor.playback.len() + lines.len() > PLAYBACK_LINES {
                    self.monitor.playback.clear();
                    return Err(format!("{name}: more than {PLAYBACK_LINES} lines to run (a file that plays itself?)"));
                }
                // before the ones that wait already: a file played by a file runs where it is named
                for line in lines.into_iter().rev() {
                    self.monitor.playback.push_front(line.to_owned());
                }
            }
            "condition" => {
                let (first, condition) = rest.split_once(char::is_whitespace).ok_or_else(wrong)?;
                let index = self.monitor_checknum(first)?;
                let condition = condition.trim().strip_prefix("if").ok_or_else(wrong)?;
                self.advanced[index].condition =
                    Some(Condition::parse_with(condition.trim(), &self.counters)?);
                self.watch_what_is_needed(motherboard);
                self.command();
            }
            "ignore" => {
                let index = self.monitor_checknum(args.first().ok_or_else(wrong)?)?;
                let count = match args.get(1) {
                    Some(word) => u64::from(self.monitor_number(word).ok_or_else(wrong)?),
                    None => 1,
                };
                // (from now: the crossings counted so far are not among them)
                let brk = &mut self.advanced[index];
                brk.after = brk.hits + count;
                self.command();
            }
            "load" | "bload" => {
                let (name, rest) = args.split_first().ok_or_else(wrong)?;
                let name = self.monitor_file(name, FileUse::Read(LOADED_BYTES))?;
                // VICE's device: 0 is the host's files, the only one there is here
                let rest = match rest.split_first() {
                    Some((&"0", rest)) if !rest.is_empty() || spec.name == "load" => rest,
                    _ => rest,
                };
                let at = match rest.first() {
                    Some(word) => Some(self.monitor_address(word, motherboard)?),
                    None => None,
                };
                let bytes = std::fs::read(name).map_err(|error| format!("{name}: {error}"))?;
                let (load, data) = if spec.name == "bload" {
                    (at.ok_or_else(wrong)?, &bytes[..])
                } else {
                    match (parse_binary(name, &bytes), at) {
                        (Ok(binary), at) => (at.unwrap_or(binary.load), binary.data),
                        (Err(_), Some(at)) => (at, &bytes[..]),
                        (Err(error), None) => return Err(error),
                    }
                };
                if data.is_empty() {
                    return Err(format!("{name}: an empty file"));
                }
                if data.len() > 0x10000 {
                    return Err(format!("{name}: {} bytes, more than the 64K there are", data.len()));
                }
                for (i, byte) in data.iter().enumerate() {
                    self.monitor_write(motherboard, load.wrapping_add(i as u16), *byte)?;
                }
                self.monitor_wrote();
                let _ = writeln!(out, "Loading {name} from 0x{load:04x} to 0x{:04x} (0x{:x} bytes)", load.wrapping_add((data.len() - 1) as u16), data.len());
            }
            "save" | "bsave" => {
                let (name, rest) = args.split_first().ok_or_else(wrong)?;
                let name = self.monitor_file(name, FileUse::Write)?;
                let (from, to) = match rest {
                    [from, to] | ["0", from, to] => self.monitor_range(from, to, motherboard)?,
                    _ => return Err(wrong()),
                };
                let data: Vec<u8> = (from..=to).map(|address| motherboard.read_byte(address as u16)).collect();
                let mut file = Vec::new();
                if spec.name == "save" {
                    // (the header counts the bytes on 16 bits)
                    let length = u16::try_from(data.len())
                        .map_err(|_| "save: a file with a header has FFFF bytes at most (bsave writes the 64K without one)".to_owned())?;
                    file.extend_from_slice(&amsdos_header(name, from as u16, length));
                }
                file.extend_from_slice(&data);
                bemu_base::file::write_whole(name, file).map_err(|error| format!("{name}: {error}"))?;
                let _ = writeln!(out, "Saving {name} from 0x{from:04x} to 0x{to:04x} (0x{:x} bytes)", data.len());
            }
            "dump" | "undump" | "attach" | "autostart" | "screenshot" => {
                let used = if matches!(spec.name, "dump" | "screenshot") { FileUse::Write } else { FileUse::Read(u64::MAX) };
                let name = self.monitor_file(args.first().ok_or_else(wrong)?, used)?;
                let command = match spec.name {
                    "dump" => "snapshot-save",
                    "undump" => "snapshot-load",
                    "screenshot" => "screenshot-save",
                    _ => "file-open",
                };
                let ran = self.run_command(command, Some(CommandArg::Text(name.to_owned())), motherboard);
                match (ran, &self.last_frame) {
                    (Ok(_), _) => {}
                    // a host with no window has no such command: the last frame, each line twice
                    // as the window's raw picture has them
                    (Err(_), Some(frame)) if spec.name == "screenshot" => {
                        lines_twice(frame).save_with_format(name, image::ImageFormat::Png).map_err(|error| format!("{name}: {error}"))?;
                    }
                    (Err(_), None) if spec.name == "screenshot" => {
                        return Err("no frame yet: the machine has not drawn one since it was started".to_owned());
                    }
                    (Err(error), _) => return Err(error.error),
                }
                if spec.name == "autostart" {
                    self.autorun_request(motherboard).map_err(|error| error.error)?;
                }
            }
            "keybuf" => {
                let text = rest.strip_prefix('"').map_or(rest, |text| text.strip_suffix('"').unwrap_or(text));
                let text = text.replace("\\n", "\n").replace("\\r", "\n");
                self.type_text(&text, motherboard.keyboard_layout())?;
            }
            "add_label" => {
                let [address, name] = &args[..] else {
                    return Err(wrong());
                };
                let address = self.monitor_address(address, motherboard)?;
                self.change_symbols(|symbols| symbols.insert(name.trim_start_matches('.'), address));
                self.keep_project()?;
            }
            "delete_label" => {
                let name = args.first().ok_or_else(wrong)?.trim_start_matches('.');
                if !self.change_symbols(|symbols| symbols.remove(name)) {
                    return Err(format!("{name}: no such label"));
                }
                self.keep_project()?;
            }
            "comment" => {
                let address = self.monitor_address(args.first().ok_or_else(wrong)?, motherboard)?;
                // (the text as it was typed, after the address)
                let text = rest.trim_start().split_once(char::is_whitespace).map_or("", |(_, text)| text);
                self.set_comment(address, text)?;
            }
            "number" => {
                let address = self.monitor_address(args.first().ok_or_else(wrong)?, motherboard)?;
                let number = match args.get(1).copied() {
                    None | Some("on") => true,
                    Some("off") => false,
                    Some(_) => return Err(wrong()),
                };
                self.set_operand_number(address, number)?;
            }
            "load_labels" => {
                let name = self.monitor_file(args.first().ok_or_else(wrong)?, FileUse::Read(TEXT_BYTES))?;
                let text = std::fs::read_to_string(name).map_err(|error| format!("{name}: {error}"))?;
                let (_, ignored) = bemu_base::symbols::SymbolTable::parse_file(&text);
                let (names, notes) = self.add_project_text(&text);
                let _ = write!(out, "{names} label(s) read, {} line(s) not understood", ignored.len());
                let _ = match notes {
                    0 => writeln!(out),
                    notes => writeln!(out, ", {notes} comment(s) and number(s)"),
                };
                self.keep_project()?;
            }
            "save_labels" => {
                let name = self.monitor_file(args.first().ok_or_else(wrong)?, FileUse::Write)?;
                // (a symbol file when there is no note: the names, a line each)
                let text: String = match self.notes.is_empty() {
                    true => self.symbols.iter().map(|(label, address)| format!("{label} equ #{address:04X}\n")).collect(),
                    false => self.project_text(),
                };
                bemu_base::file::write_whole(name, text).map_err(|error| format!("{name}: {error}"))?;
            }
            "show_labels" => {
                let mut labels: Vec<(u16, &str)> = self.symbols.iter().map(|(label, address)| (address, label)).collect();
                labels.sort();
                // with a text: the names that hold it, whatever the case
                let wanted = args.first().map(|text| text.to_lowercase());
                let before = out.len();
                for (address, label) in labels {
                    if wanted.as_ref().is_none_or(|text| label.to_lowercase().contains(text)) {
                        let _ = writeln!(out, "0x{address:04x} .{label}");
                    }
                }
                // the firmware's names are only searched: a few hundred nobody asked to see
                if let (Some(text), Some(firmware)) = (&wanted, self.symbols.firmware()) {
                    for (label, address) in firmware.iter() {
                        if label.to_lowercase().contains(text) {
                            let _ = writeln!(out, "0x{address:04x} .{label} (firmware)");
                        }
                    }
                }
                if out.len() == before {
                    let _ = writeln!(out, "No label.");
                }
            }
            "clear_labels" => {
                self.change_symbols(|symbols| symbols.clear());
                self.keep_project()?;
            }
            "warp" => {
                let command = match args.first().copied() {
                    Some("on") => "speed-max",
                    Some("off") => "speed-normal",
                    Some("toggle") => "speed-max-toggle",
                    _ => return Err(wrong()),
                };
                self.run_command(command, None, motherboard).map_err(|error| error.error)?;
            }
            "cartfreeze" => self
                .run_command("multiface-stop", None, motherboard)
                .map_err(|error| error.error)?,
            "tapectrl" => {
                let command = match args.first().copied() {
                    Some("0") => "tape-stop",
                    Some("1") => "tape-play",
                    Some("3") => "tape-rewind",
                    _ => return Err(wrong()),
                };
                self.run_command(command, None, motherboard).map_err(|error| error.error)?;
            }
            name => unreachable!("{name} is in the table and has no code"),
        }
        Ok(Flow::Stay)
    }

    fn monitor_help(&self, about: Option<&str>, out: &mut String) -> Result<(), String> {
        match about {
            Some(word) => {
                let spec = command_named(&word.to_ascii_lowercase()).ok_or_else(|| format!("{word}: no such command"))?;
                let _ = writeln!(out, "{} {}", spec.word(), spec.takes);
                let other: Vec<&str> = std::iter::once(spec.name).chain(spec.short.iter().copied()).filter(|name| *name != spec.word()).collect();
                if !other.is_empty() {
                    let _ = writeln!(out, "Short: {}", other.join(", "));
                }
                let _ = writeln!(out, "{}", spec.about);
            }
            None => {
                for spec in COMMANDS {
                    let other: Vec<&str> = std::iter::once(spec.name).chain(spec.short.iter().copied()).filter(|name| *name != spec.word()).collect();
                    let short = if other.is_empty() { String::new() } else { format!(" ({})", other.join(", ")) };
                    let _ = writeln!(out, "{:<22} {}", format!("{}{short}", spec.word()), spec.about);
                }
                let _ = writeln!(out, "A command is its word, the short form beside it, or the start of the word that no other shares.");
                let _ = writeln!(out, "Numbers are hexadecimal (+10 decimal, %1010 binary; radix changes it); a label is .name, a register .pc, .hl...");
            }
        }
        Ok(())
    }

    /// An address: a number, `.label` or a label, a register (`.pc`, `.hl`), or one of them plus
    /// or minus a number (`.sp+6`, `start-1`: hexadecimal as the monitor's other numbers).
    fn monitor_address(&self, word: &str, motherboard: &Motherboard) -> Result<u16, String> {
        let wrong = || format!("{word}: not an address (a number up to FFFF, a label, a register as .pc, or one of them + a number)");
        let one = |word: &str| -> Option<u16> {
            let Some(name) = word.strip_prefix('.') else {
                return match self.monitor_number(word) {
                    Some(address) => u16::try_from(address).ok(),
                    None => self.symbols.address_of(word),
                };
            };
            let registers = z80_registers(motherboard);
            let pair = |high: u8, low: u8| u16::from(high) << 8 | u16::from(low);
            match name.to_ascii_lowercase().as_str() {
                "pc" => Some(registers.PC),
                "sp" => Some(registers.SP),
                "ix" => Some(registers.IX),
                "iy" => Some(registers.IY),
                "af" => Some(pair(registers.A, registers.F)),
                "bc" => Some(pair(registers.B, registers.C)),
                "de" => Some(pair(registers.D, registers.E)),
                "hl" => Some(pair(registers.H, registers.L)),
                _ => self.symbols.address_of(name),
            }
        };
        if let Some(address) = one(word) {
            return Ok(address);
        }
        // the sign is looked for from the end and not at the start: `+100` is a decimal number
        let split = word.rfind(['+', '-']).filter(|&at| at > 0).ok_or_else(wrong)?;
        let base = one(&word[..split]).ok_or_else(wrong)?;
        let offset = self.monitor_number(&word[split + 1..]).and_then(|offset| u16::try_from(offset).ok()).ok_or_else(wrong)?;
        Ok(if word.as_bytes()[split] == b'+' { base.wrapping_add(offset) } else { base.wrapping_sub(offset) })
    }

    /// A range of addresses, both ends in it.
    fn monitor_range(&self, from: &str, to: &str, motherboard: &Motherboard) -> Result<(u32, u32), String> {
        let from = self.monitor_address(from, motherboard)?;
        let to = self.monitor_address(to, motherboard)?;
        if to < from {
            return Err(format!("0x{to:04x} is before 0x{from:04x}"));
        }
        Ok((u32::from(from), u32::from(to)))
    }

    /// What a display shows: the range given, or `length` bytes from the address given, or from
    /// where the last display stopped (the program counter at first). It ends at FFFF at most.
    fn monitor_span(&self, args: &[&str], length: u32, motherboard: &Motherboard) -> Result<(u32, u32), String> {
        match args {
            [from, to] => self.monitor_range(from, to, motherboard),
            [] | [_] => {
                let from = match args.first() {
                    Some(word) => self.monitor_address(word, motherboard)?,
                    None => self.monitor.dot.unwrap_or_else(|| motherboard.pc()),
                };
                let from = u32::from(from);
                Ok((from, (from + length - 1).min(0xffff)))
            }
            _ => Err("an address, or two".to_owned()),
        }
    }

    /// Write a byte where the Z80 would write it now.
    fn monitor_write(&self, motherboard: &mut Motherboard, address: u16, byte: u8) -> Result<(), String> {
        let through = bemu_debug::paging::Paging::from_api(&bemu_api::Paging::default(), motherboard);
        let (bank, offset) = through.write_location(motherboard, address);
        if motherboard.write_bank_byte(bank, offset, byte) {
            Ok(())
        } else {
            Err(format!("0x{address:04x}: no RAM there"))
        }
    }

    /// The memory was written: told as a write of the API is.
    fn monitor_wrote(&mut self) {
        self.ram_seq += 1;
        self.command();
    }

    /// `registers`: shown, or set (`pc = 4000, hl = c000`).
    fn monitor_registers(&mut self, rest: &str, motherboard: &mut Motherboard, out: &mut String) -> Result<(), String> {
        if !rest.is_empty() {
            let mut set = serde_json::Map::new();
            for assignment in rest.split(',') {
                let (name, value) = assignment
                    .split_once('=')
                    .ok_or_else(|| format!("{}: a register is set as pc = 4000", assignment.trim()))?;
                let name = name.trim().trim_start_matches('.').to_ascii_uppercase().replace('\'', "2");
                let value = self.monitor_number(value.trim()).ok_or_else(|| format!("{}: not a number", value.trim()))?;
                set.insert(name, json!(value));
            }
            let set: SetZ80 = serde_json::from_value(Value::Object(set))
                .map_err(|error| format!("not a register: {error}"))?;
            self.apply_z80(&set, motherboard).map_err(|error| error.error)?;
            self.monitor_history_from_here(motherboard, false);
            return Ok(());
        }
        let r = z80_registers(motherboard);
        let _ = writeln!(out, "  PC     AF     BC     DE     HL     IX     IY     SP     AF'    BC'    DE'    HL'    I    R    IM IFF SZ5H3PNC");
        let _ = writeln!(
            out,
            "  0x{:04x} 0x{:02x}{:02x} 0x{:02x}{:02x} 0x{:02x}{:02x} 0x{:02x}{:02x} 0x{:04x} 0x{:04x} 0x{:04x} 0x{:02x}{:02x} 0x{:02x}{:02x} 0x{:02x}{:02x} 0x{:02x}{:02x} 0x{:02x} 0x{:02x} {}  {}{}  {}",
            r.PC, r.A, r.F, r.B, r.C, r.D, r.E, r.H, r.L, r.IX, r.IY, r.SP,
            r.A2, r.F2, r.B2, r.C2, r.D2, r.E2, r.H2, r.L2, r.I, r.R, r.IM, r.IFF1, r.IFF2,
            flags(r.F),
        );
        Ok(())
    }

    /// The index of the checkpoint numbered `word`.
    fn monitor_checknum(&self, word: &str) -> Result<usize, String> {
        self.monitor_number(word.trim_start_matches('#'))
            .map(|index| index as usize)
            .filter(|index| *index < self.advanced.len())
            .ok_or_else(|| format!("{word}: no such checkpoint (break lists them)"))
    }

    /// `counter`: see its help. An empty error: the line is not one it takes.
    fn monitor_counter(
        &mut self,
        args: &[&str],
        rest: &str,
        motherboard: &mut Motherboard,
        out: &mut String,
    ) -> Result<(), String> {
        let Some(action) = args.first().map(|word| word.to_ascii_lowercase()) else {
            let bank = &self.counters;
            for id in bank.counters() {
                let _ = writeln!(
                    out,
                    "{:<24} {:>10} {}  {}",
                    bank.name(id),
                    bank.value(id).unwrap_or(0),
                    if bank.is_running(id) {
                        "runs   "
                    } else {
                        "stopped"
                    },
                    bank.defined_as(id),
                );
            }
            return Ok(());
        };
        if action == "new" {
            let text = rest
                .trim_start()
                .split_once(char::is_whitespace)
                .map_or("", |(_, text)| text);
            let id = self.change_counters(motherboard, |bank| bank.define_as(text))?;
            let _ = writeln!(out, "{}", self.counters.defined_as(id));
            return Ok(());
        }
        // (a name with spaces, given by the API or the window, is the rest of the line)
        let named = |bank: &CounterBank, text: &str| {
            bank.counter(text)
                .ok_or_else(|| format!("no counter {text} (counter lists them)"))
        };
        let text = rest
            .trim()
            .split_once(char::is_whitespace)
            .map_or("", |(_, text)| text.trim());
        if text.is_empty() {
            return Err(String::new());
        }
        if action == "history" {
            let (id, count) = match (
                named(&self.counters, text),
                text.rsplit_once(char::is_whitespace),
            ) {
                (Err(_), Some((name, count))) => (
                    named(&self.counters, name.trim())?,
                    self.monitor_number(count).ok_or("")? as usize,
                ),
                (id, _) => (id?, 16),
            };
            let runs = self.counters.runs_of_resets(id, count);
            if runs.is_empty() {
                let _ = writeln!(out, "not reset by its trigger yet");
            }
            for (times, value) in runs {
                let _ = writeln!(out, "{times:>5} x {value}");
            }
            return Ok(());
        }
        let id = named(&self.counters, text)?;
        let act: fn(&mut CounterBank, CounterId) -> Result<(), String> = match action.as_str() {
            "start" => |bank, id| Ok(bank.start(id)),
            "stop" => |bank, id| Ok(bank.stop(id)),
            "reset" => |bank, id| Ok(bank.forget(id)),
            "delete" => CounterBank::delete,
            _ => return Err(String::new()),
        };
        self.change_counters(motherboard, |bank| act(bank, id))
    }

    /// `break`, `watch`, `trace`: a checkpoint set, or with nothing given the list of them.
    fn monitor_checkpoint(&mut self, command: &str, rest: &str, motherboard: &mut Motherboard, out: &mut String) -> Result<(), String> {
        // the condition is the rest of the line, in its own language
        let (places, condition) = match condition_of(rest) {
            Some((places, condition)) => (
                places,
                Some(Condition::parse_with(condition.trim(), &self.counters)?),
            ),
            None => (rest, None),
        };
        let mut args = &words(places)[..];
        let operation = match args.first().map(|word| word.to_ascii_lowercase()) {
            Some(word)
                if matches!(word.as_str(), "load" | "store" | "exec" | "in" | "out")
                    || BoardEvent::named(&word).is_some() =>
            {
                args = &args[1..];
                Some(word)
            }
            _ => None,
        };
        if let Some(event) = operation.as_deref().and_then(BoardEvent::named) {
            if command == "watch" || !args.is_empty() {
                return Err(format!(
                    "{command}: break {0}, or trace {0}, and no address",
                    event.name()
                ));
            }
            let brk = AdvancedBreakpoint {
                kind: BreakpointKind::Event(event),
                run: if command == "trace" {
                    RunMode::Watch
                } else {
                    RunMode::Stop
                },
                condition,
                ..AdvancedBreakpoint::exec(0)
            };
            self.add_advanced_breakpoint(brk, motherboard);
            self.command();
            let _ = writeln!(
                out,
                "{}",
                self.monitor_checkpoint_line(self.advanced.len() - 1)
            );
            return Ok(());
        }
        if args.is_empty() {
            if operation.is_some() || condition.is_some() {
                return Err(format!("{command}: no address given"));
            }
            self.monitor_checkpoints(out);
            return Ok(());
        }
        let (from, to) = match args {
            [at] => {
                let at = u32::from(self.monitor_address(at, motherboard)?);
                (at, at)
            }
            [from, to] => self.monitor_range(from, to, motherboard)?,
            _ => return Err(format!("{command}: an address, or two")),
        };
        let (kind, access) = match (operation.as_deref(), command) {
            (Some("exec"), "watch") => return Err("watch: load or store (break stops on exec)".to_owned()),
            (Some("exec"), _) | (None, "break" | "trace") => (BreakpointKind::Exec, BreakpointAccess::ReadWrite),
            (Some("load"), _) => (BreakpointKind::Memory, BreakpointAccess::Read),
            (Some("store"), _) => (BreakpointKind::Memory, BreakpointAccess::Write),
            (Some("in"), _) => (BreakpointKind::Io, BreakpointAccess::Read),
            (Some("out"), _) => (BreakpointKind::Io, BreakpointAccess::Write),
            _ => (BreakpointKind::Memory, BreakpointAccess::ReadWrite),
        };
        let brk = AdvancedBreakpoint {
            kind,
            access,
            run: if command == "trace" { RunMode::Watch } else { RunMode::Stop },
            // (the size is counted on 16 bits: the 64K whole are told as the widest it counts,
            // and the last address is refused rather than silently left out)
            size: u16::try_from(to - from + 1)
                .map_err(|_| format!("{command}: FFFF addresses at most (two checkpoints cover the 64K)"))?,
            condition,
            ..AdvancedBreakpoint::exec(from as u16)
        };
        self.add_advanced_breakpoint(brk, motherboard);
        self.command();
        let index = self.advanced.len() - 1;
        let _ = writeln!(out, "{}", self.monitor_checkpoint_line(index));
        Ok(())
    }

    /// `#2: Stop on store c000-ffff if A = 0 (3 crossings)`.
    pub(super) fn monitor_checkpoint_line(&self, index: usize) -> String {
        let brk = &self.advanced[index];
        let what = match (brk.kind, brk.access) {
            (BreakpointKind::Exec, _) => "exec",
            (BreakpointKind::Memory, BreakpointAccess::Read) => "load",
            (BreakpointKind::Memory, BreakpointAccess::Write) => "store",
            (BreakpointKind::Memory, BreakpointAccess::ReadWrite) => "load store",
            (BreakpointKind::Io, BreakpointAccess::Read) => "in",
            (BreakpointKind::Io, BreakpointAccess::Write) => "out",
            (BreakpointKind::Io, BreakpointAccess::ReadWrite) => "in out",
            (BreakpointKind::Event(event), _) => event.name(),
        };
        let does = match brk.run {
            RunMode::Stop => "Stop on",
            RunMode::Watch => "Trace",
            RunMode::Count => "Count",
        };
        let mut line = format!("#{index}: {does} {what}");
        if brk.kind.event().is_none() {
            let _ = write!(line, " 0x{:04x}", brk.address);
        }
        if brk.size > 1 {
            let _ = write!(line, "-0x{:04x}", brk.address.wrapping_add(brk.size - 1));
        }
        if brk.mask != 0xffff {
            let _ = write!(line, " mask 0x{:04x}", brk.mask);
        }
        if let Some(condition) = &brk.condition {
            let _ = write!(line, " if {}", condition.source());
        }
        if let Some(name) = &brk.name {
            let _ = write!(line, " \"{name}\"");
        }
        if let Some(command) = &brk.command {
            let _ = write!(line, " command \"{command}\"");
        }
        if brk.disabled {
            line.push_str(" disabled");
        }
        let _ = write!(line, " ({} crossing(s)", brk.hits);
        if brk.after > brk.hits {
            let _ = write!(line, ", the next {} ignored", brk.after - brk.hits);
        }
        line.push(')');
        line
    }

    /// The checkpoints: the numbered ones, then the plain execution breakpoints set elsewhere.
    fn monitor_checkpoints(&self, out: &mut String) {
        for index in 0..self.advanced.len() {
            let _ = writeln!(out, "{}", self.monitor_checkpoint_line(index));
        }
        let mut plain: Vec<String> = self.exec_breakpoints.iter().map(|location| location_name(*location)).collect();
        plain.sort();
        for location in &plain {
            let _ = writeln!(out, "Stop on exec {location} (no number: set by the Breakpoints window or /api/z80_bp)");
        }
        if self.advanced.is_empty() && plain.is_empty() {
            let _ = writeln!(out, "No checkpoint");
        }
    }
}

/// A listed instruction made as wide as the others, for what is told beside it: its last line,
/// when the label of its address is above it.
fn beside(listed: &str) -> String {
    let (above, line) = listed.rsplit_once('\n').map_or(("", listed), |(above, line)| (above, line));
    let above = if above.is_empty() { String::new() } else { format!("{above}\n") };
    format!("{above}{line:<40}")
}

/// A chip's state as lines of text: a name and its value, the numbers in hexadecimal as
/// everywhere in the monitor, what is nested under its name.
fn plain(value: &Value, depth: usize, out: &mut String) {
    fn scalar(value: &Value) -> Option<String> {
        match value {
            Value::Null => Some("-".to_owned()),
            Value::Bool(set) => Some(if *set { "yes" } else { "no" }.to_owned()),
            Value::Number(number) => Some(match number.as_u64() {
                Some(whole) if whole < 0x100 => format!("0x{whole:02x}"),
                Some(whole) => format!("0x{whole:04x}"),
                None => number.to_string(),
            }),
            Value::String(text) => Some(text.clone()),
            Value::Array(items) => {
                let items: Option<Vec<String>> = items.iter().map(scalar).collect();
                items.map(|items| items.join(" "))
            }
            Value::Object(_) => None,
        }
    }
    let pad = "  ".repeat(depth);
    match value {
        Value::Object(fields) => {
            for (name, field) in fields {
                match scalar(field) {
                    Some(text) => {
                        let _ = writeln!(out, "{pad}{name}: {text}");
                    }
                    None => {
                        let _ = writeln!(out, "{pad}{name}:");
                        plain(field, depth + 1, out);
                    }
                }
            }
        }
        Value::Array(items) => {
            for (at, item) in items.iter().enumerate() {
                let _ = writeln!(out, "{pad}{at}:");
                plain(item, depth + 1, out);
            }
        }
        other => {
            let _ = writeln!(out, "{pad}{}", scalar(other).unwrap_or_default());
        }
    }
}

/// An access that crossed a checkpoint, as the monitor names them: `store c000, value 02`.
fn accessed(kind: &str, access: &EventAccess) -> String {
    let operation = match (kind, access.access_type.as_str()) {
        ("io", "read") => "in",
        ("io", _) => "out",
        (_, "read") => "load",
        _ => "store",
    };
    let address = access.addr.trim_start_matches("0x").to_ascii_lowercase();
    format!("{operation} 0x{address}, value 0x{:02x}", access.value)
}

/// The Z80's flags, a letter for each one set: `SZ5H3PNC`.
fn flags(f: u8) -> String {
    "SZ5H3PNC"
        .chars()
        .enumerate()
        .map(|(i, name)| if f & (0x80 >> i) != 0 { name } else { '-' })
        .collect()
}

#[cfg(test)]
mod test {
    use super::*;
    use bemu_core::motherboard::MotherboardBuilder;

    fn machine() -> (DebugServer, Motherboard) {
        let motherboard = MotherboardBuilder::default()
            .disable_lower_rom()
            .disable_upper_rom()
            .build();
        let mut server = DebugServer::with_requests(mpsc::channel().1);
        server.pause();
        (server, motherboard)
    }

    /// The lines run, with no error: what they printed.
    fn typed(server: &mut DebugServer, motherboard: &mut Motherboard, lines: &str) -> String {
        let answer = server.monitor(lines, motherboard);
        assert_eq!(answer.error, None, "{lines}");
        answer.output
    }

    /// The machine run until the debugger stops it.
    fn run(server: &mut DebugServer, motherboard: &mut Motherboard) {
        for _ in 0..100_000 {
            if server.paused() {
                return;
            }
            motherboard.execute_next_opcode_no_video();
            server.after_instruction(motherboard);
        }
        panic!("the machine did not stop");
    }

    #[test]
    fn numbers_are_hexadecimal_unless_they_say_otherwise() {
        assert_eq!(number("10"), Some(0x10));
        assert_eq!(number("$c000"), Some(0xc000));
        assert_eq!(number("&BB5A"), Some(0xbb5a));
        assert_eq!(number("0x1f"), Some(0x1f));
        assert_eq!(number("+10"), Some(10));
        assert_eq!(number("%1010"), Some(10));
        assert_eq!(number("loop"), None);
    }

    #[test]
    fn a_line_is_split_at_spaces_and_commas_but_not_in_a_text() {
        assert_eq!(words(r#"4000, 21 "a b,c"  ff"#), ["4000", "21", "\"a b,c\"", "ff"]);
        assert_eq!(words(""), [""; 0]);
    }

    #[test]
    fn memory_is_written_shown_filled_found_compared_and_moved() {
        let (mut server, mut mb) = machine();
        typed(&mut server, &mut mb, "f 4000 400f 00\n> 4000 21 00 c0 \"AB\" 1234");
        let shown = typed(&mut server, &mut mb, "m 4000 400f");
        assert_eq!(
            shown,
            "0x4000  21 00 c0 41 42 34 12 00 00 00 00 00 00 00 00 00   !..AB4..........\n"
        );
        assert_eq!(typed(&mut server, &mut mb, "i 4000 4007"), "0x4000  !..AB4..\n");
        // with no address, a display goes on where the last one stopped, and so does a write
        assert!(typed(&mut server, &mut mb, "m").starts_with("0x4008  "));
        typed(&mut server, &mut mb, "m 5000 500f\n> \"Z\"");
        assert_eq!(mb.read_byte(0x5010), b'Z');

        typed(&mut server, &mut mb, "f 5000 5007 aa 55");
        assert_eq!(typed(&mut server, &mut mb, "h 4000 5fff 55 aa"), "0x5001\n0x5003\n0x5005\n");
        assert_eq!(typed(&mut server, &mut mb, "h 4000 4fff 21 xx c0"), "0x4000\n");
        assert_eq!(typed(&mut server, &mut mb, "h 4000 4fff 99"), "Not found\n");
        assert_eq!(typed(&mut server, &mut mb, "c 5000 5003 5004"), "The same\n");
        typed(&mut server, &mut mb, "t 5000 5003 6001");
        assert_eq!(
            typed(&mut server, &mut mb, "c 5000 5001 6000"),
            "0x5000 0x6000: aa 00\n0x5001 0x6001: 55 aa\n"
        );
    }

    #[test]
    fn code_is_disassembled_under_its_labels() {
        let (mut server, mut mb) = machine();
        typed(&mut server, &mut mb, "> 4000 21 00 c0 c9\nal 4003 .done");
        let listing = typed(&mut server, &mut mb, "d 4000 4003");
        let lines: Vec<&str> = listing.lines().collect();
        assert_eq!(lines.len(), 3, "{listing}");
        assert!(lines[0].starts_with("0x4000  21 00 c0     "), "{listing}");
        assert_eq!(lines[1], "done:");
        assert!(lines[2].starts_with("0x4003  c9  "), "{listing}");
        // by its label, 16 instructions, then the 16 after them
        assert_eq!(typed(&mut server, &mut mb, "d .done").lines().count(), 17);
        assert!(typed(&mut server, &mut mb, "d").starts_with("0x4013  "));
        // the instructions run are kept from the first time they are asked for
        assert!(typed(&mut server, &mut mb, "chis").starts_with("No instruction kept yet.\nThe instructions run are kept"));
        typed(&mut server, &mut mb, "r pc = 4000\nz");
        run(&mut server, &mut mb);
        server.monitor_stop(&mb);
        let ran = typed(&mut server, &mut mb, "chis");
        assert!(ran.starts_with("0x4000  21 00 c0     ") && ran.lines().count() == 1, "{ran}");
        // where the machine stops: the registers in the same column, under a label or not
        typed(&mut server, &mut mb, "r pc = 4000");
        let plain = server.monitor_stop(&mb);
        typed(&mut server, &mut mb, "r pc = 4003");
        let labelled = server.monitor_stop(&mb);
        let (above, line) = labelled.split_once('\n').unwrap();
        assert_eq!(above, "done:");
        assert_eq!(line.find(" - AF:"), plain.find(" - AF:"), "{plain}{labelled}");
        assert_eq!(plain.find(" - AF:"), Some(40));
    }

    #[test]
    fn registers_are_shown_and_set() {
        let (mut server, mut mb) = machine();
        typed(&mut server, &mut mb, "r pc = 4000, hl = c123, af' = 1234, a = ff");
        assert_eq!(mb.pc(), 0x4000);
        let shown = typed(&mut server, &mut mb, "r");
        let values = shown.lines().nth(1).unwrap();
        assert!(values.starts_with("  0x4000 0xff"), "{shown}");
        assert!(values.contains(" 0xc123 "), "{shown}");
        assert!(values.contains(" 0x1234 "), "{shown}");
        assert_eq!(typed(&mut server, &mut mb, "p HL"), "49443 (0xc123)\n");
        assert_eq!(typed(&mut server, &mut mb, "~ ff"), "0xff +255 0377 %11111111\n");
        assert_eq!(server.monitor_prompt(&mb), "(PC=0x4000) ");
        let wrong = server.monitor("r xy = 1", &mut mb);
        assert!(wrong.error.is_some());
    }

    #[test]
    fn steps_run_one_instruction_or_several_and_tell_where_they_are() {
        let (mut server, mut mb) = machine();
        // LD A,1: INC A: INC A: INC A: RET
        typed(&mut server, &mut mb, "> 4000 3e 01 3c 3c 3c c9\nr pc = 4000");
        let answer = server.monitor("z", &mut mb);
        assert!(answer.running, "the step is to be run");
        run(&mut server, &mut mb);
        let place = server.monitor_stop(&mb);
        assert!(place.starts_with("0x4002  3c "), "{place}");
        assert!(place.contains(" - AF:0x01"), "{place}");

        typed(&mut server, &mut mb, "z 3");
        run(&mut server, &mut mb);
        let ran = server.monitor_stop(&mb);
        let lines: Vec<&str> = ran.lines().collect();
        assert_eq!(lines.len(), 3, "the two instructions on the way, then the place: {ran}");
        assert!(lines[0].starts_with("0x4003  "), "{ran}");
        assert!(lines[2].starts_with("0x4005  c9 "), "{ran}");
        assert!(lines[2].contains(" - AF:0x04"), "{ran}");
    }

    #[test]
    fn next_runs_a_call_as_a_whole_and_return_leaves_the_routine() {
        let (mut server, mut mb) = machine();
        // CALL 4010: NOP ... 4010: NOP: RET
        typed(&mut server, &mut mb, "> 4000 cd 10 40 00\n> 4010 00 c9\nr pc = 4000, sp = 8000");
        typed(&mut server, &mut mb, "n");
        run(&mut server, &mut mb);
        assert_eq!(mb.pc(), 0x4003);
        typed(&mut server, &mut mb, "r pc = 4000\nz");
        run(&mut server, &mut mb);
        assert_eq!(mb.pc(), 0x4010, "a step enters the call");
        typed(&mut server, &mut mb, "ret");
        run(&mut server, &mut mb);
        assert_eq!(mb.pc(), 0x4003);
    }

    #[test]
    fn checkpoints_stop_trace_are_listed_and_removed() {
        let (mut server, mut mb) = machine();
        // LD A,1: LD (C000),A: INC A: JR 4002
        typed(&mut server, &mut mb, "> 4000 3e 01 32 00 c0 3c 18 fa\nr pc = 4000");
        assert_eq!(typed(&mut server, &mut mb, "bk 4005"), "#0: Stop on exec 0x4005 (0 crossing(s))\n");
        assert_eq!(
            typed(&mut server, &mut mb, "tr store c000 c0ff if A = 2"),
            "#1: Trace store 0xc000-0xc0ff if A = 2 (0 crossing(s))\n"
        );
        let answer = server.monitor("g", &mut mb);
        assert!(answer.running && answer.error.is_none());
        run(&mut server, &mut mb);
        let stop = server.monitor_stop(&mb);
        assert!(stop.starts_with("#0 (Stop on exec 0x4005)\n0x4005  3c "), "{stop}");

        // around again: the write is traced the second time (A is 2), and told with the stop
        typed(&mut server, &mut mb, "g");
        run(&mut server, &mut mb);
        let stop = server.monitor_stop(&mb);
        assert!(stop.starts_with("#1 (Trace store 0xc000, value 0x02)\n#0 (Stop on exec 0x4005)\n"), "{stop}");

        // the next two crossings of #0 pass
        typed(&mut server, &mut mb, "ignore 0 2\ncond 1 if A = 99\nw store c000");
        let listed = typed(&mut server, &mut mb, "bk");
        assert_eq!(
            listed,
            "#0: Stop on exec 0x4005 (2 crossing(s), the next 2 ignored)\n\
             #1: Trace store 0xc000-0xc0ff if A = 99 (1 crossing(s))\n\
             #2: Stop on store 0xc000 (0 crossing(s))\n"
        );
        typed(&mut server, &mut mb, "g");
        run(&mut server, &mut mb);
        let stop = server.monitor_stop(&mb);
        assert!(stop.starts_with("#2 (Stop on store 0xc000, value 0x03)\n"), "{stop}");

        typed(&mut server, &mut mb, "del 2\ndel 0");
        assert_eq!(typed(&mut server, &mut mb, "bk").lines().count(), 1);
        typed(&mut server, &mut mb, "del");
        assert_eq!(typed(&mut server, &mut mb, "bk"), "No checkpoint\n");
        assert!(server.monitor("del 0", &mut mb).error.is_some());

        // until: once
        typed(&mut server, &mut mb, "un 4006");
        run(&mut server, &mut mb);
        assert_eq!(mb.pc(), 0x4006);
        assert_eq!(typed(&mut server, &mut mb, "un"), "No checkpoint\n");
    }

    #[test]
    fn a_pause_asked_from_outside_ends_a_counted_step() {
        let (mut server, mut mb) = machine();
        typed(&mut server, &mut mb, "r pc = 4000\nz 50");
        mb.execute_next_opcode_no_video();
        server.after_instruction(&mut mb);
        assert!(!server.paused(), "49 steps to go");
        server.set_paused(true);
        typed(&mut server, &mut mb, "x");
        for _ in 0..10 {
            mb.execute_next_opcode_no_video();
            server.after_instruction(&mut mb);
        }
        assert!(!server.paused(), "the machine runs: the steps were given up");
    }

    /// The lines of a request name files of the folder requests have, and no other; the ones
    /// typed at the keyboard name any.
    #[test]
    fn the_files_of_a_request_stay_in_its_folder() {
        let (mut server, mut mb) = machine();
        let folder = std::env::temp_dir().join(format!("bemu-monitor-confined-{}", std::process::id()));
        let inside = folder.join("inside");
        std::fs::create_dir_all(&inside).unwrap();
        std::fs::write(folder.join("secret.bin"), [1, 2, 3]).unwrap();
        server.set_remote_files(Files::Under(inside.clone()));
        let (secret, mine) = (folder.join("secret.bin"), inside.join("mine.bin"));
        let (secret, mine) = (secret.to_str().unwrap(), mine.to_str().unwrap());
        // outside: not read, not written, not listed, by any of the commands that name a file
        let escaped = inside.join("../secret.bin");
        for line in [
            format!("bload \"{secret}\" 4000"),
            format!("bload \"{}\" 4000", escaped.display()),
            format!("bsave \"{secret}\" 4000 4002"),
            format!("save \"{secret}\" 4000 4002"),
            format!("playback \"{secret}\""),
            format!("load_labels \"{secret}\""),
            format!("save_labels \"{secret}\""),
            format!("record \"{secret}\""),
            format!("dump \"{secret}\""),
            format!("screenshot \"{secret}\""),
        ] {
            let error = server.monitor_asked(&line, &mut mb).error.unwrap_or_else(|| panic!("{line}: run"));
            assert!(error.contains("outside"), "{line}: {error}");
        }
        assert_eq!(std::fs::read(secret).unwrap(), [1, 2, 3]);
        let completer = MonitorCompleter { files: Some(Files::Under(inside.clone())), ..server.monitor_completer() };
        assert!(completer.complete(&format!("bload \"{}/", folder.display())).candidates.is_empty());
        // inside: as before
        assert_eq!(server.monitor_asked(&format!("> 4000 11 22 33\nbsave \"{mine}\" 4000 4002"), &mut mb).error, None);
        assert_eq!(std::fs::read(mine).unwrap(), [0x11, 0x22, 0x33]);
        assert_eq!(completer.complete(&format!("bload \"{}/", inside.display())).candidates.len(), 1);
        // a link out of the folder is where it leads
        #[cfg(unix)]
        {
            let link = inside.join("link.bin");
            std::os::unix::fs::symlink(secret, &link).unwrap();
            let error = server.monitor_asked(&format!("bload \"{}\" 4000", link.display()), &mut mb).error.unwrap();
            assert!(error.contains("outside"), "{error}");
        }
        // the keyboard's lines go anywhere, and so do a request's where no folder is set
        typed(&mut server, &mut mb, &format!("bload \"{secret}\" 5000"));
        assert_eq!(mb.read_byte(0x5002), 3);
        server.set_remote_files(Files::Anywhere);
        assert_eq!(server.monitor_asked(&format!("bload \"{secret}\" 6000"), &mut mb).error, None);
        std::fs::remove_dir_all(&folder).unwrap();
    }

    /// What is no file of a size that is read is refused before it is read; the 64K are loaded
    /// and saved whole.
    #[test]
    fn a_file_read_is_a_file_of_a_size() {
        let (mut server, mut mb) = machine();
        let folder = std::env::temp_dir().join(format!("bemu-monitor-sizes-{}", std::process::id()));
        std::fs::create_dir_all(&folder).unwrap();
        let name = |file: &str| folder.join(file).to_str().unwrap().to_owned();
        assert!(server.monitor(&format!("bload \"{}\" 4000", folder.display()), &mut mb).error.unwrap().contains("not a file"));
        std::fs::write(name("big.bin"), vec![0; 0x10000 + 129]).unwrap();
        assert!(server.monitor(&format!("bload \"{}\" 0", name("big.bin")), &mut mb).error.unwrap().contains("more than"));
        std::fs::write(name("more.bin"), vec![0; 0x10001]).unwrap();
        assert!(server.monitor(&format!("bload \"{}\" 0", name("more.bin")), &mut mb).error.unwrap().contains("64K"));
        // the whole memory, there and back
        let all = name("all.bin");
        typed(&mut server, &mut mb, &format!("> 8000 a1 b2\nbsave \"{all}\" 0 ffff"));
        assert_eq!(std::fs::read(&all).unwrap().len(), 0x10000);
        let said = typed(&mut server, &mut mb, &format!("> 8000 0 0\nbload \"{all}\" 0"));
        assert!(said.contains("to 0xffff (0x10000 bytes)"), "{said}");
        assert_eq!(mb.read_byte(0x8001), 0xb2);
        assert!(server.monitor(&format!("save \"{all}\" 0 ffff"), &mut mb).error.unwrap().contains("FFFF bytes"));
        std::fs::remove_dir_all(&folder).unwrap();
    }

    #[test]
    fn a_line_with_letters_of_elsewhere_is_completed() {
        let (mut server, mut mb) = machine();
        if server.monitor("a 4000", &mut mb).error.is_some() {
            return; // (no assembler in this build)
        }
        let completion = server.monitor_completer().complete("ld a,€x");
        assert!(completion.candidates.is_empty());
        let _ = server.monitor_completer().complete("ld a,é");
    }

    #[test]
    fn the_condition_of_a_checkpoint_is_after_if_in_any_case() {
        let (mut server, mut mb) = machine();
        for line in ["break 4000 if a == 0", "break 4000 IF a == 0", "break 4000\tIf a == 0", "watch store 5000 5010 iF a == 1"] {
            assert!(typed(&mut server, &mut mb, line).contains("if"), "{line}");
        }
        assert_eq!(condition_of("4000 if a == 0"), Some(("4000 ", " a == 0")));
        assert_eq!(condition_of("if a == 0"), Some(("", " a == 0")));
        assert_eq!(condition_of("4000 iffy"), None);
        assert_eq!(condition_of(".elif 4000"), None);
        // the whole of the 64K is not a size a checkpoint has: said, not cut short
        assert!(server.monitor("watch store 0 ffff", &mut mb).error.unwrap().contains("FFFF addresses"));
        assert_eq!(server.monitor("watch store 1 ffff", &mut mb).error, None);
    }

    #[test]
    fn files_are_saved_and_loaded_with_and_without_a_header() {
        let (mut server, mut mb) = machine();
        let folder = std::env::temp_dir().join(format!("bemu-monitor-{}", std::process::id()));
        std::fs::create_dir_all(&folder).unwrap();
        let (with, without) = (folder.join("prog.bin"), folder.join("raw.bin"));
        let (with, without) = (with.to_str().unwrap(), without.to_str().unwrap());
        typed(&mut server, &mut mb, "f 4000 400f 12 34");
        let said = typed(&mut server, &mut mb, &format!("s \"{with}\" 0 4000 400f\nbs \"{without}\" 4000 400f"));
        assert!(said.contains("from 0x4000 to 0x400f (0x10 bytes)"), "{said}");
        assert_eq!(std::fs::read(with).unwrap().len(), 128 + 16);
        assert_eq!(std::fs::read(without).unwrap(), [0x12, 0x34].repeat(8));

        // the header says where the file goes; without one, the address has to be given
        typed(&mut server, &mut mb, "f 4000 400f 00");
        let said = typed(&mut server, &mut mb, &format!("l \"{with}\""));
        assert!(said.contains("from 0x4000 to 0x400f (0x10 bytes)"), "{said}");
        assert_eq!(mb.read_byte(0x400f), 0x34);
        typed(&mut server, &mut mb, &format!("l \"{with}\" 0 5000\nbl \"{without}\" 6000"));
        assert_eq!((mb.read_byte(0x5000), mb.read_byte(0x600f)), (0x12, 0x34));
        assert!(server.monitor(&format!("bl \"{without}\""), &mut mb).error.is_some());
        assert!(server.monitor("l \"/no/such/file\"", &mut mb).error.is_some());
        std::fs::remove_dir_all(&folder).unwrap();
    }

    #[test]
    fn labels_are_added_listed_saved_read_and_forgotten() {
        let (mut server, mut mb) = machine();
        typed(&mut server, &mut mb, "al 4000 .start\nal bb5a txt_output");
        assert_eq!(typed(&mut server, &mut mb, "shl"), "0x4000 .start\n0xbb5a .txt_output\n");
        assert_eq!(typed(&mut server, &mut mb, "shl STAR"), "0x4000 .start\n");
        // a label is an address wherever one is taken
        typed(&mut server, &mut mb, "> .start 11\n> start+1 22\n> .start+10 33\nr hl = 4021\n> .hl-1 44");
        assert_eq!((mb.read_byte(0x4000), mb.read_byte(0x4001)), (0x11, 0x22));
        // what is added is hexadecimal, as the monitor's other numbers
        assert_eq!((mb.read_byte(0x4010), mb.read_byte(0x4020)), (0x33, 0x44));
        let file = std::env::temp_dir().join(format!("bemu-monitor-{}.sym", std::process::id()));
        let name = file.to_str().unwrap();
        typed(&mut server, &mut mb, &format!("sl \"{name}\"\ncl"));
        assert_eq!(typed(&mut server, &mut mb, "shl"), "No label.\n");
        let said = typed(&mut server, &mut mb, &format!("ll \"{name}\"\ndl .start"));
        assert_eq!(said, "2 label(s) read, 0 line(s) not understood\n");
        assert_eq!(typed(&mut server, &mut mb, "shl"), "0xbb5a .txt_output\n");
        assert!(server.monitor("dl nothing", &mut mb).error.is_some());
        std::fs::remove_file(file).unwrap();
    }

    #[test]
    fn comments_and_numbers_are_told_saved_and_read() {
        let (mut server, mut mb) = machine();
        // LD HL,&5000: LD A,7
        typed(&mut server, &mut mb, "> 4000 21 00 50 3e 07\nal 5000 .table");
        let listed = |server: &mut DebugServer, mb: &mut Motherboard| typed(server, mb, "d 4000 4000");
        assert!(listed(&mut server, &mut mb).trim_end().ends_with("; table"), "{}", listed(&mut server, &mut mb));
        typed(&mut server, &mut mb, "comment 4000 the  table of the sprites; 16 of them");
        let said = listed(&mut server, &mut mb);
        assert!(said.trim_end().ends_with("; table ; the table of the sprites; 16 of them"), "{said}");
        // the operand is a number that happens to be the label's address: not named
        typed(&mut server, &mut mb, "number 4000");
        let said = listed(&mut server, &mut mb);
        assert!(!said.contains("; table") && said.trim_end().ends_with("; the table of the sprites; 16 of them"), "{said}");
        typed(&mut server, &mut mb, "num 4003\nnum 4003 off");
        assert_eq!(server.notes().numbers().collect::<Vec<_>>(), [0x4000]);

        // saved with the labels, in a file that is a symbol file too; read back by another
        let file = std::env::temp_dir().join(format!("bemu-monitor-notes-{}.sym", std::process::id()));
        let name = file.to_str().unwrap();
        typed(&mut server, &mut mb, &format!("sl \"{name}\""));
        let text = std::fs::read_to_string(&file).unwrap();
        assert!(text.contains("table equ #5000\n; comment #4000 the table of the sprites; 16 of them\n; number #4000\n"), "{text}");
        let (mut other, mut other_mb) = machine();
        let said = typed(&mut other, &mut other_mb, &format!("ll \"{name}\""));
        assert_eq!(said, "1 label(s) read, 0 line(s) not understood, 2 comment(s) and number(s)\n");
        assert_eq!((other.notes(), other.symbols().own_name_at(0x5000)), (server.notes(), Some("table")));
        std::fs::remove_file(file).unwrap();

        // forgotten
        typed(&mut server, &mut mb, "com 4000\nnum 4000 off");
        assert!(server.notes().is_empty());
        assert!(listed(&mut server, &mut mb).trim_end().ends_with("; table"));
        assert!(server.monitor("comment", &mut mb).error.is_some());
        assert!(server.monitor("number 4000 maybe", &mut mb).error.is_some());
    }

    #[test]
    fn what_is_wrong_is_told_and_ends_the_lines() {
        let (mut server, mut mb) = machine();
        let answer = server.monitor("> 4000 11\nnosuch 1\n> 4000 22", &mut mb);
        assert_eq!(answer.error.as_deref(), Some("nosuch: no such command (help lists them)"));
        assert_eq!(mb.read_byte(0x4000), 0x11, "the line after the wrong one is not run");
        for wrong in ["m 12345", "m 5000 4000", "f 4000", "> 4000 zz", "bk load", "z 0", "io", "s \"x\" 1"] {
            assert!(server.monitor(wrong, &mut mb).error.is_some(), "{wrong}");
        }
        // a comment and an empty line are no error
        assert_eq!(typed(&mut server, &mut mb, "; nothing\n\n"), "");
    }

    #[test]
    fn every_command_of_the_help_has_its_code() {
        let (mut server, mut mb) = machine();
        let help = typed(&mut server, &mut mb, "help");
        for spec in COMMANDS {
            assert!(help.contains(spec.name), "{}", spec.name);
            for name in std::iter::once(&spec.name).chain(spec.short) {
                assert_eq!(command_named(name).map(|found| found.name), Some(spec.name), "{name} names another");
                // (with nothing given: it runs or says what it takes, and does not panic)
                let _ = server.monitor(name, &mut mb);
            }
            let about = typed(&mut server, &mut mb, &format!("help {}", spec.name));
            assert!(about.starts_with(spec.word()), "{about}");
        }
    }

    #[test]
    fn the_stopwatch_counts_the_nops_run() {
        let (mut server, mut mb) = machine();
        // four NOPs
        typed(&mut server, &mut mb, "> 4000 00 00 00 00\nr pc = 4000\nsw reset\nz 4");
        run(&mut server, &mut mb);
        assert_eq!(typed(&mut server, &mut mb, "sw"), "4 NOPs (16 T-states)\n");
    }

    #[test]
    fn the_header_written_is_one_amsdos_reads() {
        let header = amsdos_header("/tmp/my prog.bin", 0x4000, 0x1234);
        let mut file = header.to_vec();
        file.resize(128 + 0x1234, 0);
        let binary = parse_binary("prog.bin", &file).unwrap();
        assert_eq!((binary.load, binary.data.len(), binary.entry), (0x4000, 0x1234, Some(0x4000)));
        assert_eq!(&header[1..12], b"MY PROG BIN");
    }

    #[test]
    fn a_command_is_its_word_a_short_form_or_the_start_of_its_word() {
        let (mut server, mut mb) = machine();
        typed(&mut server, &mut mb, "fill 4000 400f 00\nwrite 4000 41 42\nwri 4002 43");
        assert_eq!(typed(&mut server, &mut mb, "text 4000 4002"), "0x4000  ABC\n");
        assert_eq!(typed(&mut server, &mut mb, "tex 4000 4002"), typed(&mut server, &mut mb, "i 4000 4002"));
        assert_eq!(typed(&mut server, &mut mb, "convert ff"), typed(&mut server, &mut mb, "~ff"));
        assert_eq!(typed(&mut server, &mut mb, "reg"), typed(&mut server, &mut mb, "r"));
        assert_eq!(typed(&mut server, &mut mb, "disas 4000 4000"), typed(&mut server, &mut mb, "d 4000 4000"));
        // a start that several words share is no command, nor is one letter
        for shared in ["re", "de", "s 1"] {
            assert!(server.monitor(shared, &mut mb).error.is_some(), "{shared}");
        }
        // the help names the words
        let help = typed(&mut server, &mut mb, "help");
        assert!(help.contains("\nwrite (>) ") && help.contains("\ntext (i) ") && help.contains("\nconvert (~) "), "{help}");
        assert!(typed(&mut server, &mut mb, "help >").starts_with("write [<address>] <data_list>\nShort: >\n"));
    }

    #[test]
    fn a_line_is_completed_with_commands_then_with_what_each_takes() {
        let (mut server, mut mb) = machine();
        typed(&mut server, &mut mb, "al 4000 start\nal 4010 stop\nal 5000 other");
        let completer = server.monitor_completer();
        let complete = |line: &str| {
            let completion = completer.complete(line);
            (completion.start, completion.candidates)
        };
        let texts = |words: &[&str]| words.iter().map(|word| (*word).to_owned()).collect::<Vec<_>>();
        // the first word: the commands' words, a short form giving its word
        assert_eq!(complete("disa"), (0, texts(&["disable ", "disass "])));
        assert_eq!(complete("mov"), (0, texts(&["move "])));
        assert_eq!(complete("  re"), (2, texts(&["record ", "registers ", "reset ", "return "])));
        assert_eq!(complete("z"), (0, texts(&["step "])));
        assert_eq!(complete("wr"), (0, texts(&["write "])));
        assert_eq!(complete("").1.len(), COMMANDS.len());
        assert_eq!(complete("nosuch"), (0, Vec::new()));
        assert_eq!(complete("help con"), (5, texts(&["condition ", "convert "])));
        // addresses: the labels, after a dot or not, and the registers after one
        assert_eq!(complete("g st"), (2, texts(&["start", "stop"])));
        assert_eq!(complete("mem 4000 .S"), (9, texts(&[".sp", ".start", ".stop"])));
        assert_eq!(complete("m "), (2, texts(&["other", "start", "stop"])));
        assert_eq!(complete(">.o"), (1, texts(&[".other"])));
        assert_eq!(complete("dl o"), (3, texts(&["other"])));
        // the registers set, a name at a time
        assert_eq!(complete("r h"), (2, texts(&["h = ", "hl = ", "hl' = "])));
        assert_eq!(complete("r hl = 12, i"), (11, texts(&["i = ", "iff1 = ", "iff2 = ", "im = ", "ix = ", "iy = "])));
        assert_eq!(complete("r hl = 1"), (7, Vec::new()));
        // a command's own words
        assert_eq!(complete("bk l"), (3, texts(&["line ", "load "])));
        assert_eq!(complete("watch s"), (6, texts(&["start", "stop", "store "])));
        // an expression: its names, then what goes on
        assert_eq!(complete("bk 4000 if s"), (11, texts(&["SP", "start", "stop"])));
        assert_eq!(complete("bk 4000 if SP = &C"), (18, Vec::new()));
        assert_eq!(complete("watch store 4000 if va"), (20, texts(&["VALUE"])));
        assert_eq!(complete("bk vsync if (A=1) o"), (18, texts(&["OR"])));
        assert_eq!(
            complete("p vsync_l"),
            (2, texts(&["VSYNC_LINES_ELAPSED", "VSYNC_LINES_LAST"]))
        );
        assert_eq!(complete("var x = pee"), (8, texts(&["PEEK("])));
        assert_eq!(complete("var vsync_n"), (4, texts(&["VSYNC_NOPS_LAST"])));
        assert_eq!(complete("cond 1 if ix"), (10, texts(&["IX", "IXH", "IXL"])));
        assert_eq!(
            complete("cnt new x on if asicpageo"),
            (16, texts(&["ASICPAGEOFF", "ASICPAGEON"]))
        );
        assert_eq!(complete("cnt new x on if va"), (16, Vec::new()));
        assert_eq!(
            complete("cnt new x on if PC = 1 r"),
            (23, texts(&["reset "]))
        );
        assert_eq!(
            complete("cnt new x on if PC = 1 reset v"),
            (29, texts(&["vsync "]))
        );
        assert_eq!(
            complete("cnt new x on if PC = 1 reset vsync b"),
            (35, texts(&["backup "]))
        );
        assert_eq!(
            complete("cnt new x on line backup VSYNC_L"),
            (25, texts(&["VSYNC_LINES_LAST"]))
        );
        assert_eq!(
            complete("io ").1,
            texts(&["asic ", "crtc ", "fdc ", "ga ", "psg "])
        );
        assert_eq!(complete("warp t"), (5, texts(&["toggle "])));
        assert_eq!(complete("counter n"), (8, texts(&["new "])));
        assert_eq!(complete("cnt new mine o"), (13, texts(&["on "])));
        assert_eq!(complete("cnt new mine on l"), (16, texts(&["line "])));
        assert_eq!(complete("cnt new mine on line r"), (21, texts(&["reset "])));
        assert_eq!(complete("cnt new mine on if"), (16, texts(&["if "])));
        assert_eq!(complete("step 1"), (5, Vec::new()));

        // the firmware's names once a letter is typed
        let with_firmware = MonitorCompleter {
            labels: texts(&["mine"]),
            firmware: bemu_base::symbols::firmware_names(mb.model()),
            assembling: false,
            files: None,
            counters: CounterBank::default(),
        };
        assert!(with_firmware.firmware.is_some());
        assert_eq!(with_firmware.complete("bk txt_outp").candidates, texts(&["TXT_OUTPUT"]));
        assert_eq!(with_firmware.complete("d ").candidates, texts(&["mine"]));
    }

    /// Labels in every expression: a checkpoint's, a counter's, one printed; they follow a label
    /// that moves, and Tab types them.
    #[test]
    fn an_expression_names_labels() {
        let (mut server, mut mb) = machine();
        typed(
            &mut server,
            &mut mb,
            "al 4000 routine\nal 4100 table\n\
             counter new calls on PC = routine reset if PC = routine + 6 AND calls = 9\n\
             break 4001 if HL = table",
        );
        assert!(typed(&mut server, &mut mb, "print table + 1").contains("0x4101"));
        let completer = server.monitor_completer();
        for line in ["print rou", "break 1 if PC = rou", "counter new x on if PC = rou"] {
            assert_eq!(completer.complete(line).candidates, ["routine"], "{line}");
        }
        // (what a variable of that name would be is not what is meant)
        let refused = server.monitor("counter new x on routine", &mut mb).error;
        assert!(refused.is_some_and(|error| error.contains("is a label")));

        // both move: what was set goes with them
        typed(&mut server, &mut mb, "al 5000 routine\nal 5100 table");
        for (byte, at) in [0x00, 0xc3, 0x00, 0x50].into_iter().zip(0x5000..) {
            mb.write_byte(at, byte);
        }
        typed(&mut server, &mut mb, "r pc = 5001\nstep 6");
        run(&mut server, &mut mb);
        let calls = server.counter_bank().counter("calls").unwrap();
        assert_eq!(server.counter_bank().value(calls), Some(3));
        let condition = server.advanced[0].condition.clone().unwrap();
        assert_eq!(condition.source(), "HL = table");
        for (hl, holds) in [("4100", 0), ("5100", -1)] {
            typed(&mut server, &mut mb, &format!("r hl = {hl}"));
            assert_eq!(server.expression_value(&mb, &condition), holds, "{hl}");
        }
    }

    #[test]
    fn a_file_is_completed_in_its_folder() {
        let (server, _) = machine();
        let folder = std::env::temp_dir().join(format!("bemu-monitor-complete-{}", std::process::id()));
        std::fs::create_dir_all(folder.join("discs")).unwrap();
        std::fs::write(folder.join("prog.bin"), [0]).unwrap();
        std::fs::write(folder.join("picture.scr"), [0]).unwrap();
        std::fs::write(folder.join(".hidden"), [0]).unwrap();
        let folder_name = folder.to_str().unwrap();
        let completer = server.monitor_completer();
        // in quotes, from the quote: a file whole and closed, a folder left open
        let completion = completer.complete(&format!("load \"{folder_name}/p"));
        assert_eq!(completion.start, 5);
        assert_eq!(completion.candidates, [format!("\"{folder_name}/picture.scr\" "), format!("\"{folder_name}/prog.bin\" ")]);
        assert_eq!(completer.complete(&format!("undump \"{folder_name}/d")).candidates, [format!("\"{folder_name}/discs/")]);
        // the quote is given when it was not typed; the hidden files once their dot is
        let all = completer.complete(&format!("bl {folder_name}/"));
        assert_eq!((all.start, all.candidates.len()), (3, 3), "{all:?}");
        assert_eq!(completer.complete(&format!("bl \"{folder_name}/.h")).candidates, [format!("\"{folder_name}/.hidden\" ")]);
        // after the file, addresses
        assert_eq!(completer.complete(&format!("bl \"{folder_name}/prog.bin\" .p")).candidates, [".pc"]);
        std::fs::remove_dir_all(&folder).unwrap();
    }

    #[test]
    fn radix_chooses_the_base_of_bare_numbers() {
        let (mut server, mut mb) = machine();
        assert!(typed(&mut server, &mut mb, "radix").starts_with("Numbers are hexadecimal"));
        assert!(typed(&mut server, &mut mb, "radix d").starts_with("Numbers are decimal"));
        // (an address is one of them; the prefixes keep their base)
        typed(&mut server, &mut mb, "> $4000 16 255 $10 %11\n> 16384 7");
        assert_eq!([0x4000, 0x4001, 0x4002, 0x4003].map(|at| mb.read_byte(at)), [7, 255, 0x10, 3]);
        assert!(server.monitor("m c000", &mut mb).error.unwrap().starts_with("c000: not an address"));
        typed(&mut server, &mut mb, "rad b\n> $4004 101");
        assert_eq!(mb.read_byte(0x4004), 5);
        typed(&mut server, &mut mb, "radix o\n> $4005 17");
        assert_eq!(mb.read_byte(0x4005), 0o17);
        typed(&mut server, &mut mb, "radix h\n> 4006 ff");
        assert_eq!(mb.read_byte(0x4006), 0xff);
        assert_eq!(server.monitor("radix x", &mut mb).error.as_deref(), Some("radix [h|d|o|b]"));
    }

    #[test]
    fn a_disabled_checkpoint_is_kept_and_crossed() {
        let (mut server, mut mb) = machine();
        typed(&mut server, &mut mb, "f 4000 40ff 0\nbk 4003\nwatch store c000\ndisable 0\nr pc = 4000");
        assert_eq!(typed(&mut server, &mut mb, "bk"), "#0: Stop on exec 0x4003 disabled (0 crossing(s))\n#1: Stop on store 0xc000 (0 crossing(s))\n");
        typed(&mut server, &mut mb, "un 4010");
        run(&mut server, &mut mb);
        assert_eq!(mb.pc(), 0x4010);
        typed(&mut server, &mut mb, "disable\nenable 0\nr pc = 4000");
        assert_eq!(typed(&mut server, &mut mb, "bk"), "#0: Stop on exec 0x4003 (0 crossing(s))\n#1: Stop on store 0xc000 disabled (0 crossing(s))\n");
        typed(&mut server, &mut mb, "g");
        run(&mut server, &mut mb);
        assert_eq!(mb.pc(), 0x4003);
        assert!(server.monitor_stop(&mb).starts_with("#0 (Stop on exec 0x4003)\n"));
        // a store that the disabled watch does not see, then that it sees again
        typed(&mut server, &mut mb, "> 4003 32 00 c0 32 00 c0\nz");
        run(&mut server, &mut mb);
        assert_eq!(server.monitor_stop(&mb).lines().count(), 1);
        typed(&mut server, &mut mb, "enable\ng");
        run(&mut server, &mut mb);
        assert!(server.monitor_stop(&mb).starts_with("#1 (Stop on store 0xc000"));
        assert_eq!(server.monitor("disable 2", &mut mb).error.as_deref(), Some("2: no such checkpoint (break lists them)"));
    }

    #[test]
    fn backtrace_tells_the_calls_of_the_stack() {
        let (mut server, mut mb) = machine();
        assert_eq!(typed(&mut server, &mut mb, "r sp = 8000\nbt"), "No call found on the stack.\n");
        // CALL 4010, where PUSH HL then CALL NZ, 4020 (taken: the flags of a reset are all set but...)
        typed(&mut server, &mut mb, "> 4000 cd 10 40\n> 4010 e5 cd 20 40\nal 4010 .draw\nr pc = 4000, hl = 4003\nz 3");
        run(&mut server, &mut mb);
        assert_eq!(mb.pc(), 0x4020);
        // (the word HL left between them is a return address too, to the eye of a debugger:
        // it follows the first CALL)
        assert_eq!(
            typed(&mut server, &mut mb, "backtrace"),
            "(0) 0x4020, called at 0x4011, returns to 0x4014\n(1) 0x4010 draw, called at 0x4000, returns to 0x4003\n(2) 0x4010 draw, called at 0x4000, returns to 0x4003\n"
        );
    }

    #[test]
    fn a_checkpoint_runs_its_command() {
        let (mut server, mut mb) = machine();
        typed(&mut server, &mut mb, "bk 4003\ntr 4001\nbk 4006");
        assert_eq!(typed(&mut server, &mut mb, "command 0 \"m 4000 4001\""), "#0: Stop on exec 0x4003 command \"m 4000 4001\" (0 crossing(s))\n");
        // the trace writes a byte and the machine goes on; the stop tells memory, and stays
        typed(&mut server, &mut mb, "command 1 \"> 5000 12\"\nr pc = 4000\ng");
        run(&mut server, &mut mb);
        assert_eq!((mb.pc(), mb.read_byte(0x5000)), (0x4003, 0x12));
        let told = server.monitor_stop(&mb);
        let told: Vec<&str> = told.lines().collect();
        assert_eq!(told[0], "#1 (Trace exec 0x4001)");
        assert_eq!(told[1], "#0 (Stop on exec 0x4003)");
        assert!(told[2].starts_with("0x4000  00 00 "), "{told:?}");
        assert!(told[3].starts_with("0x4003  00 "), "{told:?}");
        assert_eq!(told.len(), 4);
        // a command that runs the machine: the stop is told, and passed
        typed(&mut server, &mut mb, "command 0 \"g\"\ncommand 1 \"\"\nr pc = 4000\ng");
        run(&mut server, &mut mb);
        assert_eq!(mb.pc(), 0x4006);
        let told = server.monitor_stop(&mb);
        let told: Vec<&str> = told.lines().collect();
        assert_eq!(told[..3], ["#1 (Trace exec 0x4001)", "#0 (Stop on exec 0x4003)", "#2 (Stop on exec 0x4006)"]);
        assert_eq!(typed(&mut server, &mut mb, "bk").lines().next(), Some("#0: Stop on exec 0x4003 command \"g\" (2 crossing(s))"));
        // a wrong one is told where the run's news are
        typed(&mut server, &mut mb, "command 0 \"nosuch\"\nr pc = 4000\ng");
        run(&mut server, &mut mb);
        assert!(server.monitor_stop(&mb).contains("nosuch: nosuch: no such command"));
    }

    #[test]
    fn lines_are_recorded_and_played_back() {
        let (mut server, mut mb) = machine();
        let folder = std::env::temp_dir().join(format!("bemu-monitor-playback-{}", std::process::id()));
        std::fs::create_dir_all(&folder).unwrap();
        let file = |name: &str| folder.join(name).display().to_string();
        assert!(server.monitor("stop", &mut mb).error.is_some());
        let recorded = file("recorded.mon");
        typed(&mut server, &mut mb, &format!("record \"{recorded}\"\n> 4100 aa\n\n; a comment\nr pc = 4000"));
        assert!(server.monitor(&format!("rec \"{recorded}\""), &mut mb).error.is_some());
        assert_eq!(typed(&mut server, &mut mb, "stop"), format!("3 line(s) written to {recorded}\n"));
        assert_eq!(std::fs::read_to_string(&recorded).unwrap(), "> 4100 aa\n; a comment\nr pc = 4000\n");

        // the lines after the one that runs the machine wait for it to stop
        let played = file("played.mon");
        std::fs::write(&played, "bk 4003\n; then\n\ng\n> 4101 bb\nm 4100 4101\n").unwrap();
        typed(&mut server, &mut mb, "> 4100 0");
        let answer = server.monitor(&format!("playback \"{recorded}\"\npb \"{played}\"\n> 4102 cc"), &mut mb);
        assert_eq!((answer.error, answer.running), (None, true));
        assert_eq!([0x4100, 0x4101, 0x4102].map(|at| mb.read_byte(at)), [0xaa, 0, 0]);
        run(&mut server, &mut mb);
        assert_eq!((mb.pc(), mb.read_byte(0x4101)), (0x4003, 0xbb));
        let told = server.monitor_stop(&mb);
        let told: Vec<&str> = told.lines().collect();
        assert_eq!(told[0], "#0 (Stop on exec 0x4003)");
        assert!(told[1].starts_with("0x4100  aa bb "), "{told:?}");
        assert_eq!(told.len(), 3);

        // a file plays a file where it names it; a wrong line gives up the rest
        let outer = file("outer.mon");
        std::fs::write(&outer, format!("> 4200 1\nplayback \"{recorded}\"\n> 4201 2\nnosuch\n> 4202 3\n")).unwrap();
        let answer = server.monitor(&format!("playback \"{outer}\""), &mut mb);
        assert_eq!(answer.error.as_deref(), Some("nosuch: no such command (help lists them)"));
        assert_eq!([0x4200, 0x4201, 0x4202].map(|at| mb.read_byte(at)), [1, 2, 0]);
        assert_eq!(mb.pc(), 0x4000);
        // one that plays itself ends
        let itself = file("itself.mon");
        std::fs::write(&itself, format!("playback \"{itself}\"\n")).unwrap();
        assert!(server.monitor(&format!("playback \"{itself}\""), &mut mb).error.unwrap().contains("plays itself"));

        // the command of a checkpoint that only tells plays its file as the machine runs
        let told = file("told.mon");
        std::fs::write(&told, "> 4100 dd\n> 4101 ee\n").unwrap();
        typed(&mut server, &mut mb, &format!("del 0\ntr 4001\ncommand 0 \"playback \"{told}\"\"\nbk 4005\nr pc = 4000\ng"));
        run(&mut server, &mut mb);
        assert_eq!((mb.pc(), mb.read_byte(0x4100), mb.read_byte(0x4101)), (0x4005, 0xdd, 0xee));
        std::fs::remove_dir_all(&folder).unwrap();
    }

    /// An assembler of three instructions, for the monitor's `a` (the real one is above).
    fn assembler(_address: u16, text: &str) -> Result<Vec<u8>, String> {
        let mut bytes = Vec::new();
        for instruction in text.split(':').map(str::trim) {
            match instruction.split_whitespace().collect::<Vec<_>>()[..] {
                ["nop"] => bytes.push(0),
                ["ret"] => bytes.push(0xc9),
                ["jp", to] => {
                    let to = to.strip_prefix('&').and_then(|to| u16::from_str_radix(to, 16).ok()).ok_or(format!("{to}: unknown"))?;
                    bytes.extend([0xc3, to as u8, (to >> 8) as u8]);
                }
                _ => return Err(format!("{instruction}: not an instruction")),
            }
        }
        Ok(bytes)
    }

    #[test]
    fn a_assembles_the_lines_until_an_empty_one() {
        let (mut server, mut mb) = machine();
        assert!(server.monitor("a 4000 nop", &mut mb).error.unwrap().contains("no assembler"));
        assert_eq!(server.monitor("a", &mut mb).error.as_deref(), Some("a <address> [<instruction> [: <instruction>]*]"));
        let mut server = server.with_assembler(assembler);
        typed(&mut server, &mut mb, "al 4000 .start\nal 1234 .ld\nal 1 .hl\nal 2 .be\nrecord \"unused\"");
        // the labels become their values: not a mnemonic, a register, a text or a number's digits
        assert_eq!(
            server.monitor_valued("ld hl,start+1:ld a,(start) : ld a,'ld' : db \"start\",ld,&be,0be,be : ex af,af' : jp ld"),
            "ld hl,&4000+1:ld a,(&4000) : ld a,'ld' : db \"start\",&1234,&be,0be,&0002 : ex af,af' : jp &1234"
        );
        // the instructions of the line, then the ones of the lines after it
        let answer = server.monitor("a 4000 nop : jp start", &mut mb);
        assert_eq!((answer.error, answer.prompt.as_str()), (None, "0x4004  "));
        let listed: Vec<&str> = answer.output.lines().collect();
        assert_eq!(listed[0], "start:");
        assert!(listed[1].starts_with("0x4000  00 ") && listed[2].starts_with("0x4001  c3 00 40 "), "{listed:?}");
        assert_eq!(server.monitor_assembling(), Some(0x4004));
        // (a command's name is an instruction there; a comment is one in both)
        let answer = server.monitor("ret\n; the end\nr", &mut mb);
        assert!(answer.output.starts_with("0x4004  c9 "), "{}", answer.output);
        assert_eq!((answer.error.as_deref(), answer.prompt.as_str()), (Some("r: not an instruction"), "0x4005  "));
        assert_eq!([0x4000, 0x4001, 0x4002, 0x4003, 0x4004].map(|at| mb.read_byte(at)), [0, 0xc3, 0, 0x40, 0xc9]);
        // the names of an instruction are completed; an empty line gives the commands back
        let complete = |server: &DebugServer, line: &str| server.monitor_completer().complete(line);
        assert_eq!(complete(&server, "jp st"), MonitorCompletion { start: 3, candidates: vec!["start".to_owned()] });
        assert_eq!(complete(&server, "nop : j").candidates, Vec::<String>::new());
        let answer = server.monitor("\nr pc = 4000", &mut mb);
        assert_eq!((answer.error, answer.prompt.as_str(), server.monitor_assembling()), (None, "(PC=0x4000) ", None));
        // the command of a checkpoint is a command, while instructions are typed too
        typed(&mut server, &mut mb, "tr 4001\ncommand 0 \"> 5000 77\"\nbk 4000\na 4010");
        server.set_paused(false);
        run(&mut server, &mut mb);
        assert_eq!((mb.pc(), mb.read_byte(0x5000), server.monitor_assembling()), (0x4000, 0x77, Some(0x4010)));
        assert!(server.monitor_stop(&mb).starts_with("#0 (Trace exec 0x4001)\n#1 (Stop on exec 0x4000)\n"));
        typed(&mut server, &mut mb, "\n");
        // `a` alone with its address waits for the lines; a wrong first one leaves the commands
        assert_eq!(server.monitor("assemble .start+5", &mut mb).prompt, "0x4005  ");
        typed(&mut server, &mut mb, "nop");
        assert_eq!(server.monitor("", &mut mb).prompt, "0x4006  ");
        assert_eq!(server.monitor_entered("", &mut mb).prompt, "(PC=0x4000) ");
        assert!(server.monitor("a 4006 jp nowhere", &mut mb).error.is_some());
        assert_eq!(server.monitor_assembling(), None);
        // what was typed is recorded with the empty lines that end the instructions
        let (_, recorded) = server.monitor.recording.take().unwrap();
        assert_eq!(recorded, ["a 4000 nop : jp start", "ret", "; the end", "", "r pc = 4000", "tr 4001", "command 0 \"> 5000 77\"", "bk 4000", "a 4010", "", "assemble .start+5", "nop", ""]);
    }

    #[test]
    fn the_console_keeps_what_is_typed_answered_and_met() {
        let (mut server, mut mb) = machine();
        let console = |server: &DebugServer| -> Vec<(MonitorLineKind, String)> {
            server.monitor_console().map(|line| (line.kind, line.text.clone())).collect()
        };
        // nothing typed: nothing kept, whatever the machine does
        typed(&mut server, &mut mb, "> 4000 3e 07 32 00 c0 00 c9\nr pc = 4000\ntr store c000\nz");
        run(&mut server, &mut mb);
        assert_eq!(server.monitor_console().len(), 0);

        typed(&mut server, &mut mb, "r pc = 4000");
        server.monitor_typed("mem 4000 4001", &mut mb);
        server.monitor_typed("nosuch", &mut mb);
        assert_eq!(
            console(&server),
            [
                (MonitorLineKind::Typed, "(PC=0x4000) mem 4000 4001".to_owned()),
                (MonitorLineKind::Said, "0x4000  3e 07                                             >.".to_owned()),
                (MonitorLineKind::Typed, "(PC=0x4000) nosuch".to_owned()),
                (MonitorLineKind::Wrong, "nosuch: no such command (help lists them)".to_owned()),
            ]
        );
        // a counted step: its instructions, the trace it crosses, then where it stops
        server.monitor_typed("step 3", &mut mb);
        run(&mut server, &mut mb);
        let lines = console(&server);
        let told: Vec<&str> = lines[4..].iter().map(|(_, text)| text.as_str()).collect();
        assert_eq!(told[0], "(PC=0x4000) step 3");
        assert!(told[1].starts_with("0x4002  32 00 c0 "), "{told:?}");
        assert_eq!(told[2], "#0 (Trace store 0xc000, value 0x07)");
        assert!(told[3].starts_with("0x4005  00 "), "{told:?}");
        assert!(told[4].starts_with("0x4006  c9 ") && told[4].contains(" - AF:0x07"), "{told:?}");
        assert_eq!(told.len(), 5);
        // a checkpoint that stops a free run: why, then where
        server.monitor_typed("r pc = 4000", &mut mb);
        server.monitor_typed("break 4005", &mut mb);
        server.monitor_typed("goto", &mut mb);
        run(&mut server, &mut mb);
        let lines = console(&server);
        let last: Vec<&str> = lines[lines.len() - 3..].iter().map(|(_, text)| text.as_str()).collect();
        assert_eq!(last[0], "#0 (Trace store 0xc000, value 0x07)");
        assert_eq!(last[1], "#1 (Stop on exec 0x4005)");
        assert!(last[2].starts_with("0x4005  00 "), "{last:?}");
        // the oldest lines go, the numbers go on
        for _ in 0..CONSOLE_LINES {
            server.monitor_typed("~1", &mut mb);
        }
        assert_eq!(server.monitor_console().len(), CONSOLE_LINES);
        let numbers: Vec<u64> = server.monitor_console().map(|line| line.number).collect();
        assert!(numbers[0] > 0 && numbers.windows(2).all(|pair| pair[1] == pair[0] + 1));
    }

    /// `POST /api/monitor` from a client: the answer to a step waits for the machine to have
    /// made it.
    #[test]
    fn the_api_answers_a_step_once_it_is_made() {
        let (requests, received) = mpsc::channel();
        let mut server = DebugServer::with_requests(received);
        server.pause();
        let mut mb = MotherboardBuilder::default().disable_lower_rom().disable_upper_rom().build();
        let ask = |body: &str| {
            let (reply, answer) = mpsc::channel();
            let request = ApiRequest {
                method: "POST".to_owned(),
                path: "/api/monitor".to_owned(),
                query: Vec::new(),
                body: body.as_bytes().to_vec(),
            };
            requests.send((request, reply)).unwrap();
            answer
        };
        let json = |response: ApiResponse| serde_json::from_slice::<Value>(&response.body).unwrap();

        let answer = ask("> 4000 3e 07 c9\nr pc = 4000\nm 4000 4002");
        server.poll(&mut mb);
        let said = json(answer.try_recv().expect("answered at once"));
        assert_eq!(said["running"], false);
        assert_eq!(said["prompt"], "(PC=0x4000) ");
        assert!(said["output"].as_str().unwrap().starts_with("0x4000  3e 07 c9"), "{said}");

        let answer = ask("p 1 + 1\nz");
        server.poll(&mut mb);
        assert!(answer.try_recv().is_err(), "the step is not made yet");
        run(&mut server, &mut mb);
        server.poll(&mut mb);
        let said = json(answer.try_recv().expect("answered once stopped"));
        assert_eq!(said["running"], false);
        assert_eq!(said["prompt"], "(PC=0x4002) ");
        let output = said["output"].as_str().unwrap();
        assert!(output.starts_with("2 (0x2)\n0x4002  c9 "), "{output}");
        assert!(output.contains(" - AF:0x07"), "{output}");

        // a machine left to run is told as running, at once
        let answer = ask("x");
        server.poll(&mut mb);
        assert_eq!(json(answer.try_recv().expect("answered at once"))["running"], true);

        let answer = ask("nosuch");
        server.poll(&mut mb);
        let said = json(answer.try_recv().unwrap());
        assert_eq!(said["error"], "nosuch: no such command (help lists them)");

        // what a free run met is told with the next answer: a trace, the stop and its place
        server.set_paused(true);
        let answer = ask("> 4000 3e 07 32 00 c0 00 00 c9\nr pc = 4000\ntr store c000\nbk 4006\ng");
        server.poll(&mut mb);
        assert_eq!(json(answer.try_recv().expect("answered at once"))["running"], true);
        run(&mut server, &mut mb);
        let answer = ask("p 2 + 2");
        server.poll(&mut mb);
        let said = json(answer.try_recv().unwrap());
        let output = said["output"].as_str().unwrap();
        let lines: Vec<&str> = output.lines().collect();
        assert_eq!(lines[0], "#0 (Trace store 0xc000, value 0x07)", "{output}");
        assert_eq!(lines[1], "#1 (Stop on exec 0x4006)", "{output}");
        assert!(lines[2].starts_with("0x4006  00 "), "{output}");
        assert_eq!(lines[3], "4 (0x4)", "{output}");
        // once
        let answer = ask("");
        server.poll(&mut mb);
        assert_eq!(json(answer.try_recv().unwrap())["output"], "");
    }
}
