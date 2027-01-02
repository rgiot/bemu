//! The debugger: running and stepping, breakpoints, counters, symbols, the edits of the machine,
//! BASIC, the debug server: what each command does ([`run`]), then when it is available
//! ([`state`]).

use super::*;
use bemu_base::numbers::{parse, parse_in};

/// The places `arg` names, by commas: bytes of a bank or a ROM (`B01:0010`, `LOWER:0038`), paged
/// in or not. `None`: it is an address of the Z80.
fn places(arg: &Arg) -> Option<String> {
    let hex = |text: &str| !text.is_empty() && text.bytes().all(|c| c.is_ascii_hexdigit());
    let text = arg.text().to_uppercase();
    let place = |place: &str| {
        place.trim().split_once(':').is_some_and(|(bank, offset)| {
            let bank = bank
                .strip_prefix("UPPER")
                .or(bank.strip_prefix('B'))
                .map_or(bank == "LOWER", hex);
            bank && hex(offset)
        })
    };
    // (a label may have `::` in it)
    text.split(',').all(place).then_some(text)
}

/// The execution breakpoints at `places` added (`POST`) or removed (`DELETE`).
fn places_done(
    target: &mut dyn CommandTarget,
    method: &str,
    places: &str,
    done: &str,
) -> CommandResult {
    let (debugger, mb) = debugger(target)?;
    debugger
        .api(method, "/api/z80_bp", &[("add", "1")], places, mb)
        .map_err(CommandError::Invalid)?;
    let count = places.split(',').count();
    said(match count {
        1 => format!("breakpoint at {places}{done}"),
        2..=4 => format!("breakpoints at {places}{done}"),
        _ => format!(
            "{count} breakpoints{}",
            if done.is_empty() { " added" } else { done }
        ),
    })
}

