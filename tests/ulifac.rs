//! The ULIfAC on a whole machine, plugged as the menus and the command line plug it: a ROM of its
//! board found by the firmware, the RAM of each mode banked, the 464 that starts as a 6128.
#![cfg(feature = "ext-ulifac")]

use crate::common;
use bemu::commands::{cards, DeviceFiles};
use bemu::fdc::FdcDrive;
use bemu::motherboard::{CpcModel, Motherboard, MotherboardBuilder, Precision};
use bemu::ulifac::{Mode, Ulifac};
use bemu::z80::{HasValue, Reg16};
use bemu_ext_ulifac::streams::Stream;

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
        // (5 is the card's own)
        files.ulifac_roms.insert(6, file.display().to_string());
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

/// The machine runs for `us`, what the card asks of it done at each frame's time, as a host does.
fn run(mb: &mut Motherboard, us: u64) {
    for _ in 0..us.div_ceil(20_000) {
        cards::serve_ulifac(mb);
        common::run_us(mb, 20_000);
    }
}

/// `text` typed at the keyboard, then the machine runs for `then_us`.
fn typed(mb: &mut Motherboard, text: &str, then_us: u64) {
    let mut typist = bemu::typist::Typist::new(text, 0.0, Default::default());
    while !typist.is_done() {
        typist.update(mb);
        run(mb, 5_000);
    }
    run(mb, then_us);
}

/// `text` typed, then the machine runs until `done` says so, for `at_most_us`.
fn typed_until(mb: &mut Motherboard, text: &str, at_most_us: u64, done: impl Fn(&Motherboard) -> bool) {
    typed(mb, text, 0);
    for _ in 0..at_most_us / 200_000 {
        if done(mb) {
            return;
        }
        run(mb, 200_000);
    }
    panic!("{text}: {}", screen(mb));
}

/// `key` pressed, again and again, until `done` says so.
fn pressed(mb: &mut Motherboard, key: &str, done: impl Fn(&Motherboard) -> bool) {
    for _ in 0..12 {
        if done(mb) {
            return;
        }
        typed(mb, key, 1_000_000);
    }
    panic!("{key}: {}", screen(mb));
}

/// A 6128 with the card in RAM mode, started.
fn started(files: &DeviceFiles) -> Motherboard {
    let mut mb = machine(CpcModel::Cpc6128, files);
    run(&mut mb, 3_000_000);
    mb
}

/// A folder of the host with `files`, as the card's USB key.
fn key(name: &str, files: &[(&str, &[u8])]) -> (std::path::PathBuf, DeviceFiles) {
    let folder = std::env::temp_dir().join(format!("bemu-ulifac-it-{}-{name}", std::process::id()));
    let _ = std::fs::remove_dir_all(&folder);
    std::fs::create_dir_all(&folder).unwrap();
    for (file, content) in files {
        std::fs::write(folder.join(file), content).unwrap();
    }
    let mut devices = DeviceFiles::default();
    devices.ulifac_usb = Some(folder.clone());
    (folder, devices)
}

/// The card's own ROM starts with the CPC, and its commands answer: |HELP is an overlay the
/// microcontroller brings, |STAT its report.
#[test]
fn the_cards_rom_says_what_it_is() {
    let mut mb = started(&DeviceFiles::default());
    let banner = screen(&mb);
    assert!(banner.contains("ULIfAC Enhanced (5)") && banner.contains("512Kb Ram"), "{banner}");
    typed(&mut mb, "MODE 2\n|STAT\n", 1_000_000);
    let report = screen(&mb);
    for line in ["Interface Rom Number:5", "765 FDC Emulation:OFF", "DOS Emulation:AMSDOS"] {
        assert!(report.contains(line), "{line}: {report}");
    }
    typed(&mut mb, "MODE 2\n|HELP\n", 2_000_000);
    let help = screen(&mb);
    assert!(help.contains("|CAT") && help.contains("|FDC"), "{help}");
}

