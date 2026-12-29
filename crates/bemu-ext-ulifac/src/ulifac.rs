//! The ULIfAC (ikonsgr, 2023): the "Ultimate Interface for Amstrad CPC", a card of the expansion
//! port with 512K of static RAM that is a RAM expansion, a ROM board or both, and a serial port
//! behind a PIC microcontroller.
//!
//! - **Its modes.** 512K of RAM (as it starts); 32 ROMs of 16K; or both ("dual"): 256K of RAM and
//!   16 ROMs on a 664 or a 6128, 192K and 16 ROMs on a 464, where 64K more take the place of the
//!   CPC's own RAM so that the configuration &C3 works. The RAM/ROM button goes from the RAM to
//!   the ROM mode chosen (32 ROMs or dual) and back, and resets the CPC.
//! - **Its RAM** is a standard expansion's (&7Fxx, &C4 to &FF): the machine's own
//!   ([`ram_kb`] tells how much each mode brings, and who plugs the card fits it), not here. So
//!   are the 64K that stand for the 464's RAM in dual mode: a machine with a RAM expansion has
//!   &C3 whole.
//! - **Port &EF00** configures the ROM board: a slot enabled (0-31) or not (100-131), all of them
//!   (61, 60), the lower ROM (51, 50), the slot upper ROM 0 is read from while the lower ROM is on
//!   (151-181: slots 1-31), the ROM mode the button goes to (71: 32 ROMs, 72: dual), the RAM
//!   (41, 40). A question (191, 192, 194, 195, 196, 199, 200-231) is answered by the next read of
//!   the port.
//! - **Its ROMs.** The lower ROM is slot 0. An upper ROM is the slot of its number, when that
//!   number is enabled; with the lower ROM on, upper ROM 0 is the slot mapped for it. Elsewhere
//!   the CPC's own ROMs are read. In RAM mode the board is off.
//! - **Its serial port.** &FBD0 is the data: a byte written is sent, a read takes the next byte
//!   received. &FBD1 read tells whether one waits (255) or none (1); written, it is a command of
//!   the interface: 0 resets it, 1 empties what was received, 2 and 3 turn the burst mode on and
//!   off, 10 to 23 set the speed. &FBD2 written is the number of the card's own ROM (5 as it
//!   comes). &FBDD reads the speed's code.
//! - **A reset** of the CPC leaves all of it as it was, but the upper ROM selected.
//!
//! Source: the card's user guide (v5, January 2025) and CPCWiki's page. The card's own ROM and
//! the program of its PIC are not here, nor is anything they do: the USB stick, the disc images
//! and the FDC they stand for, the file manager, the RSX commands (|MROM, |SW, |SM, |6128...), the
//! EEPROM. The slots are filled by the host ([`Ulifac::set_rom`]), and nothing is at the other end
//! of the serial port: what is sent is kept ([`Ulifac::take_sent`]), what is to be received is
//! given ([`Ulifac::receive`]).
//!
//! The guide does not say, and it is assumed here:
//! - the addresses are compared whole: &EF00 (the CPC's printer latch, &EFxx, takes the byte too),
//!   &FBD0 to &FBDF by their twelve upper bits. The upper ROM's number is taken as the CPC's own
//!   latch takes it (A13 low);
//! - the basic mode (|SM: 664/6128, or 464) is the one of the machine the card is plugged in;
//! - the ROMs are beside the RAM: a slot keeps its ROM while the card is in RAM mode;
//! - the card starts with the 32 ROMs as the ROM mode chosen, every slot off but those the host
//!   fills (as |MROM does), the lower ROM off, upper ROM 0 mapped to slot 1 (the `01` of the
//!   guide's CONFIG.TXT);
//! - &EF00 acts the same in every mode (the guide: "dual mode is not supported"); 71 and 72 only
//!   choose where the button goes next; 70 (the experimental "CPR mode") does nothing;
//! - an upper ROM whose number is above the slots of the mode, or mapped above them, is the
//!   CPC's; a slot enabled and never filled reads &FF;
//! - a read of &EF00 gives the answer to the last question, 0 before any. 196 gives 2 in dual
//!   mode as with the 32 ROMs; 194 gives 0 with the 32 ROMs, which leave no RAM; 191 gives the
//!   slot upper ROM 0 is read from (0 with the lower ROM off), 192 gives 1: no command moves
//!   upper ROM 1;
//! - 40 and 41 are kept and read back (194), no more: the RAM, the machine's own, stays;
//! - the 464's RAM mode has no &C3 on the real card (the guide says so); the machine's own
//!   banking has it, here too;
//! - a read of &FBD0 with nothing received gives 0. The burst mode is kept, no more: the real
//!   card then holds the CPC until 3100 bytes came;
//! - command 0 of &FBD1 empties what was received and leaves the burst mode; the speed and the
//!   ROM number, kept in the EEPROM, stay. 4 and 5 (the direct mode), 65 and 66 (the folder after
//!   a reset), 92 and 93 (the USB stick found at start) are kept and seen
//!   ([`Ulifac::direct`]...), which is all they can be without the firmware. The others (30, the
//!   report of |STAT, among them) do nothing;
//! - &FBDE and &FBDF (the USB mode, the FDC emulation) read 0: neither is there. &FBD2 is not
//!   read, nor &FBD5 (the disc image chosen).