/// Run `command` if it is one of this area's ([`elsewhere`] otherwise).
pub(super) fn run(command: &Command, target: &mut dyn CommandTarget) -> CommandResult {
    let id = command.id;
    match id {
        id!("debug-run") => set_paused(target, false),
        id!("debug-pause") => set_paused(target, true),
        // F8
        id!("debug-pause-toggle") => {
            let paused = paused(target);
            set_paused(target, !paused)
        }
        id!("machine-reset-soft") | id!("machine-reset-hard") => {
            let hard = id == id!("machine-reset-hard");
            // what was being typed (a queue, a held key, an autorun waiting) is not for the new run
            if let Some((debugger, mb)) = target.debugger_and_motherboard() {
                debugger.cancel_typing(mb);
            }
            if hard {
                target.power_cycle();
            } else {
                target.motherboard_mut().restart();
            }
            if let Some(debugger) = target.debugger_mut() {
                debugger.reset_done(hard);
                // a reset starts the machine again, even stopped in the debugger
                debugger.set_paused(false);
            }
            done()
        }
        id!("debug-step-in") => {
            debugger(target)?.0.step();
            done()
        }
        id!("debug-step-over") => {
            let (debugger, mb) = debugger(target)?;
            debugger.step_over(mb);
            done()
        }
        id!("debug-step-out") => {
            let (debugger, mb) = debugger(target)?;
            debugger.step_out(mb);
            done()
        }
        id!("debug-step-frame") => {
            debugger(target)?.0.step_frame();
            done()
        }
        #[cfg(feature = "rewind")]
        id!("debug-back-instruction") | id!("debug-back-line") | id!("debug-back-frame") => {
            let grain = match id {
                id!("debug-back-instruction") => crate::debugger::rewind::Grain::Instruction,
                id!("debug-back-line") => crate::debugger::rewind::Grain::Line,
                _ => crate::debugger::rewind::Grain::Frame,
            };
            debugger(target)?
                .0
                .step_back(grain)
                .map_err(CommandError::Invalid)?;
            done()
        }
        #[cfg(feature = "rewind")]
        id!("debug-back-cancel") => {
            debugger(target)?.0.cancel_back_run();
            done()
        }
        #[cfg(feature = "rewind")]
        id!("basic-back-statement") | id!("basic-back-line") | id!("basic-back-breakpoint") => {
            use crate::debugger::Back;
            let back = match id {
                id!("basic-back-statement") => Back::BasicStatement,
                id!("basic-back-line") => Back::BasicLine,
                _ => Back::BasicBreakpoint,
            };
            debugger(target)?.0.go_back(back).map_err(CommandError::Invalid)?;
            done()
        }
        #[cfg(feature = "rewind")]
        id!("debug-back-breakpoint") => {
            debugger(target)?
                .0
                .go_back(crate::debugger::Back::Breakpoint)
                .map_err(CommandError::Invalid)?;
            done()
        }
        #[cfg(feature = "rewind")]
        id!("debug-back-to") => {
            let (oldest, newest) = target
                .debugger()
                .and_then(|d| d.rewind())
                .and_then(|t| t.oldest_t_state().zip(t.newest_t_state()))
                .unwrap_or((0, 0));
            let now = target.motherboard().t_state_counter().value();
            let arg = arg!(
                command,
                "Go to the T-state",
                ArgKind::Number {
                    min: oldest as i64,
                    max: newest as i64,
                    default: now as i64
                }
            );
            let t_state = usize::try_from(arg.number()?)
                .map_err(|_| CommandError::Invalid("a T-state of the past kept".into()))?;
            debugger(target)?
                .0
                .go_back(crate::debugger::Back::To(t_state))
                .map_err(CommandError::Invalid)?;
            done()
        }
        #[cfg(feature = "rewind")]
        id!("history-branch-go") | id!("history-branch-forget") => {
            // the branch, and where on it (a T-state): N, or N@T
            let arg = arg!(command, "The branch (N, or N@T-state)", ArgKind::Text);
            let invalid = || CommandError::Invalid("a branch of the past: N, or N@T-state".into());
            let (branch, at) = match &arg {
                Arg::Number(number) => (u32::try_from(*number).map_err(|_| invalid())?, None),
                Arg::Text(text) => {
                    let (branch, at) = text.split_once('@').map_or((text.as_str(), None), |(b, t)| (b, Some(t)));
                    let branch = parse(branch).ok_or_else(invalid)?;
                    let at = at.map(|t| t.trim().parse::<usize>().map_err(|_| invalid())).transpose()?;
                    (branch, at)
                }
                _ => return Err(invalid()),
            };
            let (debugger, _) = debugger(target)?;
            if id == id!("history-branch-forget") {
                debugger
                    .rewind_mut()
                    .ok_or_else(|| CommandError::Invalid("the machine's past is not kept".into()))?
                    .forget_branch(branch)
                    .map_err(CommandError::Invalid)?;
            } else {
                debugger
                    .go_back(crate::debugger::Back::Branch(branch, at))
                    .map_err(CommandError::Invalid)?;
            }
            done()
        }
        #[cfg(feature = "rewind")]
        id!("history-who-wrote") => {
            // a RAM byte: Bnn:hhhh (a bank, an offset), or a CPU address (where a write goes now)
            let arg = arg!(command, "The RAM byte (Bnn:hhhh, or an address)", ArgKind::Text);
            let text = arg.text();
            let address = match text.trim().strip_prefix(['B', 'b']).and_then(|rest| rest.split_once(':')) {
                Some((bank, offset)) => {
                    let parse = |hex: &str| bemu_base::numbers::parse_in(hex, 16).and_then(|value| u16::try_from(value).ok());
                    match (parse(bank), parse(offset)) {
                        (Some(bank), Some(offset)) if offset < 0x4000 => {
                            bemu_chips::memory::PhysicalAddress::Ram { bank, offset }
                        }
                        _ => return Err(CommandError::Invalid(format!("{text}: Bnn:hhhh (hex), hhhh below 4000"))),
                    }
                }
                None => {
                    let cpu = address(&arg, target)?;
                    target.motherboard().physical_address_for_write(cpu)
                }
            };
            debugger(target)?
                .0
                .go_back(crate::debugger::Back::Wrote(address))
                .map_err(CommandError::Invalid)?;
            done()
        }
        #[cfg(feature = "rewind")]
        id!("history-bookmark-add") => {
            // a name, or none: the next free Bn
            let name = command.arg.as_ref().map(|arg| arg.text());
            let (debugger, mb) = debugger(target)?;
            let now = mb.t_state_counter().value();
            // the machine there, to compare it (Compare states)
            let sna = bemu_snapshot::snapshot::save_sna_bytes(mb).ok();
            let timeline = debugger
                .rewind_mut()
                .ok_or_else(|| CommandError::Invalid("the machine's past is not kept".into()))?;
            let index = timeline.add_bookmark(name, now).map_err(CommandError::Invalid)?;
            if let Some(sna) = sna {
                timeline.keep_bookmark_state(index, sna);
            }
            done()
        }
        #[cfg(feature = "rewind")]
        id!("history-bookmark-go") | id!("history-bookmark-forget") => {
            let arg = arg!(
                command,
                "The bookmark (its number, from 0)",
                ArgKind::Number {
                    min: 0,
                    max: 999,
                    default: 0
                }
            );
            let index = arg
                .number()
                .ok()
                .and_then(|n| usize::try_from(n).ok())
                .ok_or_else(|| CommandError::Invalid("a bookmark: its number, from 0".into()))?;
            let (debugger, _) = debugger(target)?;
            let timeline = debugger
                .rewind_mut()
                .ok_or_else(|| CommandError::Invalid("the machine's past is not kept".into()))?;
            if id == id!("history-bookmark-forget") {
                timeline.forget_bookmark(index).map_err(CommandError::Invalid)?;
            } else {
                let back = match timeline.bookmark_target(index).map_err(CommandError::Invalid)? {
                    (Some(branch), at) => crate::debugger::Back::Branch(branch, Some(at)),
                    (None, at) => crate::debugger::Back::To(at),
                };
                debugger.go_back(back).map_err(CommandError::Invalid)?;
            }
            done()
        }
        #[cfg(feature = "rewind")]
        id!("history-rewind-toggle") => {
            let debugger = target.debugger_mut().ok_or(CommandError::Unsupported)?;
            debugger.set_rewind(debugger.rewind().is_none());
            done()
        }
        id!("debug-run-to-address") => {
            let arg = arg!(command, "Run to the address or symbol", ArgKind::Address);
            let address = address(&arg, target)?;
            debugger(target)?.0.run_to(address);
            done()
        }
        id!("debug-run-to-beam") | id!("breakpoint-add-raster") => {
            let arg = arg!(command, "Beam position: LINE,NOP (NOP 0-63)", ArgKind::BeamPosition);
            let text = arg.text();
            let (line, nop) = text.split_once(',').unwrap_or((text.as_str(), "0"));
            let (debugger, mb) = debugger(target)?;
            if id == id!("debug-run-to-beam") {
                let number = |text: &str| {
                    Arg::Text(text.trim().to_owned())
                        .number()
                        .ok()
                        .and_then(|n| usize::try_from(n).ok())
                        .ok_or_else(|| CommandError::Invalid(format!("{text}: not a number")))
                };
                debugger.run_to_beam(number(line)?, number(nop)?);
            } else {
                debugger
                    .api(
                        "POST",
                        "/api/raster_bp",
                        &[("add", "1"), ("line", line.trim()), ("nop", nop.trim())],
                        "",
                        mb,
                    )
                    .map_err(CommandError::Invalid)?;
            }
            done()
        }
        id!("debug-set-pc") => {
            let arg = arg!(command, "Set the PC to", ArgKind::Address);
            let address = address(&arg, target)?;
            target.motherboard_mut().set_pc(address);
            done()
        }
        id!("breakpoint-add") => {
            let arg = arg!(
                command,
                "Execution breakpoint: address or symbol",
                ArgKind::Address
            );
            if let Some(places) = places(&arg) {
                return places_done(target, "POST", &places, "");
            }
            let address = address(&arg, target)?;
            let (debugger, mb) = debugger(target)?;
            debugger.add_exec_breakpoint(address, mb);
            said(format!("breakpoint at 0x{address:04X}"))
        }
        id!("breakpoint-toggle") => {
            let arg = arg!(
                command,
                "Toggle the execution breakpoint: address or symbol",
                ArgKind::Address
            );
            let address = address(&arg, target)?;
            let (debugger, mb) = debugger(target)?;
            if debugger.remove_exec_breakpoint(address, mb) {
                said(format!("breakpoint at 0x{address:04X} removed"))
            } else {
                debugger.add_exec_breakpoint(address, mb);
                said(format!("breakpoint at 0x{address:04X}"))
            }
        }
        id!("breakpoint-remove") => {
            let arg = arg!(
                command,
                "Remove a breakpoint: address or symbol, or #N for memory / I/O breakpoint N",
                ArgKind::Text
            );
            let text = arg.text();
            if let Some(index) = text.trim().strip_prefix('#') {
                let (debugger, mb) = debugger(target)?;
                debugger
                    .api(
                        "DELETE",
                        "/api/breakpoints",
                        &[("index", index.trim())],
                        "",
                        mb,
                    )
                    .map_err(CommandError::Invalid)?;
                return said(format!("breakpoint #{} removed", index.trim()));
            }
            if let Some(places) = places(&arg) {
                return places_done(target, "DELETE", &places, " removed");
            }
            let address = address(&arg, target)?;
            let (debugger, mb) = debugger(target)?;
            if debugger.remove_exec_breakpoint(address, mb) {
                said(format!("breakpoint at 0x{address:04X} removed"))
            } else {
                Err(CommandError::Unavailable(format!(
                    "no breakpoint at 0x{address:04X}"
                )))
            }
        }
        id!("breakpoint-add-advanced") => {
            let arg = arg!(
                command,
                "Memory / I/O breakpoint: JSON {kind, access, addr, mask, value, run} or a REMU acebreak",
                ArgKind::Text
            );
            let text = arg.text();
            let body = if text.trim_start().starts_with('{') {
                text
            } else {
                serde_json::json!({ "remu": text }).to_string()
            };
            let (debugger, mb) = debugger(target)?;
            debugger
                .api("POST", "/api/breakpoints", &[], &body, mb)
                .map_err(CommandError::Invalid)?;
            done()
        }
        id!("breakpoint-add-basic") => {
            let arg = arg!(command, "Stop at the BASIC line", ArgKind::BasicLine);
            let line = basic_line(target, &arg)?;
            let (debugger, _) = debugger(target)?;
            // the statement breakpoints stay
            let mut lines = debugger.basic_line_breakpoints().clone();
            lines.insert(line);
            let statements = debugger.basic_statement_breakpoints().clone();
            debugger.set_basic_breakpoints_to(lines, statements);
            done()
        }
        id!("breakpoints-clear") => {
            let (debugger, mb) = debugger(target)?;
            debugger.clear_breakpoints(mb);
            done()
        }
        id!("counter-between") => {
            let arg = arg!(command, "Time between two places: FROM TO, and a name", ArgKind::Text);
            let text = arg.text();
            let mut words = text.split_whitespace();
            let (Some(from), Some(to)) = (words.next(), words.next()) else {
                return Err(CommandError::Invalid("two addresses or symbols: FROM TO".into()));
            };
            let name = words.collect::<Vec<_>>().join(" ");
            let name = if name.is_empty() { format!("{from} to {to}") } else { name };
            let [start, stop] = [from, to].map(|place| address(&Arg::Text(place.to_owned()), target));
            let (start, stop) = (start?, stop?);
            let (debugger, mb) = debugger(target)?;
            // two breakpoints that only act on the counter
            for (addr, does) in [(start, ["reset", "start"].as_slice()), (stop, &["stop"])] {
                let mut body = serde_json::json!({ "addr": addr, "run": "count", "name": name });
                for action in does {
                    body[action] = serde_json::json!(name);
                }
                debugger
                    .api("POST", "/api/breakpoints", &[], &body.to_string(), mb)
                    .map_err(CommandError::Invalid)?;
            }
            said(format!("{name}: timed from 0x{start:04X} to 0x{stop:04X}, in Debug > Counters"))
        }
        id!("counter-new") => {
            let arg = arg!(command, "New counter", ArgKind::Counter);
            let text = arg.text();
            let (debugger, mb) = debugger(target)?;
            let defined = debugger.change_counters(mb, |bank| {
                bank.define_as(&text).map(|id| bank.defined_as(id))
            });
            said(defined.map_err(CommandError::Invalid)?)
        }
        id!("counter-toggle") | id!("counter-reset") | id!("counter-delete") => {
            let arg = arg!(
                command,
                "Counter name (empty: all, to delete)",
                ArgKind::Text
            );
            let name = arg.text();
            let name = name.trim();
            let (debugger, mb) = debugger(target)?;
            let changed = debugger.change_counters(mb, |bank| {
                if id == id!("counter-delete") && (name.is_empty() || name == "all") {
                    bank.delete_all();
                    return Ok(());
                }
                let counter = bank
                    .counter(name)
                    .ok_or_else(|| format!("no counter \"{name}\""))?;
                match id {
                    id!("counter-delete") => return bank.delete(counter),
                    id!("counter-reset") => bank.forget(counter),
                    _ if bank.is_asked(counter) => bank.stop(counter),
                    _ => bank.start(counter),
                }
                Ok(())
            });
            changed.map_err(CommandError::Invalid)?;
            done()
        }
        id!("symbols-load") => {
            let arg = arg!(
                command,
                "Load symbols",
                ArgKind::OpenFile(&["sym", "lst", "txt", "asm"])
            );
            let (name, bytes) = arg.bytes()?;
            let (symbols, errors) =
                bemu_base::symbols::SymbolTable::parse_file(&String::from_utf8_lossy(&bytes));
            let count = symbols.len();
            debugger(target)?.0.add_symbols(&symbols);
            said(format!(
                "{name}: {count} symbols{}",
                if errors.is_empty() {
                    String::new()
                } else {
                    format!(", {} lines not understood", errors.len())
                }
            ))
        }
        id!("label-set") | id!("comment-set") => {
            let label = id == id!("label-set");
            let arg = arg!(
                command,
                if label { "Label: ADDRESS NAME (the address alone forgets its name)" } else { "Comment: ADDRESS text (the address alone forgets its comment)" },
                ArgKind::Text
            );
            let text = arg.text();
            let text = text.trim();
            let (at, rest) = text.split_once(char::is_whitespace).unwrap_or((text, ""));
            let at = address(&Arg::Text(at.to_owned()), target)?;
            let debugger = debugger(target)?.0;
            match label {
                true => debugger.set_label(at, rest),
                false => debugger.set_comment(at, rest),
            }
            .map_err(CommandError::Failed)?;
            done()
        }
        id!("operand-number-toggle") => {
            let arg = arg!(command, "The instruction whose operand is a number, or a label again", ArgKind::Address);
            let at = address(&arg, target)?;
            let debugger = debugger(target)?.0;
            let number = !debugger.notes().keeps_number(at);
            debugger.set_operand_number(at, number).map_err(CommandError::Failed)?;
            said(format!("0x{at:04X}: its operand is {}", if number { "a number" } else { "named" }))
        }
        id!("project-open") | id!("project-save-as") => {
            let open = id == id!("project-open");
            let arg = arg!(
                command,
                if open { "Open a project" } else { "Save the project as" },
                if open { ArgKind::OpenFile(PROJECT_FILES) } else { ArgKind::SaveFile(PROJECT_FILES, "project.sym") }
            );
            // (the file is written again at each change: a page has none to write)
            if !target.has_file_system() || matches!(arg, Arg::Bytes { .. }) {
                return Err(CommandError::Unavailable("a project is a file of the computer bemu runs on".into()));
            }
            let file = arg.text();
            let debugger = debugger(target)?.0;
            match open {
                true => said(debugger.open_project(&file).map_err(CommandError::Failed)?),
                false => {
                    debugger.save_project_as(&file).map_err(CommandError::Failed)?;
                    said(format!("{file} written"))
                }
            }
        }
        id!("project-close") => {
            debugger(target)?.0.close_project();
            done()
        }
        id!("source-map-load") => {
            let arg = arg!(command, "Load a source map", ArgKind::OpenFile(&["json", "map"]));
            let (name, bytes) = arg.bytes()?;
            if bytes.is_empty() {
                debugger(target)?.0.set_source_lines(Default::default());
                return said(format!("{name}: no source line"));
            }
            let lines = crate::source_map::read(&bytes)
                .ok_or_else(|| CommandError::Invalid(format!("{name}: not a source map of basm")))?;
            let files = lines.files.len();
            debugger(target)?.0.set_source_lines(lines);
            said(format!("{name}: the lines of {files} source file{}", if files == 1 { "" } else { "s" }))
        }
        id!("symbol-source") => {
            let arg = arg!(command, "The symbol, or its address", ArgKind::Address);
            let text = arg.text();
            let (debugger, mb) = debugger(target)?;
            let symbols = debugger.symbols();
            // (an address: the symbol there)
            let (symbol, address) = match symbols.address_of(text.trim()) {
                Some(address) => (text.trim().to_owned(), Some(address)),
                None => match arg.number().ok().and_then(|n| u16::try_from(n).ok()) {
                    Some(address) => match symbols.own_name_at(address) {
                        Some(name) => (name.to_owned(), Some(address)),
                        None => {
                            return Err(CommandError::Invalid(format!(
                                "no symbol at 0x{address:04X}"
                            )))
                        }
                    },
                    None => (text.trim().to_owned(), None),
                },
            };
            let lines = debugger.source_lines();
            let at = address
                .and_then(|address| lines.at(address, |address| mb.read_byte(address)))
                .map(|(file, line)| (file.to_owned(), line));
            let files = lines.files.clone();
            host(target, HostRequest::ShowDefinition { symbol, files, at })
        }
        id!("profile-reset") => {
            debugger(target)?.0.reset_activity();
            done()
        }
        id!("memory-poke") => {
            let arg = arg!(
                command,
                "Poke: ADDRESS then hexadecimal bytes (0x4000 3E 01 C9)",
                ArgKind::Text
            );
            let text = arg.text();
            let mut words = text.split_whitespace();
            let start = address(
                &Arg::Text(words.next().unwrap_or_default().to_owned()),
                target,
            )?;
            let bytes = words
                .map(|word| {
                    // bytes in hexadecimal, as a monitor takes them
                    parse_in(word, 16)
                        .and_then(|byte| u8::try_from(byte).ok())
                        .ok_or_else(|| CommandError::Invalid(format!("{word}: not a byte")))
                })
                .collect::<Result<Vec<u8>, _>>()?;
            if bytes.is_empty() {
                return Err(CommandError::Invalid("no byte to write".into()));
            }
            let mb = target.motherboard_mut();
            for (i, byte) in bytes.iter().enumerate() {
                mb.write_byte(start.wrapping_add(i as u16), *byte);
            }
            said(format!("{} bytes at 0x{start:04X}", bytes.len()))
        }
        id!("screen-write-bytes") => {
            let arg = arg!(command, "Write in the RAM: BANK:OFFSET=BYTE, in hexadecimal but the bank", ArgKind::Text);
            let places = arg
                .text()
                .split_whitespace()
                .map(|word| {
                    let (bank, rest) = word.split_once(':')?;
                    let (offset, byte) = rest.split_once('=')?;
                    let offset = parse_in(offset, 16).filter(|offset| *offset < 0x4000)? as u16;
                    Some((parse(bank)?.try_into().ok()?, offset, parse_in(byte, 16)?.try_into().ok()?))
                })
                .collect::<Option<Vec<(u16, u16, u8)>>>()
                .ok_or_else(|| CommandError::Invalid("not BANK:OFFSET=BYTE".into()))?;
            let mb = target.motherboard_mut();
            for (bank, offset, byte) in places {
                if !mb.write_bank_byte(bank, offset, byte) {
                    return Err(CommandError::Invalid(format!("no bank {bank}")));
                }
            }
            done()
        }
        id!("ga-set-ink") => {
            let arg = arg!(
                command,
                "Pen (0-15, 16 or B the border) then ink (0-26): 1 24",
                ArgKind::Text
            );
            let text = arg.text();
            let mut words = text.split_whitespace();
            let pen = match words.next().map(str::to_uppercase).as_deref() {
                Some("B" | "BORDER") => 16,
                Some(word) => parse(word)
                    .filter(|&pen| pen <= 16)
                    .map(|pen| pen as u8)
                    .ok_or_else(|| CommandError::Invalid(format!("{word}: not a pen")))?,
                None => return Err(CommandError::Invalid("PEN INK".into())),
            };
            let ink = words
                .next()
                .and_then(parse)
                .filter(|&ink| ink <= 26)
                .map(|ink| ink as u8)
                .ok_or_else(|| CommandError::Invalid("an ink 0-26".into()))?;
            // the pen selected, then its ink, as the Z80 would write them; the pen the program
            // selected is selected again
            let mb = target.motherboard_mut();
            let selected = mb.ga_selected_pen();
            let select = |pen: u8| if pen >= 16 { 0x10 } else { pen };
            mb.ga_load_register(select(pen));
            mb.ga_load_register(0x40 | bemu_chips::ga::Ink::from(ink).hardware_number());
            mb.ga_load_register(select(selected));
            done()
        }
        id!("ga-set-mode") => {
            let arg = arg!(
                command,
                "Screen mode",
                ArgKind::Number {
                    min: 0,
                    max: 3,
                    default: 1
                }
            );
            let mode = arg
                .number()
                .ok()
                .filter(|mode| (0..=3).contains(mode))
                .ok_or_else(|| CommandError::Invalid("a mode 0-3".into()))?
                as u8;
            // the RMR with this mode, as the Z80 would write it (the next line takes it)
            let mb = target.motherboard_mut();
            mb.ga_load_register(mb.ga_rmr() & 0x8c | mode);
            done()
        }
        id!("z80-set-register") => {
            let arg = arg!(
                command,
                "Register = value (HL=0xC000, A=3, PC=label)",
                ArgKind::Text
            );
            let text = arg.text();
            let (name, value) = text
                .split_once('=')
                .ok_or_else(|| CommandError::Invalid("REGISTER=VALUE".into()))?;
            let name = name.trim().to_uppercase();
            let value = address(&Arg::Text(value.trim().to_owned()), target)?;
            let mb = target.motherboard_mut();
            match name.as_str() {
                "PC" => mb.set_pc(value),
                "SP" => mb.set_sp(value),
                "AF" => mb.set_af(value),
                "BC" => mb.set_bc(value),
                "DE" => mb.set_de(value),
                "HL" => mb.set_hl(value),
                "IX" => mb.set_ix(value),
                "IY" => mb.set_iy(value),
                // a shadow pair: its two halves (A2 and F2...), as the debug API names them
                "AF'" | "BC'" | "DE'" | "HL'" => {
                    let (high, low) = match name.as_str() {
                        "AF'" => ("A2", "F2"),
                        "BC'" => ("B2", "C2"),
                        "DE'" => ("D2", "E2"),
                        _ => ("H2", "L2"),
                    };
                    let (debugger, mb) = debugger(target)?;
                    debugger
                        .api(
                            "POST",
                            "/api/z80",
                            &[],
                            &format!("{{\"{high}\":{},\"{low}\":{}}}", value >> 8, value & 0xff),
                            mb,
                        )
                        .map_err(CommandError::Invalid)?;
                }
                _ => {
                    let (debugger, mb) = debugger(target)?;
                    debugger
                        .api(
                            "POST",
                            "/api/z80",
                            &[],
                            &format!("{{\"{name}\":{value}}}"),
                            mb,
                        )
                        .map_err(CommandError::Invalid)?;
                }
            }
            done()
        }
        id!("breakpoint-bad-vsync-toggle") => {
            let (debugger, mb) = debugger(target)?;
            let on = !debugger.breaks_on_bad_vsync();
            debugger.set_break_on_bad_vsync(on, mb);
            said(if on {
                "stop when a VSYNC is not 312 lines after the previous one"
            } else {
                "no stop on a bad VSYNC"
            }
            .to_owned())
        }
        id!("breakpoint-interrupt-toggle") => {
            let (debugger, _) = debugger(target)?;
            let on = !debugger.breaks_on_interrupt();
            debugger.set_break_on_interrupt(on);
            said(if on {
                "stop on the handler of each interrupt taken"
            } else {
                "no stop on an interrupt"
            }
            .to_owned())
        }
        id!("breakpoint-bad-hsync-toggle") => {
            let (debugger, mb) = debugger(target)?;
            let on = !debugger.breaks_on_bad_hsync();
            debugger.set_break_on_bad_hsync(on, mb);
            said(if on {
                "stop when an HSYNC is not 64 NOPs after the previous one"
            } else {
                "no stop on a bad HSYNC"
            }
            .to_owned())
        }
        id!("symbols-firmware-toggle") => {
            let (debugger, mb) = target.debugger_and_motherboard().ok_or(CommandError::Unsupported)?;
            let on = !debugger.names_firmware();
            debugger.name_firmware(on, mb);
            said(if on { "the firmware's entries are named" } else { "the firmware's entries are not named" })
        }
        id!("history-save") => {
            let arg = arg!(
                command,
                "Save the history (.txt, .csv, or .jsonl for JSON Lines)",
                ArgKind::SaveFile(&["txt", "csv", "jsonl"], "history.txt")
            );
            let debugger = target.debugger().ok_or(CommandError::Unsupported)?;
            let name = match &arg {
                Arg::Path(path) => path.to_string_lossy().into_owned(),
                Arg::Text(name) => name.clone(),
                _ => String::new(),
            };
            let format = HistoryFormat::of(&name);
            let entries: Vec<_> = debugger.history_entries().collect();
            let bus: Vec<_> = debugger.history_bus().collect();
            if entries.is_empty() {
                return Err(failed(
                    "no instruction kept: Debug > History > Record the history, or a breakpoint",
                ));
            }
            let text = history_text(&entries, &bus, debugger.symbols(), format);
            super::save(target, &arg, "history.txt", text.into_bytes())
        }
        id!("history-bus-toggle") => {
            let (debugger, mb) = debugger(target)?;
            let on = !debugger.traces_bus();
            debugger.set_tracing_bus(on, mb);
            said(if on {
                "the history keeps what each instruction reads, writes and its I/O"
            } else {
                "the history keeps the instructions only"
            })
        }
        id!("history-record-toggle") => {
            let debugger = target.debugger_mut().ok_or(CommandError::Unsupported)?;
            debugger.set_recording_history(!debugger.records_history());
            done()
        }
        id!("monitor-run") => {
            let arg = arg!(command, "A command of the monitor (help lists them)", ArgKind::Text);
            let (debugger, mb) = debugger(target)?;
            debugger.monitor_typed(&arg.text(), mb);
            // what it answers, or what is wrong with it, is read in the Monitor window (a host
            // with no windows has the monitor in its terminal)
            let _ = target.request(HostRequest::Open(View::Monitor));
            done()
        }
        id!("history-set-size") => {
            // the size now: what a configuration keeps
            let default = target.debugger().map_or(20, |d| d.history_size() as i64);
            let arg = arg!(
                command,
                "Instructions kept",
                ArgKind::Number {
                    min: 1,
                    max: 100_000,
                    default
                }
            );
            let size = arg.number()?;
            if !(1..=100_000).contains(&size) {
                return Err(CommandError::Invalid("1 to 100000".into()));
            }
            debugger(target)?.0.set_history_size(size as usize);
            done()
        }
        id!("basic-export") => {
            let arg = arg!(
                command,
                "Export the BASIC listing",
                ArgKind::SaveFile(TEXT_FILES, "listing.bas")
            );
            let listing = bemu_basic::basic_program::program(target.motherboard())
                .map(|program| program.to_string())
                .map_err(CommandError::Unavailable)?;
            save(target, &arg, "listing.bas", listing.into_bytes())
        }
        id!("basic-step") | id!("basic-step-line") | id!("basic-step-over") | id!("basic-step-out") => {
            let mode = match id {
                id!("basic-step-line") => "line",
                id!("basic-step-over") => "over",
                id!("basic-step-out") => "out",
                _ => "statement",
            };
            let (debugger, mb) = debugger(target)?;
            debugger
                .api("POST", "/api/basic_step", &[("mode", mode)], "", mb)
                .map_err(failed)?;
            done()
        }
        id!("basic-pause") => {
            let (debugger, mb) = debugger(target)?;
            debugger
                .api("POST", "/api/basic_pause", &[], "", mb)
                .map_err(failed)?;
            done()
        }
        id!("breakpoint-toggle-basic") => {
            let arg = arg!(
                command,
                "BASIC breakpoint: a line, or a statement (0xHHHH)",
                ArgKind::Text
            );
            let entry = arg.text();
            let entry = entry.trim();
            let (debugger, _) = debugger(target)?;
            let number = parse(entry)
                .and_then(|number| u16::try_from(number).ok())
                .ok_or_else(|| CommandError::Invalid(format!("{entry}: a line number, or 0xHHHH")))?;
            // (a line is in decimal, as BASIC has it)
            let is_line = entry.bytes().all(|c| c.is_ascii_digit());
            let (line, statement) = (is_line.then_some(number), (!is_line).then_some(number));
            let mut lines = debugger.basic_line_breakpoints().clone();
            let mut statements = debugger.basic_statement_breakpoints().clone();
            if let Some(line) = line {
                if !lines.remove(&line) {
                    lines.insert(line);
                }
            }
            if let Some(statement) = statement {
                if !statements.remove(&statement) {
                    statements.insert(statement);
                }
            }
            debugger.set_basic_breakpoints_to(lines, statements);
            done()
        }
        id!("basic-run-to") => {
            let arg = arg!(command, "Run to the BASIC line", ArgKind::BasicLine);
            let line = basic_line(target, &arg)?.to_string();
            let (debugger, mb) = debugger(target)?;
            debugger
                .api("POST", "/api/basic_runto", &[("line", &line)], "", mb)
                .map_err(CommandError::Invalid)?;
            done()
        }
        id!("basic-load") => {
            let arg = arg!(
                command,
                "Load a BASIC listing",
                ArgKind::OpenFile(TEXT_FILES)
            );
            let (name, bytes) = arg.bytes()?;
            if !open::is_text(&bytes) {
                return open::load_amsdos(target, &name, &bytes, true);
            }
            let (debugger, mb) = debugger(target)?;
            debugger
                .api(
                    "POST",
                    "/api/basic",
                    &[("run", "1")],
                    &String::from_utf8_lossy(&bytes),
                    mb,
                )
                .map_err(CommandError::Invalid)?;
            done()
        }
        id!("basic-put") => {
            let arg = arg!(command, "Put a BASIC listing in memory", ArgKind::OpenFile(TEXT_FILES));
            let (name, bytes) = arg.bytes()?;
            if !open::is_text(&bytes) {
                return open::load_amsdos(target, &name, &bytes, false);
            }
            let (debugger, mb) = debugger(target)?;
            if !bemu_basic::basic_program::direct_mode(mb) {
                return Err(CommandError::Invalid("BASIC is not at its prompt: a program is running".into()));
            }
            debugger
                .api("POST", "/api/basic", &[], &String::from_utf8_lossy(&bytes), mb)
                .map_err(CommandError::Invalid)?;
            done()
        }
        id!("basic-break") => {
            use bemu_input::keyboard::CpcKey;
            debugger(target)?.0.type_keys(vec![vec![CpcKey::Esc], vec![CpcKey::Esc]]);
            done()
        }
        id!("debug-server-toggle") => {
            let listening = target.debugger().and_then(|d| d.listening_port()).is_some();
            host(target, HostRequest::DebugServer(!listening))
        }
        id!("debug-server-set-port") => {
            // the port now: what a configuration keeps
            let default = target
                .settings()
                .map_or(crate::commands::DEFAULT_DEBUG_PORT, |s| s.debug_port);
            let arg = arg!(
                command,
                "The debug server's port",
                ArgKind::Number {
                    min: 1,
                    max: 65535,
                    default: default as i64
                }
            );
            let port = u16::try_from(arg.number()?)
                .ok()
                .filter(|p| *p > 0)
                .ok_or_else(|| CommandError::Invalid("a port from 1 to 65535".into()))?;
            settings(target)?.debug_port = port;
            if target.debugger().and_then(|d| d.listening_port()).is_some() {
                target.request(HostRequest::DebugServer(true))?;
            }
            done()
        }
        id!("debug-server-open-doc") | id!("help-api-doc") => {
            let port = target
                .debugger()
                .and_then(|d| d.listening_port())
                .ok_or_else(|| {
                    CommandError::Unavailable("the debug server is not running".into())
                })?;
            host(
                target,
                HostRequest::OpenUrl(format!("http://127.0.0.1:{port}/api/doc")),
            )
        }
        id!("overlay-toggle") => {
            let settings = settings(target)?;
            settings.overlay = !settings.overlay;
            done()
        }
        id!("overlay-interrupts-toggle") => {
            let settings = settings(target)?;
            settings.overlay_interrupts = !settings.overlay_interrupts;
            done()
        }
        id!("keys-shown-toggle") => {
            let settings = settings(target)?;
            settings.keys_shown = !settings.keys_shown;
            done()
        }
        _ => Err(elsewhere()),
    }
}