/// The key is found when the CPC starts: CAT, RUN, SAVE and |CD are about the folder of the host.
#[test]
fn the_files_of_the_key_are_catalogued_run_and_saved() {
    let (folder, files) = key("files", &[("HELLO.BAS", b"10 PRINT \"FROM\";\" THE KEY\"\r\n")]);
    std::fs::create_dir_all(folder.join("GAMES")).unwrap();
    std::fs::write(folder.join("GAMES").join("INSIDE.BAS"), b"10 PRINT 1\r\n").unwrap();
    let mut mb = started(&files);
    assert!(card(&mut mb).usb() && card(&mut mb).direct(), "{}", screen(&mb));
    typed(&mut mb, "MODE 2\nCAT\n", 2_000_000);
    let root = screen(&mb);
    assert!(root.contains("HELLO") && root.contains("GAMES"), "{root}");
    typed(&mut mb, "RUN\"HELLO\n", 3_000_000);
    assert!(screen(&mb).contains("FROM THE KEY"), "{}", screen(&mb));
    // (the card's AMSDOS writes the name as it is typed, without the extension of BASIC)
    typed(&mut mb, "SAVE\"KEPT\n", 3_000_000);
    let kept = std::fs::read(folder.join("KEPT")).unwrap_or_else(|e| panic!("{e}: {}", screen(&mb)));
    // (an AMSDOS header, the tokens after it)
    assert!(kept.len() > 0x80 && kept.windows(8).any(|text| text == b" THE KEY"), "{kept:02x?}");
    typed(&mut mb, "NEW\nLOAD\"KEPT\nLIST\n", 3_000_000);
    assert!(screen(&mb).contains("10 PRINT"), "{}", screen(&mb));
    typed(&mut mb, "|CD,\"GAMES\"\nMODE 2\nCAT\n", 2_000_000);
    assert_eq!(card(&mut mb).folder(), "/GAMES");
    let inside = screen(&mb);
    assert!(inside.contains("INSIDE") && !inside.contains("HELLO"), "{inside}");
    std::fs::remove_dir_all(folder).unwrap();
}

/// |MG names a disc image of the key and |FDC gives it to the FDC: the CPC's own AMSDOS reads it,
/// and what it writes is in the file of the key.
#[test]
fn a_disc_image_of_the_key_is_the_fdcs() {
    let mut disc = bemu::disc_image::DiscImage::formatted_data();
    bemu_media::amsdos::add_file(&mut disc, "ONDISC.BAS", b"10 PRINT \"FROM\";\" THE DISC\"\r\n", false).unwrap();
    let before = disc.to_bytes();
    let (folder, files) = key("disc", &[("DISC.DSK", &before)]);
    let mut mb = started(&files);
    typed(&mut mb, "MODE 2\n|MG,\"DISC.DSK\"\n|FDC\n", 2_000_000);
    assert!(card(&mut mb).fdc() && card(&mut mb).has_image_mounted(), "{}", screen(&mb));
    typed_until(&mut mb, "CAT\n", 8_000_000, |mb| screen(mb).contains("free"));
    let catalogue = screen(&mb);
    assert!(catalogue.contains("Drive A") && catalogue.contains("ONDISC"), "{catalogue}");
    typed_until(&mut mb, "RUN\"ONDISC\n", 8_000_000, |mb| screen(mb).contains("FROM THE DISC"));
    let image = || std::fs::read(folder.join("DISC.DSK")).unwrap();
    // (the file is written once the motor has stopped)
    typed_until(&mut mb, "SAVE\"WRITTEN\n", 15_000_000, |_| image() != before);
    assert!(image().windows(8).any(|name| name == b"WRITTEN "), "{}", screen(&mb));
    // turned off, the drive is left empty and the files are the key's again
    typed(&mut mb, "|EN\nMODE 2\nCAT\n", 3_000_000);
    assert!(!card(&mut mb).has_image_mounted() && screen(&mb).contains("DISC"), "{}", screen(&mb));
    std::fs::remove_dir_all(folder).unwrap();
}

/// An image that is not on the key: the emulation does not start.
#[test]
fn a_disc_image_that_is_not_there_is_refused() {
    let (folder, files) = key("nodisc", &[("HELLO.TXT", b"hello")]);
    let mut mb = started(&files);
    typed(&mut mb, "MODE 2\n|MG,\"NONE.DSK\"\n|FDC\n", 2_000_000);
    assert!(screen(&mb).contains("Image file not found"), "{}", screen(&mb));
    assert!(!card(&mut mb).fdc() && !card(&mut mb).has_image_mounted());
    std::fs::remove_dir_all(folder).unwrap();
}

