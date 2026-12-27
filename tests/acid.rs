//! Kevin Thacker's CPC "Acid tests" (from the Arnold emulator's distribution, see
//! `tests/fixtures/acid/README.md`): the automatic ones, built with his test library, which print
//! `name-PASS` or `name-FAIL` for each test through the firmware.
//!
//! Each binary runs as on a real CPC: BASIC up, the binary in memory, `CALL &xxxx` typed. The
//! harness keeps what the firmware prints (TXT OUTPUT, &BB5A) and answers the key waits (KM WAIT
//! CHAR, &BB06: `n`, which is also "no" to the questions; KM READ CHAR, &BB09: no key) by
//! returning from them at once. The binaries aren't changed.
//!
//! The tests are slow (minutes of emulated time each): they are ignored by default, run them
//! with `cargo test --release --test it acid:: -- --ignored`. Each one lists the tests bemu still
//! fails; any other failure fails it, and a listed one that passes is reported (to be removed
//! from its list).

use bemu::crtc::CrtcType;
use bemu::keyboard::CpcKey;
use bemu::motherboard::{CpcModel, Motherboard, MotherboardBuilder};
use bemu::z80::{HasValue, Reg16, Reg8, Z80Flags};

const FIXTURES: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/fixtures/acid");

fn run_for(motherboard: &mut Motherboard, t_states: usize) {
    let end = motherboard.t_state_counter().value() + t_states;
    while motherboard.t_state_counter().value() < end {
        motherboard.execute_next_opcode_no_video();
    }
}

fn press(motherboard: &mut Motherboard, keys: &[CpcKey]) {
    for &key in keys {
        motherboard.keyboard_mut().set_pressed(key, true);
    }
    run_for(motherboard, 240_000);
    for &key in keys {
        motherboard.keyboard_mut().set_pressed(key, false);
    }
    run_for(motherboard, 160_000);
}

/// Returns from the firmware routine the CPU is at the entry of, with A and the carry.
fn return_with(motherboard: &mut Motherboard, a: u8, carry: bool) {
    let sp = motherboard.cpu().reg16(Reg16::Sp).value();
    let pc = motherboard.read_word(sp);
    motherboard
        .cpu_mut()
        .reg16_mut(Reg16::Sp)
        .set(sp.wrapping_add(2));
    motherboard.cpu_mut().reg8_mut(Reg8::A).set(a);
    motherboard.cpu_mut().set_flag(Z80Flags::C, carry);
    motherboard.set_pc(pc);
}

/// Runs `bin` (an AMSDOS binary) on a 6128 with `crtc`, or a 6128+ for CRTC 3 (a 464+ for
/// `crtctest`): what it printed, up to "Done." or `seconds` of emulated time. The key waits get
/// `answers`, then `n`.
fn printed(bin: &str, crtc: CrtcType, seconds: usize, answers: &[u8]) -> String {
    let mut answers = answers.iter().copied();
    let file = std::fs::read(format!("{FIXTURES}/{bin}")).unwrap_or_else(|e| panic!("{bin}: {e}"));
    let (header, body) = file.split_at(128);
    let load = u16::from_le_bytes([header[0x15], header[0x16]]);
    let exec = u16::from_le_bytes([header[0x1a], header[0x1b]]);

    let mut builder = MotherboardBuilder::default();
    if crtc == CrtcType::Crtc3 {
        // (crtctest writes &FF to every port, &0000 included: on a machine with 128K that puts
        // another bank in place of its own code)
        let model = if bin == "crtctest.bin" {
            "464plus"
        } else {
            "6128plus"
        };
        builder.set_model(model.parse::<CpcModel>().unwrap());
    }
    builder.set_crtc(crtc);
    let mut motherboard = builder.build();
    // nobody looks at the picture (the CPC+'s ASIC does depend on the video fetches)
    motherboard.set_video(crtc == CrtcType::Crtc3);
    run_for(&mut motherboard, 3 * 4_000_000);
    motherboard.write_buffer(load, body);
    for c in format!("CALL &{exec:04X}").chars() {
        let keys = motherboard.keyboard_layout().keys_of_char(c).unwrap();
        press(&mut motherboard, &keys);
    }
    motherboard.keyboard_mut().set_pressed(CpcKey::Return, true);
    run_for(&mut motherboard, 240_000);
    motherboard
        .keyboard_mut()
        .set_pressed(CpcKey::Return, false);

    let mut log = String::new();
    let end = motherboard.t_state_counter().value() + seconds * 4_000_000;
    while motherboard.t_state_counter().value() < end {
        match motherboard.pc() {
            0xbb5a => match motherboard.cpu().reg8(Reg8::A).value() {
                13 => log.push('\n'),
                c @ 32..=126 => log.push(c as char),
                _ => (),
            },
            0xbb06 => {
                if log.contains("Done.") {
                    break;
                }
                let key = answers.next().unwrap_or(b'n');
                return_with(&mut motherboard, key, true);
                continue;
            }
            0xbb09 => {
                return_with(&mut motherboard, 0, false);
                continue;
            }
            _ => (),
        }
        motherboard.execute_next_opcode_no_video();
    }
    log
}

