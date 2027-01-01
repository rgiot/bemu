//! Programs speak to the PicoGX through the addresses they read: one that saves, and its own menu.
#![cfg(feature = "ext-picogx")]

use bemu::motherboard::{CpcModel, Motherboard, MotherboardBuilder, Precision};
use bemu::picogx::PicoGx;
use std::path::{Path, PathBuf};

/// A cartridge that writes "SAVED" in its save, reads it back at &9000 with the byte that is there
/// again once done, then chooses its second block and copies its first byte to &9010.
const SAVER: &[u8] = cpclib_macros::assemble!(
    r#"
	org &8000
	di
	ld sp,&bf00
	ld hl,0 : ld de,&8000 : ld bc,&200 : ldir
	jp start
start
	ld a,(&133c) : ld a,(&25c4) : ld a,(6)
	ld hl,saved : ld b,0
.write	ld a,(hl) : or a : jr z,.written
	ld c,a : ld a,(bc) : inc hl : jr .write
.written
	ld a,(&133c) : ld a,(&25c4) : ld a,(7)
	ld a,(&133c) : ld a,(&25c4) : ld a,(5)
	ld hl,0 : ld de,&9000 : ld bc,6 : ldir
	ld a,(&133c) : ld a,(&25c4) : ld a,(7)
	ld a,(0) : ld (&9008),a
	ld a,(&3ffe)
	ld a,(0) : ld (&9010),a
	jr $
saved	db "SAVED",0
"#
);

/// A cartridge that writes &AA at &9010, and stays there.
const GAME: [u8; 9] = [0xf3, 0x3e, 0xaa, 0x32, 0x10, 0x90, 0x18, 0xfe, 0x00];

