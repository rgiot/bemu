//! The Play2CPC (abalore and TotO, 2021): it plays a CPC+'s cartridges on a CPC, and adds 512K of RAM, a
//! sound chip and an interrupt at any line.
//!
//! - **The cartridge** takes the place of the CPC's ROMs, paged as a CPC+'s ASIC does it: at the bottom, the
//!   page of RMR2 where RMR2 says; at the top, the page of the ROM chosen. A rewritable cartridge (an
//!   `.xpr`) is flash memory: a program writes it through the ROMs, with the commands of
//!   [`bemu_chips::flash`].
//! - **The V-ROM**, 512K of RAM: the ROMs &E0 to &FF, written as they are read. Nothing written there
//!   goes to the CPC's RAM underneath.
//! - **The interrupt**: an NMI on the CRTC's CURSOR, as the PlayCity's CTC gives it, while the last output
//!   to the Gate Array with A13 high had A8 low (&7Exx; &7Fxx, as programs do, stops it).
//! - **The sound**: an [OPN3](crate::opn3). A register of its first page is chosen at &F988, one of the
//!   second at &F984, its value is at &F888; its two states are read at &F988 and &F984. Its AY part is
//!   where the PlayCity has its left one, and is it here.
//! - **Its other ports**: a register at &F98A, one of the second page at &F98B, their values at &F88A and
//!   &F88B. Inferred, no document gives them: the program CPCWiki names for the card (`validation/play2cpc`)
//!   uses no others, and the recording that comes with it has the FM played through them.
//!
//! With no cartridge, the CPC starts as without the card (its BOOT switch), and the rest works.
//!
//! What the card does is from CPCWiki's page on it and the emulator ACE's card.

use std::any::Any;

use bemu_base::shortcut::Shortcuts;
use bemu_chips::asic::{lower_rom_quarter, Asic};
use bemu_chips::cartridge::{Cartridge, SLOT_PAGES};
use bemu_chips::expansion_port::{decode_state, decode_with_memory, encode_state, encode_with_memory};
use bemu_chips::expansion_port::{DeviceState, ExpansionDevice, ExpansionPin, ExpansionPort, Rested};
use bemu_chips::flash::{self, Registers as FlashRegisters};
use bemu_chips::psg::Psg;

use crate::opn3::{Opn3, Opn3State};
use crate::PlayCity;

const PAGE: usize = 0x4000;
/// What the cartridge port reaches, and the size of the V-ROM.
const SLOT: usize = SLOT_PAGES * PAGE;
/// The first ROM of the V-ROM.
const V_ROM: u8 = 0xe0;

// (a slot of a rewritable cartridge is a chip of flash memory)
const _: () = assert!(SLOT == flash::SIZE);

/// The ports of its sound chip: of the PlayCity's left AY too; the register of the second page.
/// Then the PlayCity's, of the CTC's channel the CURSOR triggers.
const SOUND_REGISTER: u16 = 0xf988;
const SOUND_SECOND_REGISTER: u16 = 0xf984;
const SOUND_VALUE: u16 = 0xf888;
/// The others (inferred: see above).
const OTHER_REGISTER: u16 = 0xf98a;
const OTHER_SECOND_REGISTER: u16 = 0xf98b;
const OTHER_VALUE: u16 = 0xf88a;
const OTHER_SECOND_VALUE: u16 = 0xf88b;
const CURSOR_CHANNEL: u16 = 0xf881;
/// The channel counts one rising edge, or stops.
const EACH_CURSOR: [u8; 2] = [0x57, 1];
const NO_CURSOR: [u8; 1] = [0x03];

/// Everything of it that moves but its memory.
#[derive(Default, serde::Serialize, serde::Deserialize)]
struct Registers {
    /// The last bytes written to the Gate Array for the ROMs, and for the page at the bottom.
    rmr: u8,
    rmr2: u8,
    /// The ROM chosen (&DFxx).
    rom: u8,
    /// The slot of the cartridge ([`Cartridge::slot`]).
    slot: usize,
    flash: FlashRegisters,
    /// The page and the offset being read, told to the cartridge once the read is over.
    reading: Option<(u8, u16)>,
    /// The CURSOR gives an NMI.
    interrupts: bool,
    /// The register chosen of the sound chip is one of its second page.
    second_page: bool,
    /// What the two cards have in common; no program reaches the rest of it.
    playcity: PlayCity,
}