/// How `id` shows, if it is one of this area's.
#[allow(unused_variables)]
pub(super) fn state(id: Id, cx: &StateCx) -> Option<CommandState> {
    let StateCx {
        target,
        mb,
        settings,
        has_settings,
        debugger,
        paused,
        ..
    } = *cx;
    let toggle = |on: bool| cx.toggle(on);
    let needs_debugger = CommandState::enabled(debugger.is_some());
    Some(match id {
        id!("debug-run") => CommandState::enabled(paused),
        id!("symbol-source") => CommandState::enabled(
            debugger.is_some()
                && target.can(&HostRequest::ShowDefinition {
                    symbol: String::new(),
                    files: Vec::new(),
                    at: None,
                }),
        ),
        id!("debug-pause") => CommandState::enabled(!paused),
        id!("debug-pause-toggle") => CommandState {
            enabled: debugger.is_some() || cx.has_settings,
            checked: paused,
        },
        id!("machine-reset-soft") | id!("machine-reset-hard") => CommandState::enabled(true),
        id!("debug-step-in")
        | id!("debug-step-over")
        | id!("debug-step-out")
        | id!("debug-run-to-address")
        | id!("debug-run-to-beam")
        | id!("breakpoint-add")
        | id!("breakpoint-toggle")
        | id!("breakpoint-remove")
        | id!("breakpoint-add-advanced")
        | id!("breakpoint-add-raster")
        | id!("breakpoint-add-basic")
        | id!("counter-new")
        | id!("counter-between")
        | id!("monitor-run")
        | id!("symbols-load")
        | id!("label-set")
        | id!("comment-set")
        | id!("operand-number-toggle")
        | id!("project-open")
        | id!("project-save-as")
        | id!("source-map-load")
        | id!("history-set-size")
        | id!("breakpoint-toggle-basic")
        | id!("basic-load")
        | id!("basic-put")
        | id!("autotype-text")
        | id!("autotype-file") => needs_debugger,
        id!("profile-reset") => CommandState::enabled(debugger.is_some_and(|d| d.activity().is_some())),
        id!("debug-step-frame") => CommandState::enabled(debugger.is_some() && paused),
        #[cfg(feature = "rewind")]
        id!("debug-back-instruction") | id!("debug-back-line") | id!("debug-back-frame") | id!("debug-back-to") => {
            CommandState::enabled(
                debugger.is_some_and(|d| d.rewind().is_some_and(|timeline| !timeline.is_empty())),
            )
        }
        #[cfg(feature = "rewind")]
        id!("history-branch-go") | id!("history-branch-forget") => CommandState::enabled(
            debugger.is_some_and(|d| d.rewind().is_some_and(|timeline| timeline.branches().len() > 1)),
        ),
        #[cfg(feature = "rewind")]
        id!("history-who-wrote") => CommandState::enabled(
            debugger.is_some_and(|d| d.rewind().is_some_and(|timeline| !timeline.is_empty())),
        ),
        #[cfg(feature = "rewind")]
        id!("history-bookmark-add") => CommandState::enabled(
            debugger.is_some_and(|d| d.rewind().is_some_and(|timeline| !timeline.is_empty())),
        ),
        #[cfg(feature = "rewind")]
        id!("history-bookmark-go") | id!("history-bookmark-forget") => CommandState::enabled(
            debugger.is_some_and(|d| d.rewind().is_some_and(|timeline| !timeline.bookmarks().is_empty())),
        ),
        #[cfg(feature = "rewind")]
        id!("debug-back-cancel") => CommandState::enabled(debugger.is_some_and(|d| d.back_progress().is_some())),
        #[cfg(feature = "rewind")]
        id!("basic-back-statement") | id!("basic-back-line") => CommandState::enabled(
            debugger.is_some_and(|d| d.rewind().is_some_and(|timeline| !timeline.is_empty())),
        ),
        #[cfg(feature = "rewind")]
        id!("basic-back-breakpoint") => CommandState::enabled(debugger.is_some_and(|d| {
            d.has_basic_breakpoints() && d.rewind().is_some_and(|timeline| !timeline.is_empty())
        })),
        #[cfg(feature = "rewind")]
        id!("debug-back-breakpoint") => CommandState::enabled(debugger.is_some_and(|d| {
            d.has_backward_stops() && d.rewind().is_some_and(|timeline| !timeline.is_empty())
        })),
        #[cfg(feature = "rewind")]
        id!("history-rewind-toggle") => CommandState {
            enabled: debugger.is_some(),
            checked: debugger.is_some_and(|d| d.rewind().is_some()),
        },
        // in a program (not at the prompt), paused / running
        id!("basic-step") | id!("basic-step-line") | id!("basic-step-over") | id!("basic-run-to") => {
            CommandState::enabled(
                debugger.is_some()
                    && (paused || bemu_basic::basic_program::state(mb).line.is_none()),
            )
        }
        id!("basic-step-out") => CommandState::enabled(
            debugger.is_some() && paused && bemu_basic::basic_info::gosub_depth(mb) > 0,
        ),
        id!("basic-pause") => CommandState::enabled(
            debugger.is_some_and(|d| !d.basic_running_to())
                && !paused
                && bemu_basic::basic_program::running(mb),
        ),
        id!("debug-set-pc") | id!("memory-poke") | id!("screen-write-bytes") | id!("z80-set-register") | id!("ga-set-ink") | id!("ga-set-mode") => {
            CommandState::enabled(true)
        }
        id!("breakpoints-clear") => CommandState::enabled(debugger.is_some_and(|d| d.has_breakpoints())),
        id!("counter-toggle") | id!("counter-reset") | id!("counter-delete") => {
            CommandState::enabled(debugger.is_some())
        }
        id!("breakpoint-bad-vsync-toggle") => CommandState {
            enabled: debugger.is_some(),
            checked: debugger.is_some_and(|d| d.breaks_on_bad_vsync()),
        },
        id!("breakpoint-interrupt-toggle") => CommandState {
            enabled: debugger.is_some(),
            checked: debugger.is_some_and(|d| d.breaks_on_interrupt()),
        },
        id!("breakpoint-bad-hsync-toggle") => CommandState {
            enabled: debugger.is_some(),
            checked: debugger.is_some_and(|d| d.breaks_on_bad_hsync()),
        },
        id!("history-record-toggle") => CommandState {
            enabled: debugger.is_some(),
            checked: debugger.is_some_and(|d| d.records_history()),
        },
        id!("history-save") => {
            CommandState::enabled(debugger.is_some_and(|d| d.history().next().is_some()))
        }
        id!("history-bus-toggle") => CommandState {
            enabled: debugger.is_some(),
            checked: debugger.is_some_and(|d| d.traces_bus()),
        },
        id!("symbols-firmware-toggle") => CommandState {
            enabled: debugger.is_some(),
            checked: debugger.is_some_and(|d| d.names_firmware()),
        },
        id!("project-close") => CommandState::enabled(debugger.is_some_and(|d| d.project_file().is_some())),
        id!("basic-break") => CommandState::enabled(
            debugger.is_some_and(|d| !d.paused()) && bemu_basic::basic_program::running(mb),
        ),
        id!("basic-export") => CommandState::enabled(bemu_basic::basic_program::program(mb).is_ok()),
        id!("debug-server-toggle") => CommandState {
            enabled: target.can(&HostRequest::DebugServer(true)),
            checked: debugger.and_then(|d| d.listening_port()).is_some(),
        },
        id!("debug-server-set-port") => {
            CommandState::enabled(has_settings && target.can(&HostRequest::DebugServer(true)))
        }
        id!("debug-server-open-doc") | id!("help-api-doc") => CommandState::enabled(
            debugger.and_then(|d| d.listening_port()).is_some()
                && target.can(&HostRequest::OpenUrl(String::new())),
        ),
        id!("overlay-toggle") => toggle(settings.is_some_and(|s| s.overlay)),
        id!("overlay-interrupts-toggle") => toggle(settings.is_some_and(|s| s.overlay_interrupts)),
        id!("keys-shown-toggle") => toggle(settings.is_some_and(|s| s.keys_shown)),
        _ => return None,
    })
}

