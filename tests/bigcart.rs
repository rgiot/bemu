//! A cartridge of more than 512K on a whole 6128+: the program of
//! `validation/hardware_tests/bigcart/make_cartridge.py` sees what it sees on ACE-DL.

use bemu::asic::Cartridge;
use bemu::motherboard::{CpcModel, Motherboard, MotherboardBuilder, Precision};
use bemu::z80::{HasValue, Reg16};

/// The script's page 0. It reads &3FFF, &3FFE... and notes the numbers of the pages it then sees
/// from &4000 on.
const PROGRAM: [u8; 136] = [
    0xf3, 0x31, 0x00, 0xc0, 0x18, 0x0e, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, //
    0x00, 0x00, 0x00, 0x00, 0x21, 0x22, 0x00, 0x11, 0x00, 0x80, 0x01, 0x66, 0x00, 0xed, 0xb0, 0xc3, //
    0x00, 0x80, 0x01, 0x80, 0x7f, 0xed, 0x49, 0x11, 0x00, 0x40, 0x21, 0xff, 0x3f, 0x7e, 0xe5, 0x01, //
    0x80, 0xdf, 0xed, 0x49, 0x21, 0x10, 0xc0, 0xed, 0xa0, 0xed, 0xa0, 0x01, 0x81, 0xdf, 0xed, 0x49, //
    0x21, 0x10, 0xc0, 0xed, 0xa0, 0xed, 0xa0, 0x21, 0x10, 0x00, 0xed, 0xa0, 0xed, 0xa0, 0xe1, 0x2b, //
    0x7d, 0xfe, 0xef, 0x20, 0xd8, 0x3a, 0xff, 0x3f, 0x01, 0x80, 0xdf, 0xed, 0x49, 0x3a, 0xfe, 0xff, //
    0x01, 0x80, 0xdf, 0xed, 0x49, 0x21, 0x10, 0xc0, 0xed, 0xa0, 0xed, 0xa0, 0x3a, 0xff, 0x3f, 0x01, //
    0x81, 0xdf, 0xed, 0x49, 0x3a, 0xfe, 0xff, 0x01, 0x80, 0xdf, 0xed, 0x49, 0x21, 0x10, 0xc0, 0xed, //
    0xa0, 0xed, 0xa0, 0x3e, 0xa5, 0x12, 0x18, 0xfe,
];

fn cartridge(pages: u16) -> Cartridge {
    let mut rom = PROGRAM.to_vec();
    rom.resize(usize::from(pages) * 0x4000, 0);
    for page in 0..pages {
        rom[usize::from(page) * 0x4000 + 0x10..][..2].copy_from_slice(&page.to_le_bytes());
    }
    Cartridge::from_rom(&rom).unwrap()
}

/// The numbers the program notes, and whether it ended.
fn run(pages: u16, precision: Precision) -> (Vec<u16>, Motherboard) {
    let mut mb = MotherboardBuilder::default()
        .set_model(CpcModel::Cpc6128Plus)
        .set_precision(precision)
        .build();
    mb.insert_cartridge(Some(cartridge(pages)));
    mb.restart();
    mb.run_unseen(20_000 * 4);
    assert_eq!(mb.read_byte(0x4064), 0xa5, "the program ended");
    let word = |at: u16| u16::from(mb.read_byte(at)) | u16::from(mb.read_byte(at + 1)) << 8;
    ((0..50).map(|n| word(0x4000 + n * 2)).collect(), mb)
}

#[test]
fn the_slots_are_those_of_ace_dl() {
    for (pages, last) in [(96u16, 64u16), (40, 32), (32, 0), (128, 96)] {
        let mut wanted: Vec<u16> = (0..16).map(|slot| (slot * 32).min(last)).flat_map(|p| [p, p + 1, p]).collect();
        // &FFFE read in the upper ROM: with ROM &80 it chooses, with ROM &81 it does not
        wanted.extend([32.min(last), 0]);
        for precision in [Precision::Ga, Precision::Nop] {
            assert_eq!(run(pages, precision).0, wanted, "{pages} pages");
        }
    }
}

#[test]
fn a_saved_state_keeps_the_slot_and_a_reset_goes_back_to_the_first() {
    let (_, mut mb) = run(96, Precision::Ga);
    let slot = |mb: &Motherboard| mb.cartridge().unwrap().slot();
    assert_eq!(slot(&mb), 0);
    // LD A,(&3FFD) : JR $ in the RAM
    mb.write_buffer(0x8000, &[0x3a, 0xfd, 0x3f, 0x18, 0xfe]);
    mb.cpu_mut().reg16_mut(Reg16::Pc).set(0x8000);
    mb.run_unseen(200);
    assert_eq!(slot(&mb), 2);
    let state = mb.save_state();
    mb.restart();
    assert_eq!(slot(&mb), 0);
    mb.restore_state(&state).unwrap();
    assert_eq!(slot(&mb), 2);
}
