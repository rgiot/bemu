//! Romantic Robot's Multiface II, as MAME (`bus/cpc/mface2.cpp`) and Arnold (`multface.c`) describe
//! it.
//!
//! - **Its memory.** 8K of ROM (Romantic Robot's program: a dump the user gives) and 8K of RAM. When
//!   paged in, they take the place of &0000-&1FFF and &2000-&3FFF, whatever the CPC's own
//!   ROM and RAM configuration is (ROMDIS over the CPC's ROM, RAMDIS over its RAM). The writes
//!   there go to the card's RAM (or nowhere, under its ROM), not to the CPC's.
//! - **The stop button.** It pages the card in and pulls /NMI: the Z80 runs the card's ROM at
//!   &0066. Pressing it again does nothing until the program stopped has been given back.
//! - **Visible and invisible.** Only a visible card answers OUT &FEE8 (page in) and &FEEA (page
//!   out): it is after a reset (a program can find it) and while its program runs. To give the
//!   program back, its ROM calls &0065 (a RET), then pages itself out with an OUT &FEEA from its
//!   RAM (Romantic Robot's 1986 ROM: `LD BC,&FEEA : CALL &0065 : ... JP` to its RAM, `OUT (C),C`
//!   there): that OUT hides the card, and the stop button works again.
//! - **The hardware's state.** It keeps what the CPU writes to the Gate Array, the CRTC, the
//!   PPI's control and the ROM select in its RAM, for its program to save and restore. The ports
//!   are decoded fully by their high byte.

use std::any::Any;

use bemu_base::chip::Chip;
use bemu_base::shortcut::Shortcuts;
use bemu_chips::expansion_port::{ExpansionDevice, ExpansionPin, ExpansionPort};

/// The size of the ROM and of the RAM.
pub const SIZE: usize = 0x2000;

/// How long the stop button pulls /NMI, in the port's ticks.
const NMI_TICKS: u8 = 16;

/// The RAM's offsets where the card keeps the hardware's state (the Z80 sees them at &2000 more).
pub mod saved {
    /// The PPI's control (&F7xx).
    pub const PPI_CONTROL: usize = 0x17ff;
    /// The upper ROM selected (&DFxx).
    pub const ROM_SELECT: usize = 0x1aac;
    /// The CRTC's register selected (&BCxx).
    pub const CRTC_SELECT: usize = 0x1cff;
    /// The CRTC's registers 0-15 (&BDxx).
    pub const CRTC_REGISTERS: usize = 0x1db0;
    /// The 16 pens' colours (bits 0-4).
    pub const PENS: usize = 0x1f90;
    /// The Gate Array's pen selected.
    pub const PEN_SELECT: usize = 0x1fcf;
    /// The border's colour (a pen select with bit 4 set: &1FDF + its low bits).
    pub const BORDER: usize = 0x1fdf;
    /// The screen mode and the ROMs' enables.
    pub const MODE_AND_ROMS: usize = 0x1fef;
    /// The RAM configuration (the 6128's banking).
    pub const RAM_CONFIGURATION: usize = 0x1fff;
}

#[derive(Clone, serde::Serialize, serde::Deserialize)]
pub struct Multiface2 {
    /// Its ROM, the machine's configuration: not in its state.
    #[serde(skip, default = "Multiface2::no_rom")]
    rom: Box<[u8; SIZE]>,
    #[serde(with = "bemu_base::serde_arrays::boxed")]
    ram: Box<[u8; SIZE]>,
    /// Answers OUT &FEE8 and &FEEA.
    visible: bool,
    /// Its ROM and RAM in place of the CPC's at &0000-&3FFF.
    paged: bool,
    /// The stop button was pressed and the program stopped is not given back yet.
    stopped: bool,
    /// Since the stop, &0065 was called: the program is being given back.
    leaving: bool,
    /// The ticks /NMI is still pulled.
    nmi: u8,
    /// The address of the opcode being fetched.
    fetching: Option<u16>,
}

/// The 8K program bemu comes with: the Multiface II's 1986 ROM (Romantic Robot's), embedded
/// packed and unpacked when first used.
pub use bemu_base::roms::MULTIFACE2 as BUNDLED_ROM;

impl Multiface2 {
    /// A card with the ROM bemu comes with ([`BUNDLED_ROM`]).
    pub fn with_bundled_rom() -> Self {
        Self::new(BUNDLED_ROM.get()).expect("the bundled ROM is 8K")
    }

