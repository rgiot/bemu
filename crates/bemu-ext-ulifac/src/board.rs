//! The ULIfAC's RAM and ROM board: 512K of static RAM that are a RAM expansion, 32 ROM slots or
//! both, and the second chip that configures them at &EFxx and holds the programs it gives away
//! byte by byte ([`crate::streams`]).
//!
//! From the card's user guide: the modes, the commands 0 to 181 of &EF00 and its questions. From
//! the card's ROM, which writes them (`OUT (C),C` with BC = &EFxx, the answer read at &EFxx or
//! &EF00): the port is decoded by its high byte; 189 asks the BASIC mode (&55: the 464's), 74 and
//! 75 set it (|SM); 196 answers 1 in RAM mode, 2 with the 32 ROMs, anything else in dual mode; 90
//! is the RAM/ROM button (|SW); 80 to 84 start a stream. From the ROM too: a slot is a 16K of the
//! RAM (|MROM and |6128 fill it through &7Fxx, slot `n` under the code &C4 + (n & 3) + 8 (n >> 2)).

use bemu_base::model::CpcModel;
use bemu_chips::memory::rom_image;

use crate::streams::Stream;

/// The slots of the ROM board.
pub const SLOTS: u8 = 32;
pub const ROM_SIZE: usize = 0x4000;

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

/// The commands of &EFxx that are not a slot's.
mod command {
    pub const RAM_OFF: u8 = 40;
    pub const RAM_ON: u8 = 41;
    pub const LOWER_OFF: u8 = 50;
    pub const LOWER_ON: u8 = 51;
    pub const ALL_OFF: u8 = 60;
    pub const ALL_ON: u8 = 61;
    pub const ROM32: u8 = 71;
    pub const DUAL: u8 = 72;
    pub const BASIC_6128: u8 = 74;
    pub const BASIC_464: u8 = 75;
    pub const BUTTON: u8 = 90;
    pub const BASIC_MODE: u8 = 189;
}

/// All of the board but its RAM.
#[derive(Clone, Debug, serde::Serialize, serde::Deserialize)]
struct State {
    /// The ROM mode chosen (71, 72).
    chosen: RomMode,
    /// The ROM mode the card is in; none, the RAM mode.
    on: Option<RomMode>,
    /// The upper ROMs enabled, a bit each.
    enabled: u32,
    lower: bool,
    /// The slot upper ROM 0 is read from while the lower ROM is on.
    mapping: u8,
    /// 40, 41.
    ram: bool,
    /// The BASIC mode is the 464's (75), not the 664's and the 6128's (74).
    basic_464: bool,
    /// What a read of &EFxx gives.
    answer: u8,
    /// The program a read of &EFxx gives the next byte of, and how many it gave.
    stream: Option<(Stream, u32)>,
    /// The upper ROM the Z80 selected (&DFxx).
    selected_rom: u8,
    /// The RAM the Z80 chose (&7Fxx, &C0 to &FF).
    banking: u8,
}

/// The RAM and ROM board.
pub struct Board {
    /// The 32 slots, one after the other: the board's 512K.
    roms: Vec<u8>,
    state: State,
}

impl Board {
    /// The board with its slots empty: `chosen` is the ROM mode its button goes to, `on` whether
    /// it is in it (else in RAM mode).
    pub fn new(chosen: RomMode, on: bool) -> Self {
        Self {
            roms: vec![0xff; usize::from(SLOTS) * ROM_SIZE],
            state: State {
                chosen,
                on: on.then_some(chosen),
                enabled: 0,
                lower: false,
                mapping: 1,
                ram: true,
                basic_464: false,
                answer: 0,
                stream: None,
                selected_rom: 0,
                banking: 0xc0,
            },
        }
    }

    pub fn mode(&self) -> Mode {
        match self.state.on {
            None => Mode::Ram,
            Some(RomMode::Rom32) => Mode::Rom32,
            Some(RomMode::Dual) => Mode::Dual,
        }
    }

    pub fn rom_mode(&self) -> RomMode {
        self.state.chosen
    }

