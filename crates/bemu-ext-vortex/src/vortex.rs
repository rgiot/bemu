//! Vortex's RAM expansions for the CPC 464 and 664 (1985): the SP 64, SP 128, SP 256, SP 320 and
//! SP 512, a board fitted inside the computer between the main board and the Z80 and Gate Array,
//! with 64K to 512K of RAM and the 16K ROM of BOS, its Banked Operating System.
//!
//! - **Its RAM.** Blocks of 64K, 1 to 8 of them. One half of a block (32K) is seen at a time, at
//!   its own addresses, in place of the CPC's RAM: the lower half at &0000-&7FFF or the upper one at
//!   &8000-&FFFF. The other half of the memory stays the CPC's, and so does the picture: the Gate
//!   Array always reads the CPC's own 64K.
//! - **Its two registers.** An OUT to &FBBD (A10, A6 and A1 low) chooses the block (bits 2-0) and
//!   whether the card's RAM is asked for (bit 5). The card also keeps what is written to the Gate
//!   Array (&7Fxx) with bit 7 set: bit 5 lets the RAM chosen in, bit 6 tells which half (0: the lower
//!   one, 1: the upper one). The Gate Array itself ignores the bytes with bits 7 and 6 set, so BOS
//!   writes those to move the half without touching the screen mode or the ROMs.
//! - **ROM first.** Where the CPC reads a ROM, the ROM is read, not the card's RAM; a write goes to
//!   the card's RAM, and never to the CPC's under it.
//! - **Its ROM.** BOS is the upper ROM 6, the number compared whole. With bit 3 of &FBBD set, it is
//!   read wherever a ROM is: at &C000-&FFFF whatever the ROM selected, and at &0000-&3FFF in the
//!   firmware's place.
//! - **A reset** clears the two registers and leaves the RAM as it was: BOS keeps there what
//!   |DISBOS noted.
//!
//! Sources: CPCWiki's page on the card (the decoding of the ports, the ROM's slot, bit 3 as its
//! author measured it on his card), Kevin Thacker's notes on the SP512 (the bits of the two
//! registers, the ROM's priority) and the code of BOS 1.0 and 2.1, which drives the card as told
//! here. Bit 3 is used by neither BOS; what it does is the least sure of these.
//!
//! - **Where it goes.** The board plugs in the sockets of the Z80 and of the Gate Array: those of a
//!   464 or of a 664. Not the cost-down 464 (its Gate Array is soldered, the CRTC in it), nor a 6128
//!   (its chips are elsewhere, and its own RAM banking answers the bytes the card keeps), nor a CPC+
//!   (an ASIC). [`ExpansionDevice::fits`] says so, and the board keeps the card out of the others.
//!
//! A block the card has no chips for reads &FF and keeps nothing: BOS counts the blocks at start by
//! writing each its number.

use std::any::Any;

use bemu_base::chip::Chip;
use bemu_base::model::CpcModel;
use bemu_base::shortcut::Shortcuts;
use bemu_chips::crtc::CrtcType;
use bemu_chips::expansion_port::{ExpansionDevice, ExpansionPin, ExpansionPort};

/// A block of its RAM.
pub const BLOCK: usize = 0x1_0000;
/// The size of its ROM.
pub const ROM_SIZE: usize = 0x4000;
/// The upper ROM BOS is.
pub const BOS_SLOT: u8 = 6;

/// &FBBD: the card's RAM is asked for.
const BANK_ON: u8 = 0x20;
/// &FBBD: its ROM wherever a ROM is read.
const BANK_ROM: u8 = 0x08;
/// The Gate Array's byte: the card's RAM is let in.
const GATE_ON: u8 = 0x20;
/// The Gate Array's byte: the upper half.
const GATE_UPPER: u8 = 0x40;

/// The models Vortex sold, by their RAM.
#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum Size {
    Sp64,
    Sp128,
    Sp256,
    Sp320,
    Sp512,
}

impl Size {
    pub const ALL: [Size; 5] = [
        Size::Sp64,
        Size::Sp128,
        Size::Sp256,
        Size::Sp320,
        Size::Sp512,
    ];

    /// Its RAM, in K.
    pub fn kb(self) -> usize {
        match self {
            Size::Sp64 => 64,
            Size::Sp128 => 128,
            Size::Sp256 => 256,
            Size::Sp320 => 320,
            Size::Sp512 => 512,
        }
    }

