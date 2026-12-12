//! The Z80 test suites of `validation/z80test/`, run from their CPC discs:
//!
//! - Patrik Rak's z80test 2012 (RAXOFT), CPC port: `full` (all flags and
//!   registers), `doc` and `docflags` (documented behaviour only), `flags`
//!   (all flags), `memptr` (the flags leaked by MEMPTR) and `ccf` (the
//!   flags of SCF/CCF after a flag-changing instruction or not).
//!   They print through RST &10 (one character in A) with the firmware
//!   switched off, and end with "all tests passed." or
//!   "N tests failed.".
//! - Manuel Sainz de Baranda y Goñi's Z80 XCF Flavor v1.6, ported by
//!   cpcitor: the flags X and Y of CCF/SCF tell the CPU maker. It prints
//!   through TXT OUTPUT (&BB5A) and ends with "Result: <maker> flavor".
//!
//! Each test boots the 6128, types `RUN"<program>"` and captures what the
//! program prints, which `--nocapture` shows as it comes, with a progress
//! line every 10 s of CPC time on stderr.

use bemu::debug::MonitorContext;
use bemu::csl_runner::CslRunner;
use bemu::motherboard::Motherboard;
use bemu::z80::{HasValue, Reg16, Reg8};
use std::cell::RefCell;
use std::io::Write;

const DISCS: &str = "validation/z80test";

/// How a suite prints, and when it is over.
#[derive(Clone, Copy)]
enum Printer {
    /// RST &10, firmware off.
    Rst10,
    /// TXT OUTPUT, firmware on.
    TxtOutput,
}

impl Printer {
    fn address(self) -> u16 {
        match self {
            Printer::Rst10 => 0x0010,
            Printer::TxtOutput => 0xbb5a,
        }
    }

    fn finished(self, output: &str) -> bool {
        match self {
            Printer::Rst10 => {
                output.contains("all tests passed.") || output.contains(" tests failed.")
            }
            Printer::TxtOutput => output.contains(" flavor"),
        }
    }
}

/// Runs the program `file` of `disc` to the end of its report and returns
/// what it printed.
fn run(disc: &str, file: &str, printer: Printer) -> String {
    let dir = std::env::temp_dir().join(format!("bemu_z80test_{}_{disc}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let mut runner = CslRunner::new(&dir);
    // the firmware loads the program; the script is over once RUN is typed
    let script = format!(
        "csl_version 1.0\n\
         reset\n\
         wait 3000000\n\
         disk_insert '{disc}'\n\
         key_delay 70000 70000 400000\n\
         key_output 'RUN\"{file}\"\\(RET)'\n"
    );
    let report = runner
        .run_text(&script, DISCS)
        .unwrap_or_else(|e| panic!("{disc}: {e}"));
    assert!(report.ignored.is_empty(), "{disc}: {:?}", report.ignored);
    let motherboard = runner.motherboard_mut();

    let output = RefCell::new(String::new());
    let mut print = |motherboard: &mut Motherboard| {
        if motherboard.cpu().reg16(Reg16::Pc).value() == printer.address() {
            let c = match motherboard.cpu().reg8(Reg8::A).value() {
                // the firmware ends a line with \r\n, RST &10 with \r
                b'\r' if matches!(printer, Printer::Rst10) => '\n',
                c @ (b' '..=b'~' | b'\n') => char::from(c),
                _ => return false,
            };
            let mut output = output.borrow_mut();
            output.push(c);
            print!("{c}");
            std::io::stdout().flush().unwrap();
            return printer.finished(&output);
        }
        false
    };
    let mut context = MonitorContext::new(Box::new(&mut print));
    // the full test takes about 25 minutes of a real CPC
    let begin = motherboard.t_state_counter().value();
    let limit = begin + 4_000_000 * 60 * 60;
    let mut next_progress = begin;
    while !context.execute_next(motherboard) {
        let now = motherboard.t_state_counter().value();
        if now >= next_progress {
            // where it is, every 10 s of CPC time
            eprintln!(
                "[{disc}] {:>4} s of CPC time, pc &{:04x}, {} characters printed",
                (now - begin) / 4_000_000,
                motherboard.cpu().reg16(Reg16::Pc).value(),
                output.borrow().len()
            );
            next_progress += 40_000_000;
        }
        assert!(
            motherboard.t_state_counter().value() < limit,
            "{disc}: no end of report after an hour of CPC time:\n{}",
            output.borrow()
        );
    }
    drop(context);
    output.into_inner()
}

/// A z80test 2012 suite passes all its tests.
fn raxoft(disc: &str, file: &str) {
    let output = run(disc, file, Printer::Rst10);
    assert!(
        output.contains("all tests passed."),
        "{disc}: some tests failed:\n{output}"
    );
}

#[test]
#[ignore = "minutes: Z80 test suite"]
fn z80test_ccf() {
    raxoft("ccf.dsk", "Z80CCF.BIN");
}

#[test]
#[ignore = "minutes: Z80 test suite"]
fn z80test_doc() {
    raxoft("doc.dsk", "Z80DOC.BIN");
}

#[test]
#[ignore = "minutes: Z80 test suite"]
fn z80test_docflags() {
    raxoft("docflags.dsk", "Z80DOCFL.BIN");
}

#[test]
#[ignore = "minutes: Z80 test suite"]
fn z80test_flags() {
    raxoft("flags.dsk", "Z80FLAGS.BIN");
}

#[test]
#[ignore = "minutes: Z80 test suite"]
fn z80test_full() {
    raxoft("full.dsk", "Z80FULL.BIN");
}

#[test]
#[ignore = "minutes: Z80 test suite"]
fn z80test_memptr() {
    raxoft("memptr.dsk", "Z80MEMPT.BIN");
}

/// The CPC's Z80 is a Zilog one: CCF and SCF behave like it.
#[test]
#[ignore = "seconds: Z80 test suite"]
fn z80_xcf_flavor() {
    let output = run("xcf.dsk", "Z80XCFFL.BIN", Printer::TxtOutput);
    assert!(
        output.contains("Result: Zilog flavor"),
        "not a Zilog flavor:\n{output}"
    );
}