use std::any::Any;
use std::collections::VecDeque;

use bemu_base::chip::Chip;
use bemu_base::model::CpcModel;
use bemu_base::shortcut::Shortcuts;
use bemu_chips::expansion_port::{decode_state, decode_with_memory, encode_state, encode_with_memory};
use bemu_chips::expansion_port::{DeviceState, ExpansionDevice, ExpansionPin, ExpansionPort};
use bemu_chips::memory::rom_image;

/// The slots of the ROM board.
pub const SLOTS: u8 = 32;
pub const ROM_SIZE: usize = 0x4000;
/// The bytes the serial port keeps until they are read.
pub const RECEIVE_BUFFER: usize = 3100;
/// The bytes sent that are kept for who takes them: the oldest go first.
pub const SENT_KEPT: usize = 0x1_0000;
/// The number of the card's own ROM as it comes.
pub const DEFAULT_ROM_NUMBER: u8 = 5;
/// The speed as it comes: the code of 1065600 bps.
pub const DEFAULT_SPEED: u8 = 23;

/// The speeds of the serial port in bps, from the code 10 on.
const SPEEDS: [u32; 14] = [
    300, 2400, 9600, 19_200, 38_400, 57_600, 115_200, 230_400, 460_800, 576_000, 31_250, 921_600, 1_000_000, 1_065_600,
];

/// The configuration port.
const CONFIG_PORT: u16 = 0xef00;
/// The serial port's registers, &FBD0 to &FBDF.
const SERIAL_PORTS: u16 = 0xfbd0;
const DATA: u8 = 0;
const CONTROL: u8 = 1;
const ROM_NUMBER: u8 = 2;
const SPEED: u8 = 0x0d;
const USB_MODE: u8 = 0x0e;
const FDC_EMULATION: u8 = 0x0f;

/// The ROM mode the RAM/ROM button goes to.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum RomMode {
    /// 32 ROMs, no RAM.
    #[default]
    Rom32,
    /// 16 ROMs beside the RAM.
    Dual,
}

/// What the card is now.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mode {
    Ram,
    Rom32,
    Dual,
}

impl Mode {
    /// Its slots: none in RAM mode.
    pub fn slots(self) -> u8 {
        match self {
            Mode::Ram => 0,
            Mode::Rom32 => SLOTS,
            Mode::Dual => SLOTS / 2,
        }
    }

    pub fn name(self) -> &'static str {
        match self {
            Mode::Ram => "512K of RAM",
            Mode::Rom32 => "32 ROMs",
            Mode::Dual => "dual: RAM and 16 ROMs",
        }
    }
}

/// Whether the card's basic mode in a `model` is the CPC 464's (|SM,2), not the 664's and the
/// 6128's.
pub fn is_464_mode(model: CpcModel) -> bool {
    matches!(model, CpcModel::Cpc464 | CpcModel::Cpc464Plus)
}

/// The RAM a `model` has in all with the card in `mode`, in K: the CPC's first 64K and the
/// card's. None: the card brings no RAM, the machine has its own.
///
/// The card's first 64K take the place of a 6128's second 64K (the same bytes written to &7Fxx
/// choose them). In dual mode on a 464, 64K of the card's 256K stand for the CPC's own RAM: 192K
/// are left.
pub fn ram_kb(mode: Mode, model: CpcModel) -> Option<usize> {
    match mode {
        Mode::Ram => Some(64 + 512),
        Mode::Rom32 => None,
        Mode::Dual if is_464_mode(model) => Some(64 + 192),
        Mode::Dual => Some(64 + 256),
    }
}