    /// The model with `kb` K of RAM.
    pub fn of_kb(kb: usize) -> Option<Self> {
        Self::ALL.into_iter().find(|size| size.kb() == kb)
    }

    /// Its blocks of 64K.
    pub fn blocks(self) -> usize {
        self.kb() / 64
    }
}

/// The BOS ROMs bemu comes with.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Bos {
    /// BOS 2.1 (1987), for the CPC 464.
    V21,
    /// BOS 2.1 for the CPC 664.
    V21For664,
    /// BOS 1.0 (1985), for the CPC 464: the one of the English handbook.
    V10,
}

impl Bos {
    /// The latest BOS made for `model`.
    pub fn of(model: CpcModel) -> Self {
        if model == CpcModel::Cpc664 {
            Bos::V21For664
        } else {
            Bos::V21
        }
    }

    /// Its name among the ROMs bemu comes with (`inner://NAME`).
    pub fn name(self) -> &'static str {
        match self {
            Bos::V21 => "bos21",
            Bos::V21For664 => "bos21_664",
            Bos::V10 => "bos10",
        }
    }

    fn rom(self) -> &'static [u8; ROM_SIZE] {
        match self {
            Bos::V21 => bemu_base::roms::BOS21.get(),
            Bos::V21For664 => bemu_base::roms::BOS21_664.get(),
            Bos::V10 => bemu_base::roms::BOS10.get(),
        }
    }
}

/// Whether the card can be fitted in a `model` with a CRTC of `crtc`: inside a 464 or a 664 with
/// their socketed chips, and nowhere else.
pub fn fits(model: CpcModel, crtc: CrtcType) -> Result<(), String> {
    if !matches!(model, CpcModel::Cpc464 | CpcModel::Cpc664) {
        return Err(format!(
            "the Vortex RAM card is fitted inside a CPC 464 or 664, not a {}",
            model.name()
        ));
    }
    if crtc == CrtcType::Crtc4 {
        return Err("the Vortex RAM card does not fit the cost-down 464 (CRTC 4): its Gate Array is soldered".to_owned());
    }
    Ok(())
}

pub struct VortexRam {
    size: Size,
    ram: Vec<u8>,
    /// BOS; none on a card without its EPROM (the SP 64/M).
    rom: Option<Box<[u8; ROM_SIZE]>>,
    /// The last byte written to &FBBD.
    bank: u8,
    /// The last byte written to the Gate Array with bit 7 set.
    gate: u8,
    /// The upper ROM the Z80 selected (&DFxx).
    selected_rom: u8,
}

impl VortexRam {
    pub const NAME: &'static str = "Vortex RAM";

    /// A card of `size`, with `rom` in its EPROM socket: 16K, or 16K after an AMSDOS header.
    /// Without one it is the RAM alone.
    pub fn new(size: Size, rom: Option<&[u8]>) -> Result<Self, String> {
        let rom = match rom {
            None => None,
            Some(file) => {
                let program = match file.len() {
                    ROM_SIZE => file,
                    n if n == ROM_SIZE + 128 => &file[128..],
                    n => return Err(format!("the Vortex RAM card's ROM is 16K, not {n} bytes")),
                };
                let mut rom = Box::new([0; ROM_SIZE]);
                rom.copy_from_slice(program);
                Some(rom)
            }
        };
        Ok(Self {
            size,
            ram: vec![0; size.blocks() * BLOCK],
            rom,
            bank: 0,
            gate: 0,
            selected_rom: 0,
        })
    }

    /// A card of `size` with one of the BOS ROMs bemu comes with.
    pub fn with_bundled_rom(size: Size, bos: Bos) -> Self {
        Self::new(size, Some(bos.rom())).expect("an embedded ROM is 16K")
    }

    pub fn size(&self) -> Size {
        self.size
    }

    /// Its RAM, block after block.
    pub fn ram(&self) -> &[u8] {
        &self.ram
    }

    pub fn ram_mut(&mut self) -> &mut [u8] {
        &mut self.ram
    }

    /// It has its EPROM.
    pub fn has_rom(&self) -> bool {
        self.rom.is_some()
    }

    /// The block chosen (0-7: with fewer chips, the last ones are not there).
    pub fn block(&self) -> u8 {
        self.bank & 7
    }