/// The BASIC line `arg` names: one of the program's.
fn basic_line(target: &dyn CommandTarget, arg: &Arg) -> Result<u16, CommandError> {
    let line = u16::try_from(arg.number()?)
        .map_err(|_| CommandError::Invalid("a BASIC line is from 0 to 65535".into()))?;
    let lines = bemu_basic::basic_program::listing(target.motherboard())
        .map_err(CommandError::Unavailable)?;
    if lines.iter().any(|l| l.number == line) {
        Ok(line)
    } else {
        Err(CommandError::Invalid(format!("the program has no line {line}")))
    }
}

/// How the history is written to a file, by the file's extension.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum HistoryFormat {
    /// A listing: an instruction a line, the labels on lines of their own.
    Text,
    Csv,
    /// A JSON object a line.
    JsonLines,
}

impl HistoryFormat {
    fn of(name: &str) -> Self {
        match name
            .rsplit_once('.')
            .map(|(_, extension)| extension.to_ascii_lowercase())
            .as_deref()
        {
            Some("csv") => Self::Csv,
            Some("jsonl" | "ndjson" | "json") => Self::JsonLines,
            _ => Self::Text,
        }
    }
}

/// The instructions run, the oldest first, as a file: when each started (in T-states, and in NOPs
/// from the first), its address, its bytes as they were fetched, the instruction, the NOPs it
/// took, the symbol of its address, and what it did on the bus where the bus was traced (`bus`:
/// as long as `entries`, or shorter).
fn history_text(
    entries: &[crate::debugger::RanInstruction],
    bus: &[&[bemu_core::motherboard::BusAccess]],
    symbols: &bemu_base::symbols::SymbolTable,
    format: HistoryFormat,
) -> String {
    use crate::bus_trace::Told;
    use std::fmt::Write;
    let first = entries.first().map_or(0, |entry| entry.start);
    let mut text = match format {
        HistoryFormat::Text => format!("; {} instructions, the oldest first: NOPs from the first, address, bytes, instruction, NOPs taken, the bus (r read, w written and the byte replaced, in, out, int an interrupt taken after it)\n", entries.len()),
        HistoryFormat::Csv => "t_states,nop,address,bytes,instruction,nops,label,bus\n".to_owned(),
        HistoryFormat::JsonLines => String::new(),
    };
    for (index, entry) in entries.iter().enumerate() {
        let decoded = bemu_core::motherboard::disassemble_bytes(entry.pc, &entry.bytes);
        let hex: String = decoded
            .memory
            .iter()
            .map(|byte| format!("{byte:02X}"))
            .collect();
        let instruction = decoded.token.to_string().trim().to_owned();
        let at = (entry.start - first) / 4;
        let nops = (entry.end - entry.start) / 4;
        let label = symbols.name_at(entry.pc);
        let accesses = bus.get(index).copied().unwrap_or_default();
        let accesses = crate::bus_trace::of(entry.pc, &decoded.memory, accesses);
        let told = |between: &str| {
            accesses.iter().map(|(what, access)| what.text(access)).collect::<Vec<_>>().join(between)
        };
        let _ = match format {
            HistoryFormat::Text => {
                if let Some(label) = label {
                    let _ = writeln!(text, "{label}:");
                }
                let line = format!("{at:>10}  {:04X}  {hex:<8}  {instruction:<24}; {nops}", entry.pc);
                match accesses.is_empty() {
                    true => writeln!(text, "{line}"),
                    false => writeln!(text, "{line:<52}  {}", told("  ")),
                }
            }
            HistoryFormat::Csv => {
                // (an instruction has commas: quoted)
                writeln!(
                    text,
                    "{},{at},{:04X},{hex},\"{instruction}\",{nops},{},{}",
                    entry.start,
                    entry.pc,
                    label.unwrap_or(""),
                    told(" | ")
                )
            }
            HistoryFormat::JsonLines => {
                let bus: Vec<serde_json::Value> = accesses
                    .iter()
                    .map(|(what, access)| match what {
                        Told::Interrupt => serde_json::json!({"kind": what.name()}),
                        Told::Write => serde_json::json!({
                            "kind": what.name(),
                            "address": access.address,
                            "value": access.value,
                            "replaced": access.previous,
                        }),
                        _ => serde_json::json!({"kind": what.name(), "address": access.address, "value": access.value}),
                    })
                    .collect();
                let line = serde_json::json!({
                    "t_states": entry.start,
                    "nop": at,
                    "address": entry.pc,
                    "bytes": hex,
                    "instruction": instruction,
                    "nops": nops,
                    "label": label,
                    "bus": bus,
                });
                writeln!(text, "{line}")
            }
        };
    }
    text
}

