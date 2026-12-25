//! The X-MEM and the X-MASS on a whole machine.
#![cfg(feature = "ext-xmem")]

use bemu::disc_image::DiscImage;
use bemu::fdc::FdcDrive;
use bemu::motherboard::{Motherboard, MotherboardBuilder, Precision};
use bemu::xmass::XMass;
use bemu::xmem::{Switches, XMem};
use bemu::z80::{HasValue, Reg16};
use std::path::PathBuf;

fn run(mb: &mut Motherboard, ms: usize) {
    let end = mb.t_state_counter().value() + ms * 4_000;
    while mb.t_state_counter().value() < end {
        mb.execute_next_opcode_no_video();
    }
}

fn machine(precision: Precision) -> Motherboard {
    let mut mb = MotherboardBuilder::default().build();
    mb.set_precision(precision);
    mb
}

fn temporary(name: &str) -> PathBuf {
    let path = std::env::temp_dir().join(format!("bemu_test_{name}_{}", std::process::id()));
    let _ = std::fs::remove_file(&path);
    path
}

/// It boots its own firmware: here a program that reads the ROM 5 and writes a byte of it.
const FIRMWARE: &[u8] = cpclib_macros::assemble!(
    r#"
	org &0000
	di
	ld sp,&bf00
	ld bc,&7f80 : out (c),c			; both ROMs on
	ld bc,&df05 : out (c),c
	ld a,(&c000) : ld (&9000),a
	ld hl,flash : ld de,&8000 : ld bc,&80 : ldir
	call &8000
	ld bc,&df05 : out (c),c
	ld a,(&c010) : ld (&9001),a
	ld bc,&df07 : out (c),c			; the machine's own
	ld a,(&c000) : ld (&9002),a
.end	jr .end
; From the RAM: &F0 at &C010 of the ROM 5, erased there.
flash
	ld de,&df00
	ld bc,&df01 : out (c),c : ld a,&aa : ld (&d555),a
	ld bc,&df02 : out (c),c : ld a,&55 : ld (&eaaa),a
	ld bc,&df01 : out (c),c : ld a,&a0 : ld (&d555),a
	ld bc,&df05 : out (c),c : ld a,&f0 : ld (&c010),a
	ret
"#
);

#[test]
fn the_xmem_boots_its_firmware_which_writes_its_flash() {
    for precision in [Precision::Ga, Precision::Nop] {
        let mut mb = machine(precision);
        let mut card = XMem::new(None, Switches { boot: true, writable: true, readable: true }).unwrap();
        card.set_rom(7, Some(FIRMWARE));
        card.set_rom(5, Some(&[0x42]));
        mb.plug_expansion(Box::new(card));
        mb.restart();
        run(&mut mb, 20);
        let noted = [0x9000, 0x9001, 0x9002].map(|address| mb.read_byte(address));
        assert_eq!(noted, [0x42, 0xf0, 1], "{precision:?}: ROM 7 is AMSDOS");
        // the RAM under the ROM gets the bytes too
        assert_eq!(mb.ram_banks()[3][0x10], 0xf0);
    }
}

/// A program writes a sector of the X-MASS and reads it back.
const DISC: &[u8] = cpclib_macros::assemble!(
    r#"
	org &4000
	di
	ld a,&30 : call ask
	ld e,2 : xor a
.write	out (c),a : inc a : jr nz,.write
	dec e : jr nz,.write
	ld a,&20 : call ask
	ld hl,&8000 : ld de,512
.read	in a,(c) : ld (hl),a : inc hl
	dec de : ld a,d : or e : jr nz,.read
	ld bc,&fd0f : in a,(c) : ld (&8200),a
.end	jr .end
; The command A for the sector &10203; BC is then the data register.
ask
	push af
	ld hl,values : ld bc,&fd0a
.one	ld a,(hl) : out (c),a : inc hl : inc c
	ld a,c : cp &0f : jr nz,.one
	pop af : out (c),a
.wait	in a,(c) : and 8 : jr z,.wait
	ld c,8
	ret
values	db 1,&03,&02,&01,&e0
"#
);