    /// The half of the memory its RAM is in now: `false` the lower one (&0000-&7FFF), `true` the
    /// upper one (&8000-&FFFF); none while the CPC's RAM is whole.
    pub fn mapped_half(&self) -> Option<bool> {
        (self.bank & BANK_ON != 0 && self.gate & GATE_ON != 0)
            .then_some(self.gate & GATE_UPPER != 0)
    }

    /// Whether the card's RAM is in place of the CPC's at `address`.
    fn takes(&self, address: u16) -> bool {
        self.mapped_half() == Some(address >= 0x8000)
    }

    /// Where `address` is in its RAM when the card has it there, in a block that has its chips.
    fn offset(&self, address: u16) -> Option<usize> {
        let offset = usize::from(self.block()) * BLOCK + usize::from(address);
        (offset < self.ram.len()).then_some(offset)
    }

    /// An output of the Z80: the card's own register, the byte it keeps of the Gate Array's, the
    /// upper ROM selected.
    fn output(&mut self, address: u16, value: u8) {
        // A10, A6 and A1 low
        if address & 0x0442 == 0 {
            self.bank = value;
        }
        // the Gate Array: A15 low, A14 high
        if address & 0xc000 == 0x4000 && value & 0x80 != 0 {
            self.gate = value;
        }
        if address & 0x2000 == 0 {
            self.selected_rom = value;
        }
    }

    /// With its RAM out of the memory, it only looks for the outputs of the Z80, but for its ROM
    /// where that is the one read (`upper_rom`: the upper ROM is paged in).
    fn rests(&self, upper_rom: bool) -> bool {
        self.mapped_half().is_none()
            && (self.rom.is_none()
                || (self.bank & BANK_ROM == 0 && !(upper_rom && self.selected_rom == BOS_SLOT)))
    }

    /// The byte of its ROM read at `address`, where the CPC reads a ROM and BOS is that one.
    fn rom_at(&self, address: u16) -> Option<u8> {
        let rom = self.rom.as_ref()?;
        let everywhere = self.bank & BANK_ROM != 0;
        let there = match address {
            0xc000..=0xffff => everywhere || self.selected_rom == BOS_SLOT,
            0x0000..=0x3fff => everywhere,
            _ => false,
        };
        there.then(|| rom[usize::from(address & 0x3fff)])
    }
}

/// Its registers (its RAM follows them, see
/// [`DeviceState::memory`](bemu_chips::expansion_port::DeviceState::memory)).
#[derive(serde::Serialize, serde::Deserialize)]
struct VortexState {
    bank: u8,
    gate: u8,
    selected_rom: u8,
}

impl VortexRam {
    fn registers(&self) -> VortexState {
        VortexState {
            bank: self.bank,
            gate: self.gate,
            selected_rom: self.selected_rom,
        }
    }

    fn set_registers(
        &mut self,
        VortexState {
            bank,
            gate,
            selected_rom,
        }: VortexState,
    ) {
        self.bank = bank;
        self.gate = gate;
        self.selected_rom = selected_rom;
    }
}

impl bemu_chips::expansion_port::DeviceState for VortexRam {
    fn state_code(&self) -> [u8; 4] {
        *b"VRTX"
    }

    fn save_state(&self) -> Vec<u8> {
        bemu_chips::expansion_port::encode_with_memory(&self.registers(), &self.ram)
    }

    fn restore_state(&mut self, state: &[u8]) -> Result<(), String> {
        let (registers, ram) =
            bemu_chips::expansion_port::decode_with_memory(state, self.ram.len())?;
        self.ram.copy_from_slice(ram);
        self.set_registers(registers);
        Ok(())
    }

    fn memory(&self) -> Option<&[u8]> {
        Some(&self.ram)
    }

    fn memory_mut(&mut self) -> Option<&mut [u8]> {
        Some(&mut self.ram)
    }

    fn save_registers(&self) -> Vec<u8> {
        bemu_chips::expansion_port::encode_state(&self.registers())
    }

    fn restore_registers(&mut self, state: &[u8]) -> Result<(), String> {
        self.set_registers(bemu_chips::expansion_port::decode_state(state)?);
        Ok(())
    }
}

