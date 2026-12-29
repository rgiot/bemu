//! The ULIfAC's microcontroller as the Z80 sees it: its registers at &FBD0 to &FBDF and &FBC0 to
//! &FBC8, the ring of 2900 bytes the serial port receives in, the control codes of &FBD1, its
//! EEPROM, and the two ROMs it answers for ([`crate::rom`]). Not its program: what the program
//! does, read in its disassembly (the dispatcher at `0x004B4`, the writes up to `0x00DFE`, the
//! reads up to `0x0115A`, the start at `0x0014A`).
//!
//! The serial port itself (what is at its other end) and the disc image are the card's
//! ([`crate::ulifac`]): a write to &FBD0 and a read of &FBC2 are its to do.

use bemu_base::numbers;

use crate::rom::{Reading, RomServer};

/// The ring the serial port receives in: its cells are 1 to 2900, never emptied.
pub const RING: u16 = 2900;
/// The number of the card's own ROM where the EEPROM has none.
pub const DEFAULT_ROM_NUMBER: u8 = 5;
/// The speed where the EEPROM has none: the code of 1065600 bps.
pub const DEFAULT_SPEED: u8 = 23;
pub const EEPROM_SIZE: usize = 0x400;

/// The speeds of the serial port in bps, from the code 10 on.
pub const SPEEDS: [u32; 14] = [
    300, 2400, 9600, 19_200, 38_400, 57_600, 115_200, 230_400, 460_800, 576_000, 31_250, 921_600, 1_000_000, 1_065_600,
];

/// The EEPROM's two last bytes: the ROM number (bits 0-5), AMSDOS not PARADOS (bit 6), back to
/// the root folder after a reset (bit 7); the speed (bits 0-4), the USB key looked for at start
/// (bit 7).
const SETTINGS: usize = 0x3fe;
const SERIAL: usize = 0x3ff;

/// The folder of the key, `/DIR/SUB`: 27 characters.
const PATH: usize = 0x1b;
/// A file's name: 13 characters.
const NAME: usize = 0x0d;

/// The registers, by the low byte of their port.
pub mod port {
    pub const DATA: u8 = 0xd0;
    pub const CONTROL: u8 = 0xd1;
    pub const ROM_NUMBER: u8 = 0xd2;
    pub const IMAGE_OPEN: u8 = 0xc2;
}

/// The control codes (&FBD1) the card itself has a use for.
pub mod control {
    pub const RESET: u8 = 0x00;
    pub const EMPTY: u8 = 0x01;
    pub const BURST: u8 = 0x02;
    pub const BURST_OFF: u8 = 0x03;
    pub const DIRECT_OFF: u8 = 0x04;
    pub const DIRECT_ON: u8 = 0x05;
    pub const FDC_TOGGLE: u8 = 0x06;
    pub const FDC_OFF: u8 = 0x07;
    pub const USB_OFF: u8 = 0x08;
    pub const OWN_ROM: u8 = 0x09;
    pub const WAITING_READS: u8 = 0x1d;
    pub const STATUS_TEXT: u8 = 0x1e;
    pub const IMAGES_TEXT: u8 = 0x1f;
    pub const DOS_ONLY: u8 = 0x32;
    pub const USB_TOGGLE: u8 = 0x33;
    pub const FORGET_IMAGE: u8 = 0x34;
    pub const ROOT: u8 = 0x35;
    pub const FORGET_IMAGE_AND_DIRECT_OFF: u8 = 0x36;
    pub const NO_NAME: u8 = 0x37;
    pub const WRITE_EEPROM: u8 = 0x3c;
    pub const EEPROM_START: u8 = 0x3d;
    pub const DOS_START: u8 = 0x3e;
    pub const STAY_IN_FOLDER: u8 = 0x41;
    pub const BACK_TO_ROOT: u8 = 0x42;
    pub const FIRST_IMAGE: u8 = 0x46;
    pub const AMSDOS: u8 = 0x50;
    pub const PARADOS: u8 = 0x51;
    pub const USB_STAYS: u8 = 0x5a;
    pub const USB_GOES: u8 = 0x5b;
    pub const AUTO_USB: u8 = 0x5c;
    pub const NO_AUTO_USB: u8 = 0x5d;
    pub const RESET_ALL: u8 = 0xc8;
}

/// What a control code asks of the card around the PIC.
#[derive(Debug, PartialEq, Eq)]
pub enum Asked {
    Nothing,
    /// The PIC starts again.
    Reset,
    /// And it resets the CPC.
    ResetCpc,
}

