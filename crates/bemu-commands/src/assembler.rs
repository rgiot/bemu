//! A Z80 source assembled by any of the assemblers cpclib-bndbuild drives (its `asm` command: basm,
//! in the program; rasm, sjasmplus, vasm... downloaded the first time they are used), in a thread
//! of its own: the bytes and the address they go at, the symbols, what the assembler said.

use bemu_base::source_lines::{SourceLines, UNSAVED};
use std::path::{Path, PathBuf};
use std::sync::mpsc::{channel, Receiver, TryRecvError};
use std::sync::Arc;

use bemu_base::symbols::SymbolTable;
use camino::Utf8PathBuf;
use cpclib_bndbuild::runners::asm::{AsmChoice, AsmFacadeRunner};
use cpclib_runner::runner::Runner;

use crate::tool_output::Output;

/// The stack of the assembler's thread: basm parses by recursion.
const STACK: usize = 64 << 20;

/// The names of the assemblers, as bndbuild has them.
pub fn flavours() -> Vec<String> {
    use cpclib_bndbuild::cpclib_common::clap::ValueEnum;
    AsmChoice::value_variants()
        .iter()
        .filter_map(|choice| Some(choice.to_possible_value()?.get_name().to_owned()))
        .collect()
}

/// What is assembled.
#[derive(Clone, Debug, Default)]
pub struct Source {
    pub text: String,
    /// The file it came from: what it includes is searched in its folder.
    pub file: Option<PathBuf>,
    /// What it is called in its program's lines when it is in no file ([`UNSAVED`] if it is empty).
    pub name: String,
    /// One of [`flavours`].
    pub flavour: String,
    /// Where the bytes go (`None`: the source's first ORG).
    pub address: Option<u16>,
}

/// What an assembler made.
#[derive(Clone, Debug)]
pub struct Program {
    pub bytes: Vec<u8>,
    pub address: u16,
    /// Where it starts: the source's RUN, else its first byte.
    pub start: u16,
    /// The symbol file, as the assembler wrote it (empty: it writes none).
    pub symbols: Vec<u8>,
    pub symbol_count: usize,
    /// The source line of each address (basm says them).
    pub lines: SourceLines,
    /// The `BREAKPOINT`s of the source (basm says them): an address and its RAM page.
    pub breakpoints: Vec<(u16, u8)>,
    /// How many of them have a condition, or are on a memory or I/O access: not among them.
    pub other_breakpoints: usize,
}

impl Program {
    /// It as an AMSDOS binary, what `program-put` and `program-start` take.
    pub fn amsdos(&self) -> Vec<u8> {
        bemu_firmware::amsdos_file::file(2, self.address, self.start, &self.bytes)
    }
}

/// A run of an assembler.
#[derive(Debug)]
pub struct Outcome {
    pub program: Result<Program, String>,
    /// What it printed.
    pub said: Vec<Said>,
}

/// A line an assembler printed.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Said {
    pub text: String,
    /// The line of the source it is about, from 1.
    pub line: Option<usize>,
}

/// An assembler running.
pub struct Job(Receiver<Outcome>);

impl Job {
    /// `source` assembled in the background; `done` is called at the end (the interface repaints).
    pub fn start(source: Source, done: impl FnOnce() + Send + 'static) -> Result<Self, String> {
        let (sender, receiver) = channel();
        std::thread::Builder::new()
            .name("assembler".into())
            .stack_size(STACK)
            .spawn(move || {
                let _ = sender.send(assemble(&source));
                done();
            })
            .map_err(|e| e.to_string())?;
        Ok(Self(receiver))
    }

    /// The end of the run (`None`: not yet).
    pub fn poll(&self) -> Option<Outcome> {
        match self.0.try_recv() {
            Ok(outcome) => Some(outcome),
            Err(TryRecvError::Empty) => None,
            Err(TryRecvError::Disconnected) => Some(Outcome {
                program: Err("the assembler stopped on an error of its own".into()),
                said: Vec::new(),
            }),
        }
    }
}

/// Assemble `source`, waiting for the end.
pub fn assemble(source: &Source) -> Outcome {
    let output = Arc::new(Output::default());
    let folder = match Folder::new() {
        Ok(folder) => folder,
        Err(error) => return Outcome { program: Err(error), said: Vec::new() },
    };
    let program = build(source, &folder, &output);
    // the source's own name, not where its text was put for the assembler
    let place = format!("{}{}", folder.0, std::path::MAIN_SEPARATOR);
    let name = file_name(source);
    let mut lines = output.lines();
    // basm gives its report as the error: its lines with the others, its first one the reason
    let program = program.map_err(|error| {
        let report = Output::default();
        report.push(&error);
        let report = report.lines();
        if report.len() < 2 {
            return error.replace(&place, "");
        }
        lines.extend(report);
        format!("{} did not assemble it", source.flavour)
    });
    let said = lines
        .into_iter()
        .map(|text| text.replace(&place, ""))
        .map(|text| Said { line: line_said(&text, &name), text })
        .collect();
    Outcome { program, said }
}