    /// The ROM mode chosen by the host: the card goes to it if it is in the other one.
    pub fn set_rom_mode(&mut self, chosen: RomMode) {
        self.state.chosen = chosen;
        self.state.on = self.state.on.map(|_| chosen);
    }

    /// The RAM/ROM button: from the RAM mode to the ROM mode chosen, and back.
    pub fn press_ram_rom(&mut self) -> Mode {
        self.state.on = if self.state.on.is_some() { None } else { Some(self.state.chosen) };
        self.mode()
    }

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

    /// Whether the upper ROM `number` is the board's.
    pub fn enabled(&self, number: u8) -> bool {
        number < SLOTS && self.state.enabled >> number & 1 != 0
    }

    fn enable(&mut self, number: u8, on: bool) {
        self.state.enabled = self.state.enabled & !(1 << number) | u32::from(on) << number;
    }

    pub fn lower(&self) -> bool {
        self.state.lower
    }

    pub fn set_lower(&mut self, on: bool) {
        self.state.lower = on;
    }

    pub fn mapping(&self) -> u8 {
        self.state.mapping
    }

    pub fn ram_enabled(&self) -> bool {
        self.state.ram
    }

    pub fn basic_464(&self) -> bool {
        self.state.basic_464
    }

    pub fn set_basic_464(&mut self, basic_464: bool) {
        self.state.basic_464 = basic_464;
    }

    pub fn select_rom(&mut self, number: u8) {
        self.state.selected_rom = number;
    }

    /// The Z80 chooses its RAM (a byte from &C0 written to &7Fxx).
    pub fn bank(&mut self, value: u8) {
        self.state.banking = value;
    }

    /// The slot the upper ROM selected is read from, when it is the board's.
    fn upper_slot(&self) -> Option<usize> {
        let (number, slots) = (self.state.selected_rom, self.mode().slots());
        if number >= slots || !self.enabled(number) {
            return None;
        }
        let slot = if number == 0 && self.state.lower { self.state.mapping } else { number };
        (slot < slots).then_some(usize::from(slot))
    }

    /// What a read of a ROM at `address` gets from the board.
    pub fn rom_at(&self, address: u16) -> Option<u8> {
        let slot = match address >> 14 {
            0 if self.state.on.is_some() && self.state.lower => 0,
            3 => self.upper_slot()?,
            _ => return None,
        };
        Some(self.roms[slot * ROM_SIZE + usize::from(address & 0x3fff)])
    }

    /// The 16K of the board a write of the Z80 at `address` goes to, as the RAM chosen has it:
    /// the standard expansion's (64K by 64K, the bits 3 to 5; the bits 0 to 2 say where).
    ///
    /// Assumed: in dual mode the RAM is the board's upper half, the slots are out of its reach.
    fn page_written(&self, address: u16) -> Option<usize> {
        let (block, where_) = (usize::from(self.state.banking >> 3 & 7), self.state.banking & 7);
        let page = match (where_, address >> 14) {
            (4..=7, 1) => usize::from(where_ - 4),
            (2, quarter) => usize::from(quarter),
            (1 | 3, 3) => 3,
            _ => return None,
        };
        Some((block * 4 + page + if self.mode() == Mode::Dual { 16 } else { 0 }) % usize::from(SLOTS))
    }

    /// The Z80 writes `value` at `address`: where the board's RAM is chosen, the slot that is
    /// that RAM takes it.
    pub fn ram_written(&mut self, address: u16, value: u8) {
        if let Some(page) = self.page_written(address) {
            self.roms[page * ROM_SIZE + usize::from(address & 0x3fff)] = value;
        }
    }

    /// Whether the Z80's writes may be for the board's RAM.
    pub fn ram_chosen(&self) -> bool {
        self.state.banking & 7 != 0
    }

