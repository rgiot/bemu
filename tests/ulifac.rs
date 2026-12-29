//! The ULIfAC on a whole machine, plugged as the menus and the command line plug it: a ROM of its
//! board found by the firmware, the RAM of each mode banked, the 464 that starts as a 6128.
#![cfg(feature = "ext-ulifac")]

use crate::common;
use bemu::commands::{cards, DeviceFiles};
use bemu::motherboard::{CpcModel, Motherboard, MotherboardBuilder, Precision};
use bemu::ulifac::{Mode, Ulifac};
use bemu::z80::{HasValue, Reg16};

/// A `model` with the card as `files` have it.
fn machine(model: CpcModel, files: &DeviceFiles) -> Motherboard {
    let mut builder = MotherboardBuilder::default();
    builder.set_model(model);
    let mut mb = builder.build();
    cards::fit_ulifac(&mut mb, files).unwrap();
    mb
}

fn in_mode(mode: Mode) -> DeviceFiles {
    let mut files = DeviceFiles::default();
    (files.ulifac_board, files.ulifac_dual) = (mode != Mode::Ram, mode == Mode::Dual);
    files
}

fn card(mb: &mut Motherboard) -> &mut Ulifac {
    mb.expansion_port_mut().and_then(|port| port.device_mut::<Ulifac>()).unwrap()
}

fn screen(mb: &Motherboard) -> String {
    common::screen_lines(mb).join("\n")
}

/// A background ROM that says it is there when the firmware starts it: its text is at &C100.
fn rom() -> Vec<u8> {
    let program = cpclib_macros::assemble!(
        "
        org 0xc000
        db 1, 1, 0, 0
        dw names
        jp start
names
        db 0x55, 0x4c, 0xc9, 0
start
        push hl
        ld hl,0xc100
show
        ld a,(hl) : or a : jr z,shown
        call 0xbb5a
        inc hl
        jr show
shown
        pop hl
        scf
        ret
        "
    );
    let mut rom = program.to_vec();
    rom.resize(0x100, 0);
    rom.extend(b" A ROM of the board\r\n\0");
    rom
}

/// A ROM file in a slot is an upper ROM of the 6128 in ROM mode, which its firmware starts; in RAM
/// mode the board is off. The same at both precisions.
#[test]
fn a_rom_of_the_board_is_found_when_the_6128_starts() {
    let file = std::env::temp_dir().join(format!("bemu-ulifac-{}.rom", std::process::id()));
    std::fs::write(&file, rom()).unwrap();
    for (mode, found) in [(Mode::Rom32, true), (Mode::Dual, true), (Mode::Ram, false)] {
        let mut files = in_mode(mode);
        files.ulifac_roms.insert(5, file.display().to_string());
        let mut screens = Vec::new();
        for precision in [Precision::Ga, Precision::Nop] {
            let mut mb = machine(CpcModel::Cpc6128, &files);
            mb.set_precision(precision);
            assert_eq!(card(&mut mb).mode(), mode);
            common::run_us(&mut mb, 4_000_000);
            let screen = screen(&mb);
            assert!(screen.contains("BASIC 1.1"), "{mode:?} {precision:?}: {screen}");
            assert_eq!(screen.contains("A ROM of the board"), found, "{mode:?} {precision:?}: {screen}");
            screens.push(screen);
        }
        assert_eq!(screens[0], screens[1], "{mode:?}");
    }
    std::fs::remove_file(&file).unwrap();
}

/// The bytes written to &7Fxx that choose each 16K of an expansion of `pages` 64K.
fn codes(pages: u8) -> Vec<u8> {
    (0..pages).flat_map(|page| (4..8).map(move |bank| 0xc0 | page << 3 | bank)).collect()
}

