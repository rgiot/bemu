//! The block of memory the user works on (Debug > Memory block, the Find and blocks window): its
//! bounds, filled, copied, compared, read from a file or written to one, as bytes or as a source. The
//! memory is the CPU's: read through the ROMs paged in, written under them.

use super::*;
use crate::commands::host::Block;
use crate::memory_search::Pattern;

/// The files of bytes.
const BYTES: &[&str] = &["bin", "scr", "raw"];

/// The bytes of `block`, as the CPU reads them.
fn bytes(mb: &Mb, block: Block) -> Vec<u8> {
    (block.start..=block.end).map(|at| mb.read_byte(at)).collect()
}

fn write(mb: &mut Mb, start: u16, bytes: &[u8]) {
    for (i, byte) in bytes.iter().enumerate() {
        mb.write_byte(start.wrapping_add(i as u16), *byte);
    }
}

/// `count` bytes from `start` are within the memory.
fn fits(start: u16, count: usize) -> Result<(), CommandError> {
    if usize::from(start) + count > 0x1_0000 {
        return Err(CommandError::Invalid(format!(
            "{count} bytes from 0x{start:04X}: past the end of the memory"
        )));
    }
    Ok(())
}

fn word(word: &str, target: &dyn CommandTarget) -> Result<u16, CommandError> {
    address(&Arg::Text(word.to_owned()), target)
}

/// `START END`, or `START +LENGTH`.
fn bounds(text: &str, target: &dyn CommandTarget) -> Result<Block, CommandError> {
    let words: Vec<&str> = text.split_whitespace().collect();
    let [start, end] = words[..] else {
        return Err(CommandError::Invalid("START END, or START +LENGTH".into()));
    };
    let start = word(start, target)?;
    let end = match end.strip_prefix('+') {
        Some(length) => {
            let length = usize::from(word(length, target)?);
            if length == 0 {
                return Err(CommandError::Invalid("a length of 0".into()));
            }
            fits(start, length)?;
            start + (length - 1) as u16
        }
        None => word(end, target)?,
    };
    if end < start {
        return Err(CommandError::Invalid(format!("0x{end:04X} is before 0x{start:04X}")));
    }
    Ok(Block { start, end })
}

/// What the program did with an address while the debugger followed it (the Access map).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
struct Use {
    /// An instruction started there.
    run: bool,
    read: bool,
    written: bool,
    /// A routine called starts there.
    routine: bool,
}

/// The bytes of data a line of the source holds.
const DATA_BYTES: usize = 8;