#[cfg(test)]
mod history_file {
    use super::*;
    use crate::debugger::RanInstruction;

    #[test]
    fn the_history_is_written_as_text_csv_or_json_lines() {
        assert_eq!(HistoryFormat::of("run.CSV"), HistoryFormat::Csv);
        assert_eq!(HistoryFormat::of("run.jsonl"), HistoryFormat::JsonLines);
        assert_eq!(HistoryFormat::of("run"), HistoryFormat::Text);
        // LD A,&12 (2 NOPs), then CALL &BB5A (5 NOPs): the bytes kept go past the instruction
        let entries = [
            RanInstruction {
                pc: 0x4000,
                bytes: [0x3e, 0x12, 0xcd, 0x5a],
                start: 1000,
                end: 1008,
            },
            RanInstruction {
                pc: 0x4002,
                bytes: [0xcd, 0x5a, 0xbb, 0xc9],
                start: 1008,
                end: 1028,
            },
        ];
        let mut symbols = bemu_base::symbols::SymbolTable::default();
        symbols.insert("start", 0x4000);
        // what they did on the bus: the bytes after the opcodes are read as data (left out),
        // the CALL pushes its return address
        use bemu_core::motherboard::{BusAccess, BusAccessKind};
        let access = |kind, address, value, previous| BusAccess { kind, address, value, previous };
        let read = |address, value| access(BusAccessKind::MemoryRead, address, value, value);
        let loaded = [read(0x4001, 0x12)];
        let called = [
            read(0x4003, 0x5a),
            read(0x4004, 0xbb),
            access(BusAccessKind::MemoryWrite, 0xbfff, 0x40, 0x00),
            access(BusAccessKind::MemoryWrite, 0xbffe, 0x05, 0xff),
        ];
        let bus: [&[BusAccess]; 2] = [&loaded, &called];

        let text = history_text(&entries, &bus, &symbols, HistoryFormat::Text);
        let lines: Vec<&str> = text.lines().collect();
        assert_eq!(lines[1], "start:");
        assert!(
            lines[2].contains("4000  3E12 ") && lines[2].ends_with("; 2"),
            "{text}"
        );
        assert!(
            lines[3].trim_start().starts_with("2  4002  CD5ABB")
                && lines[3].ends_with("; 5  w 0xBFFF=40 (00)  w 0xBFFE=05 (FF)"),
            "{text}"
        );
        // not traced: the instructions alone
        let alone = history_text(&entries, &[], &symbols, HistoryFormat::Text);
        assert!(alone.lines().nth(3).unwrap().ends_with("; 5"), "{alone}");

        let csv = history_text(&entries, &bus, &symbols, HistoryFormat::Csv);
        let rows: Vec<&str> = csv.lines().collect();
        assert_eq!(rows[0], "t_states,nop,address,bytes,instruction,nops,label,bus");
        assert!(
            rows[1].starts_with("1000,0,4000,3E12,\"") && rows[1].ends_with("\",2,start,"),
            "{csv}"
        );
        assert!(
            rows[2].starts_with("1008,2,4002,CD5ABB,\"") && rows[2].ends_with("\",5,,w 0xBFFF=40 (00) | w 0xBFFE=05 (FF)"),
            "{csv}"
        );

        // an I/O
        let out = [access(BusAccessKind::IoWrite, 0x7f8c, 0x8c, 0x8c), access(BusAccessKind::IoRead, 0xf500, 0x7e, 0x7e)];
        let port = [RanInstruction { pc: 0x4005, bytes: [0xed, 0x49, 0, 0], start: 1028, end: 1044 }];
        let text = history_text(&port, &[&out], &symbols, HistoryFormat::Text);
        // OUT (C),C reads no port: the input the board recorded is an interrupt acknowledge
        assert!(text.trim_end().ends_with("out 0x7F8C=8C  int"), "{text}");
        // IN A,(C) then an interrupt: its own input, then the acknowledge and the address pushed
        let read_port = [RanInstruction { pc: 0x4005, bytes: [0xed, 0x78, 0, 0], start: 1028, end: 1064 }];
        let taken = [
            access(BusAccessKind::IoRead, 0xf500, 0x7e, 0x7e),
            access(BusAccessKind::IoRead, 0x4007, 0xff, 0xff),
            access(BusAccessKind::MemoryWrite, 0xbfff, 0x40, 0x00),
            access(BusAccessKind::MemoryWrite, 0xbffe, 0x07, 0x00),
        ];
        let text = history_text(&read_port, &[&taken], &symbols, HistoryFormat::Text);
        assert!(text.trim_end().ends_with("in 0xF500=7E  int  w 0xBFFF=40 (00)  w 0xBFFE=07 (00)"), "{text}");
        let json = history_text(&read_port, &[&taken], &symbols, HistoryFormat::JsonLines);
        let line: serde_json::Value = serde_json::from_str(json.trim()).unwrap();
        let kinds: Vec<_> = line["bus"].as_array().unwrap().iter().map(|access| access["kind"].as_str().unwrap()).collect();
        assert_eq!(kinds, ["in", "interrupt", "write", "write"]);

        let json = history_text(&entries, &bus, &symbols, HistoryFormat::JsonLines);
        let objects: Vec<serde_json::Value> = json
            .lines()
            .map(|line| serde_json::from_str(line).unwrap())
            .collect();
        assert_eq!(objects.len(), 2);
        assert_eq!(objects[0]["bus"].as_array().map(Vec::len), Some(0));
        let pushed = objects[1]["bus"].as_array().unwrap();
        assert_eq!(pushed.len(), 2);
        assert_eq!(
            (pushed[0]["kind"].as_str(), pushed[0]["address"].as_u64(), pushed[0]["value"].as_u64(), pushed[0]["replaced"].as_u64()),
            (Some("write"), Some(0xbfff), Some(0x40), Some(0))
        );
        assert_eq!(
            (objects[0]["address"].as_u64(), objects[0]["label"].as_str()),
            (Some(0x4000), Some("start"))
        );
        assert_eq!(
            (objects[1]["bytes"].as_str(), objects[1]["nops"].as_u64()),
            (Some("CD5ABB"), Some(5))
        );
        assert!(objects[1]["label"].is_null());
        assert!(objects[1]["instruction"]
            .as_str()
            .unwrap()
            .to_ascii_lowercase()
            .starts_with("call"));
    }
}