/// The instructions of the monitor's `a` (`:` between two) assembled by basm for `address`:
/// their bytes (see `DebugServer::with_assembler`).
pub fn assemble_at(address: u16, instructions: &str) -> Result<Vec<u8>, String> {
    let text = format!(" org &{address:04X}\n {instructions}\n");
    let source = Source { text, flavour: "basm".into(), address: Some(address), ..Default::default() };
    // (basm's parser needs more stack than the thread of a window or of a test has)
    let made = std::thread::Builder::new()
        .name("assembler".into())
        .stack_size(STACK)
        .spawn(move || assemble(&source))
        .map_err(|error| error.to_string())?
        .join()
        .map_err(|_| "the assembler stopped on an error of its own")?;
    made.program.map(|program| program.bytes).map_err(|error| {
        // basm's reasons, without its picture of a file nobody has
        let reasons: Vec<&str> = made
            .said
            .iter()
            .map(|said| said.text.trim())
            .filter_map(|text| text.strip_prefix("error:"))
            .map(str::trim)
            .collect();
        if reasons.is_empty() { error } else { reasons.join(". ") }
    })
}

fn unsaved_name(source: &Source) -> &str {
    if source.name.is_empty() { UNSAVED } else { &source.name }
}

/// The name the source is given to the assembler under.
fn file_name(source: &Source) -> String {
    source
        .file
        .as_deref()
        .and_then(Path::file_name)
        .and_then(|name| name.to_str())
        .unwrap_or(unsaved_name(source))
        .to_owned()
}

/// The folder of one run, removed with it.
struct Folder(Utf8PathBuf);

impl Folder {
    fn new() -> Result<Self, String> {
        // (numbered: two sources assembled at once may see the same time, and would share a folder)
        static COUNT: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
        let base = std::env::temp_dir().join(format!(
            "bemu-asm-{}-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map_or(0, |d| d.as_nanos()),
            COUNT.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
        ));
        std::fs::create_dir_all(&base).map_err(|e| format!("{}: {e}", base.display()))?;
        Utf8PathBuf::from_path_buf(base)
            .map(Self)
            .map_err(|base| format!("{}: not a UTF-8 path", base.display()))
    }
}

impl Drop for Folder {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn build(source: &Source, folder: &Folder, output: &Arc<Output>) -> Result<Program, String> {
    // the text as it is in the window, not the file's
    let input = folder.0.join(file_name(source));
    let (binary, symbols) = (folder.0.join("bemu-out.bin"), folder.0.join("bemu-out.sym"));
    std::fs::write(&input, &source.text).map_err(|e| format!("{input}: {e}"))?;
    let flavour = source.flavour.as_str();
    let mut args: Vec<String> =
        ["-a", flavour, input.as_str(), "-o", binary.as_str()].map(str::to_owned).to_vec();
    // what `asm` refuses for an assembler that has no equivalent
    let writes_symbols = !matches!(flavour, "vasm" | "uz80");
    let takes_folder = flavour != "fantams";
    if writes_symbols {
        args.extend(["--sym".to_owned(), symbols.to_string()]);
    }
    let from = source
        .file
        .as_deref()
        .and_then(Path::parent)
        .filter(|folder| !folder.as_os_str().is_empty())
        .and_then(Path::to_str);
    if let (true, Some(from)) = (takes_folder, from) {
        args.extend(["-I".to_owned(), from.to_owned()]);
    }
    let map = folder.0.join("bemu-out.map");
    if flavour == "basm" {
        args.extend(["--", "--sourcemap", map.as_str()].map(str::to_owned));
    }
    AsmFacadeRunner::<Output>::default().inner_run(&args, output)?;
    let bytes = std::fs::read(&binary)
        .map_err(|_| format!("{flavour} wrote no binary (nothing assembled, or the source saves it itself)"))?;
    if bytes.is_empty() {
        return Err("nothing to put in memory: the source makes no byte".into());
    }
    let symbols = std::fs::read(&symbols).unwrap_or_default();
    let (table, _) = SymbolTable::parse_file(&String::from_utf8_lossy(&symbols));
    let address = source
        .address
        .or_else(|| operand(&source.text, "org", &table))
        .ok_or("where does it go? The source has no ORG that is a number or a symbol: give the address")?;
    if usize::from(address) + bytes.len() > 0x1_0000 {
        return Err(format!("{} bytes at 0x{address:04X}: past the end of the memory", bytes.len()));
    }
    let map = std::fs::read(&map).unwrap_or_default();
    let (breakpoints, other_breakpoints) = crate::source_map::breakpoints(&map);
    let mut lines = crate::source_map::read(&map).unwrap_or_default();
    for file in lines.files.iter_mut().filter(|file| **file == *input) {
        *file = source.file.as_ref().map_or_else(|| unsaved_name(source).to_owned(), |file| file.display().to_string());
    }
    Ok(Program {
        lines,
        breakpoints,
        other_breakpoints,
        start: operand(&source.text, "run", &table).unwrap_or(address),
        symbol_count: table.len(),
        bytes,
        address,
        symbols,
    })
}

/// The value of the first `directive` of `text` (`org &4000`, `start: ORG base`).
fn operand(text: &str, directive: &str, symbols: &SymbolTable) -> Option<u16> {
    text.lines().find_map(|line| {
        let code = line.split(';').next()?;
        let mut words = code.split_whitespace();
        // alone on the line, or after a label
        let found = words.by_ref().take(2).any(|word| {
            word.trim_start_matches('.').eq_ignore_ascii_case(directive)
        });
        let value = words.next().filter(|_| found)?;
        symbols.resolve(value.split(',').next()?)
    })
}

/// The line of the source `name` that `text` is about: `name:12`, `name(12)`, `line 12 of "name"`.
fn line_said(text: &str, name: &str) -> Option<usize> {
    let number = |text: &str| {
        let digits: String = text.chars().take_while(char::is_ascii_digit).collect();
        digits.parse().ok().filter(|line| *line > 0)
    };
    let at = text.find(name)?;
    let after = text[at + name.len()..].trim_start_matches(['"', '\'', ']']);
    after
        .strip_prefix([':', '('])
        .and_then(|rest| number(rest.trim_start()))
        .or_else(|| {
            let lower = text.to_ascii_lowercase();
            let line = lower.find("line ")?;
            number(&lower[line + 5..])
        })
}

#[cfg(test)]
mod test {
    use super::*;

