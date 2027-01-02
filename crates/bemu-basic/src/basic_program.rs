//! The Locomotive BASIC program and interpreter state in RAM, for
//! debuggers: where the program and its variables are, the line and
//! statement being run, the program as lines of statements, and loading a
//! program in place of the one in memory.
//!
//! Everything is read in the base 64K, whatever the CPU's mapping (the
//! program at `0x0170` sits under the lower ROM). BASIC 1.1 (664, 6128)
//! keeps its variables where AMSpiriT and cpclib-dap read them; BASIC 1.0
//! (464) keeps the same block `&19` bytes higher (found by running the
//! same program on the three ROMs, see [`BasicRom`]).

use cpclib::basic::memory::{BasicMemory, BasicVersion, ProgramState, Workspace};
use cpclib::basic::BasicProgram;

pub use cpclib::basic::memory::{
    listing_text, Hidden, MemoryLine as ListedLine, MemoryStatement as ListedStatement,
};

use bemu_core::motherboard::{CpcModel, Motherboard};

/// The base 64K of a machine, as cpclib-basic reads a BASIC program and its variables.
pub struct Ram<'a>(pub &'a Motherboard);

impl BasicMemory for Ram<'_> {
    fn peek(&self, address: u16) -> u8 {
        self.0.read_video_ram_byte(address)
    }
}

/// Where a BASIC ROM keeps what a debugger needs: its workspace (cpclib-basic's
/// [`Workspace`], by version) and the point of its code run once per statement.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct BasicRom {
    /// 10 (1.0) or 11 (1.1).
    pub version: u8,
    pub basic: BasicVersion,
    /// The 27 chain heads of the scalar variables (A-Z and `DEF FN`).
    pub variable_chain_heads: u16,
    /// What a load clears: the `AUTO` flag, `ERR` (the last error's
    /// number) and the `PROTECT` flag.
    pub flags: &'static [u16],
    /// The ROM's per-statement point: just after it stored the statement's
    /// address in `current_statement` (`LD (nnnn),HL`, the 3 bytes
    /// before): reached once per statement run, both pointers fresh.
    pub(crate) statement_hook: u16,
    /// The firmware's: `&FF` while ESC breaks (`KM ARM BREAK`). BASIC has it so while it runs
    /// something, and while `AUTO` waits for a line; not at its prompt.
    pub(crate) break_armed: u16,
    /// The rest of the workspace.
    pub workspace: &'static Workspace,
}

impl BasicRom {
    /// BASIC 1.1 of the 6128.
    pub(crate) const BASIC_6128: BasicRom = BasicRom {
        version: 11,
        basic: BasicVersion::V11,
        variable_chain_heads: Workspace::BASIC_11.variable_heads,
        flags: &[0xAC01, 0xAD90, 0xAE2C],
        statement_hook: 0xDE63,
        break_armed: 0xB656,
        workspace: &Workspace::BASIC_11,
    };
    /// BASIC 1.1 of the 664: the same workspace, the code 5 bytes further.
    pub(crate) const BASIC_664: BasicRom = BasicRom {
        statement_hook: 0xDE68,
        ..Self::BASIC_6128
    };
    /// BASIC 1.0 of the 464.
    pub(crate) const BASIC_464: BasicRom = BasicRom {
        version: 10,
        basic: BasicVersion::V10,
        variable_chain_heads: Workspace::BASIC_10.variable_heads,
        // Located by the code using them, matched against 1.1's: not all
        // on the &19 shift of the rest.
        flags: &[0xAC1C, 0xADAA, 0xAE45],
        statement_hook: 0xDD7F,
        break_armed: 0xB50C,
        workspace: &Workspace::BASIC_10,
    };

    pub fn of(model: CpcModel) -> Self {
        match model {
            CpcModel::Cpc464 => Self::BASIC_464,
            CpcModel::Cpc664 => Self::BASIC_664,
            // the CPC+'s BASIC (its system cartridge's page 1) differs from the 6128's, but not
            // in its statement hook nor its workspace
            CpcModel::Cpc6128 | CpcModel::Cpc464Plus | CpcModel::Cpc6128Plus | CpcModel::Gx4000 => {
                Self::BASIC_6128
            }
        }
    }

