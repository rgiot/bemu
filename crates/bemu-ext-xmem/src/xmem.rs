//! The X-MEM (ACME, 2014): 512K of RAM and 512K of flash memory, 32 ROMs of 16K which can take the
//! place of the machine's firmware and BASIC too.
//!
//! - The RAM is a standard extension's (&7Fxx, &C4 to &FF): the machine's own (Machine > RAM), not
//!   here.
//! - The ROM chosen (a write to &DFxx) is the card's place of that number: bits 4 to 0, bit 5 not
//!   looked at. With bit 7 the card keeps quiet. ROM 7 (the disc's) is the machine's own, and so is
//!   ROM 0 (BASIC) unless the card boots. The places 7 and 0 hold the firmware and the BASIC the card
//!   boots with: with bit 6 (&47, &40) they are in the ROM area whatever the switches say, which is
//!   how a program writes them.
//! - The flash ([`bemu_chips::flash`]) is written through the ROM area, &C000-&FFFF: a byte goes to
//!   the RAM there and to the chip, at the address of the ROM chosen.
//! - Three switches: BOOT, where the firmware and the BASIC are from; ROM LOCK/FREE, whether the
//!   flash can be written; READ ROM, off to start a machine whose ROMs no longer do.
//!
//! What the card does was learned from TuxAPE's notes on its manual, and from its firmware 3.15.

use std::any::Any;
use std::path::PathBuf;

use bemu_base::chip::Chip;
use bemu_base::shortcut::Shortcuts;
use bemu_chips::expansion_port::{decode_state, decode_with_memory, encode_state, encode_with_memory};
use bemu_chips::expansion_port::{DeviceState, ExpansionDevice, ExpansionPin, ExpansionPort};
use bemu_chips::flash::{Flash, Registers, SIZE};

pub const PLACES: u8 = 32;
/// Where the firmware and the BASIC the card boots with are.
pub const FIRMWARE: u8 = 7;
pub const BASIC: u8 = 0;
const ROM: usize = 0x4000;

/// The card's switches.
#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct Switches {
    /// The firmware and the BASIC are the card's.
    pub boot: bool,
    /// The flash can be written.
    pub writable: bool,
    /// The machine sees the card's ROMs.
    pub readable: bool,
}

impl Default for Switches {
    fn default() -> Self {
        Self { boot: false, writable: false, readable: true }
    }
}

pub struct XMem {
    flash: Flash,
    switches: Switches,
    /// The last byte written to &DFxx.
    chosen: u8,
    /// Where the flash is kept.
    file: Option<PathBuf>,
}

impl XMem {
    /// The card, its flash read from `file` (made when the flash is first kept), or erased without
    /// one.
    pub fn new(file: Option<PathBuf>, switches: Switches) -> Result<Self, String> {
        let image = match &file {
            None => Vec::new(),
            Some(path) => match std::fs::read(path) {
                Ok(image) => image,
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => Vec::new(),
                Err(e) => return Err(format!("{}: {e}", path.display())),
            },
        };
        // (another file, a ROM, is not one: the flash would be written over it)
        if !matches!(image.len(), 0 | SIZE) {
            return Err(format!("a file of {} bytes: the X-MEM's flash is one of 512K, or a new one", image.len()));
        }
        Ok(Self { flash: Flash::new(&image), switches, chosen: 0, file })
    }

    pub fn switches(&self) -> Switches {
        self.switches
    }

    pub fn set_switches(&mut self, switches: Switches) {
        self.switches = switches;
    }

    /// The 16K of a place (0-31).
    pub fn rom(&self, place: u8) -> &[u8] {
        &self.flash.bytes()[usize::from(place % PLACES) * ROM..][..ROM]
    }

    /// A place written as a whole, as a programmer does: `None` erases it.
    pub fn set_rom(&mut self, place: u8, rom: Option<&[u8]>) {
        let to = &mut self.flash.bytes_mut()[usize::from(place % PLACES) * ROM..][..ROM];
        to.fill(0xff);
        if let Some(rom) = rom {
            let length = rom.len().min(ROM);
            to[..length].copy_from_slice(&rom[..length]);
        }
    }

    /// The flash written to its file, if it changed.
    pub fn save(&mut self) -> Result<(), String> {
        if let (true, Some(file)) = (self.flash.changed(), &self.file) {
            bemu_base::file::write_whole(file, self.flash.bytes()).map_err(|e| format!("{}: {e}", file.display()))?;
            self.flash.kept();
        }
        Ok(())
    }

    /// The place the ROM chosen is, when it is the card's.
    fn place(&self) -> Option<usize> {
        let place = self.chosen & 0x1f;
        let own = match self.chosen & 0xc0 {
            0 => place != FIRMWARE && (place != BASIC || self.switches.boot),
            0x40 => true,
            _ => false,
        };
        own.then_some(usize::from(place))
    }