    fn source(flavour: &str, text: &str) -> Source {
        Source { text: text.into(), flavour: flavour.into(), ..Default::default() }
    }

    #[test]
    fn a_source_is_assembled_with_its_address_and_symbols() {
        assert!(flavours().contains(&"basm".to_owned()) && flavours().contains(&"rasm".to_owned()));
        let made = assemble(&source("basm", "base equ &8000\n org base\n nop\nstart\n ld a,1\n ret\n"));
        let program = made.program.unwrap_or_else(|e| panic!("{e} {:?}", made.said));
        assert_eq!((program.address, program.start), (0x8000, 0x8000));
        assert_eq!(program.bytes, [0, 0x3e, 1, 0xc9]);
        let read = |address: u16| program.bytes[usize::from(address - 0x8000)];
        assert_eq!(program.lines.at(0x8002, read), Some((UNSAVED, 5)));
        let (table, _) = SymbolTable::parse_file(&String::from_utf8_lossy(&program.symbols));
        assert_eq!(table.address_of("start"), Some(0x8001));
        // an address given wins, one missing is asked
        let mut elsewhere = source("basm", " ret\n");
        assert!(assemble(&elsewhere).program.unwrap_err().contains("ORG"));
        elsewhere.address = Some(0x1234);
        assert_eq!(assemble(&elsewhere).program.unwrap().address, 0x1234);
    }

    #[test]
    fn the_instructions_of_the_monitor_are_assembled_where_they_go() {
        assert_eq!(assemble_at(0x4003, "ld a,65 : call &BB5A : jr &4000"), Ok(vec![0x3e, 65, 0xcd, 0x5a, 0xbb, 0x18, 0xf6]));
        assert_eq!(assemble_at(0xc000, "ret"), Ok(vec![0xc9]));
        let wrong = assemble_at(0x4000, "ld a,nowhere").unwrap_err();
        assert!(wrong.contains("nowhere") && !wrong.contains("bemu-asm"), "{wrong}");
        let wrong = assemble_at(0x4000, "lda 1").unwrap_err();
        assert!(wrong.contains("lda") && !wrong.contains("bemu-asm"), "{wrong}");
    }

    #[test]
    fn an_error_says_its_line() {
        let made = assemble(&source("basm", " org &4000\n nop\n ld a,unknown_thing\n"));
        assert!(made.program.is_err());
        assert!(made.said.iter().any(|said| said.line == Some(3)), "{:?}", made.said);
    }

    /// A relative jump too far is an error with its line, not a jump of 0 (basm assembled it so
    /// when every symbol was known at the first pass, and its listing pass then stopped the
    /// program).
    #[test]
    fn a_relative_jump_too_far_is_an_error() {
        for jump in ["jr &14", "djnz &14", "jr nz,&4200"] {
            let made = assemble(&source("basm", &format!(" org &4000\n nop\n {jump}\n")));
            assert!(made.program.is_err(), "{jump}");
            assert!(made.said.iter().any(|said| said.line == Some(3)), "{jump}: {:?}", made.said);
        }
        let made = assemble(&source("basm", " org &4000\nback\n nop\n jr back\n"));
        assert_eq!(made.program.unwrap().bytes, [0x00, 0x18, 0xfd]);
    }