/// Each 16K of the expansion (its codes are at &8100, 0 after them) takes its code at &4000,
/// then all are read again and noted from &9000 on; the CPC's own &4000 is noted after them.
fn banks() -> &'static [u8] {
    cpclib_macros::assemble!(
        "
        org 0x8000
        di
        ld b,0x7f
        ld a,0xc0 : out (c),a
        ld a,0x55 : ld (0x4000),a
        ld hl,0x8100
put_next
        ld a,(hl) : inc hl
        or a : jr z,all_put
        out (c),a
        ld (0x4000),a
        jr put_next
all_put
        ld hl,0x8100
        ld de,0x9000
read_next
        ld a,(hl) : inc hl
        or a : jr z,all_read
        out (c),a
        ld a,(0x4000) : ld (de),a : inc de
        jr read_next
all_read
        ld a,0xc0 : out (c),a
        ld a,(0x4000) : ld (de),a
stay
        jr stay
        "
    )
}

/// What [`banks`] notes on `mb` for an expansion of `pages` 64K.
fn banked(mb: &mut Motherboard, pages: u8) -> Vec<u8> {
    let mut codes = codes(pages);
    codes.push(0);
    mb.write_buffer(0x8000, banks());
    mb.write_buffer(0x8100, &codes);
    mb.cpu_mut().reg16_mut(Reg16::Pc).set(0x8000);
    common::run_us(mb, 20_000);
    (0..codes.len() as u16).map(|at| mb.read_byte(0x9000 + at)).collect()
}

/// The RAM mode is an expansion of 512K, the dual mode one of 256K (192K on a 464); with the 32
/// ROMs the machine has its own RAM.
#[test]
fn each_mode_brings_its_ram() {
    for (model, mode, kb) in [
        (CpcModel::Cpc6128, Mode::Ram, 576),
        (CpcModel::Cpc464, Mode::Ram, 576),
        (CpcModel::Cpc6128, Mode::Dual, 320),
        (CpcModel::Cpc464, Mode::Dual, 256),
        (CpcModel::Cpc6128, Mode::Rom32, 128),
        (CpcModel::Cpc464, Mode::Rom32, 64),
    ] {
        for precision in [Precision::Ga, Precision::Nop] {
            let mut mb = machine(model, &in_mode(mode));
            mb.set_precision(precision);
            assert_eq!(mb.total_ram_kb(), kb, "{model:?} {mode:?}");
            let pages = (kb / 64 - 1) as u8;
            let mut expected = codes(pages);
            expected.push(0x55);
            if pages == 0 {
                // no expansion: &C4 chooses nothing, the CPC's own &4000 takes it
                assert_eq!(banked(&mut mb, 1), [0xc7, 0xc7, 0xc7, 0xc7, 0xc7], "{model:?} {mode:?} {precision:?}");
            } else {
                assert_eq!(banked(&mut mb, pages), expected, "{model:?} {mode:?} {precision:?}");
            }
        }
    }
}

/// The RAM/ROM button on the machine: the RAM of the mode it goes to, by the card's own switch.
#[test]
fn the_button_changes_the_ram_with_the_mode() {
    let mut mb = machine(CpcModel::Cpc6128, &in_mode(Mode::Ram));
    assert_eq!(card(&mut mb).press_ram_rom(), Mode::Rom32);
    cards::fit_ulifac_ram(&mut mb).unwrap();
    assert_eq!(mb.total_ram_kb(), 128);
    card(&mut mb).press_ram_rom();
    cards::fit_ulifac_ram(&mut mb).unwrap();
    assert_eq!(mb.total_ram_kb(), 576);
    mb.unplug_expansion::<Ulifac>();
    cards::fit_ulifac_ram(&mut mb).unwrap();
    assert_eq!(mb.total_ram_kb(), 128, "its RAM goes with it");
}

/// The configuration &C3: the CPC's screen memory at &4000, a 16K of the expansion at &C000. What
/// is read is noted at &9000.
fn c3() -> &'static [u8] {
    cpclib_macros::assemble!(
        "
        org 0x8000
        di
        ld b,0x7f
        ld a,0x8c : out (c),a
        ld a,0xc0 : out (c),a
        ld a,0x11 : ld (0xc000),a
        ld a,0xc3 : out (c),a
        ld a,(0x4000) : ld (0x9000),a
        ld a,0x22 : ld (0xc000),a
        ld a,0x33 : ld (0x4001),a
        ld a,0xc0 : out (c),a
        ld a,(0xc000) : ld (0x9001),a
        ld a,(0xc001) : ld (0x9002),a
        ld a,0xc7 : out (c),a
        ld a,(0x4000) : ld (0x9003),a
        ld a,0xc0 : out (c),a
stay
        jr stay
        "
    )
}