/// `block` as a source: each instruction with its address and bytes, the symbols as labels.
///
/// With `uses` (what the program did, where it ran in the block at all): an instruction only where
/// one was run; the rest is data, `db` lines that say whether the program read or wrote them. A
/// routine that was called has a label, `routine_XXXX` where no symbol names it. Without it every
/// byte is read as code, one instruction after the other from the start of the block.
fn source(
    mb: &Mb,
    block: Block,
    symbols: Option<&bemu_base::symbols::SymbolTable>,
    notes: Option<&bemu_base::notes::Notes>,
    uses: Option<&dyn Fn(u16) -> Use>,
) -> String {
    use std::fmt::Write;
    let comment = |pc: u16| notes.and_then(|notes| notes.comment_at(pc));
    let uses = uses.filter(|uses| (block.start..=block.end).any(|at| uses(at).run));
    let label = |pc: u16| {
        let named = symbols.and_then(|symbols| symbols.name_at(pc)).map(|name| name.to_string());
        named.or_else(|| uses.filter(|uses| uses(pc).routine).map(|_| format!("routine_{pc:04X}")))
    };
    let mut text = format!("; &{:04X}-&{:04X}\n", block.start, block.end);
    text.push_str(match uses {
        Some(_) => "; code where the program ran, data elsewhere (as the Access map followed it)\n",
        None => "; every byte read as code (the Access map, open while the program runs, tells code from data)\n",
    });
    let _ = writeln!(text, "\torg &{:04X}", block.start);
    let mut at = u32::from(block.start);
    let end = u32::from(block.end);
    while at <= end {
        let pc = at as u16;
        if let Some(name) = label(pc) {
            let _ = writeln!(text, "{name}");
        }
        // the comment written on the address: a line of its own, above what it is about
        if let Some(comment) = comment(pc) {
            let _ = writeln!(text, "\t; {comment}");
        }
        let db = |bytes: &[u8]| {
            format!("db {}", bytes.iter().map(|byte| format!("&{byte:02X}")).collect::<Vec<_>>().join(","))
        };
        if let Some(uses) = uses.filter(|uses| !uses(pc).run) {
            // data: until an instruction, a label, the end of the line or of the block
            let mut bytes = vec![mb.read_byte(pc)];
            let (mut read, mut written) = (uses(pc).read, uses(pc).written);
            while bytes.len() < DATA_BYTES && at + (bytes.len() as u32) <= end {
                let next = (at + bytes.len() as u32) as u16;
                if uses(next).run || label(next).is_some() || comment(next).is_some() {
                    break;
                }
                bytes.push(mb.read_byte(next));
                read |= uses(next).read;
                written |= uses(next).written;
            }
            let how = match (read, written) {
                (true, true) => "read and written",
                (true, false) => "read",
                (false, true) => "written",
                (false, false) => "not used",
            };
            let _ = writeln!(text, "\t{:<40}; {pc:04X}  {how}", db(&bytes));
            at += bytes.len() as u32;
            continue;
        }
        let instruction = mb.disassemble_instruction_at(pc);
        let length = instruction.memory.len().max(1) as u32;
        let hex: Vec<String> = instruction.memory.iter().map(|byte| format!("{byte:02X}")).collect();
        let written = instruction.token.to_string().trim().to_owned();
        let line = if at + length - 1 > end {
            // an instruction cut by the end of the block: its bytes
            db(&instruction.memory[..(end - at + 1) as usize])
        } else {
            match assembled_back(pc, &instruction.memory, &written) {
                Some(line) => line,
                // one an assembler would make other bytes of: its bytes, what it does after them
                None => match unprefixed(pc, &instruction.memory) {
                    // a prefix that changes nothing: its byte, then the instruction it is before
                    Some(after) => {
                        let prefix = format!("{:<24}; {pc:04X}  a prefix that changes nothing", db(&instruction.memory[..1]));
                        let _ = writeln!(text, "\t{prefix}");
                        after
                    }
                    None => format!("{:<24}; {written}", db(&instruction.memory)),
                },
            }
        };
        let _ = writeln!(text, "\t{line:<24}; {pc:04X}  {}", hex.join(" "));
        at += length;
    }
    text
}

/// The instruction at `pc`, made of `bytes` and `written` so by the disassembler, as an assembler
/// makes the same bytes of it; `None` when it would not (the test of the round trip says which,
/// with basm): a prefix that changes nothing, a second encoding of an instruction, an
/// undocumented one that has no name.
/// The instruction after the first byte of `bytes` at `pc`, a DD or FD prefix that changes
/// nothing of it, as an assembler makes its bytes; `None` when the bytes are not that.
fn unprefixed(pc: u16, bytes: &[u8]) -> Option<String> {
    let [0xdd | 0xfd, after @ ..] = bytes else { return None };
    let pc = pc.wrapping_add(1);
    let instruction = bemu_core::motherboard::disassemble_bytes(pc, after);
    if after.is_empty() || instruction.memory[..] != *after {
        return None;
    }
    assembled_back(pc, after, instruction.token.to_string().trim())
}

fn assembled_back(pc: u16, bytes: &[u8], written: &str) -> Option<String> {
    match bytes {
        // a relative jump: its displacement is written, an assembler wants where it goes
        [0x10 | 0x18 | 0x20 | 0x28 | 0x30 | 0x38, displacement] => {
            let target = pc.wrapping_add(2).wrapping_add(*displacement as i8 as u16);
            let (jump, _) = written.rsplit_once(' ')?;
            Some(format!("{jump} &{target:04X}"))
        }
        // IN (C) with the flags only: written with a 0 that no assembler takes
        [0xed, 0x70] => Some("IN F, (C)".to_owned()),
        [0xed, opcode, ..] => {
            let named = match opcode {
                0x40..=0x7f => !matches!(
                    opcode,
                    0x4c | 0x4e | 0x54 | 0x55 | 0x5c | 0x5d | 0x63..=0x66 | 0x6b..=0x6e | 0x74..=0x77 | 0x7c..=0x7f
                ),
                0xa0..=0xbf => opcode & 7 < 4,
                _ => false,
            };
            named.then(|| written.to_owned())
        }
        // (BIT n,(IX+d) has eight encodings, which all do the same: the decoder writes the seven
        // others with the register RES and SET copy into, which basm takes)
        // a prefix that changes nothing is not written by an assembler
        [0xdd | 0xfd, ..] if !written.contains("IX") && !written.contains("IY") => None,
        _ => Some(written.to_owned()),
    }
}