#[test]
fn a_program_writes_and_reads_the_xmass() {
    let path = temporary("xmass.img");
    for precision in [Precision::Ga, Precision::Nop] {
        let mut mb = machine(precision);
        mb.plug_expansion(Box::new(XMass::open(&path).unwrap()));
        run(&mut mb, 100);
        mb.write_buffer(0x4000, DISC);
        mb.cpu_mut().reg16_mut(Reg16::Pc).set(0x4000);
        run(&mut mb, 100);
        let read: Vec<u8> = (0x8000..0x8200).map(|address| mb.read_byte(address)).collect();
        let wanted: Vec<u8> = (0..512).map(|n| n as u8).collect();
        assert!(read == wanted, "{precision:?}: {:02x?}", &read[..16]);
        assert_eq!(mb.read_byte(0x8200), 0x50, "{precision:?}");
        let disc = std::fs::read(&path).unwrap();
        assert_eq!((disc.len(), &disc[0x10203 * 512..]), ((0x10203 + 1) * 512, &wanted[..]));
        std::fs::remove_file(&path).unwrap();
    }
}

/// The X-MEM's own firmware 3.15 starts and its `|FLASH` writes a ROM of a disc in the flash. It is
/// not here: `XMEM_FIRMWARE` is `XMEM_FW_3_15_UK.rom` (the firmware, then the BASIC) and
/// `XMEM_EXTENSION` its ROM 1, `XMEM_FW_3_15_Ext_Ramdisk_256K.rom` (ACE-DL has both).
#[test]
#[ignore = "needs XMEM_FIRMWARE and XMEM_EXTENSION"]
fn the_xmems_own_firmware_flashes_a_rom() {
    let file = |name: &str| std::fs::read(std::env::var(name).unwrap_or_else(|_| panic!("{name}"))).unwrap();
    let (firmware, extension) = (file("XMEM_FIRMWARE"), file("XMEM_EXTENSION"));
    let mut card = XMem::new(None, Switches { boot: true, writable: true, readable: true }).unwrap();
    card.set_rom(7, Some(&firmware[..0x4000]));
    card.set_rom(0, Some(&firmware[0x4000..]));
    card.set_rom(1, Some(&extension));
    // every value of a byte, &F0 too
    let rom: Vec<u8> = (0..0x4000u32).map(|n| (n * 7 + (n >> 8)) as u8).collect();
    let mut disc = DiscImage::formatted_data();
    bemu_media::amsdos::add_file(&mut disc, "TEST.ROM", &rom, true).unwrap();
    // (it loads the file where its header says, and takes the ROM from the screen)
    bemu_media::amsdos::set_header(&mut disc, "TEST.ROM", 2, 0xc000, 0xc000).unwrap();
    let mut mb = machine(Precision::Nop);
    mb.plug_expansion(Box::new(card));
    mb.set_total_ram_kb(Some(576)).unwrap();
    mb.fdc_mut().insert_image(FdcDrive::A, Some(disc));
    mb.restart();
    run(&mut mb, 2_000);
    let mut typist = bemu::typist::Typist::new("|FLASH,\"TEST.ROM\",5\n", 0.0, Default::default());
    for _ in 0..4_000 {
        typist.update(&mut mb);
        run(&mut mb, 5);
    }
    let card = mb.expansion_port().unwrap().device::<XMem>().unwrap();
    assert!(card.rom(5) == rom, "{:02x?}", &card.rom(5)[..16]);
}

/// Loading a snapshot leaves the X-MEM's flash as its file has it: a ROM put there since the
/// snapshot was taken is not lost.
#[test]
fn a_snapshot_leaves_the_flash_of_the_xmem() {
    let file = temporary("xmem_snapshot");
    let mut mb = machine(Precision::Nop);
    mb.plug_expansion(Box::new(XMem::new(Some(file.clone()), Switches::default()).unwrap()));
    let snapshot = bemu::snapshot::save_sna_bytes(&mb).unwrap();
    mb.expansion_port_mut().unwrap().device_mut::<XMem>().unwrap().set_rom(5, Some(&[1, 2, 3]));
    run(&mut mb, 10);
    let pc = mb.pc();
    bemu::snapshot::load_sna_bytes(&mut mb, &snapshot).unwrap();
    assert_ne!(mb.pc(), pc, "the snapshot is loaded");
    drop(mb);
    let card = XMem::new(Some(file.clone()), Switches::default()).unwrap();
    assert_eq!(card.rom(5)[..3], [1, 2, 3]);
    std::fs::remove_file(&file).unwrap();
}