    /// `(IX)` without its displacement, which the Z80 does not have, is assembled as `(IX+0)`, and
    /// its line is told.
    #[test]
    fn an_index_without_displacement_is_told() {
        let made = assemble(&source("basm", " org &4000\n nop\n ld l,(ix)\n"));
        assert_eq!(made.program.unwrap().bytes, [0x00, 0xdd, 0x6e, 0x00]);
        assert!(made.said.iter().any(|said| said.line == Some(3)), "{:?}", made.said);
        let made = assemble(&source("basm", " org &4000\n nop\n ld l,(ix+0)\n"));
        assert_eq!(made.program.unwrap().bytes, [0x00, 0xdd, 0x6e, 0x00]);
        assert!(made.said.iter().all(|said| said.line.is_none()), "{:?}", made.said);
    }

    /// A `BREAKPOINT` is known wherever it is assembled, a macro's too, as is the line of the macro.
    #[test]
    fn the_breakpoints_of_the_source_are_known() {
        let text = " org &8000\n macro two\n breakpoint\n inc a\n dec a\n endm\n two (void)\n nop\n two (void)\n ret\n";
        let program = assemble(&source("basm", text)).program.unwrap();
        assert_eq!(
            (program.breakpoints, program.other_breakpoints),
            (vec![(0x8000, 0), (0x8003, 0)], 0)
        );
        let starts = program.lines.starts(|_| true);
        assert_eq!(
            starts[&4].iter().map(|row| row.address).collect::<Vec<_>>(),
            [0x8000, 0x8003]
        );
        let text = " org &8000\n breakpoint type=mem, access=write, addr=&C000\n ret\n";
        let program = assemble(&source("basm", text)).program.unwrap();
        assert_eq!(
            (program.breakpoints, program.other_breakpoints),
            (vec![], 1)
        );
    }

    /// Sources assembled at the same time each have a folder.
    #[test]
    fn each_source_has_its_folder() {
        let made = || (0..200).map(|_| Folder::new().unwrap()).collect::<Vec<_>>();
        let folders: Vec<Folder> = std::thread::scope(|scope| {
            let threads: Vec<_> = (0..8).map(|_| scope.spawn(made)).collect();
            threads.into_iter().flat_map(|thread| thread.join().unwrap()).collect()
        });
        let names: std::collections::BTreeSet<_> = folders.iter().map(|folder| folder.0.clone()).collect();
        assert_eq!(names.len(), folders.len());
    }

    /// The other files of its folder are found.
    #[test]
    fn a_file_includes_its_neighbours() {
        let folder = Folder::new().unwrap();
        std::fs::write(folder.0.join("other.asm"), " ld a,7\n").unwrap();
        let made = assemble(&Source {
            file: Some(folder.0.join("main.asm").into()),
            ..source("basm", " org &4000\n include \"other.asm\"\n")
        });
        assert_eq!(made.program.map(|p| p.bytes), Ok(vec![0x3e, 7]));
    }

    #[test]
    fn the_lines_of_every_assembler_are_read() {
        for (text, line) in [
            ("   ┌─ /tmp/x/source.asm:12:3", Some(12)),
            ("source.asm(7): error: Unrecognized instruction", Some(7)),
            ("[/tmp/x/source.asm:9] Error: unknown", Some(9)),
            ("error 2 in line 4 of \"source.asm\": unknown mnemonic", Some(4)),
            ("Assembling source.asm", None),
            ("3 errors", None),
        ] {
            assert_eq!(line_said(text, "source.asm"), line, "{text}");
        }
    }

    #[test]
    fn org_and_run_are_found() {
        let none = SymbolTable::default();
        assert_eq!(operand("; org 1\nstart: ORG #4000,1\n org 5", "org", &none), Some(0x4000));
        assert_eq!(operand(" .org 0x100", "org", &none), Some(0x100));
        assert_eq!(operand(" ld a,1\n run &4010", "run", &none), Some(0x4010));
        assert_eq!(operand(" call org", "run", &none), None);
    }

    /// Those downloaded, and compiled for some: needs the network.
    #[test]
    #[ignore = "downloads the assemblers"]
    fn every_flavour_assembles() {
        for flavour in flavours() {
            let made = assemble(&source(&flavour, "  org 32768\n  nop\n  ret\n"));
            println!("{flavour}: {:?}", made.program.as_ref().map(|p| (p.address, p.bytes.clone())));
            for said in made.said.iter().rev().take(4).rev() {
                println!("    {}", said.text);
            }
        }
    }
}