    pub fn of_machine(motherboard: &Motherboard) -> Self {
        Self::of(motherboard.model())
    }
}

const VARIABLE_CHAIN_HEADS_SIZE: u16 = 27 * 2;
/// HIMEM with AMSDOS: a program must end below.
const HIGHEST_PROGRAM_END: u16 = 0xA67B;

pub(crate) fn peek(motherboard: &Motherboard, address: u16) -> u8 {
    motherboard.read_video_ram_byte(address)
}

pub(crate) fn deek(motherboard: &Motherboard, address: u16) -> u16 {
    u16::from_le_bytes([
        peek(motherboard, address),
        peek(motherboard, address.wrapping_add(1)),
    ])
}

fn doke(motherboard: &mut Motherboard, address: u16, value: u16) {
    let [low, high] = value.to_le_bytes();
    motherboard.write_base_ram(address, low);
    motherboard.write_base_ram(address.wrapping_add(1), high);
}

/// What `GET /api/basic_state` reports: cpclib-basic's [`ProgramState`].
pub type BasicState = ProgramState;

/// The program's state in a machine.
pub fn state(motherboard: &Motherboard) -> BasicState {
    ProgramState::read(&Ram(motherboard), BasicRom::of_machine(motherboard).basic)
}

/// Whether a BASIC program runs: BASIC's current line is one of the program's, and the firmware
/// is still there, its RST 7 (`&38`, the interrupts' entry) the one the lower ROM copied in RAM.
/// A machine-code program that took the machine over (a game started by a BASIC loader) leaves
/// BASIC's workspace as it was, the loader's line included: the firmware is what it replaces.
pub fn running(motherboard: &Motherboard) -> bool {
    let state = state(motherboard);
    let line = deek(
        motherboard,
        BasicRom::of_machine(motherboard).workspace.current_line,
    );
    state.line.is_some()
        && (state.prog_start..state.txttop).contains(&line)
        && firmware_up(motherboard)
}

/// Whether BASIC waits in direct mode (its `Ready` prompt, a line being typed, a command typed
/// there running): no line of a program is the current one, the firmware is up, the BASIC ROM is
/// the upper ROM chosen and the CPU is in a ROM's addresses or in the firmware's part of the RAM,
/// from &B900 (the interrupts enter there, at each frame): not in a program.
pub fn direct_mode(motherboard: &Motherboard) -> bool {
    let pc = motherboard.pc();
    state(motherboard).line.is_none()
        && firmware_up(motherboard)
        && motherboard.upper_rom_number() == 0
        && !(0x4000..0xb900).contains(&pc)
}

/// Whether what is typed in direct mode would not be a line of its own: one is begun, `AUTO` has
/// given its number to the next, or a command runs. ESC ends all of them.
pub fn line_begun(motherboard: &Motherboard) -> bool {
    let rom = BasicRom::of_machine(motherboard);
    peek(motherboard, rom.workspace.input_buffer) != 0 || peek(motherboard, rom.break_armed) == 0xFF
}

/// The error that stopped the program, BASIC back at its prompt since: its line, its number
/// (`ERR`'s). `None` once the program is run again, or one of its lines is changed.
///
/// An error no `ON ERROR GOTO` takes leaves `CONT` at its own statement, where a `STOP`, an ESC
/// or an `END` leave it after the last one run, or nowhere. A syntax error opens BASIC's line editor
/// on its line, `ERR` being 0 again.
pub fn stopped_by(motherboard: &Motherboard) -> Option<(u16, u8)> {
    const SYNTAX_ERROR: u8 = 2;
    let ws = BasicRom::of_machine(motherboard).workspace;
    let state = state(motherboard);
    let at = deek(motherboard, ws.error_line);
    // (beside ERR: the statement of the error before it, CONT's before the error's line)
    let resumes = deek(motherboard, ws.error_line - 2);
    let in_program = (state.prog_start..state.txttop).contains(&at);
    if !in_program || resumes != deek(motherboard, ws.err - 2) || !firmware_up(motherboard) {
        return None;
    }
    let line = deek(motherboard, at);
    let error = match state.line {
        None => peek(motherboard, ws.err),
        Some(run) if run == line => {
            let edited = format!("{line} ");
            let typed = (ws.input_buffer..).map(|address| peek(motherboard, address));
            if typed
                .zip(edited.bytes())
                .all(|(typed, edited)| typed == edited)
            {
                SYNTAX_ERROR
            } else {
                0
            }
        }
        Some(_) => 0,
    };
    (error != 0).then_some((line, error))
}