/// All of the card but its ROMs.
#[derive(Clone, Debug, serde::Serialize, serde::Deserialize)]
struct State {
    /// The ROM mode chosen (71, 72).
    chosen: RomMode,
    /// The card is in it: the ROM board is on.
    board: bool,
    /// The upper ROMs enabled, a bit each.
    enabled: u32,
    lower: bool,
    /// The slot upper ROM 0 is read from while the lower ROM is on.
    mapping: u8,
    /// 40, 41.
    ram: bool,
    /// What a read of &EF00 gives.
    answer: u8,
    /// The upper ROM the Z80 selected (&DFxx).
    selected_rom: u8,
    /// The code of the serial port's speed (10-23).
    speed: u8,
    burst: bool,
    direct: bool,
    to_root: bool,
    auto_usb: bool,
    /// The number of the card's own ROM (&FBD2).
    rom_number: u8,
    received: VecDeque<u8>,
    sent: VecDeque<u8>,
    /// The byte an IN under way reads.
    read_latch: u8,
}

pub struct Ulifac {
    /// The 32 slots, one after the other.
    roms: Vec<u8>,
    state: State,
}

impl Ulifac {
    pub const NAME: &'static str = "ULIfAC";

    /// The card with its slots empty: `chosen` is the ROM mode its button goes to, `board` whether
    /// it is in it (else in RAM mode).
    pub fn new(chosen: RomMode, board: bool) -> Self {
        Self {
            roms: vec![0xff; usize::from(SLOTS) * ROM_SIZE],
            state: State {
                chosen,
                board,
                enabled: 0,
                lower: false,
                mapping: 1,
                ram: true,
                answer: 0,
                selected_rom: 0,
                speed: DEFAULT_SPEED,
                burst: false,
                direct: false,
                to_root: false,
                auto_usb: true,
                rom_number: DEFAULT_ROM_NUMBER,
                received: VecDeque::new(),
                sent: VecDeque::new(),
                read_latch: 0,
            },
        }
    }

    pub fn mode(&self) -> Mode {
        match (self.state.board, self.state.chosen) {
            (false, _) => Mode::Ram,
            (true, RomMode::Rom32) => Mode::Rom32,
            (true, RomMode::Dual) => Mode::Dual,
        }
    }

    /// The ROM mode the RAM/ROM button goes to.
    pub fn rom_mode(&self) -> RomMode {
        self.state.chosen
    }

    pub fn set_rom_mode(&mut self, chosen: RomMode) {
        self.state.chosen = chosen;
    }

    /// The RAM/ROM button: from the RAM mode to the ROM mode chosen, and back. (The CPC is reset
    /// with it, and its RAM is the machine's to fit: [`ram_kb`].)
    pub fn press_ram_rom(&mut self) -> Mode {
        self.state.board = !self.state.board;
        self.mode()
    }

    /// The 16K of a slot (0-31).
    pub fn rom(&self, slot: u8) -> &[u8] {
        &self.roms[usize::from(slot % SLOTS) * ROM_SIZE..][..ROM_SIZE]
    }

    /// A ROM file put in a slot, which is enabled, as |MROM does (16K at most; an AMSDOS header
    /// before it is skipped). `None` empties the slot and turns it off.
    pub fn set_rom(&mut self, slot: u8, rom: Option<&[u8]>) -> Result<(), String> {
        if slot >= SLOTS {
            return Err(format!("{slot}: the ULIfAC has the slots 0 to {}", SLOTS - 1));
        }
        let image = rom.map(rom_image).transpose()?;
        self.roms[usize::from(slot) * ROM_SIZE..][..ROM_SIZE].copy_from_slice(&image.unwrap_or([0xff; ROM_SIZE]));
        self.enable(slot, rom.is_some());
        Ok(())
    }

    /// Whether the upper ROM `number` is the card's.
    pub fn enabled(&self, number: u8) -> bool {
        number < SLOTS && self.state.enabled >> number & 1 != 0
    }

    fn enable(&mut self, number: u8, on: bool) {
        self.state.enabled = self.state.enabled & !(1 << number) | u32::from(on) << number;
    }

    /// Slot 0 is the lower ROM.
    pub fn lower(&self) -> bool {
        self.state.lower
    }

    pub fn set_lower(&mut self, on: bool) {
        self.state.lower = on;
    }

    /// The slot upper ROM 0 is read from while the lower ROM is on.
    pub fn mapping(&self) -> u8 {
        self.state.mapping
    }

    /// 41 was the last of 40 and 41 (the RAM itself is the machine's).
    pub fn ram_enabled(&self) -> bool {
        self.state.ram
    }

    /// The speed of the serial port, in bps.
    pub fn speed(&self) -> u32 {
        SPEEDS[usize::from(self.state.speed - 10)]
    }

    pub fn burst(&self) -> bool {
        self.state.burst
    }

    /// The direct mode (5 and 4 of &FBD1), which is the firmware's to act on.
    pub fn direct(&self) -> bool {
        self.state.direct
    }

    /// Back to the root folder after a reset (66 and 65), the firmware's too.
    pub fn returns_to_root(&self) -> bool {
        self.state.to_root
    }