/// |MROM writes a ROM file in a slot through the RAM, |SW goes to the ROM mode and resets the CPC,
/// whose firmware starts the ROM.
#[test]
fn a_rom_put_in_a_slot_by_mrom_starts_after_sw() {
    let mut file = rom();
    file.resize(0x4000, 0);
    let (folder, files) = key("mrom", &[("TEST.ROM", &file)]);
    let mut mb = started(&files);
    typed(&mut mb, "MODE 2\n|MROM,\"TEST.ROM\",6\n", 6_000_000);
    assert!(card(&mut mb).rom(6) == &file[..], "{}", screen(&mb));
    typed(&mut mb, "|SW\n", 5_000_000);
    assert_eq!(card(&mut mb).mode(), Mode::Rom32);
    assert_eq!(mb.total_ram_kb(), 128);
    assert!(screen(&mb).contains("A ROM of the board"), "{}", screen(&mb));
    std::fs::remove_dir_all(folder).unwrap();
}

/// A game of the second chip started by its command: its bytes are where it goes, the CPC runs in it.
fn plays(command: &str, stream: Stream, at: u16) {
    let mut mb = started(&DeviceFiles::default());
    let mut typist = bemu::typist::Typist::new(&format!("{command}\n"), 0.0, Default::default());
    while !typist.is_done() {
        typist.update(&mut mb);
        run(&mut mb, 5_000);
    }
    let game = stream.bytes();
    let entry = &game[..16];
    // (a game may move itself: its first bytes are looked for as soon as it is loaded)
    let mut loaded = false;
    let mut entered = false;
    for _ in 0..100_000 {
        common::run_us(&mut mb, 20);
        loaded |= (0..16).all(|i| mb.read_byte(at + i) == entry[usize::from(i)]);
        let pc = mb.cpu().reg16(Reg16::Pc).value();
        entered |= loaded && (at..at + game.len() as u16).contains(&pc);
        if entered {
            break;
        }
    }
    assert!(loaded && entered, "{command}: loaded {loaded}, {}", screen(&mb));
    // the three of them play in mode 0, where BASIC does not come back by itself
    run(&mut mb, 5_000_000);
    assert_eq!(mb.ga_mode() & 3, 0, "{command} plays");
}

#[test]
fn gala_starts_galachip() {
    plays("|GALA", Stream::Galachip, 0x1388);
}

#[test]
fn pacman_starts_pac_man() {
    plays("|PACMAN", Stream::Pacman, 0x7f00);
}

#[test]
fn kgor_starts_killer_gorilla() {
    plays("|KGOR", Stream::KillerGorilla, 0x4100);
}

/// |6128 on a 464: the firmware and the BASIC of the 6128 in the slots, and the 464 starts as one.
#[test]
fn the_command_6128_makes_a_6128_of_a_464() {
    let mut mb = machine(CpcModel::Cpc464, &DeviceFiles::default());
    run(&mut mb, 3_000_000);
    assert!(screen(&mb).contains("BASIC 1.0") && screen(&mb).contains("ULIfAC"), "{}", screen(&mb));
    typed(&mut mb, "|6128\n", 10_000_000);
    let started = screen(&mb);
    assert!(started.contains("128K") && started.contains("BASIC 1.1"), "{:?}: {started}", card(&mut mb).mode());
}

/// The folders of the key made, gone in, emptied and removed: |UCOPY copies in one, |DEL leaves a
/// name half sent to the USB chip, which |DELD goes on from.
#[test]
fn folders_are_made_filled_and_removed() {
    let (folder, files) = key("folders", &[("TEXT.TXT", b"some text")]);
    let mut mb = started(&files);
    typed(&mut mb, "|MD,\"NEWDIR\"\n", 500_000);
    typed(&mut mb, "|UCOPY,\"TEXT.TXT\",\"/NEWDIR\",\"COPY.TXT\"\n", 1_000_000);
    let copy = folder.join("NEWDIR").join("COPY.TXT");
    assert_eq!(std::fs::read(&copy).ok().as_deref(), Some(&b"some text"[..]), "{}", screen(&mb));
    typed(&mut mb, "|CD,\"NEWDIR\"\n|DEL,\"COPY.TXT\"\n", 1_000_000);
    assert!(!copy.exists(), "{}", screen(&mb));
    typed(&mut mb, "|CD\n|DELD,\"NEWDIR\"\n", 1_000_000);
    assert!(screen(&mb).contains("Directory Deleted") && !folder.join("NEWDIR").exists(), "{}", screen(&mb));
    std::fs::remove_dir_all(folder).unwrap();
}