pub(super) fn run(command: &Command, target: &mut dyn CommandTarget) -> CommandResult {
    let block = target.settings().map(|settings| settings.block).unwrap_or_default();
    match command.id {
        id!("memory-block-set") => {
            let arg = arg!(command, "The block: START END, or START +LENGTH", ArgKind::Text);
            let block = bounds(&arg.text(), target)?;
            settings(target)?.block = block;
            said(format!("The block is {block}"))
        }
        id!("memory-block-fill") => {
            let arg = arg!(command, "The bytes that fill the block (00, or E5 00 \"text\")", ArgKind::Text);
            let pattern = Pattern::parse(&arg.text()).map_err(CommandError::Invalid)?;
            let fill = pattern.bytes().ok_or_else(|| CommandError::Invalid("? is for a search".into()))?;
            let filled: Vec<u8> = fill.iter().copied().cycle().take(block.len()).collect();
            write(target.motherboard_mut(), block.start, &filled);
            said(format!("{block} filled"))
        }
        id!("memory-block-copy") => {
            let arg = arg!(command, "Copy the block to the address", ArgKind::Text);
            let to = address(&arg, target)?;
            fits(to, block.len())?;
            let moved = bytes(target.motherboard(), block);
            write(target.motherboard_mut(), to, &moved);
            said(format!("{block} copied to 0x{to:04X}"))
        }
        id!("memory-block-compare") => {
            let arg = arg!(command, "Compare the block with the bytes from the address", ArgKind::Text);
            let to = address(&arg, target)?;
            fits(to, block.len())?;
            let mb = target.motherboard();
            let other = Block { start: to, end: to + (block.len() - 1) as u16 };
            let (ours, theirs) = (bytes(mb, block), bytes(mb, other));
            let differ: Vec<usize> = (0..ours.len()).filter(|i| ours[*i] != theirs[*i]).collect();
            said(match differ.first() {
                None => format!("{block} and {other} are the same"),
                Some(first) => format!(
                    "{} bytes differ, from 0x{:04X} ({:02X}) and 0x{:04X} ({:02X})",
                    differ.len(),
                    usize::from(block.start) + first,
                    ours[*first],
                    usize::from(to) + first,
                    theirs[*first]
                ),
            })
        }
        id!("memory-block-load") => {
            let arg = arg!(command, "A file to put at the start of the block", ArgKind::OpenFile(&[]));
            let (name, file) = arg.bytes()?;
            // an AMSDOS header is not of the memory
            let data = if bemu_firmware::amsdos_file::has_header(&file) {
                &file[bemu_firmware::amsdos_file::HEADER_SIZE..]
            } else {
                &file[..]
            };
            fits(block.start, data.len())?;
            if data.is_empty() {
                return Err(failed(format!("{name}: empty")));
            }
            write(target.motherboard_mut(), block.start, data);
            let block = Block { start: block.start, end: block.start + (data.len() - 1) as u16 };
            settings(target)?.block = block;
            said(format!("{name}: {} bytes at {block}", data.len()))
        }
        id!("memory-block-save") => {
            let default = format!("{:04X}-{:04X}.bin", block.start, block.end);
            let arg = arg!(command, "Save the block", ArgKind::SaveFile(BYTES, "memory.bin"));
            let data = bytes(target.motherboard(), block);
            save(target, &arg, &default, data)
        }
        id!("memory-block-disassemble") => {
            let default = format!("{:04X}-{:04X}.asm", block.start, block.end);
            let arg = arg!(command, "Save the block as a source", ArgKind::SaveFile(&["asm"], "memory.asm"));
            let symbols = target.debugger().map(|debugger| debugger.symbols());
            let notes = target.debugger().map(|debugger| debugger.notes());
            // what the Access map window had the debugger follow, if it did (a build without a
            // debugger follows nothing)
            #[cfg(feature = "debug")]
            let uses = target.debugger().and_then(|debugger| debugger.activity()).map(|activity| {
                move |at: u16| Use {
                    run: activity.executed(at) > 0,
                    read: activity.read(at) > 0,
                    written: activity.written(at) > 0,
                    routine: activity.routines().contains_key(&at),
                }
            });
            #[cfg(not(feature = "debug"))]
            let uses: Option<fn(u16) -> Use> = None;
            let uses = uses.as_ref().map(|uses| uses as &dyn Fn(u16) -> Use);
            let text = source(target.motherboard(), block, symbols, notes, uses);
            save(target, &arg, &default, text.into_bytes())
        }
        _ => Err(elsewhere()),
    }
}

