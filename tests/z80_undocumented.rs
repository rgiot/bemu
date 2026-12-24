//! Undocumented Z80 behaviour the z80test suites of `tests/z80test.rs`
//! found missing, checked instruction by instruction in a few seconds.

use bemu::memory::{Flag, RomConfig};
use bemu::motherboard::MotherboardBuilder;
use bemu::z80::{HasValue, Reg16, Reg8};

const BC: u16 = 0x1234;
const DE: u16 = 0x2345;
const HL: u16 = 0x3456;
const SP: u16 = 0x7000;
const IX: u16 = 0x4567;
const A: u8 = 0x9a;
const CODE: u16 = 0x1000;

/// Runs `code` at CODE (with MEMPTR = &5555 before) and returns MEMPTR
/// after its first instruction.
fn memptr_after(code: &[u8], flags: u8) -> u16 {
    let mut m = MotherboardBuilder::default().build();
    m.force_rom_config(RomConfig {
        lower_rom: Flag::Disable,
        upper_rom: Flag::Disable,
        rom_number: 0,
        lower_rom_page: 0,
        lower_rom_quarter: 0,
        upper_rom_page: 1,
    });
    m.write_buffer(CODE, code);
    // a return address and data on the stack
    m.write_buffer(SP, &[0x34, 0x12]);
    let cpu = m.cpu_mut();
    cpu.reg16_mut(Reg16::Pc).set(CODE);
    cpu.reg16_mut(Reg16::Bc).set(BC);
    cpu.reg16_mut(Reg16::De).set(DE);
    cpu.reg16_mut(Reg16::Hl).set(HL);
    cpu.reg16_mut(Reg16::Sp).set(SP);
    cpu.reg16_mut(Reg16::Ix).set(IX);
    cpu.reg16_mut(Reg16::Af).set(u16::from(A) << 8 | u16::from(flags));
    cpu.set_memptr(0x5555);
    m.execute_next_opcode_no_video();
    m.cpu().memptr()
}

/// MEMPTR after single instructions, against the rules of "MEMPTR,
/// esoteric register of the Zilog Z80" (boo_boo and Vladimir Kladov), which
/// the z80test MEMPTR suite (`tests/z80test.rs`) checks in hours.
#[test]
fn memptr_follows_the_documented_rules() {
    let lo = |v: u16| v & 0xff;
    let cases: Vec<(&str, Vec<u8>, u8, u16)> = vec![
        ("LD A,(nn)", vec![0x3a, 0x00, 0x20], 0, 0x2001),
        ("LD (nn),A", vec![0x32, 0xff, 0x20], 0, u16::from(A) << 8 | 0x00),
        ("LD A,(BC)", vec![0x0a], 0, BC + 1),
        ("LD A,(DE)", vec![0x1a], 0, DE + 1),
        ("LD (BC),A", vec![0x02], 0, u16::from(A) << 8 | lo(BC + 1)),
        ("LD (DE),A", vec![0x12], 0, u16::from(A) << 8 | lo(DE + 1)),
        ("LD HL,(nn)", vec![0x2a, 0x00, 0x20], 0, 0x2001),
        ("LD (nn),HL", vec![0x22, 0x00, 0x20], 0, 0x2001),
        ("LD BC,(nn)", vec![0xed, 0x4b, 0x00, 0x20], 0, 0x2001),
        ("LD (nn),BC", vec![0xed, 0x43, 0x00, 0x20], 0, 0x2001),
        ("LD SP,(nn)", vec![0xed, 0x7b, 0x00, 0x20], 0, 0x2001),
        ("LD (nn),SP", vec![0xed, 0x73, 0x00, 0x20], 0, 0x2001),
        ("LD IX,(nn)", vec![0xdd, 0x2a, 0x00, 0x20], 0, 0x2001),
        ("LD (nn),IX", vec![0xdd, 0x22, 0x00, 0x20], 0, 0x2001),
        ("EX (SP),HL", vec![0xe3], 0, 0x1234),
        ("EX (SP),IX", vec![0xdd, 0xe3], 0, 0x1234),
        ("ADD HL,BC", vec![0x09], 0, HL + 1),
        ("ADD IX,BC", vec![0xdd, 0x09], 0, IX + 1),
        ("ADC HL,BC", vec![0xed, 0x4a], 0, HL + 1),
        ("SBC HL,BC", vec![0xed, 0x42], 0, HL + 1),
        ("RLD", vec![0xed, 0x6f], 0, HL + 1),
        ("RRD", vec![0xed, 0x67], 0, HL + 1),
        ("JP nn", vec![0xc3, 0x00, 0x20], 0, 0x2000),
        ("JP NZ,nn taken", vec![0xc2, 0x00, 0x20], 0, 0x2000),
        ("JP Z,nn not taken", vec![0xca, 0x00, 0x20], 0, 0x2000),
        ("CALL nn", vec![0xcd, 0x00, 0x20], 0, 0x2000),
        ("CALL Z,nn not taken", vec![0xcc, 0x00, 0x20], 0, 0x2000),
        ("JP (HL)", vec![0xe9], 0, 0x5555),
        ("JR +2", vec![0x18, 0x02], 0, CODE + 4),
        ("JR Z not taken", vec![0x28, 0x02], 0, 0x5555),
        ("DJNZ taken", vec![0x10, 0x02], 0, CODE + 4),
        ("RET", vec![0xc9], 0, 0x1234),
        ("RET Z not taken", vec![0xc8], 0, 0x5555),
        ("RETN", vec![0xed, 0x45], 0, 0x1234),
        ("RETI", vec![0xed, 0x4d], 0, 0x1234),
        ("RST 8", vec![0xcf], 0, 0x0008),
        ("IN A,(n)", vec![0xdb, 0x40], 0, (u16::from(A) << 8 | 0x40) + 1),
        ("OUT (n),A", vec![0xd3, 0x40], 0, u16::from(A) << 8 | 0x41),
        ("IN B,(C)", vec![0xed, 0x40], 0, BC + 1),
        ("OUT (C),B", vec![0xed, 0x41], 0, BC + 1),
        ("CPI", vec![0xed, 0xa1], 0, 0x5555 + 1),
        ("CPD", vec![0xed, 0xa9], 0, 0x5555 - 1),
        ("LDI", vec![0xed, 0xa0], 0, 0x5555),
        ("LDIR repeating", vec![0xed, 0xb0], 0, CODE + 1),
        ("LDDR repeating", vec![0xed, 0xb8], 0, CODE + 1),
        ("CPIR repeating", vec![0xed, 0xb1], 0, CODE + 1),
        ("CPDR repeating", vec![0xed, 0xb9], 0, CODE + 1),
        ("INI", vec![0xed, 0xa2], 0, BC + 1),
        ("IND", vec![0xed, 0xaa], 0, BC - 1),
        ("OUTI", vec![0xed, 0xa3], 0, BC - 0x100 + 1),
        ("OUTD", vec![0xed, 0xab], 0, BC - 0x100 - 1),
        ("LD A,(IX+5)", vec![0xdd, 0x7e, 0x05], 0, IX + 5),
        ("LD (IX+5),A", vec![0xdd, 0x77, 0x05], 0, IX + 5),
        ("LD (IX-2),n", vec![0xdd, 0x36, 0xfe, 0x11], 0, IX - 2),
        ("INC (IX+5)", vec![0xdd, 0x34, 0x05], 0, IX + 5),
        ("BIT 0,(IX+5)", vec![0xdd, 0xcb, 0x05, 0x46], 0, IX + 5),
        ("RES 0,(IX+5),B", vec![0xdd, 0xcb, 0x05, 0x80], 0, IX + 5),
        ("SET 0,(IX+5)", vec![0xdd, 0xcb, 0x05, 0xc6], 0, IX + 5),
        ("RLC (IX+5)", vec![0xdd, 0xcb, 0x05, 0x06], 0, IX + 5),
        ("LD A,(HL)", vec![0x7e], 0, 0x5555),
        ("LD (HL),A", vec![0x77], 0, 0x5555),
        ("INC (HL)", vec![0x34], 0, 0x5555),
        ("RES 0,(HL)", vec![0xcb, 0x86], 0, 0x5555),
        ("BIT 0,(HL)", vec![0xcb, 0x46], 0, 0x5555),
        ("PUSH BC", vec![0xc5], 0, 0x5555),
        ("POP BC", vec![0xc1], 0, 0x5555),
        ("LD BC,nn", vec![0x01, 0x00, 0x20], 0, 0x5555),
        ("LD (HL),n", vec![0x36, 0x20], 0, 0x5555),
        ("EX DE,HL", vec![0xeb], 0, 0x5555),
    ];
    let mut wrong = 0;
    for (name, code, flags, expected) in cases {
        let got = memptr_after(&code, flags);
        if got != expected {
            wrong += 1;
            println!("{name:<22} MEMPTR {got:04x}, expected {expected:04x}");
        }
    }
    assert_eq!(wrong, 0, "instructions leaving a wrong MEMPTR");
}

