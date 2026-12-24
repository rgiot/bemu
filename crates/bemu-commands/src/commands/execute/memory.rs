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
            "{count} bytes from &{start:04X}: past the end of the memory"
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
        return Err(CommandError::Invalid(format!("&{end:04X} is before &{start:04X}")));
    }
    Ok(Block { start, end })
}

/// `block` as a source: each instruction with its address and bytes, the symbols as labels.
fn source(mb: &Mb, block: Block, symbols: Option<&bemu_base::symbols::SymbolTable>) -> String {
    use std::fmt::Write;
    let mut text = format!("; &{:04X}-&{:04X}\n\torg &{0:04X}\n", block.start, block.end);
    let mut at = u32::from(block.start);
    while at <= u32::from(block.end) {
        let pc = at as u16;
        if let Some(name) = symbols.and_then(|symbols| symbols.name_at(pc)) {
            let _ = writeln!(text, "{name}");
        }
        let instruction = mb.disassemble_instruction_at(pc);
        let length = instruction.memory.len().max(1) as u32;
        let hex: Vec<String> = instruction.memory.iter().map(|byte| format!("{byte:02X}")).collect();
        // an instruction cut by the end of the block: its bytes
        let line = if at + length - 1 <= u32::from(block.end) {
            instruction.token.to_string().trim().to_owned()
        } else {
            let inside = &hex[..(u32::from(block.end) - at + 1) as usize];
            format!("db {}", inside.iter().map(|h| format!("&{h}")).collect::<Vec<_>>().join(","))
        };
        let _ = writeln!(text, "\t{line:<24}; {pc:04X}  {}", hex.join(" "));
        at += length;
    }
    text
}

pub(super) fn run(command: &Command, target: &mut dyn CommandTarget) -> CommandResult {
    let block = target.settings().map(|settings| settings.block).unwrap_or_default();
    match command.id {
        "memory-block-set" => {
            let arg = arg!(command, "The block: START END, or START +LENGTH", ArgKind::Text);
            let block = bounds(&arg.text(), target)?;
            settings(target)?.block = block;
            said(format!("The block is {block}"))
        }
        "memory-block-fill" => {
            let arg = arg!(command, "The bytes that fill the block (00, or E5 00 \"text\")", ArgKind::Text);
            let pattern = Pattern::parse(&arg.text()).map_err(CommandError::Invalid)?;
            let fill = pattern.bytes().ok_or_else(|| CommandError::Invalid("? is for a search".into()))?;
            let filled: Vec<u8> = fill.iter().copied().cycle().take(block.len()).collect();
            write(target.motherboard_mut(), block.start, &filled);
            said(format!("{block} filled"))
        }
        "memory-block-copy" => {
            let arg = arg!(command, "Copy the block to the address", ArgKind::Text);
            let to = address(&arg, target)?;
            fits(to, block.len())?;
            let moved = bytes(target.motherboard(), block);
            write(target.motherboard_mut(), to, &moved);
            said(format!("{block} copied to &{to:04X}"))
        }
        "memory-block-compare" => {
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
                    "{} bytes differ, from &{:04X} ({:02X}) and &{:04X} ({:02X})",
                    differ.len(),
                    usize::from(block.start) + first,
                    ours[*first],
                    usize::from(to) + first,
                    theirs[*first]
                ),
            })
        }
        "memory-block-load" => {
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
        "memory-block-save" => {
            let default = format!("{:04X}-{:04X}.bin", block.start, block.end);
            let arg = arg!(command, "Save the block", ArgKind::SaveFile(BYTES, "memory.bin"));
            let data = bytes(target.motherboard(), block);
            save(target, &arg, &default, data)
        }
        "memory-block-disassemble" => {
            let default = format!("{:04X}-{:04X}.asm", block.start, block.end);
            let arg = arg!(command, "Save the block as a source", ArgKind::SaveFile(&["asm"], "memory.asm"));
            let symbols = target.debugger().map(|debugger| debugger.symbols());
            let text = source(target.motherboard(), block, symbols);
            save(target, &arg, &default, text.into_bytes())
        }
        _ => Err(elsewhere()),
    }
}

pub(super) fn state(id: &str, cx: &StateCx) -> Option<CommandState> {
    matches!(
        id,
        "memory-block-set"
            | "memory-block-fill"
            | "memory-block-copy"
            | "memory-block-compare"
            | "memory-block-load"
            | "memory-block-save"
            | "memory-block-disassemble"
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
        let mut run = |id: &str, text: &str| {
            let command = Command::with_arg(id, Arg::Text(text.into())).unwrap();
            run(&command, &mut host).map(|told| (told, host.0.read_byte(0x5003), host.1.block))
        };
        assert!(run("memory-block-set", "&5000 &4000").is_err());
        assert!(run("memory-block-set", "&FFF0 +17").is_err());
        assert_eq!(run("memory-block-set", "&4000 +4").unwrap().2, Block { start: 0x4000, end: 0x4003 });
        run("memory-block-fill", "3E 12 C9").unwrap();
        assert_eq!(run("memory-block-copy", "&5000").unwrap().1, 0x3e);
        assert!(run("memory-block-compare", "&5000").is_ok());
        assert!(run("memory-block-fill", "??").is_err());
        assert!(run("memory-block-copy", "&FFFE").is_err());
        let text = source(&host.0, host.1.block, None);
        let lines: Vec<&str> = text.lines().map(|line| line.split(';').next().unwrap().trim()).collect();
        assert_eq!(lines[1], "org &4000");
        assert!(lines[2].to_ascii_lowercase().starts_with("ld a"), "{text}");
        // the LD A,n cut by the end of the block
        assert_eq!(*lines.last().unwrap(), "db &3E", "{text}");
    }
}
