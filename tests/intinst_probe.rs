//! INTINST (validation/hardware_tests/intinst): after which copy of a run of one instruction the
//! interrupt is taken, the run shifted by 0 to 7 us. Run on a bare machine, in seconds, instead
//! of through the disc and BASIC: the program takes over the machine while it measures, and its
//! calls to the firmware (the text it prints, the key it waits for) are served here.
//!
//! No real machine was photographed yet: the tables below are what bemu gives, kept so that a
//! change of the interrupt's timing shows (validation/hardware_tests/intinst/README.md has them
//! next to the other emulators').

use bemu::crtc::CrtcType;
use bemu::motherboard::MotherboardBuilder;
use bemu::z80::{HasValue, Reg16, Reg8};

const TXT_OUTPUT: u16 = 0xbb5a;
const KM_WAIT_CHAR: u16 = 0xbb06;

/// What INTINST prints on a 6128 with `crtc`.
fn printed(crtc: CrtcType) -> String {
    let bin = include_bytes!("../validation/hardware_tests/intinst/INTINST.BIN");
    let mut builder = MotherboardBuilder::default();
    builder
        .set_crtc(crtc)
        .disable_lower_rom()
        .disable_upper_rom()
        .enable_interruptions();
    let mut mb = builder.build();
    mb.write_buffer(0x4000, &bin[128..]);
    // (the firmware's interrupt handler, which the program puts back when it has measured)
    mb.write_buffer(0x0038, &[0xfb, 0xc9]);
    mb.cpu_mut().reg16_mut(Reg16::Sp).set(0xbf00);
    mb.set_pc(0x4000);
    mb.set_video(false);
    let mut text = String::new();
    let limit = 4_000_000usize * 60;
    let start = mb.t_state_counter().value();
    loop {
        assert!(
            mb.t_state_counter().value() - start < limit,
            "INTINST did not end: {text}"
        );
        match mb.cpu().reg16(Reg16::Pc).value() {
            KM_WAIT_CHAR => break,
            TXT_OUTPUT => {
                text.push(mb.cpu().reg8(Reg8::A).value() as char);
                // (the firmware's RET)
                let sp = mb.cpu().reg16(Reg16::Sp).value();
                let back = mb.read_word(sp);
                mb.cpu_mut().reg16_mut(Reg16::Sp).set(sp.wrapping_add(2));
                mb.set_pc(back);
            }
            _ => mb.execute_next_opcode_no_video(),
        }
    }
    text.replace('\r', "").replace('\u{c}', "")
}

/// The rows of INTINST: the name, then the eight counts.
fn rows(text: &str) -> Vec<&str> {
    text.lines()
        .skip(2)
        .take_while(|line| !line.starts_with('!'))
        .collect()
}

/// A CRTC 1, where the interrupt comes a tick later: the instructions that end on a memory write
/// and have no index register (INC (HL), RLC (HL), LD (HL),A, LD (nn),A, PUSH HL) look at /INT
/// one T-state more, and keep the other types' row.
const CRTC_1: &str = "\
NOP          66 65 64 63 62 61 60 5F
LD A,(nn)    1A 1A 1A 19 19 19 19 18
EX (SP),HL   12 11 11 11 11 11 11 10
SET 0,(IX+0) 0F 0F 0F 0F 0F 0E 0E 0E
BIT 0,(IX+0) 11 11 11 11 11 11 10 10
CP (IX+0)    15 15 15 14 14 14 14 14
LD (IX+0),n  12 11 11 11 11 11 11 10
DEC DE       34 33 33 32 32 31 31 30
ADD HL,DE    23 22 22 22 21 21 21 20
INC (HL)     22 22 22 21 21 21 20 20
RLC (HL)     1A 1A 19 19 19 19 18 18
LDI          15 15 15 14 14 14 14 14
IN A,(C)     1A 1A 1A 19 19 19 19 18
LD HL,(nn)   15 15 15 14 14 14 14 14
DJNZ next    1A 1A 19 19 19 19 18 18
LD (HL),A    33 33 32 32 31 31 30 30
LD (IX+0),A  15 15 15 14 14 14 14 14
LD A,(IX+0)  15 15 15 14 14 14 14 14
LD (nn),A    1A 1A 19 19 19 19 18 18
PUSH HL      1A 1A 19 19 19 19 18 18
RLD          15 15 15 14 14 14 14 14";

/// A CRTC 0 or 2.
const CRTC_0_AND_2: &str = "\
NOP          66 65 64 63 62 61 60 5F
LD A,(nn)    1A 1A 19 19 19 19 18 18
EX (SP),HL   12 11 11 11 11 11 11 10
SET 0,(IX+0) 0F 0F 0F 0F 0E 0E 0E 0E
BIT 0,(IX+0) 11 11 11 11 11 11 10 10
CP (IX+0)    15 15 14 14 14 14 14 13
LD (IX+0),n  11 11 11 11 11 11 10 10
DEC DE       34 33 33 32 32 31 31 30
ADD HL,DE    22 22 22 21 21 21 20 20
INC (HL)     22 22 22 21 21 21 20 20
RLC (HL)     1A 1A 19 19 19 19 18 18
LDI          15 15 15 14 14 14 14 14
IN A,(C)     1A 1A 19 19 19 19 18 18
LD HL,(nn)   15 15 14 14 14 14 14 13
DJNZ next    1A 1A 19 19 19 19 18 18
LD (HL),A    33 33 32 32 31 31 30 30
LD (IX+0),A  15 15 14 14 14 14 14 13
LD A,(IX+0)  15 15 14 14 14 14 14 13
LD (nn),A    1A 1A 19 19 19 19 18 18
PUSH HL      1A 1A 19 19 19 19 18 18
RLD          15 15 14 14 14 14 14 13";

#[test]
#[ignore = "slow in a debug build (40 s): cargo test --release --test it intinst_probe:: -- --include-ignored"]
fn the_tables_are_the_ones_kept() {
    for (crtc, kept) in [
        (CrtcType::Crtc0, CRTC_0_AND_2),
        (CrtcType::Crtc1A, CRTC_1),
        (CrtcType::Crtc1B, CRTC_1),
        (CrtcType::Crtc2, CRTC_0_AND_2),
    ] {
        let text = printed(crtc);
        let got = rows(&text);
        let kept: Vec<&str> = kept.lines().collect();
        assert_eq!(got, kept, "{crtc:?}:\n{text}");
    }
}

#[test]
#[ignore = "prints the tables: cargo test --test it intinst_probe:: -- --ignored --nocapture"]
fn print_the_tables() {
    for crtc in [
        CrtcType::Crtc0,
        CrtcType::Crtc1A,
        CrtcType::Crtc1B,
        CrtcType::Crtc2,
    ] {
        println!("{crtc:?}\n{}", printed(crtc));
    }
}
