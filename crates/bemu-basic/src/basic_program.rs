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
    load_tokenised(motherboard, &typed(source)?.as_bytes())
}

/// The program `source` makes once typed: its lines by number, the last one of a number, those
/// with nothing after it left out.
pub fn typed(source: &str) -> Result<BasicProgram, String> {
    let mut lines = std::collections::BTreeMap::new();
    for (at, text) in source.lines().enumerate().filter(|(_, text)| !text.trim().is_empty()) {
        let wrong = |why: &str| format!("line {}: {why}", at + 1);
        let text = text.trim_start();
        let digits = text.find(|c: char| !c.is_ascii_digit()).unwrap_or(text.len());
        let number: u16 = text[..digits].parse().map_err(|_| wrong("no line number (1 to 65535)"))?;
        if text[digits..].trim().is_empty() {
            lines.remove(&number);
            continue;
        }
        let spaced = if text[digits..].starts_with(' ') { text.to_owned() } else { format!("{number} {}", &text[digits..]) };
        let program = BasicProgram::parse(&spaced).map_err(|_| wrong("not understood"))?;
        for line in program.lines() {
            lines.insert(line.line_number(), line.clone());
        }
    }
    Ok(BasicProgram::new(lines.into_values().collect()))
}

/// The listing of the program `source` makes once typed, as [`listing_text`] writes it.
pub fn typed_listing(source: &str) -> Result<String, String> {
    cpclib::basic::memory::program_lines(&typed(source)?.as_bytes(), 0x170).map(|lines| listing_text(&lines))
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
    for &flag in rom.flags {
        motherboard.write_base_ram(flag, 0);
    }
    Ok(bytes.len())
}