/// The undocumented DD CB d op / FD CB d op forms with op & 7 != 6 (BIT
/// apart) copy the byte they write into r[op & 7] - H and L, not IXH/IXL.
#[test]
fn indexed_cb_copies_its_result_into_the_register() {
    let regs = [Reg8::B, Reg8::C, Reg8::D, Reg8::E, Reg8::H, Reg8::L, Reg8::F, Reg8::A];
    let mut wrong = 0;
    for op in 0..=255u8 {
        if op & 7 == 6 || (0x40..0x80).contains(&op) {
            continue;
        }
        for prefix in [0xddu8, 0xfd] {
            let mut m = MotherboardBuilder::default().build();
            m.force_rom_config(RomConfig {
                lower_rom: Flag::Disable,
                upper_rom: Flag::Disable,
                rom_number: 0,
                lower_rom_page: 0,
                lower_rom_quarter: 0,
                upper_rom_page: 1,
            });
            m.write_buffer(0x1000, &[prefix, 0xcb, 0x05, op]);
            m.write_byte(0x4005, 0x81);
            let cpu = m.cpu_mut();
            cpu.reg16_mut(Reg16::Pc).set(0x1000);
            cpu.reg16_mut(Reg16::Ix).set(0x4000);
            cpu.reg16_mut(Reg16::Iy).set(0x4000);
            cpu.reg16_mut(Reg16::Bc).set(0x1122);
            cpu.reg16_mut(Reg16::De).set(0x3344);
            cpu.reg16_mut(Reg16::Hl).set(0x5566);
            cpu.reg16_mut(Reg16::Af).set(0x7700);
            m.execute_next_opcode_no_video();
            let memory = m.read_byte(0x4005);
            let r = regs[usize::from(op & 7)];
            let got = m.cpu().reg8(r).value();
            let index = m.cpu().reg16(if prefix == 0xdd { Reg16::Ix } else { Reg16::Iy }).value();
            if got != memory || index != 0x4000 {
                wrong += 1;
                println!("{prefix:02x} cb 05 {op:02x}: memory {memory:02x}, {r:?} {got:02x}, index {index:04x}");
            }
        }
    }
    assert_eq!(wrong, 0, "DD CB / FD CB forms not copying their result");
}