    /// The USB stick looked for when the CPC starts (92 and 93), the firmware's too.
    pub fn auto_usb(&self) -> bool {
        self.state.auto_usb
    }

    /// The number of the card's own ROM.
    pub fn rom_number(&self) -> u8 {
        self.state.rom_number
    }

    /// Bytes come to the serial port: those its buffer has room for are kept, and counted.
    pub fn receive(&mut self, bytes: &[u8]) -> usize {
        let room = RECEIVE_BUFFER - self.state.received.len();
        let kept = &bytes[..bytes.len().min(room)];
        self.state.received.extend(kept);
        kept.len()
    }

    /// The bytes received that the CPC has not read yet.
    pub fn waiting(&self) -> usize {
        self.state.received.len()
    }

    /// The bytes the CPC sent since the last call.
    pub fn take_sent(&mut self) -> Vec<u8> {
        std::mem::take(&mut self.state.sent).into()
    }

    /// The slot the upper ROM selected is read from, when it is the card's.
    fn upper_slot(&self) -> Option<usize> {
        let (number, slots) = (self.state.selected_rom, self.mode().slots());
        if number >= slots || !self.enabled(number) {
            return None;
        }
        let slot = if number == 0 && self.state.lower { self.state.mapping } else { number };
        (slot < slots).then_some(usize::from(slot))
    }

    /// What a read of a ROM at `address` gets from the card.
    fn rom_at(&self, address: u16) -> Option<u8> {
        let slot = match address >> 14 {
            0 if self.state.board && self.state.lower => 0,
            3 => self.upper_slot()?,
            _ => return None,
        };
        Some(self.roms[slot * ROM_SIZE + usize::from(address & 0x3fff)])
    }

    /// A byte written to &EF00.
    fn configure(&mut self, value: u8) {
        let Self { state, .. } = self;
        match value {
            0..=31 => return self.enable(value, true),
            100..=131 => return self.enable(value - 100, false),
            151..=181 => state.mapping = value - 150,
            40 | 41 => state.ram = value == 41,
            50 | 51 => state.lower = value == 51,
            60 | 61 => state.enabled = if value == 61 { u32::MAX } else { 0 },
            71 => state.chosen = RomMode::Rom32,
            72 => state.chosen = RomMode::Dual,
            _ => {}
        }
        if let Some(answer) = self.answer(value) {
            self.state.answer = answer;
        }
    }

    /// What the card answers to the question `value` of &EF00.
    fn answer(&self, value: u8) -> Option<u8> {
        let state = &self.state;
        Some(match value {
            191 if state.lower => state.mapping,
            191 => 0,
            192 => 1,
            194 if state.ram && self.mode() != Mode::Rom32 => 100,
            194 => 0,
            195 => state.mapping,
            196 if state.board => 2,
            196 => 1,
            199 if state.lower => 150,
            199 => 100,
            200..=231 if self.enabled(value - 200) => 170,
            200..=231 => 0,
            _ => return None,
        })
    }

    /// A byte written to &FBD1.
    fn command(&mut self, value: u8) {
        let state = &mut self.state;
        match value {
            0 => {
                state.received.clear();
                state.burst = false;
            }
            1 => state.received.clear(),
            2 | 3 => state.burst = value == 2,
            4 | 5 => state.direct = value == 5,
            10..=23 => state.speed = value,
            65 | 66 => state.to_root = value == 66,
            92 | 93 => state.auto_usb = value == 92,
            _ => {}
        }
    }

    /// An output of the Z80: the card's own ports, the upper ROM selected.
    fn output(&mut self, address: u16, value: u8) {
        if address == CONFIG_PORT {
            self.configure(value);
        } else if address & 0xfff0 == SERIAL_PORTS {
            match address as u8 & 0x0f {
                DATA => {
                    if self.state.sent.len() == SENT_KEPT {
                        self.state.sent.pop_front();
                    }
                    self.state.sent.push_back(value);
                }
                CONTROL => self.command(value),
                ROM_NUMBER => self.state.rom_number = value,
                _ => {}
            }
        }
        if address & 0x2000 == 0 {
            self.state.selected_rom = value;
        }
    }

    /// Whether the card answers an IN from `address`.
    fn answers(address: u16) -> bool {
        address == CONFIG_PORT
            || address & 0xfff0 == SERIAL_PORTS
                && matches!(address as u8 & 0x0f, DATA | CONTROL | SPEED | USB_MODE | FDC_EMULATION)
    }

