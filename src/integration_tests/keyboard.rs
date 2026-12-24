//! The tests of `keyboard.rs` that need the whole machine.

use crate::keyboard::KeyboardLayout;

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
    // (there are French ROMs of a 464, no Spanish ones)
    assert!(machine.set_keyboard_layout(KeyboardLayout::Spanish).is_err());
    assert_eq!(machine.keyboard_layout(), KeyboardLayout::Uk);
}

