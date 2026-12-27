//! Hackit (Siren Software, 1988; Le Hacker in France): a ROM in BASIC's place, a switch and a reset
//! button.
//!
//! - **Its memory.** 16K of ROM (its program), no RAM. While the switch is on, it is the upper ROM 0:
//!   read at &C000-&FFFF (ROMDIS over BASIC) whenever the CPC reads its ROM 0.
//! - **The way in.** With the switch on, a reset: the firmware starts the ROM 0, Hackit's, with the RAM
//!   as the program stopped left it (but what the firmware sets again). The card's reset button is the
//!   CPC's.
//! - **The way back.** The switch off, and a reset: BASIC.
//!
//! What the card does is from CPCWiki's page on it and the emulator Sugarbox's notes. The number of the
//! ROM it compares is taken whole (8 bits): what the card decodes of it is not documented.

use std::any::Any;

use bemu_base::chip::Chip;
use bemu_base::shortcut::Shortcuts;
use bemu_chips::expansion_port::{ExpansionDevice, ExpansionPin, ExpansionPort};

use crate::Program;

/// The size of its ROM.
pub const SIZE: usize = 0x4000;

#[derive(Clone, serde::Serialize, serde::Deserialize)]
pub struct Hackit {
    #[serde(skip)]
    rom: Program<SIZE>,
    /// The switch.
    on: bool,
    /// The upper ROM the Z80 selected (&DFxx).
    selected_rom: u8,
}

impl Hackit {
    pub const NAME: &'static str = "Hackit";

    /// A card with `rom`, its program: 16K, or 16K after an AMSDOS header. Its switch is off.
    pub fn new(rom: &[u8]) -> Result<Self, String> {
        Ok(Self { rom: Program::read(Self::NAME, rom)?, on: false, selected_rom: 0 })
    }

    /// The switch: on, its ROM is in BASIC's place.
    pub fn is_on(&self) -> bool {
        self.on
    }

    pub fn switch(&mut self, on: bool) {
        self.on = on;
    }

    /// Its ROM is the upper ROM the CPC reads.
    fn is_there(&self) -> bool {
        self.on && self.selected_rom == 0
    }
}

bemu_chips::device_state!(Hackit, b"HKIT", keeping rom);

impl ExpansionDevice for Hackit {
    fn name(&self) -> &'static str {
        "Hackit"
    }

    bemu_chips::device_state_hooks!();

    /// It only looks for the outputs of the Z80, but for its ROM where that is the one read.
    ///
    /// SHORTCUT: only at the precision of a NOP, never on the ticks.
    fn shortcut_rests(&self, _permit: Shortcuts, upper_rom: bool) -> bool {
        !upper_rom || !self.is_there()
    }

    fn tick(&mut self, port: &mut ExpansionPort) {
        if let Some((address, value)) = port.io_write_started() {
            if address & 0x2000 == 0 {
                self.selected_rom = value;
            }
        }
        let address = port.address();
        if !port.get_pin(ExpansionPin::Neg_ROMEN) && address >= 0xc000 && self.is_there() {
            port.replace_memory(self.rom[usize::from(address & 0x3fff)]);
        }
    }

    /// The switch stays where it is.
    fn reset(&mut self) {
        self.selected_rom = 0;
    }

    fn as_any(&self) -> &dyn Any {
        self
    }

    fn as_any_mut(&mut self) -> &mut dyn Any {
        self
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_rom_is_16k_with_or_without_an_amsdos_header() {
        let mut file = vec![0xaa; 128];
        file.extend([0x55; SIZE]);
        assert_eq!(Hackit::new(&file).unwrap().rom[0], 0x55);
        assert_eq!(Hackit::new(&[0x33; SIZE]).unwrap().rom[SIZE - 1], 0x33);
        assert!(Hackit::new(&[0; 0x2000]).is_err());
    }

    #[test]
    fn it_is_the_rom_0_while_the_switch_is_on() {
        let mut card = Hackit::new(&[0; SIZE]).unwrap();
        assert!(!card.is_there(), "the switch is off");
        card.switch(true);
        assert!(card.is_there());
        card.selected_rom = 7;
        assert!(!card.is_there(), "another ROM");
        card.reset();
        assert!(card.is_on() && card.is_there(), "a reset leaves the switch");
    }
}