    /// A byte written to &EFxx; whether it was the RAM/ROM button (which does nothing in dual
    /// mode, as the guide says of |SW).
    pub fn configure(&mut self, value: u8) -> bool {
        use command::*;
        let state = &mut self.state;
        state.stream = Stream::of(value).map(|stream| (stream, 0));
        match value {
            0..=31 => self.enable(value, true),
            100..=131 => self.enable(value - 100, false),
            151..=181 => state.mapping = value - 150,
            RAM_OFF | RAM_ON => state.ram = value == RAM_ON,
            LOWER_OFF | LOWER_ON => state.lower = value == LOWER_ON,
            ALL_OFF | ALL_ON => state.enabled = if value == ALL_ON { u32::MAX } else { 0 },
            ROM32 => state.chosen = RomMode::Rom32,
            DUAL => state.chosen = RomMode::Dual,
            BASIC_6128 | BASIC_464 => state.basic_464 = value == BASIC_464,
            BUTTON if self.mode() != Mode::Dual => {
                self.press_ram_rom();
                return true;
            }
            _ => {}
        }
        if let Some(answer) = self.answer(value) {
            self.state.answer = answer;
        }
        false
    }

    /// What the board answers to the question `value` of &EFxx.
    fn answer(&self, value: u8) -> Option<u8> {
        let state = &self.state;
        Some(match value {
            command::BASIC_MODE if state.basic_464 => 0x55,
            command::BASIC_MODE => 0xaa,
            191 if state.lower => state.mapping,
            191 => 0,
            192 => 1,
            194 if state.ram && self.mode() != Mode::Rom32 => 100,
            194 => 0,
            195 => state.mapping,
            196 => match self.mode() {
                Mode::Ram => 1,
                Mode::Rom32 => 2,
                Mode::Dual => 3,
            },
            199 if state.lower => 150,
            199 => 100,
            200..=231 if self.enabled(value - 200) => 170,
            200..=231 => 0,
            _ => return None,
        })
    }

    /// The byte a read of &EFxx gets: the next one of the stream started, else the answer to the
    /// last question.
    pub fn input(&mut self) -> u8 {
        let Some((stream, given)) = &mut self.state.stream else {
            return self.state.answer;
        };
        let Some(&byte) = stream.bytes().get(*given as usize) else {
            self.state.stream = None;
            return self.state.answer;
        };
        *given += 1;
        byte
    }

    /// Whether none of its ROMs is where the Z80 may read one (`upper_rom`: the upper ROM is
    /// paged in).
    pub fn rests(&self, upper_rom: bool) -> bool {
        !(self.state.on.is_some() && (self.state.lower || upper_rom && self.upper_slot().is_some()))
    }

    pub fn memory(&self) -> &[u8] {
        &self.roms
    }

    pub fn memory_mut(&mut self) -> &mut [u8] {
        &mut self.roms
    }

    pub fn save_registers(&self) -> Vec<u8> {
        bemu_chips::expansion_port::encode_state(&self.state)
    }

