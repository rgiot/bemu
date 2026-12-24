//! A program of the C4CPC's slot F talks to its microcontroller as its menu does, through the
//! addresses it reads, and starts another cartridge of the card.
#![cfg(feature = "ext-c4cpc")]

use bemu::c4cpc::C4Cpc;
use bemu::motherboard::{CpcModel, Motherboard, MotherboardBuilder, Precision};

/// The menu's program: it copies itself to the RAM (it changes the upper ROM it reads), asks for
/// the version, which it keeps at &9000, goes to /Games, loads its first entry and starts it.
const MENU: &[u8] = cpclib_macros::assemble!(
    r#"
	org &8000
	di
	ld sp,&bf00
	ld hl,0 : ld de,&8000 : ld bc,&200 : ldir
	jp start
start
	ld bc,&7f81 : out (c),c			; the upper ROM on, the lower one off
	ld a,&08 : call send
	ld hl,&c000 : ld de,&9000 : ld bc,8 : ldir
	ld hl,path
.path
	ld a,(hl) : inc hl
	push af : call send : pop af
	or a : jr nz,.path
	ld a,&01 : call send
	ld a,(&c009) : ld (&9008),a		; the first letter of the first name
	ld a,&81 : call send			; its first entry, then start it
	xor a : call send
.loaded	ld a,(&ffff) : cp &81 : jr nz,.loaded
	ld a,&40 : call send			; the end of the command
	ld bc,&7f89 : out (c),c			; the lower ROM: the cartridge loaded
	jp 0
; The byte A: four reads of &3Fxx; then the page of the answers.
send
	push hl
	ld h,&ff : ld l,a
	ld de,&950a
	ld bc,&df95 : out (c),c : ld a,(hl)
	ld bc,&df8a : out (c),c : ld a,(hl)
	ld bc,&df95 : out (c),c : ld a,(hl)
	ld bc,&df8a : out (c),c : ld a,(hl)
	ld bc,&df9f : out (c),c
	pop hl
	ret
path	db &97,"/Games",0
"#
);

/// The cartridge it starts: &AA at &9010, and it stays there.
const GAME: [u8; 9] = [0xf3, 0x3e, 0xaa, 0x32, 0x10, 0x90, 0x18, 0xfe, 0x00];

#[test]
fn a_menu_browses_the_card_and_starts_a_cartridge() {
    let card = std::env::temp_dir().join(format!("bemu_c4cpc_menu_{}", std::process::id()));
    for (file, bytes) in [("_C4CPC/F/menu.bin", MENU), ("Games/Game.bin", &GAME[..])] {
        let path = card.join(file);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, bytes).unwrap();
    }
    for precision in [Precision::Ga, Precision::Nop] {
        let mut builder = MotherboardBuilder::default();
        builder.set_model("6128plus".parse::<CpcModel>().unwrap());
        let mut mb = builder.build();
        mb.set_precision(precision);
        mb.plug_cartridge_device(Box::new(C4Cpc::open(&card).unwrap())).unwrap();
        mb.restart();
        let end = mb.t_state_counter().value() + 4_000_000 / 2;
        while mb.t_state_counter().value() < end {
            mb.execute_next_opcode_no_video();
        }
        let said: Vec<u8> = (0x9000..0x9009).map(|a| mb.read_byte(a)).collect();
        assert_eq!(said, b"1_00_07\0G", "{precision:?}: the version, the first name");
        assert_eq!(mb.read_byte(0x9010), 0xaa, "{precision:?}: the cartridge chosen runs");
        let loaded = mb.cartridge_device::<C4Cpc>().unwrap().loaded().unwrap();
        assert!(loaded.ends_with("Games/Game.bin"));
        assert!(mb.replayable().is_err(), "its memory is not in the saved state");
        // a power cycle: the switches' slot again
        mb.power_cycle();
        assert!(mb.cartridge_device::<C4Cpc>().unwrap().loaded().unwrap().ends_with("menu.bin"));
    }
    std::fs::remove_dir_all(&card).unwrap();
}

/// CprSelect 1.02, the C4CPC's own menu, browses a card, shows a text and starts a cartridge. It
/// is not here (nobody said it may be): `CPRSELECT` is its path, `CprSelect_v102.cpr` of the
/// firmware's archive (`C4CPC_V1.00.07.zip`, CPCWiki).
#[test]
#[ignore = "needs CPRSELECT, the menu's cartridge"]
fn cprselect_shows_a_text_and_starts_a_cartridge() {
    use bemu::keyboard::CpcKey;
    let menu = std::fs::read(std::env::var("CPRSELECT").expect("CPRSELECT")).unwrap();
    let card = std::env::temp_dir().join(format!("bemu_c4cpc_cprselect_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&card);
    let text = "A line of the text.\r\n".repeat(3000);
    for (file, bytes) in [
        ("_C4CPC/F/CprSelect.cpr", &menu[..]),
        ("_C4CPC/F/Cart/Game.bin", &GAME[..]),
        ("_C4CPC/F/Cart/Text.txt", text.as_bytes()),
    ] {
        let path = card.join(file);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, bytes).unwrap();
    }
    let mut builder = MotherboardBuilder::default();
    builder.set_model("6128plus".parse::<CpcModel>().unwrap());
    let mut mb = builder.build();
    mb.plug_cartridge_device(Box::new(C4Cpc::open(&card).unwrap())).unwrap();
    mb.restart();
    let run = |mb: &mut Motherboard, milliseconds: usize| {
        let end = mb.t_state_counter().value() + milliseconds * 4_000;
        while mb.t_state_counter().value() < end {
            mb.execute_next_opcode_no_video();
        }
    };
    let press = |mb: &mut Motherboard, key: CpcKey| {
        mb.keyboard_mut().set_pressed(key, true);
        run(mb, 100);
        mb.keyboard_mut().set_pressed(key, false);
        run(mb, 1_500);
    };
    run(&mut mb, 4_000);
    // into Cart, down to the text, which goes in the page &10 of the cartridge, back, the game
    press(&mut mb, CpcKey::Return);
    press(&mut mb, CpcKey::CursorDown);
    press(&mut mb, CpcKey::Return);
    let shown: Vec<u8> = (0..19).map(|a| mb.read_cartridge_byte(0x10, a).unwrap()).collect();
    assert_eq!(shown, b"A line of the text.");
    press(&mut mb, CpcKey::Esc);
    press(&mut mb, CpcKey::CursorUp);
    press(&mut mb, CpcKey::Return);
    assert_eq!(mb.read_byte(0x9010), 0xaa, "the game runs");
    std::fs::remove_dir_all(&card).unwrap();
}