#[derive(serde::Serialize, serde::Deserialize)]
struct State<R> {
    registers: R,
    opn3: Opn3State,
}

/// What is at an address the card answers.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Place {
    /// An offset in the V-ROM.
    VRom(usize),
    /// A page of the cartridge, and the offset in it.
    Cartridge(u8, u16),
}

pub struct Play2Cpc {
    registers: Registers,
    opn3: Opn3,
    cartridge: Option<Cartridge>,
    /// The V-ROM, then the slots of a cartridge that can be rewritten.
    memory: Vec<u8>,
}

/// The card with no cartridge.
impl Default for Play2Cpc {
    fn default() -> Self {
        Self { registers: Registers::default(), opn3: Opn3::default(), cartridge: None, memory: vec![0; SLOT] }
    }
}

impl Play2Cpc {
    /// The card with a cartridge in it.
    pub fn new(mut cartridge: Cartridge, rewritable: bool) -> Self {
        let mut card = Self::default();
        if rewritable {
            for slot in 0..cartridge.slot_count() {
                cartridge.set_slot(slot);
                for page in 0..SLOT_PAGES as u8 {
                    card.memory.extend((0..PAGE as u16).map(|offset| cartridge.read(page, offset)));
                }
            }
        }
        cartridge.set_slot(0);
        card.cartridge = Some(cartridge);
        card
    }

    /// The card with the cartridge of a file (`.cpr`, `.xpr`, `.cro`), or of a zip archive (`entry`, or its first
    /// one): a CPR is read only, an XPR can be rewritten (in memory: the file stays as it is).
    pub fn from_bytes(bytes: &[u8], name: &str, entry: Option<&str>) -> Result<Self, String> {
        let cartridge = Cartridge::from_bytes(bytes, name, entry)?;
        let rewritable = cartridge.is_expanded();
        Ok(Self::new(cartridge, rewritable))
    }

    /// The card with the cartridge of a file of the host's: `game.cpr`, `games.zip#game.xpr`.
    #[cfg(not(target_arch = "wasm32"))]
    pub fn open(spec: &str) -> Result<Self, String> {
        let cartridge = Cartridge::load_file(spec)?;
        let rewritable = cartridge.is_expanded();
        Ok(Self::new(cartridge, rewritable))
    }

    pub fn is_rewritable(&self) -> bool {
        self.memory.len() > SLOT
    }

    pub fn cartridge(&self) -> Option<&Cartridge> {
        self.cartridge.as_ref()
    }

    /// The ROM chosen.
    pub fn rom(&self) -> u8 {
        self.registers.rom
    }

    /// The cartridge's page at the bottom.
    pub fn bottom_page(&self) -> u8 {
        self.registers.rmr2 & 7
    }

    /// The CURSOR gives an NMI.
    pub fn interrupts(&self) -> bool {
        self.registers.interrupts
    }

    fn set_slot(&mut self, slot: usize) {
        if let Some(cartridge) = &mut self.cartridge {
            cartridge.set_slot(slot);
        }
    }

    fn bottom_enabled(&self) -> bool {
        self.registers.rmr & 4 == 0
    }

    fn top_enabled(&self) -> bool {
        self.registers.rmr & 8 == 0
    }

    fn place(&self, address: u16) -> Option<Place> {
        let offset = address & 0x3fff;
        let quarter = (address >> 14) as u8;
        if self.cartridge.is_some() && self.bottom_enabled() && quarter == lower_rom_quarter(self.registers.rmr2) {
            return Some(Place::Cartridge(self.bottom_page(), offset));
        }
        match self.registers.rom {
            _ if !self.top_enabled() || quarter != 3 => None,
            rom @ V_ROM.. => Some(Place::VRom(usize::from(rom - V_ROM) * PAGE + usize::from(offset))),
            rom => self.cartridge.is_some().then(|| Place::Cartridge(Asic::cartridge_page_of_rom(rom), offset)),
        }
    }