/// |FM lists the files; the arrows go to one, which RETURN runs.
#[test]
fn the_file_manager_runs_a_file() {
    let program = b"10 PRINT \"FROM\";\" THE MANAGER\"\r\n";
    let (folder, files) = key("manager", &[("A.TXT", b"a"), ("HELLO.BAS", program), ("LAST.TXT", b"z")]);
    let mut mb = started(&files);
    typed_until(&mut mb, "|FM\n", 6_000_000, |mb| screen(mb).contains("LAST"));
    typed(&mut mb, r"\(ARD)", 500_000);
    typed_until(&mut mb, r"\(RET)", 6_000_000, |mb| screen(mb).contains("FROM THE MANAGER"));
    std::fs::remove_dir_all(folder).unwrap();
}

/// |EXT,…,1 puts a program of the key in the disc image, whose file has it.
#[test]
fn a_program_of_the_key_goes_in_a_disc_image() {
    // (|EXT reads the length in the header of AMSDOS)
    let mut disc = bemu::disc_image::DiscImage::formatted_data();
    bemu_media::amsdos::add_file(&mut disc, "HELLO.BIN", &[0xc9; 200], true).unwrap();
    bemu_media::amsdos::set_header(&mut disc, "HELLO.BIN", 2, 0x4000, 0x4000).unwrap();
    let program = bemu_media::amsdos::read_file(&disc, "HELLO.BIN", true).unwrap();
    let blank = bemu::disc_image::DiscImage::formatted_data().to_bytes();
    let (folder, files) = key("ext", &[("HELLO.BIN", &program), ("DISC.DSK", &blank)]);
    let mut mb = started(&files);
    typed(&mut mb, "|MG,\"DISC.DSK\"\n", 500_000);
    typed_until(&mut mb, "|EXT,\"HELLO.BIN\",1\n", 12_000_000, |mb| screen(mb).contains("File Copied"));
    run(&mut mb, 100_000);
    let image = std::fs::read(folder.join("DISC.DSK")).unwrap();
    assert!(image.windows(11).any(|name| name == b"HELLO   BIN"), "{}", screen(&mb));
    std::fs::remove_dir_all(folder).unwrap();
}

/// |R lets the BASIC of the 464 give a command its text: its program ends where the card's does.
#[test]
fn a_464_gives_its_commands_a_text_after_r() {
    let (folder, files) = key("r464", &[("HELLO.TXT", b"hello"), ("OTHER.TXT", b"other")]);
    let mut mb = machine(CpcModel::Cpc464, &files);
    run(&mut mb, 3_000_000);
    typed(&mut mb, "|R\n", 1_500_000);
    typed(&mut mb, "MODE 2\n|CAT,\"H\"\n", 1_500_000);
    let listed = screen(&mb);
    assert!(listed.contains("HELLO") && !listed.contains("OTHER") && !listed.contains("error"), "{listed}");
    std::fs::remove_dir_all(folder).unwrap();
}

/// A folder of the host as the PC of the serial port.
fn pc(name: &str, files: &[(&str, &[u8])]) -> (std::path::PathBuf, DeviceFiles) {
    let (folder, mut devices) = key(name, files);
    devices.ulifac_usb = None;
    devices.ulifac_serial = Some(format!("pc={}", folder.display()));
    (folder, devices)
}

/// The PC's folder, once |EN is given: its files are read, run and written.
#[test]
fn the_files_of_the_pc_are_catalogued_run_and_saved() {
    let (folder, files) = pc("pc", &[("HELLO.BAS", b"10 PRINT \"FROM\";\" THE PC\"\r\n")]);
    let mut mb = started(&files);
    typed(&mut mb, "MODE 2\n|EN\nCAT\n", 1_500_000);
    assert!(screen(&mb).contains("HELLO"), "{}", screen(&mb));
    typed_until(&mut mb, "RUN\"HELLO.BAS\n", 5_000_000, |mb| screen(mb).contains("FROM THE PC"));
    typed(&mut mb, "SAVE\"KEPT\n", 2_000_000);
    let kept = std::fs::read(folder.join("KEPT")).unwrap_or_else(|e| panic!("{e}: {}", screen(&mb)));
    assert!(kept.windows(7).any(|text| text == b" THE PC"), "{kept:02x?}");
    std::fs::remove_dir_all(folder).unwrap();
}