impl ExpansionDevice for VortexRam {
    fn name(&self) -> &'static str {
        Self::NAME
    }

    bemu_chips::device_state_hooks!();

    /// SHORTCUT: only at the precision of a NOP, never on the ticks.
    fn shortcut_rests(&self, _permit: Shortcuts, upper_rom: bool) -> bool {
        self.rests(upper_rom)
    }

    fn fits(&self, model: CpcModel, crtc: CrtcType) -> Result<(), String> {
        fits(model, crtc)
    }

    fn tick(&mut self, port: &mut ExpansionPort) {
        if let Some((address, value)) = port.io_write_started() {
            self.output(address, value);
        }
        // the CPC's RAM keeps what it had under the card's
        if port
            .memory_write()
            .is_some_and(|address| self.takes(address))
        {
            port.assert(ExpansionPin::RAMDIS);
        }
        if let Some((address, value)) = port.memory_write_started() {
            if let Some(offset) = Some(address)
                .filter(|&address| self.takes(address))
                .and_then(|a| self.offset(a))
            {
                self.ram[offset] = value;
            }
        }
        let Some(address) = port.memory_read() else {
            return;
        };
        if !port.get_pin(ExpansionPin::Neg_ROMEN) {
            // a ROM is read: BOS when it is the one, and never the card's RAM
            if let Some(value) = self.rom_at(address) {
                port.replace_memory(value);
            }
        } else if self.takes(address) {
            port.replace_memory(self.offset(address).map_or(0xff, |offset| self.ram[offset]));
        }
    }

    /// The RAM stays as it was.
    fn reset(&mut self) {
        self.bank = 0;
        self.gate = 0;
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

    fn card(size: Size) -> VortexRam {
        VortexRam::new(size, Some(&[0x76; ROM_SIZE])).unwrap()
    }

    #[test]
    fn the_rom_is_16k_with_or_without_an_amsdos_header() {
        let mut file = vec![0xaa; 128];
        file.extend([0x55; ROM_SIZE]);
        assert_eq!(
            VortexRam::new(Size::Sp64, Some(&file))
                .unwrap()
                .rom
                .unwrap()[0],
            0x55
        );
        assert!(VortexRam::new(Size::Sp64, Some(&[0; 0x2000])).is_err());
        assert!(!VortexRam::new(Size::Sp64, None).unwrap().has_rom());
        for bos in [Bos::V21, Bos::V21For664, Bos::V10] {
            // a background ROM
            assert_eq!(
                VortexRam::with_bundled_rom(Size::Sp512, bos).rom.unwrap()[0],
                1,
                "{bos:?}"
            );
        }
    }

    #[test]
    fn the_models_have_their_blocks() {
        assert_eq!(Size::ALL.map(Size::blocks), [1, 2, 4, 5, 8]);
        assert_eq!(Size::of_kb(320), Some(Size::Sp320));
        assert_eq!(Size::of_kb(192), None);
        assert_eq!(card(Size::Sp320).ram().len(), 5 * BLOCK);
    }

    /// The two registers together bring a half of the block chosen.
    #[test]
    fn a_half_of_a_block_comes_with_both_registers() {
        let mut card = card(Size::Sp512);
        assert_eq!(card.mapped_half(), None);
        card.output(0xfbbd, 0x23);
        assert_eq!(
            card.mapped_half(),
            None,
            "the Gate Array's bit 5 is missing"
        );
        card.output(0x7f00, 0xa9);
        assert_eq!(card.mapped_half(), Some(false));
        assert!(card.takes(0x0000) && card.takes(0x7fff) && !card.takes(0x8000));
        assert_eq!(card.offset(0x1234), Some(3 * BLOCK + 0x1234));
        // the byte the Gate Array ignores moves the half
        card.output(0x7f00, 0xe9);
        assert_eq!(card.mapped_half(), Some(true));
        assert!(card.takes(0x8000) && card.takes(0xffff) && !card.takes(0x7fff));
        assert_eq!(card.offset(0xc000), Some(3 * BLOCK + 0xc000));
        card.output(0xfbbd, 0x03);
        assert_eq!(card.mapped_half(), None, "the CPC's RAM");
    }

    /// A pen or a colour written to the Gate Array is not the card's.
    #[test]
    fn only_the_bytes_with_bit_7_are_kept_of_the_gate_array() {
        let mut card = card(Size::Sp64);
        card.output(0xfbbd, 0x20);
        card.output(0x7f00, 0xa0);
        card.output(0x7f00, 0x54);
        card.output(0x7f00, 0x10);
        assert_eq!(card.mapped_half(), Some(false));
        // the upper ROM's number and the CRTC's ports are not the Gate Array's
        card.output(0xdf00, 0x80);
        card.output(0xbc00, 0x80);
        assert_eq!(card.mapped_half(), Some(false));
        assert_eq!(card.selected_rom, 0x80);
    }

    /// &FBBD is known by three address lines.
    #[test]
    fn the_register_is_decoded_by_a10_a6_and_a1() {
        let mut card = card(Size::Sp64);
        for port in [0xfbbd_u16, 0x0000, 0xf9b9, 0xfb3d] {
            card.bank = 0;
            card.output(port, 0x25);
            assert_eq!(card.bank, 0x25, "{port:04X}");
        }
        // the FDC's (A6 high), the PPI's and the CRTC's (A10 high)
        for port in [0xfb7e_u16, 0xfa7e, 0xf400, 0xbc00, 0x7f00, 0xdf00, 0xfbbf] {
            card.bank = 0;
            card.output(port, 0x25);
            assert_eq!(card.bank, 0, "{port:04X}");
        }
    }

    #[test]
    fn a_block_without_chips_is_not_there() {
        let mut card = card(Size::Sp128);
        card.output(0x7f00, 0xa0);
        card.output(0xfbbd, 0x21);
        assert_eq!(card.offset(0x4000), Some(BLOCK + 0x4000));
        card.output(0xfbbd, 0x22);
        assert!(card.takes(0x4000), "the CPC's RAM is out all the same");
        assert_eq!(card.offset(0x4000), None);
    }

    #[test]
    fn bos_is_the_rom_6_or_every_rom_with_bit_3() {
        let mut card = card(Size::Sp64);
        assert_eq!(card.rom_at(0xc000), None, "BASIC is selected");
        card.output(0xdf00, 6);
        assert_eq!(card.rom_at(0xc000), Some(0x76));
        assert_eq!(card.rom_at(0x0000), None, "the firmware");
        card.output(0xdf00, 0x86);
        assert_eq!(card.rom_at(0xc000), None, "the number is compared whole");
        card.output(0xfbbd, 0x08);
        assert_eq!(
            (
                card.rom_at(0xc000),
                card.rom_at(0x3fff),
                card.rom_at(0x4000)
            ),
            (Some(0x76), Some(0x76), None)
        );
        let bare = VortexRam::new(Size::Sp64, None).unwrap();
        assert_eq!(bare.rom_at(0xc000), None);
    }

    #[test]
    fn a_reset_clears_the_registers_and_leaves_the_ram() {
        let mut card = card(Size::Sp64);
        card.output(0xfbbd, 0x20);
        card.output(0x7f00, 0xa0);
        card.output(0xdf00, 6);
        card.ram[0x7d42] = 0x55;
        card.reset();
        assert_eq!(
            (card.mapped_half(), card.selected_rom, card.ram[0x7d42]),
            (None, 0, 0x55)
        );
    }

    #[test]
    fn it_rests_while_none_of_its_memory_is_read() {
        let mut card = card(Size::Sp64);
        assert!(card.rests(true), "BASIC is the upper ROM");
        card.output(0xdf00, 6);
        assert!(card.rests(false) && !card.rests(true));
        card.output(0xdf00, 0);
        card.output(0xfbbd, 0x20);
        card.output(0x7f00, 0xa0);
        assert!(!card.rests(false), "its RAM is in");
        card.output(0xfbbd, 0x08);
        assert!(!card.rests(false), "its ROM is everywhere");
    }

    /// Only the machines whose Z80 and Gate Array it can take the place of.
    #[test]
    fn it_fits_a_464_and_a_664_only() {
        let card = card(Size::Sp64);
        for model in CpcModel::ALL {
            let fits = ExpansionDevice::fits(&card, model, CrtcType::Crtc0).is_ok();
            assert_eq!(
                fits,
                matches!(model, CpcModel::Cpc464 | CpcModel::Cpc664),
                "{model:?}"
            );
        }
        assert!(fits(CpcModel::Cpc464, CrtcType::Crtc1A).is_ok());
        assert!(
            fits(CpcModel::Cpc464, CrtcType::Crtc4).is_err(),
            "the cost-down 464"
        );
        assert_eq!(
            (Bos::of(CpcModel::Cpc464), Bos::of(CpcModel::Cpc664)),
            (Bos::V21, Bos::V21For664)
        );
    }
}
