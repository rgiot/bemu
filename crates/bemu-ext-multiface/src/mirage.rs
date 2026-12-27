//! The Mirage Imager (Mirage Microcomputers, 1986): a red button stops the program, and the card's
//! own saves the whole machine to a tape or a disc.
//!
//! - **Its memory.** 8K of ROM (its program) and 8K of RAM. The ROM, while it is there, takes the place
//!   of everything from &0000 to &3FFF, twice (&2000-&3FFF is the same): neither the CPC's ROM nor its RAM
//!   is read there, nor written. The RAM is not in the Z80's memory but in its ports: a page of 512 bytes
//!   at &FC00-&FDFF, chosen by a write to &FE00-&FFFF, and only while a program is stopped.
//! - **The button.** It pulls /NMI until the Z80 fetches &0066: the ROM is there from that fetch on.
//! - **The way back.** The ROM ends with a jump to &2016, a RET: a fetch in &2000-&2FFF gives the
//!   stopped program back.
//! - **What is under the ROM.** A fetch in &3000-&3FFF takes the ROM away, or puts it back: the card's
//!   program calls &3FFB (a RET) from a routine it copied to the RAM, reads and writes &0000-&3FFF, and
//!   calls it again.
//! - **The screen mode.** While no program is stopped, what is written to the Gate Array for the mode and
//!   the ROMs chooses the page too: the card's program looks for the page it is given to know the mode.
//!
//! What the card does is from CPCWiki's page on it, its ROM (which says how it uses its ports), and the
//! emulator ACE's card.

use std::any::Any;

use bemu_base::shortcut::Shortcuts;
use bemu_chips::expansion_port::{ExpansionDevice, ExpansionPin, ExpansionPort};

use crate::Program;
pub use crate::{StopCard, SIZE};

const PAGE: usize = 0x200;

#[derive(Clone, serde::Serialize, serde::Deserialize)]
pub struct MirageImager {
    #[serde(skip)]
    rom: Program,
    #[serde(with = "bemu_base::serde_arrays::boxed")]
    ram: Box<[u8; SIZE]>,
    /// The RAM's page at &FC00-&FDFF (0-15).
    page: u8,
    /// The button was pressed, the Z80 has not come to &0066 yet.
    pressed: bool,
    /// A program is stopped.
    stopped: bool,
    /// The ROM is at &0000-&3FFF.
    paged: bool,
    /// The address of the opcode being fetched.
    fetching: Option<u16>,
}

impl StopCard for MirageImager {
    const NAME: &'static str = "Mirage Imager";

    fn bundled_rom() -> &'static [u8] {
        bemu_base::roms::MIRAGE_IMAGER.get()
    }

    fn new(rom: &[u8]) -> Result<Self, String> {
        Ok(Self {
            rom: Program::read(Self::NAME, rom)?,
            ram: Box::new([0; SIZE]),
            page: 0,
            pressed: false,
            stopped: false,
            paged: false,
            fetching: None,
        })
    }

    fn stop(&mut self) -> bool {
        self.pressed = !self.stopped;
        self.pressed
    }

    fn is_stopped(&self) -> bool {
        self.stopped
    }

    fn is_paged(&self) -> bool {
        self.paged
    }
}

impl MirageImager {
    /// Its RAM: what it kept of the machine.
    pub fn ram(&self) -> &[u8; SIZE] {
        &self.ram
    }

    fn place(&self, port: u16) -> Option<usize> {
        (self.stopped && port & 0xfe00 == 0xfc00)
            .then(|| usize::from(self.page & 0x0f) * PAGE + usize::from(port) % PAGE)
    }

    fn io_write(&mut self, port: u16, value: u8) {
        if let Some(place) = self.place(port) {
            self.ram[place] = value;
        } else if self.stopped && port & 0xfe00 == 0xfe00 || !self.stopped && port & 0x8000 == 0 && value & 0xc0 == 0x80
        {
            self.page = value & 0x0f;
        }
    }

    /// The opcode at `address` was fetched.
    fn fetched(&mut self, address: u16) {
        match address >> 12 {
            _ if !self.stopped => {}
            2 => {
                self.stopped = false;
                self.paged = false;
            }
            3 => self.paged = !self.paged,
            _ => {}
        }
    }
}