/// The PIC's registers.
#[derive(Clone, Debug, serde::Serialize, serde::Deserialize)]
pub struct Pic {
    /// The ring, its cell 0 unused.
    ring: Vec<u8>,
    /// Where the next byte received goes, where the next one is read.
    head: u16,
    tail: u16,
    /// A read of &FBD0 waits for a byte (control &1D), not the Z80.
    waiting_reads: bool,
    burst: bool,
    /// What &FBD1 reads with nothing received.
    empty: u8,
    pub usb: bool,
    /// The USB mode and the direct mode outlast a reset.
    usb_stays: bool,
    pub direct: bool,
    pub fdc: bool,
    pub dos_only: bool,
    amsdos: bool,
    /// The disc image named was found and is the one the FDC reads.
    pub image_open: bool,
    /// The number of the card's own ROM.
    rom_number: u8,
    /// The upper ROM selected is one the PIC answers for.
    answers: bool,
    /// And it is the DOS ROM in place of ROM 7.
    dos: bool,
    pub rom: RomServer,
    /// The index the folder, the name and the four bytes share.
    index: u8,
    /// The folder of the key, from its cell 1.
    path: Vec<u8>,
    /// The name of the file at work: the disc image's, or the file saved.
    name: Vec<u8>,
    /// The names of the four disc images, and the one chosen (1 to 4).
    images: [Vec<u8>; 4],
    image: u8,
    /// Four bytes kept for the ROM (the firmware's jumps direct mode replaces).
    kept: [u8; 4],
    /// Which of them &FBDA and &FBDB read next.
    kept_first: bool,
    /// The low byte of BASIC's pointers (&83 on a 464, &66 on the others).
    basic: u8,
    /// &55: the 464; &AA: the 664 and the 6128 (|SM).
    basic_mode: u8,
    /// &AA once |USB found the key.
    marker: u8,
    scratch: u8,
    speed: u8,
    eeprom: Vec<u8>,
    eeprom_at: u16,
    /// The next byte of the DOS ROM &FBC4 and &FBC5 give, from 1.
    dos_at: u16,
    /// Its RAM was cleared once since it has power.
    started: bool,
}

impl Default for Pic {
    fn default() -> Self {
        Self::new()
    }
}

impl Pic {
    /// The PIC as it starts with an erased EEPROM: the ROM number 5, 1065600 bps, AMSDOS, the USB
    /// key looked for when the CPC starts, the root folder after a reset.
    pub fn new() -> Self {
        let mut pic = Self {
            ring: vec![0; usize::from(RING) + 1],
            head: 1,
            tail: 1,
            waiting_reads: false,
            burst: false,
            empty: 1,
            usb: false,
            usb_stays: false,
            direct: false,
            fdc: false,
            dos_only: false,
            amsdos: true,
            image_open: false,
            rom_number: DEFAULT_ROM_NUMBER,
            answers: false,
            dos: false,
            rom: RomServer::default(),
            index: 1,
            path: vec![0; PATH + 1],
            name: vec![0; NAME + 1],
            images: std::array::from_fn(|_| vec![0; NAME + 1]),
            image: 1,
            kept: [0; 4],
            kept_first: true,
            basic: 0,
            basic_mode: 0,
            marker: 0,
            scratch: 0,
            speed: DEFAULT_SPEED,
            eeprom: vec![0xff; EEPROM_SIZE],
            eeprom_at: 0,
            dos_at: 0,
            started: false,
        };
        pic.reset();
        pic
    }

    /// The PIC starts again (its own reset, the CPC's): its RAM is as it was, and its program sets
    /// what it sets at `0x0014A`.
    pub fn reset(&mut self) {
        (self.head, self.tail, self.index) = (1, 1, 1);
        (self.waiting_reads, self.burst, self.empty) = (false, false, 1);
        (self.dos_only, self.fdc, self.image_open) = (false, false, false);
        (self.dos_at, self.kept_first) = (0, true);
        if self.basic == 0x66 {
            self.basic = 0x83;
        }
        let settings = self.eeprom[SETTINGS];
        self.amsdos = settings & 0x40 != 0;
        if settings & 0x80 != 0 {
            self.path.fill(0);
        }
        if !std::mem::replace(&mut self.started, true) {
            self.images.iter_mut().for_each(|name| name.fill(0));
        }
        self.direct = self.usb_stays;
        if !self.usb_stays {
            (self.usb, self.image) = (false, 1);
            self.name.copy_from_slice(&self.images[0]);
        }
        self.rom_number = match settings & 0x3f {
            number @ 1..=31 => number,
            _ => DEFAULT_ROM_NUMBER,
        };
        self.speed = match self.eeprom[SERIAL] & 0x1f {
            speed @ 10..=23 => speed,
            _ => DEFAULT_SPEED,
        };
        (self.answers, self.dos) = (false, false);
        self.rom.reset();
    }

    /// Whether the registers a state gives are ones the PIC may have.
    pub fn is_sound(&self) -> bool {
        self.ring.len() == usize::from(RING) + 1
            && self.path.len() == PATH + 1
            && self.images.iter().chain([&self.name]).all(|name| name.len() == NAME + 1)
            && self.eeprom.len() == EEPROM_SIZE
            && usize::from(self.eeprom_at) < EEPROM_SIZE
            && (1..=4).contains(&self.image)
            && (10..=23).contains(&self.speed)
            && self.rom.is_sound()
    }

    pub fn rom_number(&self) -> u8 {
        self.rom_number
    }

    /// The speed of the serial port, in bps.
    pub fn speed(&self) -> u32 {
        SPEEDS[usize::from(self.speed - 10)]
    }