/// The tests' names and whether they passed, from what the library printed.
fn results(log: &str) -> Vec<(String, bool)> {
    log.lines()
        .filter_map(|line| {
            // the first one follows the "Press a key to start" of the introduction
            let line = line.rsplit("Press a key to start").next().unwrap_or(line);
            line.strip_suffix("-PASS")
                .map(|name| (name.to_owned(), true))
                .or_else(|| {
                    line.strip_suffix("-FAIL")
                        .map(|name| (name.to_owned(), false))
                })
        })
        .collect()
}

/// Runs `bin` and checks its results: every test it ran passed but the `known_failures`, and it
/// ran at least `expected` tests.
fn check(
    bin: &str,
    crtc: CrtcType,
    seconds: usize,
    answers: &[u8],
    expected: usize,
    known_failures: &[&str],
) {
    let log = printed(bin, crtc, seconds, answers);
    let results = results(&log);
    let new: Vec<&str> = results
        .iter()
        .filter(|(name, passed)| !passed && !known_failures.contains(&name.as_str()))
        .map(|(name, _)| name.as_str())
        .collect();
    let fixed: Vec<&&str> = known_failures
        .iter()
        .filter(|known| {
            results
                .iter()
                .any(|(name, passed)| *passed && name == *known)
        })
        .collect();
    if !fixed.is_empty() {
        eprintln!("{bin}: these pass now, remove them from the known failures: {fixed:?}");
    }
    assert!(new.is_empty(), "{bin}: new failures {new:?}\n{log}");
    assert!(
        results.len() >= expected,
        "{bin}: {} tests ran, {expected} expected\n{log}",
        results.len()
    );
}

#[test]
#[ignore = "slow: minutes of emulated time"]
fn cpc() {
    check(
        "cpctest.bin",
        CrtcType::Crtc0,
        120,
        &[],
        4,
        &[
            // On Kevin's type 0 CPCs the VSYNC, read on the PPI, still runs 1 us later than bemu ends it
            "CPC int (HSYNC width)",
            // "GA I/O decode test" isn't listed: it gives io_decode an uninitialised BC as its restore
            // hook (every other caller sets it), and bemu jumps to &0000 with it
        ],
    );
}

#[test]
#[ignore = "slow: minutes of emulated time"]
fn ppi() {
    check("ppi.bin", CrtcType::Crtc0, 900, &[], 23, &[]);
}

#[test]
#[ignore = "slow: minutes of emulated time"]
fn psg() {
    check("psg.bin", CrtcType::Crtc0, 900, &[], 20, &[]);
}

#[test]
#[ignore = "slow: minutes of emulated time"]
fn z80() {
    check("cpu.bin", CrtcType::Crtc0, 300, &[], 8, &[]);
}

#[test]
#[ignore = "slow: minutes of emulated time"]
fn z80_in_flags() {
    check("inout.bin", CrtcType::Crtc0, 120, &[], 8, &[]);
}

#[test]
#[ignore = "slow: minutes of emulated time"]
fn asic_crtc_status() {
    check(
        "crtc3_4_status.bin",
        CrtcType::Crtc3,
        300,
        &[],
        5,
        &[
            // both fail on Kevin's 6128+ and type 4 CPC too, the same way ("failed 4 times, remainder
            // ok", "ok, then failed")
            "Vsync end",
            "Cursor active on scanline",
            // it expects STATUS 1's bit 6 to follow the vertical border; bemu keeps it at 1, as
            // ACCC 21.3.4.1 and the real CRTC 3 photo of Shaker DU G8
            "VBlank",
        ],
    );
}