bemu_chips::device_state!(MirageImager, b"MIRA", keeping rom);

impl ExpansionDevice for MirageImager {
    fn name(&self) -> &'static str {
        "Mirage Imager"
    }

    bemu_chips::device_state_hooks!();

    /// With no program stopped, it only looks at the outputs of the Z80.
    ///
    /// SHORTCUT: only at the precision of a NOP, never on the ticks.
    fn shortcut_rests(&self, _permit: Shortcuts, _upper_rom: bool) -> bool {
        !self.pressed && !self.stopped && self.fetching.is_none()
    }

    fn tick(&mut self, port: &mut ExpansionPort) {
        if let Some((address, value)) = port.io_write_started() {
            self.io_write(address, value);
        }
        if let Some(place) = port.io_read().and_then(|address| self.place(address)) {
            port.drive_data(self.ram[place]);
        }

        if let Some(address) = port.opcode_fetch() {
            if self.pressed && address == 0x0066 {
                self.pressed = false;
                self.stopped = true;
                self.paged = true;
            }
            self.fetching = Some(address);
        }
        let here = |address: &u16| self.paged && *address < 0x4000;
        if let Some(address) = port.memory_read().filter(here) {
            port.replace_memory(self.rom[usize::from(address) % SIZE]);
        } else if port.memory_write().filter(here).is_some() {
            port.assert(ExpansionPin::RAMDIS);
        }
        if port.m1_ends() {
            if let Some(address) = self.fetching.take() {
                self.fetched(address);
            }
        }

        if self.pressed {
            port.assert(ExpansionPin::Neg_NMI);
        }
    }

    fn reset(&mut self) {
        self.page = 0;
        self.pressed = false;
        self.stopped = false;
        self.paged = false;
        self.fetching = None;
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
    fn the_rom_is_8k_with_or_without_an_amsdos_header() {
        let mut file = vec![0xaa; 128];
        file.extend([0x55; SIZE]);
        assert_eq!(MirageImager::new(&file).unwrap().rom[0], 0x55);
        assert!(MirageImager::new(&[0; 0x4000]).is_err());
        // &0016, where the ROM jumps to give the program back, and &1FFB: RET
        let card = MirageImager::with_bundled_rom();
        assert_eq!((card.rom[0x16], card.rom[0x1ffb]), (0xc9, 0xc9));
    }

    #[test]
    fn its_ram_is_in_the_ports_while_a_program_is_stopped() {
        let mut card = MirageImager::with_bundled_rom();
        card.io_write(0xfc00, 1);
        assert_eq!(card.ram[0], 0, "not before");
        // the Gate Array's mode 2 with the upper ROM on
        card.io_write(0x7f00, 0x86);
        card.io_write(0x7f00, 0x46);
        assert_eq!(card.page, 6);
        card.stopped = true;
        card.io_write(0xfc00, 1);
        card.io_write(0xfdff, 2);
        assert_eq!((card.ram[6 * PAGE], card.ram[7 * PAGE - 1]), (1, 2));
        card.io_write(0x7f00, 0x80);
        assert_eq!(card.page, 6, "only the card's own port now");
        card.io_write(0xfe00, 0x1f);
        card.io_write(0xfc00, 3);
        assert_eq!(card.ram[15 * PAGE], 3);
    }

    #[test]
    fn the_fetches_move_the_rom() {
        let mut card = MirageImager::with_bundled_rom();
        assert!(card.stop());
        card.fetched(0x3ffb);
        assert!(!card.paged, "nothing is stopped yet");
        (card.pressed, card.stopped, card.paged) = (false, true, true);
        assert!(!card.stop(), "not twice");
        card.fetched(0x3ffb);
        assert!(!card.is_paged() && card.is_stopped());
        card.fetched(0xa103);
        card.fetched(0x3ffb);
        assert!(card.is_paged());
        card.fetched(0x2016);
        assert!(!card.is_paged() && !card.is_stopped());
        assert!(card.stop());
    }
}