    pub fn amsdos(&self) -> bool {
        self.amsdos
    }

    pub fn burst(&self) -> bool {
        self.burst
    }

    /// The next read of &FBD0 has nothing to give, and is one that waits: for a byte.
    pub fn waits_for_a_byte(&self) -> bool {
        self.burst && self.waiting_reads && self.head == self.tail
    }

    /// It is one that has the other end send [`RING`] bytes, by a byte &02.
    pub fn waits_for_a_block(&self) -> bool {
        self.burst && !self.waiting_reads && self.head == self.tail
    }

    /// The bytes that may come without going over those not read yet.
    pub fn room(&self) -> usize {
        usize::from(RING) - 1 - self.waiting()
    }

    /// The bytes not read yet, taken out of the ring.
    pub fn take_waiting(&mut self) -> Vec<u8> {
        let waiting = (0..self.waiting()).map(|at| (usize::from(self.tail) - 1 + at) % usize::from(RING) + 1);
        let bytes = waiting.filter_map(|at| self.ring.get(at).copied()).collect();
        self.empty_ring();
        bytes
    }

    /// The block asked, whole (assumed: zeros where the other end sends less, while the real PIC
    /// holds the Z80 until it has them all).
    pub fn receive_block(&mut self, block: &[u8]) {
        self.empty_ring();
        (0..usize::from(RING)).for_each(|at| self.receive(block.get(at).copied().unwrap_or(0)));
    }

    /// Back to the root folder after a reset.
    pub fn returns_to_root(&self) -> bool {
        self.eeprom[SETTINGS] & 0x80 != 0
    }

    /// The USB key is looked for when the CPC starts.
    pub fn auto_usb(&self) -> bool {
        self.eeprom[SERIAL] & 0x80 != 0
    }

    pub fn eeprom(&self) -> &[u8] {
        &self.eeprom
    }

    /// What was written in the EEPROM, as a text: the bytes that are not erased, each run of them
    /// after its address (`012:AB12 3FE:C5`). Empty: an erased one.
    pub fn eeprom_text(&self) -> String {
        let mut text = String::new();
        let mut follows = false;
        for (at, &byte) in self.eeprom.iter().enumerate() {
            if byte != 0xff {
                if !follows {
                    text += &format!("{}{at:03X}:", if text.is_empty() { "" } else { " " });
                }
                text += &format!("{byte:02X}");
            }
            follows = byte != 0xff;
        }
        text
    }

    /// The EEPROM as [`Self::eeprom_text`] tells it, and the PIC started with it.
    pub fn set_eeprom_text(&mut self, text: &str) -> Result<(), String> {
        let mut eeprom = vec![0xff; EEPROM_SIZE];
        let hexadecimal = |digits: &str| numbers::parse_in(digits, 16).map(|number| number as usize);
        for run in text.split_whitespace() {
            let written = run.split_once(':').and_then(|(at, bytes)| {
                let bytes = bytes.is_ascii().then_some(bytes.as_bytes())?.chunks(2);
                let bytes = bytes.map(|digits| hexadecimal(std::str::from_utf8(digits).ok()?).map(|byte| byte as u8));
                let bytes = bytes.collect::<Option<Vec<u8>>>()?;
                let at = hexadecimal(at)?;
                eeprom.get_mut(at..at.checked_add(bytes.len())?)?.copy_from_slice(&bytes);
                Some(())
            });
            written.ok_or_else(|| format!("{run}: not what an EEPROM of the ULIfAC has"))?;
        }
        self.eeprom = eeprom;
        self.reset();
        Ok(())
    }

    /// The text of a register that ends with its first byte under a space.
    fn text(cells: &[u8]) -> String {
        cells[1..].iter().take_while(|&&byte| byte >= b' ').map(|&byte| char::from(byte)).collect()
    }

    /// The folder of the key: `/DIR/SUB`, empty at the root.
    pub fn path(&self) -> String {
        Self::text(&self.path)
    }

    /// The name of the file at work.
    pub fn name(&self) -> String {
        Self::text(&self.name)
    }

    /// The disc image chosen (1 to 4), and its name.
    pub fn image(&self) -> (u8, String) {
        (self.image, Self::text(&self.images[usize::from(self.image) - 1]))
    }

    /// The bytes received that were not read yet.
    pub fn waiting(&self) -> usize {
        (i32::from(self.head) - i32::from(self.tail)).rem_euclid(i32::from(RING)) as usize
    }

    /// A byte comes to the serial port. (The Z80 may have sent its place out of the ring: assumed
    /// lost there, where the real PIC writes in the rest of its RAM.)
    pub fn receive(&mut self, byte: u8) {
        if let Some(cell) = self.ring.get_mut(usize::from(self.head)) {
            *cell = byte;
        }
        self.head = if self.head >= RING { 1 } else { self.head + 1 };
    }

    fn empty_ring(&mut self) {
        (self.head, self.tail) = (1, 1);
    }