    /// Where the slot of a rewritable cartridge is in the memory.
    fn slot(&self) -> std::ops::Range<usize> {
        let start = SLOT * (1 + self.registers.slot);
        start..start + SLOT
    }

    fn read(&self, place: Place) -> u8 {
        match place {
            Place::VRom(at) => self.memory[at],
            Place::Cartridge(page, offset) if self.is_rewritable() => {
                let at = usize::from(page) * PAGE + usize::from(offset);
                self.registers.flash.read(&self.memory[self.slot()], at)
            }
            Place::Cartridge(page, offset) => self.cartridge.as_ref().map_or(0xff, |it| it.read(page, offset)),
        }
    }

    fn write(&mut self, place: Place, value: u8) {
        match place {
            Place::VRom(at) => self.memory[at] = value,
            Place::Cartridge(page, offset) if self.is_rewritable() => {
                let slot = self.slot();
                self.registers.flash.write(&mut self.memory[slot], usize::from(page) * PAGE + usize::from(offset), value);
            }
            Place::Cartridge(..) => {}
        }
    }

    /// The read of [`Registers::reading`] is over.
    fn was_read(&mut self) {
        let read = self.registers.reading.take();
        if let (Some((page, offset)), Some(cartridge)) = (read, &mut self.cartridge) {
            cartridge.was_read(page, offset);
            self.registers.slot = cartridge.slot();
        }
    }

    fn set_interrupts(&mut self, on: bool) {
        if std::mem::replace(&mut self.registers.interrupts, on) != on {
            let bytes: &[u8] = if on { &EACH_CURSOR } else { &NO_CURSOR };
            for &byte in bytes {
                self.registers.playcity.write(CURSOR_CHANNEL, byte);
            }
        }
    }

    fn io_write(&mut self, port: u16, value: u8) {
        if port & 0xc000 == 0x4000 {
            if port & 0x2000 != 0 {
                self.set_interrupts(port & 0x0100 == 0);
            }
            match value >> 5 {
                0b100 => self.registers.rmr = value,
                0b101 => self.registers.rmr2 = value,
                _ => {}
            }
        }
        if port & 0x2000 == 0 {
            self.registers.rom = value;
        }
        let page = 2 * u32::from(self.registers.second_page);
        match port {
            SOUND_REGISTER | SOUND_SECOND_REGISTER | OTHER_REGISTER | OTHER_SECOND_REGISTER => {
                self.registers.second_page = matches!(port, SOUND_SECOND_REGISTER | OTHER_SECOND_REGISTER);
                self.opn3.write(2 * u32::from(self.registers.second_page), value);
                // (the second page has no register of the AY's)
                let ay = if self.registers.second_page { 0xff } else { value };
                self.registers.playcity.write(SOUND_REGISTER, ay);
            }
            SOUND_VALUE | OTHER_VALUE | OTHER_SECOND_VALUE => {
                self.opn3.write(1 + page, value);
                self.registers.playcity.write(SOUND_VALUE, value);
            }
            _ => {}
        }
    }

    fn io_read(&self, port: u16) -> Option<u8> {
        match port {
            SOUND_REGISTER | OTHER_REGISTER => Some(self.opn3.read(0)),
            SOUND_SECOND_REGISTER | OTHER_SECOND_REGISTER => Some(self.opn3.read(2)),
            SOUND_VALUE | OTHER_VALUE | OTHER_SECOND_VALUE => Some(self.opn3.read(1)),
            _ => None,
        }
    }

    fn state(&self) -> State<&Registers> {
        State { registers: &self.registers, opn3: self.opn3.state() }
    }

