//! The tests of `keyboard.rs` that need the whole machine.

use crate::keyboard::KeyboardLayout;

/// A firmware put in as a file is of a country too: its keys are what text is typed with.
#[test]
fn the_firmware_of_a_file_has_its_keyboard() {
    use crate::motherboard::MotherboardBuilder;
    let mut machine = MotherboardBuilder::default().build();
    machine.set_lower_rom(Some(&crate::roms::OS464_DK[..])).unwrap();
    assert_eq!(machine.keyboard_layout(), KeyboardLayout::Danish);
    // one bemu does not know says nothing
    machine.set_lower_rom(Some(&[0; 0x4000])).unwrap();
    assert_eq!(machine.keyboard_layout(), KeyboardLayout::Danish);
    machine.set_lower_rom(Some(&crate::roms::OS6128[..])).unwrap();
    assert_eq!(machine.keyboard_layout(), KeyboardLayout::Uk);
}

/// The French ROMs come with the layout, on a 6128 only.
#[test]
fn the_french_roms_are_fitted_on_a_6128() {
    use crate::motherboard::{CpcModel, MotherboardBuilder};
    let mut builder = MotherboardBuilder::default();
    builder.set_keyboard_layout(KeyboardLayout::French);
    let mut machine = builder.build();
    assert_eq!(machine.keyboard_layout(), KeyboardLayout::French);
    // the ROMs' own key table, as the machine reads it
    let rom = |machine: &crate::motherboard::Motherboard| machine.read_byte(0x1eef + 67);
    assert_eq!(rom(&machine), b'a', "the French OS: the UK Q key types a");
    assert!(machine.set_keyboard_layout(KeyboardLayout::Uk).is_ok());
    assert_eq!(rom(&machine), b'q');
    machine.set_model(CpcModel::Cpc464);
    // the Spanish 464's key table: ñ where the English one has a colon
    assert!(machine.set_keyboard_layout(KeyboardLayout::Spanish).is_ok());
    assert_eq!(machine.read_byte(0x1d69 + 29), 0xab);
    assert!(machine.set_keyboard_layout(KeyboardLayout::Uk).is_ok());
    machine.set_model(CpcModel::Cpc664);
    assert!(machine.set_keyboard_layout(KeyboardLayout::Spanish).is_err());
    assert_eq!(machine.keyboard_layout(), KeyboardLayout::Uk);
}