pub(super) fn state(id: Id, cx: &StateCx) -> Option<CommandState> {
    matches!(
        id,
        id!("memory-block-set")
            | id!("memory-block-fill")
            | id!("memory-block-copy")
            | id!("memory-block-compare")
            | id!("memory-block-load")
            | id!("memory-block-save")
            | id!("memory-block-disassemble")
    )
    .then(|| CommandState::enabled(cx.has_settings))
}

#[cfg(test)]
mod test {
    use super::*;

    struct Host(Mb, crate::commands::HostSettings);

    impl CommandTarget for Host {
        fn motherboard(&self) -> &Mb {
            &self.0
        }
        fn motherboard_mut(&mut self) -> &mut Mb {
            &mut self.0
        }
        fn settings(&self) -> Option<&crate::commands::HostSettings> {
            Some(&self.1)
        }
        fn settings_mut(&mut self) -> Option<&mut crate::commands::HostSettings> {
            Some(&mut self.1)
        }
    }

    #[test]
    fn a_block_is_filled_copied_compared_and_written_as_a_source() {
        let mut host = Host(Default::default(), Default::default());
        let mut run = |id: Id, text: &str| {
            let command = Command::with_arg(id, Arg::Text(text.into())).unwrap();
            run(&command, &mut host).map(|told| (told, host.0.read_byte(0x5003), host.1.block))
        };
        assert!(run(id!("memory-block-set"), "&5000 &4000").is_err());
        assert!(run(id!("memory-block-set"), "&FFF0 +17").is_err());
        assert_eq!(run(id!("memory-block-set"), "&4000 +4").unwrap().2, Block { start: 0x4000, end: 0x4003 });
        run(id!("memory-block-fill"), "3E 12 C9").unwrap();
        assert_eq!(run(id!("memory-block-copy"), "&5000").unwrap().1, 0x3e);
        assert!(run(id!("memory-block-compare"), "&5000").is_ok());
        assert!(run(id!("memory-block-fill"), "??").is_err());
        assert!(run(id!("memory-block-copy"), "&FFFE").is_err());
        let text = source(&host.0, host.1.block, None, None, None);
        let lines: Vec<&str> = text.lines().map(|line| line.split(';').next().unwrap().trim()).collect();
        assert_eq!(lines[2], "org &4000");
        assert!(lines[3].to_ascii_lowercase().starts_with("ld a"), "{text}");
        // the LD A,n cut by the end of the block
        assert_eq!(*lines.last().unwrap(), "db &3E", "{text}");
    }

