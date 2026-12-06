//! What the BASIC interpreter is doing: a summary of the program and of the workspace (its
//! buffers and pointers), and its `GOSUB` / `FOR` / `WHILE` stack. The addresses are the ROM's
//! (see [`Workspace`](crate::basic_program::Workspace)).

use bemu_api::{BasicArea, BasicProgramInfo, BasicStackEntry, BasicStackKind};
use bemu_core::motherboard::Motherboard;

use cpclib::basic::memory::{self, StackEntry, StackKind};

use crate::basic_program::{deek, peek, state, BasicRom, ListedLine, Ram};

/// The 4K a file buffer takes.
const FILE_BUFFER_SIZE: u16 = 0x1000;

/// The program and the interpreter, `lines` being the program's
/// ([`listing`](crate::basic_program::listing)).
pub fn program_info(motherboard: &Motherboard, lines: &[ListedLine]) -> BasicProgramInfo {
    let rom = BasicRom::of_machine(motherboard);
    let ws = rom.workspace;
    let state = state(motherboard);
    let pointer = |name: &str, pointer: u16| BasicArea {
        name: name.into(),
        addr: deek(motherboard, pointer),
        size: None,
        pointer: Some(pointer),
    };
    let area = |name: &str, start: u16, end: u16, at: Option<u16>| BasicArea {
        name: name.into(),
        addr: start,
        size: Some(end.saturating_sub(start)),
        pointer: at,
    };
    let stack_top = deek(motherboard, ws.stack_pointer);
    let free_end = deek(motherboard, ws.free_end);
    let mut areas = vec![
        area("Input buffer", ws.input_buffer, ws.input_buffer + 0x100, None),
        area(
            "Program",
            state.prog_start,
            state.txttop,
            Some(ws.end_of_reserved_area),
        ),
        area(
            "Variables, DEF FN",
            state.variables,
            state.vartop,
            Some(ws.variables_start),
        ),
        area("Arrays", state.vartop, state.arrend, Some(ws.arrays_start)),
        area("Free", state.arrend, free_end.wrapping_add(1), Some(ws.arrays_end)),
        area(
            "Strings",
            free_end.wrapping_add(1),
            deek(motherboard, ws.strings_end).wrapping_add(1),
            Some(ws.free_end),
        ),
        pointer("HIMEM", ws.himem),
        area(
            "Execution stack (used)",
            ws.stack_start,
            stack_top,
            Some(ws.stack_pointer),
        ),
        pointer("READ pointer", ws.read_pointer),
    ];
    if peek(motherboard, ws.file_buffer_flags) & 0x04 != 0 {
        let start = deek(motherboard, ws.file_buffer);
        areas.push(area(
            "File buffer",
            start,
            start.wrapping_add(FILE_BUFFER_SIZE),
            Some(ws.file_buffer),
        ));
    }
    let on_error = deek(motherboard, ws.on_error);
    if on_error != 0 {
        areas.push(pointer("ON ERROR GOTO", ws.on_error));
    }
    areas.sort_by_key(|a| a.addr);
    BasicProgramInfo {
        basic_ver: rom.version,
        lines: lines.len() as u16,
        hidden_lines: lines.iter().filter(|l| l.hidden.is_some()).count() as u16,
        size: state.txttop.wrapping_sub(state.prog_start),
        line: state.line,
        stmt_addr: state.stmt_addr,
        trace: peek(motherboard, ws.trace) != 0,
        protected: peek(motherboard, ws.protection) != 0,
        areas,
        stack: execution_stack(motherboard),
    }
}

fn stack_entry(entry: StackEntry) -> BasicStackEntry {
    BasicStackEntry {
        kind: match entry.kind {
            StackKind::Gosub => BasicStackKind::Gosub,
            StackKind::For => BasicStackKind::For,
            StackKind::While => BasicStackKind::While,
        },
        addr: entry.addr,
        line: entry.line,
        resume: entry.resume,
        detail: entry.detail,
    }
}

/// The entries of the `GOSUB` / `FOR` / `WHILE` stack, innermost first (cpclib-basic's
/// [`execution_stack`](memory::execution_stack)).
pub fn execution_stack(motherboard: &Motherboard) -> Vec<BasicStackEntry> {
    let rom = BasicRom::of_machine(motherboard);
    memory::execution_stack(&Ram(motherboard), rom.basic)
        .into_iter()
        .map(stack_entry)
        .collect()
}

/// How many `GOSUB`s the program is in (step over / out count them).
pub fn gosub_depth(motherboard: &Motherboard) -> usize {
    memory::gosub_depth(&Ram(motherboard), BasicRom::of_machine(motherboard).basic)
}