fn card(name: &str, files: &[(&str, &[u8])]) -> PathBuf {
    let card = std::env::temp_dir().join(format!("bemu_picogx_{name}_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&card);
    for (file, bytes) in files {
        let path = card.join(file);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, bytes).unwrap();
    }
    card
}

fn machine(picogx: PicoGx, precision: Precision) -> Motherboard {
    let mut builder = MotherboardBuilder::default();
    builder.set_model("6128plus".parse::<CpcModel>().unwrap());
    let mut mb = builder.build();
    mb.set_precision(precision);
    mb.plug_cartridge_device(Box::new(picogx)).unwrap();
    mb.restart();
    mb
}

fn run(mb: &mut Motherboard, milliseconds: usize) {
    let end = mb.t_state_counter().value() + milliseconds * 4_000;
    while mb.t_state_counter().value() < end {
        mb.execute_next_opcode_no_video();
    }
}

fn last(mb: &Motherboard) -> Option<&Path> {
    mb.cartridge_device::<PicoGx>().unwrap().last()
}

#[test]
fn a_cartridge_saves_and_changes_its_block() {
    let mut image = SAVER.to_vec();
    image.resize(0x80000, 0);
    image.push(0xbb);
    let card = card("saver", &[("Dev/Saver.bin", &image), ("PicoGX.cfg", b"[Special]\nAutoFlash=Dev/Saver.bin")]);
    for precision in [Precision::Ga, Precision::Nop] {
        let _ = std::fs::remove_dir_all(card.join("saves"));
        let mut mb = machine(PicoGx::open(&card).unwrap(), precision);
        run(&mut mb, 500);
        let read: Vec<u8> = (0x9000..0x9006).map(|a| mb.read_byte(a)).collect();
        assert_eq!(read, b"SAVED\0", "{precision:?}");
        assert_eq!(mb.read_byte(0x9008), SAVER[0], "{precision:?}: the cartridge is back");
        assert_eq!(mb.read_byte(0x9010), 0xbb, "{precision:?}: the second block");
        let saved = std::fs::read(card.join("saves/Saver.sav")).unwrap();
        assert!(saved.len() == 0x4000 && saved.starts_with(b"SAVED\0"));
    }
    std::fs::remove_dir_all(&card).unwrap();
}

/// A program of a CRO, on the card: it puts its group 7 there, asks which one is, then saves. A
/// group asked for while the save is written or read is not a command, and the page 0 that comes
/// back is the group's.
#[test]
fn a_cro_changes_its_group_and_saves() {
    use bemu::roms::cro::{Cro, Group, Rom, RomKind};
    const MENU: &[u8] = cpclib_macros::assemble!(
        r#"
	org &8000
	di
	ld sp,&bf00
	ld hl,0 : ld de,&8000 : ld bc,&200 : ldir
	jp start
ask	ld a,(&133c) : ld a,(&25c4) : ld a,(&11)
	ld a,(0) : ld (de),a : inc de
	ld a,(0) : ld (de),a : inc de
	ret
start
	ld a,(&133c) : ld a,(&25c4) : ld a,(&10) : ld a,(7)
	ld de,&9000 : call ask
	ld a,(&133c) : ld a,(&25c4) : ld a,(&10) : ld a,(9)
	call ask
	ld a,(&133c) : ld a,(&25c4) : ld a,(6)
	ld a,(&133c) : ld a,(&25c4) : ld a,(&10) : ld a,(0)
	ld a,(&133c) : ld a,(&25c4) : ld a,(7)
	ld a,(&133c) : ld a,(&25c4) : ld a,(5)
	ld a,(&133c) : ld a,(&25c4) : ld a,(&10) : ld a,(0)
	ld a,(0) : ld (&9008),a
	ld a,(&133c) : ld a,(&25c4) : ld a,(7)
	ld a,(0) : ld (&9009),a
	jr $
"#
    );
    let group = |number, page: Vec<u8>| {
        let mut group = Group::new(number, "");
        group.roms = vec![Rom::new(RomKind::Bankable, 0, 0, "", page)];
        group
    };
    let mut menu = MENU.to_vec();
    menu.resize(0x4000, 0);
    let cro = Cro::from(vec![group(0, menu.clone()), group(7, vec![0x77; 0x4000])]).to_bytes();
    let folder = card(
        "cro",
        &[
            ("set.cro", &cro),
            ("plain.bin", &menu),
            ("PicoGX.cfg", b"[Special]\nAutoFlash=set.cro"),
        ],
    );
    let answers = |mb: &Motherboard| {
        (0x9000..0x900a)
            .map(|a| mb.read_byte(a))
            .collect::<Vec<u8>>()
    };
    for precision in [Precision::Ga, Precision::Nop] {
        let _ = std::fs::remove_dir_all(folder.join("saves"));
        let mut mb = machine(PicoGx::open(&folder).unwrap(), precision);
        run(&mut mb, 500);
        let got = answers(&mb);
        assert_eq!(
            got[..4],
            [7, 0, 7, 1],
            "{precision:?}: the group, and no group 9"
        );
        assert_eq!(
            got[8], 0x3c,
            "{precision:?}: the save, whose first byte is a low byte read"
        );
        assert_eq!(got[9], 0x77, "{precision:?}: the group's page again");
        assert_eq!(
            mb.cartridge().unwrap().group().unwrap().number,
            7,
            "{precision:?}"
        );
    }
    // a cartridge that is not a CRO: the PicoGX says so
    std::fs::write(folder.join("PicoGX.cfg"), b"[Special]\nAutoFlash=plain.bin").unwrap();
    for precision in [Precision::Ga, Precision::Nop] {
        let mut mb = machine(PicoGx::open(&folder).unwrap(), precision);
        run(&mut mb, 500);
        let got = answers(&mb);
        assert_eq!(
            (&got[..4], got[9]),
            (&[0, 2, 0, 2][..], menu[0]),
            "{precision:?}"
        );
    }
    std::fs::remove_dir_all(&folder).unwrap();
}

/// The PicoGX's own menu browses a card, shows a text and starts a cartridge. Its firmware is not
/// here (it has no licence): `PICOGX_UF2` is its path, `PicoGX_1.2.3.uf2` of the project's
/// releases.
#[test]
#[ignore = "needs PICOGX_UF2, the firmware"]
fn the_firmwares_menu_shows_a_text_and_starts_a_cartridge() {
    use bemu::keyboard::CpcKey;
    let firmware = std::fs::read(std::env::var("PICOGX_UF2").expect("PICOGX_UF2")).unwrap();
    let card = card(
        "menu",
        &[
            ("PicoGX.uf2", &firmware),
            ("Games/Game.bin", &GAME),
            ("Games/Game.txt", b"A line of the text."),
            ("other.bin", &[0xf3, 0x18, 0xfe]),
        ],
    );
    for precision in [Precision::Ga, Precision::Nop] {
        let mut mb = machine(PicoGx::open(&card).unwrap(), precision);
        let press = |mb: &mut Motherboard, key: CpcKey| {
            mb.keyboard_mut().set_pressed(key, true);
            run(mb, 60);
            mb.keyboard_mut().set_pressed(key, false);
            run(mb, 1_000);
        };
        run(&mut mb, 2_000);
        // into Games, down to the game, its text and back, the game
        press(&mut mb, CpcKey::Return);
        press(&mut mb, CpcKey::CursorDown);
        press(&mut mb, CpcKey::P);
        let line: Vec<u8> = (0..20).map(|a| mb.read_cartridge_byte(0, 0x3900 + 3 * 43 + a).unwrap()).collect();
        assert_eq!(&line[1..], b"A line of the text.", "{precision:?}");
        press(&mut mb, CpcKey::P);
        assert!(last(&mb).is_none());
        press(&mut mb, CpcKey::Return);
        assert!(last(&mb).unwrap().ends_with("Games/Game.bin"), "{precision:?}");
        assert_eq!(mb.read_byte(0x9010), 0xaa, "{precision:?}: the game runs");
        mb.power_cycle();
        run(&mut mb, 2_000);
        assert!(mb.cartridge_device::<PicoGx>().unwrap().in_menu());
        press(&mut mb, CpcKey::Return);
        assert_eq!(mb.read_byte(0x9010), 0xaa, "{precision:?}: the last one is the first of the menu");
    }
    std::fs::remove_dir_all(&card).unwrap();
}