    /// The Z80 selects an upper ROM (&DFxx): the PIC answers for its own, and for 7 in direct
    /// mode, with the DOS ROM.
    pub fn select_rom(&mut self, number: u8) {
        self.dos = number == 7 && self.direct;
        self.answers = self.dos || number == self.rom_number;
    }

    /// Whether the upper ROM selected is read from the PIC.
    pub fn answers_rom(&self) -> bool {
        self.answers
    }

    /// The byte of the upper ROM at `offset`, where [`Self::answers_rom`].
    pub fn read_rom(&mut self, firmware: &crate::firmware::Firmware, offset: u16) -> u8 {
        let reading = Reading {
            dos_only: self.dos_only,
            dos: self.dos,
            amsdos: self.amsdos,
            direct: self.direct,
            eeprom: &self.eeprom,
        };
        self.rom.read(firmware, &reading, offset)
    }

    /// The next disc image that has a name becomes the one chosen (the card's disc swap button):
    /// whether another was.
    pub fn next_image(&mut self) -> bool {
        let before = self.image;
        let named = |image: u8| self.images[usize::from(image) - 1][1] > 0x1f;
        let Some(next) = (1..4).map(|step| (before - 1 + step) % 4 + 1).find(|&image| named(image)) else {
            return false;
        };
        self.image = next;
        self.name.copy_from_slice(&self.images[usize::from(next) - 1]);
        self.image_open = false;
        true
    }

    fn set_settings(&mut self, mask: u8, on: bool) {
        self.eeprom[SETTINGS] = self.eeprom[SETTINGS] & !mask | if on { mask } else { 0 };
    }

    /// A control code (&FBD1).
    pub fn control(&mut self, code: u8) -> Asked {
        use control::*;
        match code {
            RESET => return Asked::Reset,
            RESET_ALL => return Asked::ResetCpc,
            EMPTY => self.empty_ring(),
            BURST | BURST_OFF | WAITING_READS => {
                self.burst = code != BURST_OFF;
                if code != BURST_OFF {
                    self.waiting_reads = code == WAITING_READS;
                }
                self.empty_ring();
            }
            DIRECT_OFF => {
                (self.direct, self.dos, self.burst) = (false, false, false);
                self.rom.close_window();
            }
            DIRECT_ON => {
                (self.direct, self.fdc, self.dos) = (true, false, false);
                self.rom.close_window();
                self.usb_stays |= self.usb;
            }
            FDC_TOGGLE => {
                self.fdc = !self.fdc;
                self.direct &= !self.fdc;
            }
            FDC_OFF => self.fdc = false,
            USB_OFF => (self.usb, self.usb_stays, self.image_open) = (false, false, false),
            OWN_ROM => self.dos = false,
            // (9600 bps, the CH376's own as it starts, is not kept while it is talked to)
            10..=23 if code != 12 || !self.usb => self.speed = code,
            0x28 | 0x29 => self.empty = code - 0x28,
            STATUS_TEXT => self.append(&self.status_text()),
            IMAGES_TEXT => self.append(&self.images_text()),
            DOS_ONLY => (self.dos_only, self.fdc, self.direct, self.image_open) = (true, true, false, false),
            USB_TOGGLE => {
                self.usb = !self.usb;
                (self.usb_stays, self.image_open) = (self.usb, false);
            }
            FORGET_IMAGE => self.image_open = false,
            FORGET_IMAGE_AND_DIRECT_OFF => (self.image_open, self.direct) = (false, false),
            ROOT => {
                self.path.fill(0);
                self.index = 1;
            }
            NO_NAME => {
                self.name.fill(0);
                self.index = 1;
            }
            WRITE_EEPROM => self.write_eeprom(),
            EEPROM_START => self.eeprom_at = 0,
            DOS_START => self.dos_at = 1,
            STAY_IN_FOLDER | BACK_TO_ROOT => self.set_settings(0x80, code == BACK_TO_ROOT),
            FIRST_IMAGE => {
                // (what is left of a longer name stays after it)
                let first = self.images[0].clone();
                for (at, &byte) in first.iter().enumerate().skip(1).take_while(|(_, &byte)| byte > 0x1f) {
                    self.name[at] = byte;
                }
                (self.image, self.image_open) = (1, false);
            }
            0x47..=0x49 => self.image = code - 0x45,
            AMSDOS | PARADOS => {
                self.amsdos = code == AMSDOS;
                self.set_settings(0x40, self.amsdos);
                self.usb_stays |= self.usb;
            }
            USB_STAYS | USB_GOES => self.usb_stays = code == USB_STAYS,
            AUTO_USB | NO_AUTO_USB => {
                self.eeprom[SERIAL] = self.eeprom[SERIAL] & 0x7f | if code == AUTO_USB { 0x80 } else { 0 };
            }
            0x63 => self.tail = 3000,
            _ => {}
        }
        Asked::Nothing
    }