/// What BASIC says of the error `number`.
pub fn error_name(number: u8) -> &'static str {
    const NAMES: [&str; 32] = [
        "Unexpected NEXT",
        "Syntax error",
        "Unexpected RETURN",
        "DATA exhausted",
        "Improper argument",
        "Overflow",
        "Memory full",
        "Line does not exist",
        "Subscript out of range",
        "Array already dimensioned",
        "Division by zero",
        "Invalid direct command",
        "Type mismatch",
        "String space full",
        "String too long",
        "String expression too complex",
        "Cannot CONTinue",
        "Unknown user function",
        "RESUME missing",
        "Unexpected RESUME",
        "Direct command found",
        "Operand missing",
        "Line too long",
        "EOF met",
        "File type error",
        "NEXT missing",
        "File already open",
        "Unknown command",
        "WEND missing",
        "Unexpected WEND",
        "File not open",
        "Broken in",
    ];
    let name = usize::from(number)
        .checked_sub(1)
        .and_then(|at| NAMES.get(at));
    name.copied().unwrap_or("Unknown error")
}

/// Whether the RAM's RST 7 at `&38` is the firmware's (see [`running`]).
pub fn firmware_up(motherboard: &Motherboard) -> bool {
    (0x38..0x3b).all(|a| peek(motherboard, a) == motherboard.read_lower_rom_byte(a))
}

/// Whether the CPU is at the BASIC ROM's per-statement point (see
/// [`BasicRom::statement_hook`]), checked against the code before it.
/// The address the interpreter's PC is at when a statement starts (see [`at_statement`]): an
/// instruction there runs with every statement.
pub fn statement_hook(motherboard: &Motherboard) -> u16 {
    BasicRom::of_machine(motherboard).statement_hook
}

pub fn at_statement(motherboard: &Motherboard) -> bool {
    let rom = BasicRom::of_machine(motherboard);
    let [low, high] = rom.workspace.current_statement.to_le_bytes();
    motherboard.pc() == rom.statement_hook
        && [0x22, low, high]
            .iter()
            .enumerate()
            .all(|(i, &byte)| motherboard.read_byte(rom.statement_hook - 3 + i as u16) == byte)
}

/// The program in RAM, decoded (as `LIST` sees it).
pub fn program(motherboard: &Motherboard) -> Result<BasicProgram, String> {
    let bytes = state(motherboard).program_bytes(&Ram(motherboard));
    BasicProgram::decode(&bytes).map_err(|e| format!("{e:?}"))
}

/// The listing of a tokenised BASIC file (an AMSDOS BASIC file's data, after its header), as
/// `LIST` prints it.
pub fn listing_of_file(bytes: &[u8]) -> Result<String, String> {
    BasicProgram::decode(bytes).map(|program| program.to_string()).map_err(|e| format!("{e:?}"))
}

/// The program in RAM as lines of statements, with their addresses: the lines the
/// interpreter runs, hidden ones included (cpclib-basic's
/// [`program_lines`](cpclib::basic::memory::program_lines)).
pub fn listing(motherboard: &Motherboard) -> Result<Vec<ListedLine>, String> {
    cpclib::basic::memory::program_lines_in(&Ram(motherboard), BasicRom::of_machine(motherboard).basic)
}

/// Whether a program of `len` bytes fits in the BASIC area.
pub fn room_for(motherboard: &Motherboard, len: usize) -> Result<(), String> {
    let start = state(motherboard).prog_start;
    if start as usize + len > HIGHEST_PROGRAM_END as usize {
        return Err(format!(
            "program too large: {len} bytes, {} available",
            HIGHEST_PROGRAM_END.saturating_sub(start)
        ));
    }
    Ok(())
}

/// Replace the program in RAM by `source` (lines of Locomotive BASIC, as
/// typed), as `LOAD` would: no variables, no `AUTO`, no `ON ERROR`, not
/// protected. Returns the program's size.
pub fn load(motherboard: &mut Motherboard, source: &str) -> Result<usize, String> {
    let program = typed_over(source, &listing_now(motherboard))?;
    load_tokenised(motherboard, &program.as_bytes())
}

