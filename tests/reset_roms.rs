//! A reset pages the firmware ROMs back in and selects BASIC, whatever a program left.

use amsrust::motherboard::MotherboardBuilder;

#[test]
fn a_reset_restores_the_roms_a_program_paged_out() {
    let mut mb = MotherboardBuilder::default().build();
    let before = format!("{:?}", mb.memory_config());
    // both ROMs off (RMR), and the upper ROM 7 selected
    let mut config = mb.memory_config().0;
    config.lower_rom = amsrust::memory::Flag::Disable;
    config.upper_rom = amsrust::memory::Flag::Disable;
    config.rom_number = 7;
    mb.force_rom_config(config);
    assert_ne!(format!("{:?}", mb.memory_config()), before);
    mb.restart();
    assert_eq!(format!("{:?}", mb.memory_config()), before);
    assert_eq!(mb.upper_rom_number(), 0);
}