    /// What a read of a ROM at `address` gets from the card.
    fn read(&self, address: u16) -> Option<u8> {
        if !self.switches.readable {
            return None;
        }
        let place = match address >> 14 {
            0 if self.switches.boot => usize::from(FIRMWARE),
            3 => self.place()?,
            _ => return None,
        };
        Some(self.flash.read(place * ROM + usize::from(address & 0x3fff)))
    }

    fn write(&mut self, address: u16, value: u8) {
        if let (true, 3, Some(place)) = (self.switches.writable, address >> 14, self.place()) {
            self.flash.write(place * ROM + usize::from(address & 0x3fff), value);
        }
    }
}

impl DeviceState for XMem {
    fn state_code(&self) -> [u8; 4] {
        *b"XMEM"
    }

    fn save_state(&self) -> Vec<u8> {
        encode_with_memory(&self.registers(), self.flash.bytes())
    }

    fn restore_state(&mut self, state: &[u8]) -> Result<(), String> {
        let (registers, flash) = decode_with_memory(state, SIZE)?;
        if flash != self.flash.bytes() {
            self.flash.bytes_mut().copy_from_slice(flash);
        }
        self.set_registers(registers);
        Ok(())
    }

    fn restore_snapshot(&mut self, state: &[u8]) -> Result<(), String> {
        if self.file.is_none() {
            return self.restore_state(state);
        }
        self.set_registers(decode_with_memory(state, SIZE)?.0);
        Ok(())
    }

    fn memory(&self) -> Option<&[u8]> {
        Some(self.flash.bytes())
    }

    fn memory_mut(&mut self) -> Option<&mut [u8]> {
        Some(self.flash.bytes_mut())
    }

    fn save_registers(&self) -> Vec<u8> {
        encode_state(&self.registers())
    }

    fn restore_registers(&mut self, state: &[u8]) -> Result<(), String> {
        self.set_registers(decode_state(state)?);
        Ok(())
    }
}

impl XMem {
    fn registers(&self) -> (Registers, Switches, u8) {
        (self.flash.registers(), self.switches, self.chosen)
    }

    fn set_registers(&mut self, (flash, switches, chosen): (Registers, Switches, u8)) {
        self.flash.set_registers(flash);
        self.switches = switches;
        self.chosen = chosen;
    }
}

impl ExpansionDevice for XMem {
    fn name(&self) -> &'static str {
        "X-MEM"
    }

    bemu_chips::device_state_hooks!();

    /// With no ROM of its own where the Z80 may read or write one, it only looks for the output
    /// that chooses one.
    ///
    /// SHORTCUT: only at the precision of a NOP, never on the ticks.
    fn shortcut_rests(&self, _permit: Shortcuts, upper_rom: bool) -> bool {
        let Switches { boot, writable, readable } = self.switches;
        let place = self.place().is_some();
        // (a write goes to the flash whether the ROM area is paged in or not)
        !(readable && (boot || upper_rom && place) || writable && place)
    }

    fn tick(&mut self, port: &mut ExpansionPort) {
        // (A13 low, as the CPC's own latch)
        if let Some((_, value)) = port.io_write_started().filter(|(address, _)| address & 0x2000 == 0) {
            self.chosen = value;
        }
        if let Some((address, value)) = port.memory_write_started() {
            self.write(address, value);
        }
        if !port.get_pin(ExpansionPin::Neg_ROMEN) {
            if let Some(byte) = port.memory_read().and_then(|address| self.read(address)) {
                port.replace_memory(byte);
            }
        }
    }

    fn reset(&mut self) {
        self.chosen = 0;
        self.flash.power_on();
        if let Err(e) = self.save() {
            eprintln!("the X-MEM: {e}");
        }
    }

    fn device_name(&self) -> &'static str {
        "the X-MEM"
    }

    fn as_any(&self) -> &dyn Any {
        self
    }

    fn as_any_mut(&mut self) -> &mut dyn Any {
        self
    }
}