    /// Control &3C: the ring has a length (two bytes) then as many bytes, which go to the EEPROM
    /// from its start; its two last bytes are out of reach.
    fn write_eeprom(&mut self) {
        let cell = |at: u16| self.ring.get(usize::from(at)).copied().unwrap_or(0);
        let length = (usize::from(cell(self.tail)) | usize::from(cell(self.tail.wrapping_add(1))) << 8).min(SETTINGS - 1);
        self.tail = self.tail.wrapping_add(2);
        for at in 0..length {
            self.eeprom[at] = cell(self.tail);
            self.tail = self.tail.wrapping_add(1);
        }
    }

    fn append(&mut self, text: &str) {
        text.bytes().chain([0]).for_each(|byte| self.receive(byte));
    }

    /// What |STAT prints: the strings of the PIC's program (`0x1DC46`), put together as its
    /// routine at `0x1634E` does.
    fn status_text(&self) -> String {
        let on = |on: bool| if on { "ON" } else { "OFF" };
        let yes = |yes: bool| if yes { "Yes)" } else { "No)" };
        format!(
            "Serial Port Speed:{}\r\nInterface Rom Number:{} (Rev.5)\r\nDirect Mode:{} (Ret2Root Dir:{}\r\n\
             765 FDC Emulation:{}\r\nUSB Device Enabled:{} (Auto:{}\r\nDOS Emulation:{}\r\n",
            self.speed(),
            self.rom_number,
            on(self.direct),
            yes(self.returns_to_root()),
            on(self.fdc),
            on(self.usb),
            yes(self.auto_usb()),
            if self.amsdos { "AMSDOS" } else { "PARADOS" },
        )
    }

    /// What |SMG prints: the four disc images and the one chosen. Its strings are the PIC's
    /// (`0x1DD6A`); assumed: a line each, as in the status.
    fn images_text(&self) -> String {
        let mut text = String::new();
        for (number, image) in (1..).zip(&self.images) {
            let name = Self::text(image);
            text += &format!("Image Slot {number}:{}\r\n", if name.is_empty() { "Empty" } else { &name });
        }
        text + &format!("Current Selected:{}\r\n", self.image)
    }

    /// A character of a name written at the shared index (&FBD5, &FBDD): the first one clears the
    /// name; `image`: the name of the disc image chosen takes it too.
    fn write_name(&mut self, value: u8, image: bool) {
        let at = usize::from(self.index);
        let chosen = &mut self.images[usize::from(self.image) - 1];
        if at == 1 {
            self.name.fill(0);
            if image {
                chosen.fill(0);
            }
        }
        if at <= NAME {
            self.name[at] = value;
            if image {
                chosen[at] = value;
            }
        }
        if at < NAME {
            self.index += 1;
        }
    }

    /// A byte written to the register `port` (&FBD0 is the card's).
    pub fn write(&mut self, port: u8, value: u8) -> Asked {
        let at = usize::from(self.index);
        match port {
            port::CONTROL => return self.control(value),
            port::ROM_NUMBER => {
                self.rom_number = value & 0x3f;
                // (0 and 7 are taken until the next start, and not kept)
                if !matches!(self.rom_number, 0 | 7) {
                    self.eeprom[SETTINGS] = self.eeprom[SETTINGS] & 0xc0 | self.rom_number;
                }
            }
            0xd3 => {
                if let Some(kept) = self.kept.get_mut(at.wrapping_sub(1)) {
                    *kept = value;
                }
                self.index = if self.index >= 4 { 1 } else { self.index + 1 };
            }
            0xd4 => self.basic = value,
            0xd5 => self.write_name(value, true),
            0xd6 => {
                // after what the folder has already
                let end = (at..=PATH).find(|&at| self.path[at] == 0).unwrap_or(PATH);
                self.path[end] = value;
                self.index = (end as u8 + 1).min(PATH as u8);
            }
            0xd7 => self.receive(value),
            0xd8 => self.scratch = value,
            0xd9 => self.index = value,
            0xda => {
                if let Some(cell) = self.path.get_mut(at) {
                    *cell = value;
                }
            }
            0xdb => self.tail = value.into(),
            0xdc => self.marker = value,
            0xdd => self.write_name(value, false),
            0xde => self.head = value.into(),
            0xdf => self.basic_mode = value,
            _ => {}
        }
        Asked::Nothing
    }

    /// Whether the PIC answers a read of the register `port`.
    pub fn answers(port: u8) -> bool {
        matches!(port, 0xc0..=0xc8 | 0xd0..=0xdf)
    }