#[test]
#[ignore = "slow: minutes of emulated time"]
fn crtc1_status() {
    check("type1ctrl.bin", CrtcType::Crtc1A, 300, &[], 5, &[]);
}

#[test]
#[ignore = "slow: minutes of emulated time"]
fn rom_decoding() {
    // it asks the machine: 3, a 6128
    check("romtest.bin", CrtcType::Crtc0, 300, b"3", 1, &[]);
}

/// The CPC+'s tests, on a 6128+.
fn check_plus(bin: &str, seconds: usize, expected: usize, known_failures: &[&str]) {
    check(bin, CrtcType::Crtc3, seconds, &[], expected, known_failures);
}

#[test]
#[ignore = "slow: minutes of emulated time"]
fn asic_lock() {
    check_plus("asiclock.bin", 300, 1, &[]);
}

#[test]
#[ignore = "slow: minutes of emulated time"]
fn asic_rom_mapping() {
    check_plus(
        "asicrom.bin",
        300,
        3,
        &[
            // one check reads &5000 with the register page mapped, where no register is, and
            // expects the last byte of the bus: bemu shows the RAM below, which Barbar needs
            // (see validation/hardware_tests/plusholes)
            "RMR2 configs (bit 3,4)",
        ],
    );
}

#[test]
#[ignore = "slow: minutes of emulated time"]
fn asic_registers() {
    check_plus(
        "asictest.bin",
        900,
        22,
        &[
            // its 8K of results run over the firmware's variables from &B600, which change once
            // the interrupts are back
            "sprite ram mask",
        ],
    );
}

#[test]
#[ignore = "slow: minutes of emulated time"]
fn asic_ppi() {
    check_plus("asicppi.bin", 900, 21, &[]);
}

#[test]
#[ignore = "slow: minutes of emulated time"]
fn asic_sound_dma() {
    check_plus(
        "dmatest.bin",
        900,
        25,
        &[
            // open: it expects channel 1's flag in the handler, then none for channel 2 (its source:
            // "gx4000 shows 0 here!?"). bemu serves the raster interrupt left pending since line
            // 100 first, before the DMA's line, for both; ACE-DL shows both flags
            "dma int request test (dcsr bits)",
            // with R0=0 the ASIC still does one round of the DMA; bemu, as ACE-DL, does none
            "CRTC R0 length and dma",
            // luck: once the ASIC is locked again they write &A0 to the Gate Array, the lower ROM
            // comes on over their results at &2000, and the verdict reads it unless one of the
            // firmware's interrupts has turned it off before (it then prints "got 20 - OK" under
            // its FAIL)
            "dma ay write all",
            "dma restore ay",
        ],
    );
}

#[test]
#[ignore = "slow: minutes of emulated time"]
fn asic_raster_interrupt() {
    check_plus(
        "pritest.bin",
        1600,
        20,
        &[
            // unfinished: it compares the count the test before it left with 4
            "PRI (enable norm during pri int handler)",
            // it expects vector 6; Kevin's note beside it says that his machine gave 4 or 6, the
            // vectored interrupt bug (see `Asic::acknowledge`)
            "im2 vector (pri)",
            // the same, and one R52 interrupt a frame where there are six
            "im2 vector (norm)",
        ],
    );
}

#[test]
#[ignore = "slow: minutes of emulated time"]
fn z80_interrupted_instructions() {
    check("itest.bin", CrtcType::Crtc0, 900, &[], 490, &[]);
}

/// Whatever key is pressed, as shipped, it tests the ASIC's CRTC.
#[test]
#[ignore = "very slow: over three hours of emulated time, almost four on the host"]
fn asic_crtc() {
    check_plus(
        "crtctest.bin",
        14_000,
        22,
        &[
            // it loads &F782 in BC before it notes the port it has just tried: &F782 is all it
            // ever sees
            "I/O decode test-1111011110000010",
            // it keeps bit 0 of what it reads and expects &FF
            "vsync r8 htot/2 test",
            // open, the interlace modes: the VSYNC is a line away from where it expects it, and 3 of
            // the 32 frame lengths are a line off
            "vsync r8 test (r8=1)",
            "vsync r8 test (r8=3)",
            "R8 - count lines",
        ],
    );
}