    fn set_state(&mut self, State { registers: saved, opn3 }: State<Registers>) -> Result<(), String> {
        if saved.slot >= self.cartridge.as_ref().map_or(1, Cartridge::slot_count) {
            return Err("a state of another cartridge".to_owned());
        }
        self.opn3.restore(&opn3)?;
        self.set_slot(saved.slot);
        // (the chip keeps its sound output)
        let mut playcity = std::mem::take(&mut self.registers.playcity);
        playcity.restore(saved.playcity);
        self.registers = Registers { playcity, ..saved };
        Ok(())
    }
}

/// The V-ROM is in it, and a cartridge that can be rewritten; one that cannot is the machine's
/// configuration.
impl DeviceState for Play2Cpc {
    fn state_code(&self) -> [u8; 4] {
        *b"P2CP"
    }

    fn save_state(&self) -> Vec<u8> {
        encode_with_memory(&self.state(), &self.memory)
    }

    fn restore_state(&mut self, state: &[u8]) -> Result<(), String> {
        let (state, memory) = decode_with_memory(state, self.memory.len())?;
        self.set_state(state)?;
        self.memory.copy_from_slice(memory);
        Ok(())
    }

    fn memory(&self) -> Option<&[u8]> {
        Some(&self.memory)
    }

    fn memory_mut(&mut self) -> Option<&mut [u8]> {
        Some(&mut self.memory)
    }

    fn save_registers(&self) -> Vec<u8> {
        encode_state(&self.state())
    }

    fn restore_registers(&mut self, state: &[u8]) -> Result<(), String> {
        self.set_state(decode_state(state)?)
    }
}