impl Drop for XMem {
    fn drop(&mut self) {
        if let Err(e) = self.save() {
            eprintln!("the X-MEM: {e}");
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use bemu_chips::expansion_port::CpcSide;

    /// A card whose place `n` is full of `n`.
    fn card(boot: bool, writable: bool) -> XMem {
        let mut card = XMem::new(None, Switches { boot, writable, readable: true }).unwrap();
        for place in 0..PLACES {
            card.set_rom(place, Some(&[place; ROM]));
        }
        card
    }

    fn chosen(card: &mut XMem, rom: u8) -> Option<u8> {
        card.chosen = rom;
        card.read(0xc123)
    }

    #[test]
    fn the_roms_are_the_cards_but_those_the_machine_keeps() {
        let mut card = card(false, false);
        for place in 0..PLACES {
            let own = (place != 7 && place != 0).then_some(place);
            assert_eq!(chosen(&mut card, place), own);
            assert_eq!(chosen(&mut card, place | 0x20), own, "bit 5 is not looked at");
            assert_eq!(chosen(&mut card, place | 0x40), Some(place), "by name");
            assert_eq!(chosen(&mut card, place | 0x80), None);
        }
        assert_eq!(card.read(0x0000), None);
        assert_eq!(card.read(0x4000), None);
        card.switches.boot = true;
        assert_eq!((card.read(0x0000), chosen(&mut card, 0), chosen(&mut card, 7)), (Some(7), Some(0), None));
        card.switches.readable = false;
        assert_eq!((card.read(0x0000), chosen(&mut card, 1)), (None, None));
    }

    /// The commands as a program of the CPC gives them: an odd ROM for &5555, an even one for &2AAA.
    #[test]
    fn a_rom_is_written_through_the_rom_area() {
        let command = |card: &mut XMem, base: u8, code: u8| {
            for (rom, address, value) in [(1, 0xd555, 0xaa), (2, 0xeaaa, 0x55), (1, 0xd555, code)] {
                card.chosen = base | rom;
                card.write(address, value);
            }
        };
        let mut card = card(false, true);
        command(&mut card, 0, 0xa0);
        card.chosen = 0x47;
        card.write(0xc010, 0x02);
        assert_eq!(card.rom(7)[0x10], 0x02);
        // by its number the place 7 is not the card's
        command(&mut card, 0, 0xa0);
        card.chosen = 7;
        card.write(0xc011, 0x00);
        assert_eq!(card.rom(7)[0x11], 7);
        card.switches.writable = false;
        card.chosen = 3;
        card.write(0xc000, 0x00);
        card.switches.writable = true;
        assert_eq!(card.rom(3)[0], 3, "locked");
    }

    /// The port at rest (the lines active low are high).
    fn idle() -> CpcSide {
        CpcSide {
            mreq: true,
            m1: true,
            rfsh: true,
            iorq: true,
            rd: true,
            wr: true,
            halt: true,
            busak: true,
            romen: true,
            ramrd: true,
            ..CpcSide::default()
        }
    }

    #[test]
    fn on_the_port_it_takes_the_place_of_a_rom_only() {
        let mut port = ExpansionPort::default();
        port.plug(Box::new(card(true, false)));
        port.tick_with(CpcSide { address: 0xdfff, data: 9, iorq: false, wr: false, ..idle() });
        port.tick_with(idle());
        let mut read = |address, rom: bool| {
            port.tick_with(CpcSide { address, mreq: false, rd: false, romen: !rom, ramrd: rom, ..idle() });
            port.get_pin(ExpansionPin::ROMDIS).then(|| port.data())
        };
        assert_eq!(read(0xc000, true), Some(9));
        assert_eq!(read(0xc000, false), None);
        assert_eq!(read(0x0038, true), Some(7));
        assert_eq!(read(0x4038, true), None, "a CPC+'s lower ROM moved");
    }

    #[test]
    fn the_flash_is_kept_in_its_file() {
        let path = std::env::temp_dir().join(format!("bemu_xmem_{}.bin", std::process::id()));
        let _ = std::fs::remove_file(&path);
        drop(XMem::new(Some(path.clone()), Switches::default()).unwrap());
        assert!(!path.exists(), "nothing changed, nothing kept");
        let mut card = XMem::new(Some(path.clone()), Switches::default()).unwrap();
        card.set_rom(5, Some(&[1, 2, 3]));
        let state = card.save_state();
        card.set_rom(5, None);
        assert_eq!(card.rom(5)[..4], [0xff; 4]);
        card.restore_snapshot(&state).unwrap();
        assert_eq!(card.rom(5)[..4], [0xff; 4], "a snapshot leaves what its file has");
        card.restore_state(&state).unwrap();
        drop(card);
        let card = XMem::new(Some(path.clone()), Switches::default()).unwrap();
        assert_eq!(card.rom(5)[..4], [1, 2, 3, 0xff]);
        // a ROM given as the flash would be written over by 512K
        for size in [SIZE + 1, 0x4000, 0x8000] {
            std::fs::write(&path, vec![0; size]).unwrap();
            assert!(XMem::new(Some(path.clone()), Switches::default()).is_err(), "{size}");
        }
        std::fs::write(&path, []).unwrap();
        assert!(XMem::new(Some(path.clone()), Switches::default()).is_ok(), "an empty file is a new one");
        std::fs::remove_file(&path).unwrap();
    }
}