/// The program `source` makes once typed: its lines by number, the last one of a number, those
/// with nothing after it left out.
pub fn typed(source: &str) -> Result<BasicProgram, String> {
    typed_over(source, "")
}

/// The longest line BASIC takes, typed or in a listing it loads (`Line too long`).
pub const LONGEST_LINE: usize = 255;

/// The program in memory as text, if it can be read.
pub fn listing_now(motherboard: &Motherboard) -> String {
    listing(motherboard).map_or_else(|_| String::new(), |lines| listing_text(&lines))
}

/// As [`typed`], over the program `there` (its listing): a line of it is taken whatever its length.
/// It may be listed longer than it was typed (`?` is listed `PRINT`).
pub fn typed_over(source: &str, there: &str) -> Result<BasicProgram, String> {
    let there: std::collections::HashSet<&str> = there
        .lines()
        .filter(|line| line.len() > LONGEST_LINE)
        .collect();
    let mut lines = std::collections::BTreeMap::new();
    for (at, text) in source.lines().enumerate().filter(|(_, text)| !text.trim().is_empty()) {
        let wrong = |why: &str| format!("line {}: {why}", at + 1);
        let long = text.chars().count();
        if long > LONGEST_LINE && !there.contains(text) {
            return Err(wrong(&format!(
                "{long} characters, BASIC takes {LONGEST_LINE} at most"
            )));
        }
        let text = text.trim_start();
        let digits = text.find(|c: char| !c.is_ascii_digit()).unwrap_or(text.len());
        let number: u16 = text[..digits].parse().map_err(|_| wrong("no line number (1 to 65535)"))?;
        if text[digits..].trim().is_empty() {
            lines.remove(&number);
            continue;
        }
        let spaced = if text[digits..].starts_with(' ') { text.to_owned() } else { format!("{number} {}", &text[digits..]) };
        let program = BasicProgram::parse(&spaced).map_err(|_| wrong("not understood"))?;
        // (a statement it does not know may be left out: what was typed would be lost)
        let kept = program.to_string();
        let kept = kept
            .trim_end()
            .trim_start_matches(|c: char| c.is_ascii_digit())
            .trim();
        if kept.is_empty() || (kept.ends_with(':') && !text.trim_end().ends_with(':')) {
            return Err(wrong("not understood"));
        }
        for line in program.lines() {
            lines.insert(line.line_number(), line.clone());
        }
    }
    Ok(BasicProgram::new(lines.into_values().collect()))
}

/// The listing of the program `source` makes once typed over `there` ([`typed_over`]), as
/// [`listing_text`] writes it.
pub fn typed_listing(source: &str, there: &str) -> Result<String, String> {
    cpclib::basic::memory::program_lines(&typed_over(source, there)?.as_bytes(), 0x170)
        .map(|lines| listing_text(&lines))
}


/// Replace the program in RAM by `bytes`, a tokenised program (the data of an AMSDOS BASIC file,
/// as `LOAD` reads it): see [`load`]. Returns the program's size.
pub fn load_tokenised(motherboard: &mut Motherboard, bytes: &[u8]) -> Result<usize, String> {
    room_for(motherboard, bytes.len())?;
    motherboard.host_edited();
    let start = state(motherboard).prog_start;
    let end = start as usize + bytes.len();
    for (i, &byte) in bytes.iter().enumerate() {
        motherboard.write_base_ram(start + i as u16, byte);
    }
    let end = end as u16;
    let rom = BasicRom::of_machine(motherboard);
    let ws = rom.workspace;
    for pointer in [ws.program_end, ws.variables_start, ws.arrays_start, ws.arrays_end] {
        doke(motherboard, pointer, end);
    }
    for i in 0..VARIABLE_CHAIN_HEADS_SIZE {
        motherboard.write_base_ram(rom.variable_chain_heads + i, 0);
    }
    // (no CONT: where it would go back to is no more)
    doke(motherboard, ws.error_line - 2, 0);
    for &flag in rom.flags {
        motherboard.write_base_ram(flag, 0);
    }
    Ok(bytes.len())
}