    /// The source written assembles back into the bytes it was made from: every opcode of every
    /// prefix, with operands after it.
    #[cfg(all(feature = "assembler", not(target_arch = "wasm32")))]
    #[test]
    fn a_source_assembles_back_into_its_bytes() {
        let mut host = Host(Default::default(), Default::default());
        let mut bytes = Vec::new();
        let prefixes: [&[u8]; 7] = [
            &[],
            &[0xcb],
            &[0xed],
            &[0xdd],
            &[0xfd],
            &[0xdd, 0xcb, 0x12],
            &[0xfd, 0xcb, 0x85],
        ];
        for prefix in prefixes {
            for opcode in 0..=255u8 {
                bytes.extend_from_slice(prefix);
                bytes.extend_from_slice(&[opcode, 0x12, 0x34]);
            }
        }
        let start = 0x4000u16;
        write(&mut host.0, start, &bytes);
        let block = Block {
            start,
            end: start + bytes.len() as u16 - 1,
        };
        let text = source(&host.0, block, None, None, None);
        // instructions wherever an assembler has a name for the bytes: bytes for the second
        // encodings only, and for the lone prefixes
        let code: Vec<&str> = text.lines().map(|line| line.split(';').next().unwrap().trim()).collect();
        assert!(code.windows(2).any(|lines| lines == ["db &DD", "NOP"]), "{text}");
        assert!(code.windows(2).any(|lines| lines == ["db &FD", "LD BC, 0x3412"]), "{text}");
        assert!(code.contains(&"IN F, (C)") && code.contains(&"LD IXH, IXL"), "{text}");
        // a prefix before another is alone: the second one starts the next instruction
        assert!(code.windows(2).any(|lines| lines == ["db &DD", "db &DD"]), "{text}");
        assert!(code.contains(&"BIT 0x0, (IX + 0x12), B") && code.contains(&"BIT 0x7, (IY + 0x85), A"), "{text}");
        let prefixed = |line: &&&str| line.starts_with("db &DD,") || line.starts_with("db &FD,");
        let unknown: Vec<_> = code.iter().filter(prefixed).collect();
        assert!(unknown.is_empty(), "{unknown:?}");
        let made = crate::assembler::assemble(&crate::assembler::Source {
            text: text.clone(),
            flavour: "basm".into(),
            ..Default::default()
        });
        let program = made
            .program
            .unwrap_or_else(|error| panic!("{error}\n{:#?}", made.said));
        assert_eq!(program.address, start);
        // each line that does not come back as it was
        let mut wrong = Vec::new();
        for line in text.lines() {
            let Some((_, note)) = line.split_once("; ") else {
                continue;
            };
            let Some((at, _)) = note.split_once("  ") else {
                continue;
            };
            let Ok(at) = u16::from_str_radix(at, 16) else {
                continue;
            };
            let length = note.split_whitespace().count() - 1;
            let from = usize::from(at - start);
            if program.bytes.get(from..from + length) != Some(&bytes[from..from + length]) {
                wrong.push(format!(
                    "{line}  -> {:02X?}",
                    program.bytes.get(from..from + length)
                ));
            }
        }
        assert!(
            wrong.is_empty() && program.bytes == bytes,
            "{} lines:\n{}",
            wrong.len(),
            wrong.join("\n")
        );
    }

    /// With what the program did, the source has an instruction only where one ran: a table read as
    /// code would hide the routine after it.
    #[test]
    fn a_source_tells_code_from_data_by_what_ran() {
        let mut host = Host(Default::default(), Default::default());
        // &4000: LD A,(&4004); RET; a table of 10 bytes (which starts as a CALL would); &400E: XOR A; RET
        let program = [0x3a, 0x04, 0x40, 0xc9, 0xcd, 1, 2, 3, 4, 5, 6, 7, 8, 9, 0xaf, 0xc9];
        write(&mut host.0, 0x4000, &program);
        let block = Block { start: 0x4000, end: 0x400f };
        let code = |text: &str| -> Vec<String> {
            text.lines().map(|line| line.split(';').next().unwrap().trim().to_ascii_lowercase()).collect()
        };

        // nothing known: the table is read as a CALL, and the XOR A is lost in what follows it
        let blind = code(&source(&host.0, block, None, None, None));
        assert!(blind.iter().any(|line| line.starts_with("call")), "{blind:?}");

        let uses = |at: u16| Use {
            run: matches!(at, 0x4000 | 0x4003 | 0x400e | 0x400f),
            read: at == 0x4004,
            written: at == 0x400d,
            routine: at == 0x400e,
        };
        let text = source(&host.0, block, None, None, Some(&uses));
        let lines = code(&text);
        assert!(!lines.iter().any(|line| line.starts_with("call")), "{text}");
        assert!(lines.contains(&"db &cd,&01,&02,&03,&04,&05,&06,&07".to_owned()), "{text}");
        assert!(lines.contains(&"db &08,&09".to_owned()), "{text}");
        let at = |wanted: &str| lines.iter().position(|line| line == wanted).unwrap_or_else(|| panic!("{wanted}: {text}"));
        // the routine called has its label, its code after it
        assert!(lines[at("routine_400e") + 1].starts_with("xor a"), "{text}");
        assert!(text.contains("; 4004  read\n") && text.contains("; 400C  written\n"), "{text}");

        // followed, but the program never ran in the block: as with nothing known
        let elsewhere = |_: u16| Use { read: true, ..Use::default() };
        assert_eq!(code(&source(&host.0, block, None, None, Some(&elsewhere))), blind);
    }
}