impl ExpansionDevice for Play2Cpc {
    fn name(&self) -> &'static str {
        "Play2CPC"
    }

    bemu_chips::device_state_hooks!();

    /// With none of its ROMs there and no NMI to give, it only looks at the ports and counts the time.
    ///
    /// SHORTCUT: only at the precision of a NOP, never on the ticks.
    fn shortcut_rests(&self, permit: Shortcuts, upper_rom: bool) -> bool {
        // (without a cartridge, only the V-ROM is its)
        let no_rom = match self.cartridge {
            Some(_) => !self.bottom_enabled() && !self.top_enabled(),
            None => !self.top_enabled() || self.registers.rom < V_ROM,
        };
        no_rom
            && self.registers.reading.is_none()
            && self.registers.playcity.shortcut_rests(permit, upper_rom)
    }

    /// SHORTCUT: only at the precision of a NOP, never on the ticks.
    fn shortcut_rested(&mut self, permit: Shortcuts, time: Rested) {
        self.registers.playcity.shortcut_rested(permit, time);
        self.opn3.pass(time.ticks);
    }

    fn tick(&mut self, port: &mut ExpansionPort) {
        if let Some((address, value)) = port.io_write_started() {
            self.io_write(address, value);
        }
        if let Some(value) = port.io_read().and_then(|address| self.io_read(address)) {
            port.drive_data(value);
        }

        if let Some(address) = port.memory_read() {
            if let Some(place) = self.place(address) {
                port.replace_memory(self.read(place));
                if let Place::Cartridge(page, offset) = place {
                    self.registers.reading = Some((page, offset));
                }
            }
        } else {
            self.was_read();
        }
        if let Some(place) = port.memory_write().and_then(|address| self.place(address)) {
            if matches!(place, Place::VRom(_)) {
                port.assert(ExpansionPin::RAMDIS);
            }
            if let Some((_, value)) = port.memory_write_started() {
                self.write(place, value);
            }
        }

        self.registers.playcity.run(port);
        self.opn3.pass(1);
    }

    fn reset(&mut self) {
        self.set_slot(0);
        self.opn3.reset();
        let mut playcity = std::mem::take(&mut self.registers.playcity);
        playcity.reset();
        self.registers = Registers { playcity, ..Registers::default() };
    }

    fn has_sound(&self) -> bool {
        true
    }

    fn sound(&self) -> [f32; 2] {
        let ay = self.registers.playcity.sound()[0];
        self.opn3.sample().map(|fm| ay + fm)
    }

    fn sound_chips(&mut self) -> Vec<(&'static str, &mut Psg)> {
        self.registers.playcity.sound_chips().into_iter().filter(|(name, _)| *name == "left").collect()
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

    /// A cartridge of `pages`, each full of its number.
    fn cartridge(pages: usize) -> Cartridge {
        let bytes: Vec<u8> = (0..pages).flat_map(|page| [page as u8; PAGE]).collect();
        Cartridge::from_rom(&bytes).unwrap()
    }

    fn at(card: &Play2Cpc, address: u16) -> Option<u8> {
        card.place(address).map(|place| card.read(place))
    }

    #[test]
    fn the_cartridge_is_paged_as_on_a_cpc_plus() {
        let mut card = Play2Cpc::new(cartridge(32), false);
        assert_eq!((at(&card, 0x0000), at(&card, 0x4000), at(&card, 0xc000)), (Some(0), None, Some(1)));
        card.io_write(0xdf00, 7);
        assert_eq!(at(&card, 0xc000), Some(3));
        card.io_write(0xdf00, 0x9f);
        assert_eq!(at(&card, 0xffff), Some(31));
        // RMR2: the page 5 at &4000, then at &8000
        card.io_write(0x7f00, 0xad);
        assert_eq!((at(&card, 0x0000), at(&card, 0x4000)), (None, Some(5)));
        card.io_write(0x7f00, 0xb5);
        assert_eq!((at(&card, 0x4000), at(&card, 0x8000)), (None, Some(5)));
        // the ROMs off
        card.io_write(0x7f00, 0x8c);
        assert!((0..4).all(|block| at(&card, block << 14).is_none()));
        // a smaller cartridge repeats
        let mut card = Play2Cpc::new(cartridge(8), false);
        card.io_write(0xdf00, 0x89);
        assert_eq!(at(&card, 0xc000), Some(1));
    }

    #[test]
    fn the_v_rom_is_written_and_the_cartridge_not() {
        let mut card = Play2Cpc::new(cartridge(32), false);
        for (rom, kept) in [(0xe0, true), (0xff, true), (0xdf, false), (0, false)] {
            card.io_write(0xdf00, rom);
            let place = card.place(0xc123).unwrap();
            card.write(place, 0x5a);
            assert_eq!(card.read(place) == 0x5a, kept, "ROM {rom:02X}");
        }
        let state = card.save_state();
        let mut other = Play2Cpc::new(cartridge(32), false);
        other.restore_state(&state).unwrap();
        assert_eq!(other.memory, card.memory);
        assert_eq!(other.save_state(), state);
    }

    #[test]
    fn a_rewritable_cartridge_is_flash() {
        let mut card = Play2Cpc::new(cartridge(64), true);
        // &5555 is the page 1's, &2AAA the page 0's (at the bottom)
        let write = |card: &mut Play2Cpc, rom: u8, offset: u16, value: u8| {
            card.io_write(0xdf00, 0x80 | rom);
            let place = card.place(0xc000 | offset).unwrap();
            card.write(place, value);
        };
        for (rom, offset, value) in [(1, 0x1555, 0xaa), (0, 0x2aaa, 0x55), (1, 0x1555, 0xa0), (9, 0x10, 0x08)] {
            write(&mut card, rom, offset, value);
        }
        card.io_write(0xdf00, 0x89);
        assert_eq!((at(&card, 0xc010), at(&card, 0xc011)), (Some(9 & 8), Some(9)));
        // the second half of the cartridge: a read of &3FFE of the page 0
        card.registers.reading = Some((0, 0x3ffe));
        card.was_read();
        assert_eq!(at(&card, 0xc010), Some(41));
        // and a state brings its slot back
        let state = card.save_state();
        let mut other = Play2Cpc::new(cartridge(64), true);
        other.restore_state(&state).unwrap();
        other.io_write(0xdf00, 0x89);
        assert_eq!(at(&other, 0xc010), Some(41));
        assert!(Play2Cpc::new(cartridge(32), true).restore_state(&state).is_err());
    }

    /// Without a cartridge the CPC's ROMs are its own, and the V-ROM is there.
    #[test]
    fn it_works_without_a_cartridge() {
        let mut card = Play2Cpc::default();
        assert_eq!((at(&card, 0x0000), at(&card, 0xc000)), (None, None));
        card.io_write(0xdf00, 0xe1);
        let place = card.place(0xc000).unwrap();
        card.write(place, 7);
        assert_eq!((at(&card, 0x0000), at(&card, 0xc000)), (None, Some(7)));
    }

    fn register(card: &mut Play2Cpc, port: u16, register: u8, value: u8) {
        card.io_write(port, register);
        card.io_write(if port & 2 == 0 { 0xf888 } else { port - 0x100 }, value);
    }

    /// The registers of the second page are not the AY's; the chip says what it is.
    #[test]
    fn the_sound_chip_keeps_its_two_pages_apart() {
        let mut card = Play2Cpc::default();
        register(&mut card, 0xf988, 8, 15);
        register(&mut card, 0xf988, 0x28, 1);
        register(&mut card, 0xf984, 8, 2);
        card.io_write(0xf988, 8);
        assert_eq!((card.io_read(0xf888), card.io_read(0xf988), card.io_read(0xf884)), (Some(15), Some(0), None));
        assert_eq!(card.registers.playcity.ays()[1].register(8), 15);
        card.io_write(0xf988, 0xff);
        assert_eq!(card.io_read(0xf888), Some(2), "an OPN3's");
    }

    /// The Hz of what is heard on the left, by its rises, over a tenth of a second.
    fn pitch(card: &mut Play2Cpc) -> usize {
        let (mut high, mut rises) = (false, 0);
        for _ in 0..100_000 {
            card.opn3.pass(16);
            let level = card.opn3.sample()[0];
            if level > 0.01 && !high {
                rises += 1;
            }
            high = if level.abs() > 0.01 { level > 0.0 } else { high };
        }
        rises * 10
    }

    /// A channel of each page plays an A of 440 Hz, a sine; and its state is its sound's.
    #[test]
    fn the_fm_plays() {
        for (port, key) in [(0xf988, 0xf0), (0xf984, 0xf4), (0xf98a, 0xf0), (0xf98b, 0xf4)] {
            let mut card = Play2Cpc::default();
            for operator in [0, 4, 8, 12] {
                for (at, value) in [(0x30, 1), (0x40, 0x7f), (0x50, 0x1f), (0x60, 0), (0x70, 0), (0x80, 0x0f)] {
                    register(&mut card, port, at + operator, value);
                }
            }
            register(&mut card, port, 0x4c, 0);
            register(&mut card, port, 0xb0, 7);
            register(&mut card, port, 0xb4, 0xc0);
            // 440 Hz * 144 / 8 MHz * 2^20 / 2^(block - 1): 1038 in the block 4
            register(&mut card, port, 0xa4, (4 << 3) | (1038 >> 8) as u8);
            register(&mut card, port, 0xa0, (1038 & 0xff) as u8);
            assert_eq!(pitch(&mut card), 0);
            register(&mut card, 0xf988, 0x28, key);
            assert!((430..=450).contains(&pitch(&mut card)), "{port:04X}");
            let mut other = Play2Cpc::default();
            other.restore_state(&card.save_state()).unwrap();
            for _ in 0..1000 {
                card.opn3.pass(100);
                other.opn3.pass(100);
                assert_eq!(card.sound(), other.sound());
            }
        }
    }

    /// The timer A: 1024 less its value, in samples.
    #[test]
    fn the_timers_end() {
        let mut card = Play2Cpc::default();
        register(&mut card, 0xf988, 0x24, 0xff);
        register(&mut card, 0xf988, 0x25, 0);
        register(&mut card, 0xf988, 0x27, 0x05);
        card.opn3.pass(3 * 288);
        assert_eq!(card.io_read(0xf988), Some(0));
        card.opn3.pass(2 * 288);
        assert_eq!(card.io_read(0xf988), Some(1));
    }
}