    pub fn restore_registers(&mut self, state: &[u8]) -> Result<(), String> {
        self.state = bemu_chips::expansion_port::decode_state(state)?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A board in `mode` whose slot `n` is full of `n`, every slot enabled.
    fn board(chosen: RomMode, on: bool) -> Board {
        let mut board = Board::new(chosen, on);
        for slot in 0..SLOTS {
            board.set_rom(slot, Some(&[slot; ROM_SIZE])).unwrap();
        }
        board
    }

    fn ask(board: &mut Board, question: u8) -> u8 {
        board.configure(question);
        board.input()
    }

    fn selected(board: &mut Board, rom: u8) -> Option<u8> {
        board.select_rom(rom);
        board.rom_at(0xc123)
    }

    #[test]
    fn a_slot_is_enabled_and_disabled_and_tells_so() {
        let mut board = Board::new(RomMode::Rom32, true);
        assert_eq!(board.input(), 0, "no question yet");
        for slot in 0..SLOTS {
            assert_eq!(ask(&mut board, 200 + slot), 0, "{slot}");
            board.configure(slot);
            assert_eq!(ask(&mut board, 200 + slot), 170, "{slot}");
            assert_eq!(selected(&mut board, slot), Some(0xff), "never filled");
            board.configure(100 + slot);
            assert_eq!((ask(&mut board, 200 + slot), selected(&mut board, slot)), (0, None), "{slot}");
        }
        board.configure(61);
        assert!((0..SLOTS).all(|slot| board.enabled(slot)));
        board.configure(60);
        assert!(!(0..SLOTS).any(|slot| board.enabled(slot)));
        // the bytes between the commands are none
        for other in [32, 99, 132, 150, 182, 190, 193, 197, 198, 232, 255] {
            board.configure(other);
        }
        assert!(!(0..SLOTS).any(|slot| board.enabled(slot)));
        assert_eq!((board.mapping(), board.lower()), (1, false));
    }

    #[test]
    fn a_rom_file_fills_its_slot_and_enables_it() {
        let mut board = Board::new(RomMode::Rom32, true);
        let mut file = vec![0xaa; 128];
        file.extend([0x55; ROM_SIZE]);
        board.set_rom(3, Some(&file)).unwrap();
        board.set_rom(4, Some(&[1, 2, 3])).unwrap();
        assert_eq!((board.rom(3)[0], &board.rom(4)[..4]), (0x55, &[1, 2, 3, 0xff][..]));
        assert!(board.enabled(3) && board.enabled(4) && !board.enabled(5));
        assert!(board.set_rom(5, Some(&[0; ROM_SIZE + 1])).is_err());
        assert!(board.set_rom(SLOTS, Some(&[0])).is_err());
        board.set_rom(3, None).unwrap();
        assert!(!board.enabled(3) && board.rom(3).iter().all(|&byte| byte == 0xff));
    }

    #[test]
    fn the_roms_are_read_in_the_rom_modes_only() {
        let mut ram = board(RomMode::Rom32, false);
        ram.set_lower(true);
        assert_eq!((selected(&mut ram, 5), ram.rom_at(0x0000)), (None, None));
        assert!(ram.rests(true));

        let mut rom = board(RomMode::Rom32, true);
        for slot in 0..SLOTS {
            assert_eq!(selected(&mut rom, slot), Some(slot));
        }
        assert_eq!(selected(&mut rom, 32), None, "the number is compared whole");
        assert_eq!(selected(&mut rom, 0x85), None);
        assert_eq!((rom.rom_at(0x0000), rom.rom_at(0x4000), rom.rom_at(0x8000)), (None, None, None));

        let mut dual = board(RomMode::Dual, true);
        assert_eq!((selected(&mut dual, 15), selected(&mut dual, 16)), (Some(15), None));
    }

    #[test]
    fn the_lower_rom_is_slot_0_and_upper_rom_0_moves() {
        let mut board = board(RomMode::Rom32, true);
        assert_eq!(ask(&mut board, 199), 100);
        board.configure(51);
        assert_eq!((ask(&mut board, 199), ask(&mut board, 195), ask(&mut board, 191)), (150, 1, 1));
        assert_eq!((board.rom_at(0x0038), board.rom_at(0x3fff), board.rom_at(0x4000)), (Some(0), Some(0), None));
        assert_eq!(selected(&mut board, 0), Some(1), "slot 1 as it comes");
        for slot in 1..SLOTS {
            board.configure(150 + slot);
            assert_eq!((ask(&mut board, 195), selected(&mut board, 0)), (slot, Some(slot)));
        }
        // the guide's example: the slot mapped is off as the ROM of its own number
        board.configure(152);
        board.configure(102);
        assert_eq!((selected(&mut board, 0), selected(&mut board, 2)), (Some(2), None));
        board.configure(100);
        assert_eq!(selected(&mut board, 0), None, "upper ROM 0 is off: BASIC");
        board.configure(0);
        board.configure(50);
        assert_eq!((ask(&mut board, 199), ask(&mut board, 191)), (100, 0));
        assert_eq!((board.rom_at(0x0038), selected(&mut board, 0)), (None, Some(0)));
        assert_eq!(ask(&mut board, 192), 1);

        // a slot mapped above the 16 of the dual mode
        let mut dual = Board::new(RomMode::Dual, true);
        dual.configure(61);
        dual.configure(51);
        dual.configure(170);
        assert_eq!(selected(&mut dual, 0), None);
    }

    #[test]
    fn the_button_goes_to_the_rom_mode_chosen_and_back() {
        let mut board = Board::new(RomMode::Rom32, false);
        assert_eq!((board.mode(), ask(&mut board, 196), ask(&mut board, 194)), (Mode::Ram, 1, 100));
        assert_eq!(board.press_ram_rom(), Mode::Rom32);
        assert_eq!((ask(&mut board, 196), ask(&mut board, 194)), (2, 0));
        assert_eq!(board.press_ram_rom(), Mode::Ram);
        board.configure(72);
        assert_eq!((board.mode(), board.rom_mode()), (Mode::Ram, RomMode::Dual), "for the next press");
        // |SW: the button, by a command
        assert!(board.configure(90));
        assert_eq!((board.mode(), ask(&mut board, 196), ask(&mut board, 194)), (Mode::Dual, 3, 100));
        assert!(!board.configure(90), "not in dual mode");
        assert_eq!(board.mode(), Mode::Dual);
        board.configure(40);
        assert_eq!((ask(&mut board, 194), board.ram_enabled()), (0, false));
        board.configure(41);
        assert_eq!(ask(&mut board, 194), 100);
        board.configure(70);
        assert_eq!(board.rom_mode(), RomMode::Dual, "the CPR mode is not one");
        board.configure(71);
        assert_eq!((board.mode(), board.rom_mode()), (Mode::Dual, RomMode::Rom32), "for the next press");
        board.set_rom_mode(RomMode::Dual);
        board.press_ram_rom();
        board.configure(71);
        assert_eq!(board.press_ram_rom(), Mode::Rom32);
        assert_eq!((Mode::Ram.slots(), Mode::Rom32.slots(), Mode::Dual.slots()), (0, 32, 16));
    }

    #[test]
    fn the_basic_mode_is_set_and_asked() {
        let mut board = Board::new(RomMode::Rom32, false);
        assert_eq!(ask(&mut board, 189), 0xaa);
        board.configure(75);
        assert_eq!((ask(&mut board, 189), board.basic_464()), (0x55, true));
        board.configure(74);
        assert_eq!(ask(&mut board, 189), 0xaa);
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
    fn a_slot_is_the_ram_the_z80_writes_through_7fxx() {
        let mut board = Board::new(RomMode::Rom32, false);
        assert!(!board.ram_chosen());
        board.ram_written(0x4000, 1);
        assert_eq!(board.rom(0)[0], 0xff, "the CPC's own RAM");
        // slot n: &C4 + (n & 3) + 8 (n >> 2), at &4000
        for slot in 0..SLOTS {
            board.bank(0xc4 + (slot & 3) + 8 * (slot >> 2));
            assert!(board.ram_chosen());
            board.ram_written(0x4000, slot);
            board.ram_written(0x7fff, !slot);
            board.ram_written(0x8000, 0x99);
            assert_eq!((board.rom(slot)[0], board.rom(slot)[0x3fff]), (slot, !slot), "{slot}");
        }
        // the 64K whole, and its last 16K at &C000
        board.bank(0xca);
        board.ram_written(0x8001, 0x42);
        board.bank(0xc1);
        board.ram_written(0xc002, 0x43);
        board.ram_written(0x4002, 0x44);
        assert_eq!((board.rom(6)[1], board.rom(3)[2], board.rom(1)[2]), (0x42, 0x43, 0xff));
        // in dual mode the slots are not the RAM
        let mut dual = Board::new(RomMode::Dual, true);
        dual.bank(0xc4);
        dual.ram_written(0x4000, 7);
        assert_eq!((dual.rom(0)[0], dual.rom(16)[0]), (0xff, 7));
    }

    #[test]
    fn it_rests_while_none_of_its_roms_is_read() {
        let mut board = board(RomMode::Rom32, true);
        assert!(board.rests(false) && !board.rests(true));
        board.configure(100);
        assert!(board.rests(true), "BASIC is the CPC's");
        board.configure(51);
        assert!(!board.rests(false), "its lower ROM");
        board.press_ram_rom();
        assert!(board.rests(true));
    }
}