    /// The byte an IN from `address` reads ([`Self::answers`]): the data port gives its byte
    /// away.
    fn input(&mut self, address: u16) -> u8 {
        if address == CONFIG_PORT {
            return self.state.answer;
        }
        match address as u8 & 0x0f {
            DATA => self.state.received.pop_front().unwrap_or(0),
            CONTROL if self.state.received.is_empty() => 1,
            CONTROL => 255,
            SPEED => self.state.speed,
            _ => 0,
        }
    }

    /// It only looks for the I/O of the Z80, but while one of its ROMs is where the Z80 may read
    /// one (`upper_rom`: the upper ROM is paged in).
    fn rests(&self, upper_rom: bool) -> bool {
        !(self.state.board && (self.state.lower || upper_rom && self.upper_slot().is_some()))
    }
}

impl DeviceState for Ulifac {
    fn state_code(&self) -> [u8; 4] {
        *b"ULIF"
    }

    fn save_state(&self) -> Vec<u8> {
        encode_with_memory(&self.state, &self.roms)
    }

    fn restore_state(&mut self, state: &[u8]) -> Result<(), String> {
        let (state, roms) = decode_with_memory(state, self.roms.len())?;
        self.roms.copy_from_slice(roms);
        self.state = state;
        Ok(())
    }

    fn memory(&self) -> Option<&[u8]> {
        Some(&self.roms)
    }

    fn memory_mut(&mut self) -> Option<&mut [u8]> {
        Some(&mut self.roms)
    }

    fn save_registers(&self) -> Vec<u8> {
        encode_state(&self.state)
    }

    fn restore_registers(&mut self, state: &[u8]) -> Result<(), String> {
        self.state = decode_state(state)?;
        Ok(())
    }
}