/// |2PC sends the files chosen on the floppy to the PC, |2CPC writes on it those the PC sends.
#[test]
fn files_go_from_the_floppy_to_the_pc_and_back() {
    let (folder, files) = pc("2pc", &[]);
    let mut mb = started(&files);
    let mut disc = bemu::disc_image::DiscImage::formatted_data();
    bemu_media::amsdos::add_file(&mut disc, "ONDISC.TXT", b"text of the disc\r\n", false).unwrap();
    mb.insert_disc(FdcDrive::A, Some(disc));
    card(&mut mb).pc_mut().unwrap().receive_files(true);
    typed_until(&mut mb, "|2PC\n", 8_000_000, |mb| screen(mb).contains("Files to transfer"));
    // (its program looks at the keys from time to time: each is pressed until it is seen)
    pressed(&mut mb, " ", |mb| screen(mb).contains("transfer:ONDISC"));
    pressed(&mut mb, r"\(RET)", |_| folder.join("ONDISC.TXT").exists());
    let sent = std::fs::read(folder.join("ONDISC.TXT")).unwrap_or_else(|e| panic!("{e}: {}", screen(&mb)));
    assert!(sent.starts_with(b"text of the disc\r\n"), "{sent:02x?}");

    let mut mb = started(&files);
    mb.insert_disc(FdcDrive::A, Some(bemu::disc_image::DiscImage::formatted_data()));
    card(&mut mb).pc_mut().unwrap().give("GIVEN.TXT", b"given by the PC\r\n", None).unwrap();
    let written = |mb: &Motherboard| {
        mb.fdc().image(FdcDrive::A).is_some_and(|disc| disc.to_bytes().windows(11).any(|name| name == b"GIVEN   TXT"))
    };
    typed_until(&mut mb, "|2CPC\n", 12_000_000, written);
    std::fs::remove_dir_all(folder).unwrap();
}

/// |WF,1 has the WiFi module join the network and connect to a host, whose bytes are then the
/// serial port's; what it was told is in the EEPROM.
#[test]
fn wf_connects_the_wifi_module_to_a_host() {
    use std::io::{Read, Write};
    let host = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let port = host.local_addr().unwrap().port();
    let heard = std::thread::spawn(move || {
        let (mut stream, _) = host.accept().unwrap();
        // (|EN, which |WF ends with, says so to the PC: 3 bytes)
        let mut came = [0; 5];
        stream.read_exact(&mut came).unwrap();
        stream.write_all(b"yo").unwrap();
        came
    });
    let mut files = DeviceFiles::default();
    files.ulifac_serial = Some("wifi".to_owned());
    let mut mb = started(&files);
    typed(&mut mb, "|WF,1\n", 1_000_000);
    for answer in ["home\n", "secret\n", "127.0.0.1\n"] {
        typed(&mut mb, answer, 400_000);
    }
    typed(&mut mb, &format!("{port}\n"), 1_000_000);
    typed_until(&mut mb, "yy", 15_000_000, |mb| screen(mb).contains("Module connected"));
    // (the settings end with the port)
    let saved = card(&mut mb).eeprom_text();
    assert!(saved.contains(&port.to_string().bytes().map(|b| format!("{b:02X}")).collect::<String>()), "{saved}");
    typed(&mut mb, "\nOUT &FBD0,104:OUT &FBD0,105\n", 500_000);
    assert_eq!(&heard.join().unwrap(), b"\x98\x02\x02hi", "{}", screen(&mb));
}

/// |TER sends what is typed to the WiFi module once RETURN is held, and shows its answer in its
/// other window (light on dark: read with the screen inverted).
#[test]
fn the_terminal_talks_to_the_wifi_module() {
    let mut files = DeviceFiles::default();
    files.ulifac_serial = Some("wifi".to_owned());
    let mut mb = started(&files);
    typed_until(&mut mb, "|TER\n", 6_000_000, |mb| screen(mb).contains("to quit"));
    typed(&mut mb, "AT+GMR", 1_000_000);
    let invert = |mb: &mut Motherboard| {
        for at in 0xc000..=0xffff {
            let byte = mb.read_video_ram_byte(at);
            mb.write_base_ram(at, !byte);
        }
    };
    let mut answer = String::new();
    // (its program looks at RETURN from time to time)
    for _ in 0..12 {
        typed(&mut mb, r"\(RET)", 1_000_000);
        invert(&mut mb);
        answer = screen(&mb);
        invert(&mut mb);
        if answer.contains("SDK version") {
            return;
        }
    }
    panic!("{answer}\n{}", screen(&mb));
}