/// A 464 in dual mode has the configuration &C3 as a 6128 has it; with the 32 ROMs it has no
/// banking at all.
#[test]
fn the_dual_mode_gives_a_464_the_configuration_c3() {
    for precision in [Precision::Ga, Precision::Nop] {
        let noted = |mode| {
            let mut mb = machine(CpcModel::Cpc464, &in_mode(mode));
            mb.set_precision(precision);
            mb.write_buffer(0x8000, c3());
            mb.cpu_mut().reg16_mut(Reg16::Pc).set(0x8000);
            common::run_us(&mut mb, 2_000);
            let noted: [u8; 4] = std::array::from_fn(|at| mb.read_byte(0x9000 + at as u16));
            noted
        };
        // the screen's first byte seen at &4000, kept under the expansion's, its second byte written
        // through &4001, and the expansion's 16K seen again with &C7
        assert_eq!(noted(Mode::Dual), [0x11, 0x11, 0x33, 0x22], "{precision:?}");
        assert_eq!(noted(Mode::Rom32), [0x00, 0x22, 0x00, 0x00], "{precision:?}");
    }
}

/// What |6128 does on the real card: a 464 in dual mode with the 6128's firmware as the lower ROM
/// (slot 0) and its BASIC as upper ROM 0 (slot 1) starts as a 6128.
#[test]
fn a_464_starts_with_the_firmware_and_the_basic_of_the_board() {
    let mut files = in_mode(Mode::Dual);
    files.ulifac_lower = true;
    files.ulifac_roms.insert(0, "inner://os6128".into());
    files.ulifac_roms.insert(1, "inner://basic6128".into());
    let mut mb = machine(CpcModel::Cpc464, &files);
    common::run_us(&mut mb, 4_000_000);
    let screen = screen(&mb);
    assert!(screen.contains("Amstrad 128K Microcomputer") && screen.contains("BASIC 1.1"), "{screen}");
    // the button: the 464 again, with 512K
    card(&mut mb).press_ram_rom();
    cards::fit_ulifac_ram(&mut mb).unwrap();
    mb.restart();
    common::run_us(&mut mb, 4_000_000);
    assert!(self::screen(&mb).contains("BASIC 1.0"), "{}", self::screen(&mb));
}

/// A program of the CPC talks to the serial port and asks the board how it is configured.
#[test]
fn a_program_reads_and_writes_the_ports() {
    let program = cpclib_macros::assemble!(
        "
        org 0x8000
        di
        ld bc,0xef00 : ld a,205 : out (c),a
        in a,(c) : ld (0x9000),a
        ld a,196 : out (c),a
        in a,(c) : ld (0x9001),a
        ld bc,0xfbd1
again
        in a,(c) : dec a : jr z,again
        dec c
        in a,(c) : ld (0x9002),a
        out (c),a
        inc c
        in a,(c) : ld (0x9003),a
stay
        jr stay
        "
    );
    for precision in [Precision::Ga, Precision::Nop] {
        let mut files = in_mode(Mode::Rom32);
        files.ulifac_roms.insert(5, "inner://amsdos".into());
        let mut mb = machine(CpcModel::Cpc6128, &files);
        mb.set_precision(precision);
        mb.write_buffer(0x8000, program);
        mb.cpu_mut().reg16_mut(Reg16::Pc).set(0x8000);
        common::run_us(&mut mb, 2_000);
        assert_eq!(mb.read_byte(0x9002), 0, "{precision:?}: it waits for a byte");
        card(&mut mb).receive(b"K");
        common::run_us(&mut mb, 2_000);
        let noted: [u8; 4] = std::array::from_fn(|at| mb.read_byte(0x9000 + at as u16));
        // slot 5 is enabled, the ROM mode, the byte received, and none after it
        assert_eq!(noted, [170, 2, b'K', 1], "{precision:?}");
        assert_eq!(card(&mut mb).take_sent(), b"K", "{precision:?}: sent back");
    }
}