impl ExpansionDevice for Ulifac {
    fn name(&self) -> &'static str {
        Self::NAME
    }

    bemu_chips::device_state_hooks!();

    /// SHORTCUT: only at the precision of a NOP, never on the ticks.
    fn shortcut_rests(&self, _permit: Shortcuts, upper_rom: bool) -> bool {
        self.rests(upper_rom)
    }

    fn tick(&mut self, port: &mut ExpansionPort) {
        if let Some((address, value)) = port.io_write_started() {
            self.output(address, value);
        }
        if let Some(address) = port.io_read().filter(|&address| Self::answers(address)) {
            // once per IN, when it begins, and held on the bus until the Z80 latches it
            if port.io_read_started() {
                self.state.read_latch = self.input(address);
            }
            port.drive_data(self.state.read_latch);
        }
        if !port.get_pin(ExpansionPin::Neg_ROMEN) {
            if let Some(byte) = port.memory_read().and_then(|address| self.rom_at(address)) {
                port.replace_memory(byte);
            }
        }
    }

    /// The card stays as it was configured.
    fn reset(&mut self) {
        self.state.selected_rom = 0;
    }

    fn device_name(&self) -> &'static str {
        "the ULIfAC"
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
    use bemu_chips::expansion_port::CpcSide;

    /// A card in `mode` whose slot `n` is full of `n`, every slot enabled.
    fn card(chosen: RomMode, board: bool) -> Ulifac {
        let mut card = Ulifac::new(chosen, board);
        for slot in 0..SLOTS {
            card.set_rom(slot, Some(&[slot; ROM_SIZE])).unwrap();
        }
        card
    }

    fn ask(card: &mut Ulifac, question: u8) -> u8 {
        card.output(CONFIG_PORT, question);
        card.input(CONFIG_PORT)
    }

    fn selected(card: &mut Ulifac, rom: u8) -> Option<u8> {
        card.output(0xdf00, rom);
        card.rom_at(0xc123)
    }

    #[test]
    fn a_slot_is_enabled_and_disabled_and_tells_so() {
        let mut card = Ulifac::new(RomMode::Rom32, true);
        assert_eq!(card.input(CONFIG_PORT), 0, "no question yet");
        for slot in 0..SLOTS {
            assert_eq!(ask(&mut card, 200 + slot), 0, "{slot}");
            card.output(CONFIG_PORT, slot);
            assert_eq!(ask(&mut card, 200 + slot), 170, "{slot}");
            assert_eq!(selected(&mut card, slot), Some(0xff), "never filled");
            card.output(CONFIG_PORT, 100 + slot);
            assert_eq!((ask(&mut card, 200 + slot), selected(&mut card, slot)), (0, None), "{slot}");
        }
        card.output(CONFIG_PORT, 61);
        assert!((0..SLOTS).all(|slot| card.enabled(slot)));
        card.output(CONFIG_PORT, 60);
        assert!(!(0..SLOTS).any(|slot| card.enabled(slot)));
        // the bytes between the commands are none
        for other in [32, 99, 132, 150, 182, 190, 193, 197, 198, 232, 255] {
            card.output(CONFIG_PORT, other);
        }
        assert!(!(0..SLOTS).any(|slot| card.enabled(slot)));
        assert_eq!((card.mapping(), card.lower()), (1, false));
    }

    #[test]
    fn a_rom_file_fills_its_slot_and_enables_it() {
        let mut card = Ulifac::new(RomMode::Rom32, true);
        let mut file = vec![0xaa; 128];
        file.extend([0x55; ROM_SIZE]);
        card.set_rom(3, Some(&file)).unwrap();
        card.set_rom(4, Some(&[1, 2, 3])).unwrap();
        assert_eq!((card.rom(3)[0], &card.rom(4)[..4]), (0x55, &[1, 2, 3, 0xff][..]));
        assert!(card.enabled(3) && card.enabled(4) && !card.enabled(5));
        assert!(card.set_rom(5, Some(&[0; ROM_SIZE + 1])).is_err());
        assert!(card.set_rom(SLOTS, Some(&[0])).is_err());
        card.set_rom(3, None).unwrap();
        assert!(!card.enabled(3) && card.rom(3).iter().all(|&byte| byte == 0xff));
    }

    #[test]
    fn the_roms_are_read_in_the_rom_modes_only() {
        let mut ram = card(RomMode::Rom32, false);
        ram.set_lower(true);
        assert_eq!((selected(&mut ram, 5), ram.rom_at(0x0000)), (None, None));
        assert!(ram.rests(true));

        let mut rom = card(RomMode::Rom32, true);
        for slot in 0..SLOTS {
            assert_eq!(selected(&mut rom, slot), Some(slot));
        }
        assert_eq!(selected(&mut rom, 32), None, "the number is compared whole");
        assert_eq!(selected(&mut rom, 0x85), None);
        assert_eq!((rom.rom_at(0x0000), rom.rom_at(0x4000), rom.rom_at(0x8000)), (None, None, None));

        let mut dual = card(RomMode::Dual, true);
        assert_eq!((selected(&mut dual, 15), selected(&mut dual, 16)), (Some(15), None));
    }

    #[test]
    fn the_lower_rom_is_slot_0_and_upper_rom_0_moves() {
        let mut card = card(RomMode::Rom32, true);
        assert_eq!(ask(&mut card, 199), 100);
        card.output(CONFIG_PORT, 51);
        assert_eq!((ask(&mut card, 199), ask(&mut card, 195), ask(&mut card, 191)), (150, 1, 1));
        assert_eq!((card.rom_at(0x0038), card.rom_at(0x3fff), card.rom_at(0x4000)), (Some(0), Some(0), None));
        assert_eq!(selected(&mut card, 0), Some(1), "slot 1 as it comes");
        for slot in 1..SLOTS {
            card.output(CONFIG_PORT, 150 + slot);
            assert_eq!((ask(&mut card, 195), selected(&mut card, 0)), (slot, Some(slot)));
        }
        // the guide's example: the slot mapped is off as the ROM of its own number
        card.output(CONFIG_PORT, 152);
        card.output(CONFIG_PORT, 102);
        assert_eq!((selected(&mut card, 0), selected(&mut card, 2)), (Some(2), None));
        card.output(CONFIG_PORT, 100);
        assert_eq!(selected(&mut card, 0), None, "upper ROM 0 is off: BASIC");
        card.output(CONFIG_PORT, 0);
        card.output(CONFIG_PORT, 50);
        assert_eq!((ask(&mut card, 199), ask(&mut card, 191)), (100, 0));
        assert_eq!((card.rom_at(0x0038), selected(&mut card, 0)), (None, Some(0)));
        assert_eq!(ask(&mut card, 192), 1);

        // a slot mapped above the 16 of the dual mode
        let mut dual = Ulifac::new(RomMode::Dual, true);
        dual.output(CONFIG_PORT, 61);
        dual.output(CONFIG_PORT, 51);
        dual.output(CONFIG_PORT, 170);
        assert_eq!(selected(&mut dual, 0), None);
    }

    #[test]
    fn the_button_goes_to_the_rom_mode_chosen_and_back() {
        let mut card = Ulifac::new(RomMode::Rom32, false);
        assert_eq!((card.mode(), ask(&mut card, 196), ask(&mut card, 194)), (Mode::Ram, 1, 100));
        assert_eq!(card.press_ram_rom(), Mode::Rom32);
        assert_eq!((ask(&mut card, 196), ask(&mut card, 194)), (2, 0));
        assert_eq!(card.press_ram_rom(), Mode::Ram);
        card.output(CONFIG_PORT, 72);
        assert_eq!((card.mode(), card.rom_mode()), (Mode::Ram, RomMode::Dual), "for the next press");
        assert_eq!(card.press_ram_rom(), Mode::Dual);
        assert_eq!((ask(&mut card, 196), ask(&mut card, 194)), (2, 100));
        card.output(CONFIG_PORT, 40);
        assert_eq!((ask(&mut card, 194), card.ram_enabled()), (0, false));
        card.output(CONFIG_PORT, 41);
        assert_eq!(ask(&mut card, 194), 100);
        card.output(CONFIG_PORT, 70);
        assert_eq!(card.rom_mode(), RomMode::Dual, "the CPR mode is not one");
        card.press_ram_rom();
        card.output(CONFIG_PORT, 71);
        assert_eq!(card.press_ram_rom(), Mode::Rom32);
        assert_eq!((Mode::Ram.slots(), Mode::Rom32.slots(), Mode::Dual.slots()), (0, 32, 16));
    }

    #[test]
    fn each_mode_brings_its_ram() {
        for model in CpcModel::ALL {
            assert_eq!(ram_kb(Mode::Ram, model), Some(576), "{model:?}");
            assert_eq!(ram_kb(Mode::Rom32, model), None, "{model:?}");
        }
        assert_eq!(ram_kb(Mode::Dual, CpcModel::Cpc6128), Some(320));
        assert_eq!(ram_kb(Mode::Dual, CpcModel::Cpc664), Some(320));
        assert_eq!(ram_kb(Mode::Dual, CpcModel::Cpc464), Some(256));
    }

    #[test]
    fn the_configuration_port_is_ef00_whole() {
        let mut card = Ulifac::new(RomMode::Rom32, false);
        // the printer's latch elsewhere, the Gate Array, the CRTC, the ROM number
        for port in [0xef01_u16, 0xefff, 0xee00, 0x7f00, 0xbc00, 0xdf00] {
            card.output(port, 51);
            assert!(!card.lower() && !Ulifac::answers(port), "{port:04X}");
        }
        card.output(0xef00, 51);
        assert!(card.lower() && Ulifac::answers(0xef00));
    }

    #[test]
    fn a_byte_received_is_told_then_read() {
        let mut card = Ulifac::new(RomMode::Rom32, false);
        assert_eq!((card.input(0xfbd1), card.input(0xfbd0)), (1, 0));
        assert_eq!(card.receive(b"ok"), 2);
        assert_eq!((card.input(0xfbd1), card.input(0xfbd0)), (255, b'o'));
        assert_eq!((card.input(0xfbd1), card.input(0xfbd0)), (255, b'k'));
        assert_eq!((card.input(0xfbd1), card.waiting()), (1, 0));
        // its buffer is of 3100 bytes
        assert_eq!(card.receive(&[7; RECEIVE_BUFFER + 10]), RECEIVE_BUFFER);
        assert_eq!(card.receive(&[8]), 0);
        card.output(0xfbd1, 1);
        assert_eq!((card.waiting(), card.input(0xfbd1)), (0, 1));
    }

    #[test]
    fn a_byte_written_is_sent() {
        let mut card = Ulifac::new(RomMode::Rom32, false);
        for byte in *b"AT\r\n" {
            card.output(0xfbd0, byte);
        }
        assert_eq!(card.take_sent(), b"AT\r\n");
        assert_eq!(card.take_sent(), b"");
        for byte in 0..=SENT_KEPT {
            card.output(0xfbd0, byte as u8);
        }
        let sent = card.take_sent();
        assert_eq!((sent.len(), sent[0], sent[SENT_KEPT - 1]), (SENT_KEPT, 1, 0), "the oldest went");
    }

    #[test]
    fn the_control_port_takes_the_commands_of_the_guide() {
        let mut card = Ulifac::new(RomMode::Rom32, false);
        assert_eq!((card.speed(), card.input(0xfbdd)), (1_065_600, 23));
        for (code, bps) in (10..).zip(SPEEDS) {
            card.output(0xfbd1, code);
            assert_eq!((card.speed(), card.input(0xfbdd)), (bps, code));
        }
        assert_eq!((card.burst(), card.direct(), card.returns_to_root(), card.auto_usb()), (false, false, false, true));
        for on in [2, 5, 66, 93] {
            card.output(0xfbd1, on);
        }
        assert_eq!((card.burst(), card.direct(), card.returns_to_root(), card.auto_usb()), (true, true, true, false));
        for off in [3, 4, 65, 92] {
            card.output(0xfbd1, off);
        }
        assert_eq!((card.burst(), card.direct(), card.returns_to_root(), card.auto_usb()), (false, false, false, true));
        // a reset of the interface: what waited is gone, the burst mode too, the speed stays
        card.output(0xfbd1, 2);
        card.output(0xfbd1, 12);
        card.receive(b"x");
        card.output(0xfbd1, 0);
        assert_eq!((card.waiting(), card.burst(), card.speed()), (0, false, 9600));
        // the firmware's own
        for other in [8, 30, 31, 51, 70, 255] {
            card.output(0xfbd1, other);
        }
        assert_eq!((card.speed(), card.burst()), (9600, false));
        assert_eq!((card.input(0xfbde), card.input(0xfbdf)), (0, 0));
    }

    #[test]
    fn the_number_of_its_rom_is_kept() {
        let mut card = Ulifac::new(RomMode::Rom32, false);
        assert_eq!(card.rom_number(), DEFAULT_ROM_NUMBER);
        card.output(0xfbd2, 6);
        card.reset();
        assert_eq!(card.rom_number(), 6);
        assert!(!Ulifac::answers(0xfbd2) && !Ulifac::answers(0xfbd5) && !Ulifac::answers(0xfad0));
    }

    #[test]
    fn a_reset_leaves_the_card_as_it_was_configured() {
        let mut card = card(RomMode::Dual, true);
        card.output(CONFIG_PORT, 51);
        card.output(CONFIG_PORT, 153);
        card.output(0xdf00, 9);
        card.receive(b"z");
        card.reset();
        assert_eq!((card.mode(), card.lower(), card.mapping(), card.waiting()), (Mode::Dual, true, 3, 1));
        assert_eq!(card.rom_at(0xc000), Some(3), "upper ROM 0, mapped");
    }

    #[test]
    fn it_rests_while_none_of_its_roms_is_read() {
        let mut card = card(RomMode::Rom32, true);
        assert!(card.rests(false) && !card.rests(true));
        card.output(CONFIG_PORT, 100);
        assert!(card.rests(true), "BASIC is the CPC's");
        card.output(CONFIG_PORT, 51);
        assert!(!card.rests(false), "its lower ROM");
        card.press_ram_rom();
        assert!(card.rests(true));
    }

    #[test]
    fn its_state_comes_back() {
        let mut card = card(RomMode::Dual, true);
        card.output(CONFIG_PORT, 51);
        card.output(0xfbd1, 14);
        card.receive(b"in");
        card.output(0xfbd0, b'o');
        let (whole, registers) = (card.save_state(), card.save_registers());
        let mut other = Ulifac::new(RomMode::Rom32, false);
        other.restore_registers(&registers).unwrap();
        assert_eq!((other.mode(), other.lower(), other.speed(), other.rom(7)[0]), (Mode::Dual, true, 38_400, 0xff));
        other.restore_state(&whole).unwrap();
        assert_eq!((other.rom(7)[0], other.waiting(), other.take_sent()), (7, 2, b"o".to_vec()));
        assert!(other.restore_state(&registers).is_err(), "no ROMs");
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
    fn on_the_port_it_answers_its_ports_and_takes_the_place_of_a_rom() {
        let mut port = ExpansionPort::default();
        port.plug(Box::new(card(RomMode::Rom32, true)));
        let out = |port: &mut ExpansionPort, address, data| {
            port.tick_with(CpcSide { address, data, iorq: false, wr: false, ..idle() });
            port.tick_with(idle());
        };
        let inp = |port: &mut ExpansionPort, address| {
            port.tick_with(CpcSide { address, iorq: false, rd: false, ..idle() });
            // (the byte is held while the IN lasts, and read once)
            port.tick_with(CpcSide { address, iorq: false, rd: false, ..idle() });
            let byte = port.data();
            port.tick_with(idle());
            byte
        };
        out(&mut port, 0xdf00, 9);
        out(&mut port, 0xef00, 209);
        assert_eq!(inp(&mut port, 0xef00), 170);
        port.device_mut::<Ulifac>().unwrap().receive(&[0x41, 0x42]);
        assert_eq!((inp(&mut port, 0xfbd1), inp(&mut port, 0xfbd0), inp(&mut port, 0xfbd0)), (255, 0x41, 0x42));
        assert_eq!(inp(&mut port, 0xfbd1), 1);
        out(&mut port, 0xfbd0, 0x55);
        assert_eq!(port.device_mut::<Ulifac>().unwrap().take_sent(), [0x55]);
        let mut read = |address, rom: bool| {
            port.tick_with(CpcSide { address, mreq: false, rd: false, romen: !rom, ramrd: rom, ..idle() });
            port.get_pin(ExpansionPin::ROMDIS).then(|| port.data())
        };
        assert_eq!(read(0xc000, true), Some(9));
        assert_eq!(read(0xc000, false), None, "the RAM under the ROM");
        assert_eq!(read(0x0038, true), None, "the CPC's firmware");
    }
}