    /// A card with `rom`, its program: 8K, or 8K after an AMSDOS header (a file saved on a
    /// CPC's disc).
    pub fn new(rom: &[u8]) -> Result<Self, String> {
        let rom = match rom.len() {
            SIZE => rom,
            n if n == SIZE + 128 => &rom[128..],
            n => return Err(format!("a Multiface II's ROM is 8K, not {n} bytes")),
        };
        let mut card = Self {
            rom: Box::new([0; SIZE]),
            ram: Box::new([0; SIZE]),
            visible: true,
            paged: false,
            stopped: false,
            leaving: false,
            nmi: 0,
            fetching: None,
        };
        card.rom.copy_from_slice(rom);
        Ok(card)
    }

    /// The stop button (the red one): the card pages in and stops the program with an NMI,
    /// unless a program it stopped is still to be given back.
    pub fn stop(&mut self) -> bool {
        if self.stopped {
            return false;
        }
        self.stopped = true;
        self.leaving = false;
        // its program uses its ports
        self.visible = true;
        self.paged = true;
        self.nmi = NMI_TICKS;
        true
    }

    pub fn is_visible(&self) -> bool {
        self.visible
    }

    pub fn is_paged(&self) -> bool {
        self.paged
    }

    /// A program it stopped is not given back yet.
    pub fn is_stopped(&self) -> bool {
        self.stopped
    }

    /// Its RAM (the Z80 sees it at &2000-&3FFF).
    pub fn ram(&self) -> &[u8; SIZE] {
        &self.ram
    }

    /// &0065 was fetched while the card was paged in (its program gives the stopped one back).
    fn called_0065(&mut self) {
        if self.stopped {
            self.leaving = true;
        }
    }

    /// An OUT of the CPU: the paging (when visible) and the hardware's state kept.
    fn io_write(&mut self, port: u16, value: u8) {
        if self.visible {
            match port {
                0xfee8 => self.paged = true,
                0xfeea => {
                    self.paged = false;
                    if self.leaving {
                        // the program given back: hidden, the stop button armed again
                        self.visible = false;
                        self.stopped = false;
                        self.leaving = false;
                    }
                }
                _ => {}
            }
        }
        match port >> 8 {
            0x7f => match value & 0xc0 {
                0x00 => self.ram[saved::PEN_SELECT] = value,
                0x40 => {
                    let pen = self.ram[saved::PEN_SELECT];
                    if pen & 0x10 != 0 {
                        self.ram[saved::BORDER + usize::from(pen & 0x0f)] = value;
                    } else {
                        self.ram[saved::PENS + usize::from(pen & 0x0f)] = value & 0x1f;
                    }
                }
                0x80 => self.ram[saved::MODE_AND_ROMS] = value,
                _ => self.ram[saved::RAM_CONFIGURATION] = value,
            },
            0xbc => self.ram[saved::CRTC_SELECT] = value,
            0xbd => {
                let register = usize::from(self.ram[saved::CRTC_SELECT] & 0x0f);
                self.ram[saved::CRTC_REGISTERS + register] = value;
            }
            0xf7 => self.ram[saved::PPI_CONTROL] = value,
            0xdf => self.ram[saved::ROM_SELECT] = value,
            _ => {}
        }
    }
}

impl bemu_chips::expansion_port::DeviceState for Multiface2 {
    fn state_code(&self) -> [u8; 4] {
        *b"MF2 "
    }

    fn save_state(&self) -> Vec<u8> {
        bemu_chips::expansion_port::encode_state(self)
    }

    /// Its ROM stays.
    fn restore_state(&mut self, state: &[u8]) -> Result<(), String> {
        let mut saved: Multiface2 = bemu_chips::expansion_port::decode_state(state)?;
        saved.rom = std::mem::replace(&mut self.rom, Multiface2::no_rom());
        *self = saved;
        Ok(())
    }
}

impl Multiface2 {
    fn no_rom() -> Box<[u8; SIZE]> {
        Box::new([0; SIZE])
    }
}

impl ExpansionDevice for Multiface2 {
    bemu_chips::device_state_hooks!();

    /// Paged out, with its /NMI let go, it only looks at the outputs of the Z80.
    ///
    /// SHORTCUT: only at the precision of a NOP, never on the ticks.
    fn shortcut_rests(&self, _permit: Shortcuts, _upper_rom: bool) -> bool {
        !self.paged && self.nmi == 0 && self.fetching.is_none()
    }