    /// The byte the register `port` reads; `firmware` has AMSDOS and PARADOS, which two registers
    /// give away byte by byte.
    pub fn read(&mut self, port: u8, firmware: &crate::firmware::Firmware) -> u8 {
        let at = usize::from(self.index);
        let cell = |ring: &[u8], at: u16| ring.get(usize::from(at)).copied().unwrap_or(0);
        match port {
            port::DATA => {
                // assumed: a read that waits and has nothing (after who holds the card waited for
                // it) gets 0, where the real PIC holds the Z80 until a byte comes
                if self.waits_for_a_byte() {
                    return 0;
                }
                let byte = cell(&self.ring, self.tail);
                self.tail = if self.tail >= RING { 1 } else { self.tail + 1 };
                byte
            }
            port::CONTROL if self.head == self.tail => self.empty,
            port::CONTROL => 0xff,
            0xc0 => {
                let byte = cell(&self.ring, self.tail);
                self.tail = self.tail.wrapping_sub(1);
                byte
            }
            0xc1 => {
                let byte = cell(&self.ring, self.head);
                self.head = self.head.wrapping_add(1);
                byte
            }
            port::IMAGE_OPEN => self.image_open.into(),
            0xc3 => self.basic_mode,
            0xc4 | 0xc5 => {
                let rom = firmware.dos(self.amsdos && port == 0xc4);
                let byte = usize::from(self.dos_at).checked_sub(1).and_then(|at| rom.get(at)).copied().unwrap_or(0);
                self.dos_at = self.dos_at.wrapping_add(1);
                byte
            }
            0xc6 => self.eeprom[SERIAL] & 0x80,
            0xc7 | 0xde => self.usb.into(),
            0xc8 => self.scratch,
            port::ROM_NUMBER => {
                let byte = self.eeprom[usize::from(self.eeprom_at)];
                if usize::from(self.eeprom_at) < SETTINGS {
                    self.eeprom_at += 1;
                }
                byte
            }
            0xd3 => {
                let byte = self.path.get(at).copied().unwrap_or(0);
                if at < PATH {
                    self.index += 1;
                }
                byte
            }
            0xd4 => {
                let byte = self.name.get(at).copied().unwrap_or(0);
                if at < NAME {
                    self.index += 1;
                }
                byte
            }
            0xd5 => self.image,
            0xd6 => self.index,
            0xd7 => self.marker,
            0xd8 => self.rom_number,
            0xd9 => self.direct.into(),
            0xda | 0xdb => {
                let first = self.kept_first;
                self.kept_first = !first;
                self.kept[usize::from(port - 0xda) * 2 + usize::from(!first)]
            }
            0xdc => self.basic,
            0xdd => self.speed,
            0xdf => self.fdc.into(),
            _ => 0xff,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::firmware::Firmware;

    fn read(pic: &mut Pic, port: u8) -> u8 {
        pic.read(port, &Firmware::embedded())
    }

    fn text(pic: &mut Pic) -> String {
        std::iter::from_fn(|| Some(read(pic, 0xd0)).filter(|&byte| byte != 0)).map(char::from).collect()
    }

    /// Whatever the Z80 writes and reads, the registers stay within what the PIC has.
    #[test]
    fn no_order_of_the_ports_goes_out_of_the_registers() {
        let (mut pic, firmware) = (Pic::new(), Firmware::embedded());
        let mut seed = 0x1234_5678_u32;
        for step in 0..200_000_u32 {
            seed ^= seed << 13;
            seed ^= seed >> 17;
            seed ^= seed << 5;
            let [port, value, way, _] = seed.to_le_bytes();
            let port = if port & 0x20 == 0 { 0xd0 | port & 0x0f } else { 0xc0 + port % 9 };
            if way & 1 == 0 {
                pic.write(port, value);
            } else {
                pic.read(port, &firmware);
            }
            // the places of the ring sent far out of it, by reads alone
            if step % 50_000 == 0 {
                pic.write(0xd1, 0x63);
                (0..3_100).for_each(|_| _ = pic.read(0xc1, &firmware));
                (0..3_100).for_each(|_| _ = pic.read(0xc0, &firmware));
            }
            pic.receive(value);
            assert!(pic.waiting() < usize::from(RING));
            pic.next_image();
        }
    }

    #[test]
    fn the_ring_tells_a_byte_then_gives_it_and_is_never_emptied() {
        let mut pic = Pic::new();
        assert_eq!((read(&mut pic, 0xd1), pic.waiting()), (1, 0));
        b"ok".iter().for_each(|&byte| pic.receive(byte));
        assert_eq!((read(&mut pic, 0xd1), read(&mut pic, 0xd0), read(&mut pic, 0xd0)), (0xff, b'o', b'k'));
        assert_eq!(read(&mut pic, 0xd1), 1);
        pic.write(0xd1, 0x28);
        assert_eq!(read(&mut pic, 0xd1), 0, "what nothing reads is chosen");
        // emptied: its place only, the bytes stay and are read again
        pic.write(0xd1, control::EMPTY);
        assert_eq!((pic.waiting(), read(&mut pic, 0xd0)), (0, b'o'));
        // read backwards from where it is told, and forwards from where it receives
        pic.write(0xdb, 2);
        assert_eq!((read(&mut pic, 0xc0), read(&mut pic, 0xc0)), (b'k', b'o'));
        pic.write(0xde, 1);
        assert_eq!((read(&mut pic, 0xc1), read(&mut pic, 0xc1)), (b'o', b'k'));
        // the Z80 writes in it too, and it goes round after 2900 bytes
        pic.write(0xd1, control::EMPTY);
        (0..=RING).for_each(|at| drop(pic.write(0xd7, at as u8)));
        assert_eq!(pic.waiting(), 1);
        assert_eq!(read(&mut pic, 0xd0), (RING % 256) as u8, "the last one, in the first cell");
    }

    #[test]
    fn the_eeprom_is_told_as_a_text_and_comes_back() {
        let mut pic = Pic::new();
        assert_eq!(pic.eeprom_text(), "");
        [3, 0, 201, 5, 0xff].iter().for_each(|&byte| drop(pic.write(0xd7, byte)));
        pic.write(0xd1, control::WRITE_EEPROM);
        pic.write(0xd2, 9);
        pic.write(0xd1, control::NO_AUTO_USB);
        let text = pic.eeprom_text();
        assert_eq!(text, "000:C905 3FE:C97F");
        let mut other = Pic::new();
        other.set_eeprom_text(&text).unwrap();
        assert_eq!((other.eeprom(), other.rom_number(), other.auto_usb()), (pic.eeprom(), 9, false));
        for wrong in ["3FF:0102", "C905", "0:XY", "FFFFFFFF:01"] {
            assert!(other.set_eeprom_text(wrong).is_err(), "{wrong}");
        }
        assert_eq!(other.eeprom_text(), text, "left as it was");
    }

    #[test]
    fn the_folder_and_the_names_share_an_index() {
        let mut pic = Pic::new();
        pic.write(0xd9, 1);
        b"/GAMES".iter().for_each(|&byte| drop(pic.write(0xd6, byte)));
        assert_eq!((pic.path(), read(&mut pic, 0xd6)), ("/GAMES".to_owned(), 7));
        pic.write(0xd9, 1);
        b"/A".iter().for_each(|&byte| drop(pic.write(0xd6, byte)));
        assert_eq!(pic.path(), "/GAMES/A", "after what is there");
        pic.write(0xd9, 1);
        assert_eq!((read(&mut pic, 0xd3), read(&mut pic, 0xd3)), (b'/', b'G'));
        // a cell cleared: the folder ends there
        pic.write(0xd9, 7);
        pic.write(0xda, 0);
        assert_eq!(pic.path(), "/GAMES");
        pic.write(0xd1, control::ROOT);
        assert_eq!(pic.path(), "");
        // the name of the disc image chosen
        pic.write(0xd9, 1);
        b"GAME.DSK\0".iter().for_each(|&byte| drop(pic.write(0xd5, byte)));
        assert_eq!((pic.name(), pic.image()), ("GAME.DSK".to_owned(), (1, "GAME.DSK".to_owned())));
        pic.write(0xd1, 0x47);
        pic.write(0xd9, 1);
        b"TWO.DSK\0".iter().for_each(|&byte| drop(pic.write(0xd5, byte)));
        assert_eq!((read(&mut pic, 0xd5), pic.image().1.as_str()), (2, "TWO.DSK"));
        // a file's name is not an image's
        pic.write(0xd9, 1);
        b"SAVED.BAS\0".iter().for_each(|&byte| drop(pic.write(0xdd, byte)));
        assert_eq!((pic.name().as_str(), pic.image().1.as_str()), ("SAVED.BAS", "TWO.DSK"));
        pic.write(0xd9, 1);
        assert_eq!((read(&mut pic, 0xd4), read(&mut pic, 0xd4)), (b'S', b'A'));
        pic.write(0xd1, control::FIRST_IMAGE);
        assert_eq!((pic.name().as_str(), pic.image().0), ("GAME.DSKS", 1), "the longer name shows after it");
        assert!(pic.next_image());
        assert_eq!((pic.image().0, pic.name().as_str()), (2, "TWO.DSK"));
        // the four bytes
        pic.write(0xd9, 1);
        [1, 2, 3, 4].iter().for_each(|&byte| drop(pic.write(0xd3, byte)));
        assert_eq!(read(&mut pic, 0xd6), 1);
        assert_eq!([0xda, 0xda, 0xdb, 0xdb].map(|port| read(&mut pic, port)), [1, 2, 3, 4]);
    }

    #[test]
    fn the_modes_are_turned_on_and_off_and_read() {
        let mut pic = Pic::new();
        let flags = |pic: &mut Pic| [0xde, 0xc7, 0xd9, 0xdf].map(|port| read(pic, port));
        assert_eq!(flags(&mut pic), [0, 0, 0, 0]);
        pic.write(0xd1, control::USB_TOGGLE);
        pic.write(0xd1, control::DIRECT_ON);
        assert_eq!(flags(&mut pic), [1, 1, 1, 0]);
        pic.write(0xd1, control::FDC_TOGGLE);
        assert_eq!(flags(&mut pic), [1, 1, 0, 1], "the FDC takes the place of the direct mode");
        pic.write(0xd1, control::DIRECT_ON);
        assert_eq!(flags(&mut pic), [1, 1, 1, 0]);
        // the USB mode and the direct mode outlast a reset, the FDC does not
        pic.write(0xd1, control::FDC_TOGGLE);
        pic.reset();
        assert_eq!(flags(&mut pic), [1, 1, 1, 0]);
        pic.write(0xd1, control::USB_OFF);
        pic.reset();
        assert_eq!(flags(&mut pic), [0, 0, 0, 0]);
        assert_eq!(pic.write(0xd1, control::RESET_ALL), Asked::ResetCpc);
        assert_eq!(pic.write(0xd1, control::RESET), Asked::Reset);
    }

    #[test]
    fn the_eeprom_keeps_the_rom_number_the_speed_and_the_choices() {
        let mut pic = Pic::new();
        assert_eq!((pic.rom_number(), pic.speed(), pic.amsdos()), (5, 1_065_600, true));
        assert!(pic.auto_usb() && pic.returns_to_root());
        assert!(pic.is_sound() && !Pic { speed: 9, ..pic.clone() }.is_sound() && !Pic { image: 0, ..pic.clone() }.is_sound());
        assert_eq!(read(&mut pic, 0xc6), 0x80);
        pic.write(0xd2, 0x46);
        assert_eq!((pic.rom_number(), read(&mut pic, 0xd8), pic.eeprom()[SETTINGS]), (6, 6, 0xc6));
        pic.write(0xd2, 7);
        assert_eq!(pic.rom_number(), 7, "until it starts again");
        pic.reset();
        assert_eq!(pic.rom_number(), 6);
        for (code, bps) in (10..).zip(SPEEDS) {
            pic.write(0xd1, code);
            assert_eq!((pic.speed(), read(&mut pic, 0xdd)), (bps, code));
        }
        for code in [control::PARADOS, control::NO_AUTO_USB, control::STAY_IN_FOLDER] {
            pic.write(0xd1, code);
        }
        assert_eq!((pic.amsdos(), pic.auto_usb(), pic.returns_to_root(), read(&mut pic, 0xc6)), (false, false, false, 0));
        // |WROM: a length, the bytes; |LROM reads them back
        pic.write(0xd1, control::EMPTY);
        [3, 0, b'a', b'b', b'c'].iter().for_each(|&byte| drop(pic.write(0xd7, byte)));
        pic.write(0xd1, control::WRITE_EEPROM);
        pic.write(0xd1, control::EEPROM_START);
        assert_eq!([0xd2; 4].map(|port| read(&mut pic, port)), [b'a', b'b', b'c', 0xff]);
        assert_eq!(pic.eeprom()[SETTINGS], 0x06, "out of its reach");
    }

    #[test]
    fn the_status_is_a_text_in_the_ring() {
        let mut pic = Pic::new();
        pic.write(0xd1, control::EMPTY);
        pic.write(0xd1, control::STATUS_TEXT);
        assert_eq!(
            text(&mut pic),
            "Serial Port Speed:1065600\r\nInterface Rom Number:5 (Rev.5)\r\nDirect Mode:OFF (Ret2Root Dir:Yes)\r\n\
             765 FDC Emulation:OFF\r\nUSB Device Enabled:OFF (Auto:Yes)\r\nDOS Emulation:AMSDOS\r\n"
        );
        pic.write(0xd9, 1);
        b"A.DSK\0".iter().for_each(|&byte| drop(pic.write(0xd5, byte)));
        pic.write(0xd1, control::EMPTY);
        pic.write(0xd1, control::IMAGES_TEXT);
        let images = text(&mut pic);
        assert!(images.starts_with("Image Slot 1:A.DSK\r\nImage Slot 2:Empty\r\n") && images.ends_with("Current Selected:1\r\n"));
    }

    #[test]
    fn it_answers_for_its_rom_and_for_rom_7_in_direct_mode() {
        let firmware = Firmware::embedded();
        let mut pic = Pic::new();
        for number in [0, 7, 6, 0x85] {
            pic.select_rom(number);
            assert!(!pic.answers_rom(), "{number}");
        }
        pic.select_rom(5);
        assert!(pic.answers_rom());
        assert_eq!(pic.read_rom(&firmware, 0), 1);
        pic.write(0xd1, control::DIRECT_ON);
        pic.select_rom(7);
        assert!(pic.answers_rom());
        assert_eq!(pic.read_rom(&firmware, 0xd30), 0xfd, "AMSDOS, patched");
        // back to its own ROM under the number 7, the window still open
        pic.write(0xd1, control::OWN_ROM);
        assert_eq!((pic.read_rom(&firmware, 0xd31), pic.rom.window()), (firmware.patch(0)[1], Some(0)));
        pic.write(0xd1, control::DIRECT_OFF);
        assert_eq!(pic.read_rom(&firmware, 0xa5), b'U');
        // the DOS ROM byte by byte, from its start once told
        pic.write(0xd1, control::DOS_START);
        assert_eq!([0xc4; 3].map(|port| read(&mut pic, port)), [1, 0, 5]);
        pic.write(0xd1, control::DOS_START);
        assert_eq!(read(&mut pic, 0xc5), firmware.dos(false)[0]);
        // |464: the DOS ROM whole, under the number the card is given
        pic.write(0xd1, control::DOS_ONLY);
        pic.write(0xd2, 7);
        pic.select_rom(7);
        assert!(pic.answers_rom());
        assert_eq!(pic.read_rom(&firmware, 0xd30), firmware.dos(false)[0xd30]);
    }
}