    fn tick(&mut self, port: &mut ExpansionPort) {
        if let Some((address, value)) = port.io_write_started() {
            self.io_write(address, value);
        }

        let mreq = !port.get_pin(ExpansionPin::Neg_MREQ);
        let refresh = !port.get_pin(ExpansionPin::Neg_RFSH);
        let address = port.address();
        if self.paged && mreq && !refresh && address < 0x4000 {
            let offset = usize::from(address) & (SIZE - 1);
            if let Some(address) = port.memory_read() {
                // in place of the CPC's ROM or RAM
                let rom = !port.get_pin(ExpansionPin::Neg_ROMEN);
                port.assert(if rom {
                    ExpansionPin::ROMDIS
                } else {
                    ExpansionPin::RAMDIS
                });
                port.drive_data(if address < 0x2000 {
                    self.rom[offset]
                } else {
                    self.ram[offset]
                });
                if !port.get_pin(ExpansionPin::Neg_M1) {
                    self.fetching = Some(address);
                }
            } else if !port.get_pin(ExpansionPin::Neg_WR) {
                // the CPC's RAM keeps what it had
                port.assert(ExpansionPin::RAMDIS);
            }
            if let Some((address, value)) = port.memory_write_started() {
                if address >= 0x2000 {
                    self.ram[offset] = value;
                }
            }
        }
        // the opcode fetched: &0065 hides or shows the card, once the fetch is over
        if port.m1_ends() && self.fetching.take() == Some(0x0065) {
            self.called_0065();
        }

        if self.nmi > 0 {
            self.nmi -= 1;
            port.assert(ExpansionPin::Neg_NMI);
        }
    }

    fn reset(&mut self) {
        // as on the real card: visible after a reset, paged out
        self.visible = true;
        self.paged = false;
        self.stopped = false;
        self.leaving = false;
        self.nmi = 0;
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
        assert!(Multiface2::new(&[0; SIZE]).is_ok());
        let mut file = vec![0xaa; 128];
        file.extend(std::iter::repeat_n(0x55, SIZE));
        let card = Multiface2::new(&file).unwrap();
        assert_eq!(card.rom[0], 0x55);
        assert!(Multiface2::new(&[0; 16384]).is_err());
    }

    #[test]
    fn the_hardwares_writes_are_kept_in_its_ram() {
        let mut card = Multiface2::new(&[0; SIZE]).unwrap();
        card.io_write(0x7f00, 0x03); // pen 3
        card.io_write(0x7f00, 0x4b); // bright white
        card.io_write(0x7f00, 0x10); // the border
        card.io_write(0x7f00, 0x54); // black
        card.io_write(0x7f00, 0x8d); // mode 1, the upper ROM off
        card.io_write(0x7f00, 0xc4); // RAM configuration 4
        card.io_write(0xbc00, 0x07);
        card.io_write(0xbd00, 0x1e);
        card.io_write(0xf782, 0x82);
        card.io_write(0xdf00, 0x07);
        let ram = card.ram();
        assert_eq!(ram[saved::PENS + 3], 0x0b);
        assert_eq!(ram[saved::BORDER], 0x54);
        assert_eq!(ram[saved::PEN_SELECT], 0x10);
        assert_eq!(ram[saved::MODE_AND_ROMS], 0x8d);
        assert_eq!(ram[saved::RAM_CONFIGURATION], 0xc4);
        assert_eq!(ram[saved::CRTC_SELECT], 0x07);
        assert_eq!(ram[saved::CRTC_REGISTERS + 7], 0x1e);
        assert_eq!(ram[saved::PPI_CONTROL], 0x82);
        assert_eq!(ram[saved::ROM_SELECT], 0x07);
    }

    #[test]
    fn a_visible_card_pages_in_and_out() {
        let mut card = Multiface2::new(&[0; SIZE]).unwrap();
        card.io_write(0xfee8, 0);
        assert!(card.is_paged());
        card.io_write(0xfeea, 0);
        assert!(!card.is_paged());
        card.io_write(0xfee9, 0);
        assert!(!card.is_paged(), "decoded fully");
    }

    #[test]
    fn the_stop_and_its_return_hide_the_card() {
        let mut card = Multiface2::new(&[0; SIZE]).unwrap();
        assert!(card.stop());
        assert!(card.is_paged() && card.is_stopped() && card.is_visible());
        assert!(!card.stop(), "not twice");
        // its program pages out and in, to see the CPC's memory: still stopped
        card.io_write(0xfeea, 0);
        card.io_write(0xfee8, 0);
        assert!(card.is_paged() && card.is_stopped());
        // the return: &0065, then the OUT &FEEA
        card.called_0065();
        assert!(card.is_visible() && card.is_paged());
        card.io_write(0xfeea, 0);
        assert!(!card.is_visible() && !card.is_paged() && !card.is_stopped());
        card.io_write(0xfee8, 0);
        assert!(!card.is_paged(), "invisible");
        // the button works again, and makes it visible to its program
        assert!(card.stop());
        assert!(card.is_visible());
        card.reset();
        assert!(card.is_visible() && !card.is_paged() && !card.is_stopped());
    }
}
