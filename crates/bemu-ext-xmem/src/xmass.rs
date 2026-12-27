//! The X-MASS (ACME): an IDE disc, a "disk on module" of 512 MB, at the addresses of the SYMBiFACE
//! II's: &FD08 to &FD0F the disc's eight registers, &FD06 its second status register and, written,
//! its control. The CPC's bus has eight data lines for the disc's sixteen: the 512 bytes of a sector
//! go one at a time through the data register, in order.
//!
//! The disc is the only one on its cable, the master. It knows the commands a DOS gives (ATA-1):
//! its name, sectors read, written and checked, by their number or by cylinder, head and sector, one
//! or several, and those that only ask it to get ready. A command is done at once.
//!
//! Its sectors are a file of the host's, which grows as they are written: what is past its end reads
//! as zeros.

use std::any::Any;
use std::fs::File;
use std::io::{ErrorKind, Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};

use bemu_base::shortcut::Shortcuts;
use bemu_chips::expansion_port::{decode_state, encode_state};
use bemu_chips::expansion_port::{DeviceState, ExpansionDevice, ExpansionPort};

const SECTOR: usize = 512;
const HEADS: u32 = 16;
const SECTORS_A_TRACK: u32 = 63;
/// The card's own module: 1015 cylinders.
pub const MODULE_SECTORS: u32 = 1015 * HEADS * SECTORS_A_TRACK;
/// What 28 bits number.
const MOST_SECTORS: u64 = 0x0fff_ffff;
/// What it says it is: JarvisOS knows the card by it.
const MODEL: &str = "PQI IDE DiskOnModule";

/// Bits of the status register.
mod status {
    pub const READY: u8 = 0x40;
    pub const SEEK_DONE: u8 = 0x10;
    /// A byte is to be read or written.
    pub const DATA: u8 = 0x08;
    pub const ERROR: u8 = 0x01;
    pub const IDLE: u8 = READY | SEEK_DONE;
}

/// Bits of the error register.
mod error {
    pub const ABORTED: u8 = 0x04;
    pub const NOT_FOUND: u8 = 0x10;
    pub const BAD_SECTOR: u8 = 0x40;
}

/// What the data register is doing.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
enum Transfer {
    #[default]
    None,
    Identify,
    Read,
    Write,
}

/// The disc's registers and the sector it holds.
#[derive(Clone, Debug, serde::Serialize, serde::Deserialize)]
struct Registers {
    error: u8,
    count: u8,
    sector: u8,
    cylinder: u16,
    /// Bit 6: by number; bit 4: the slave; bits 3 to 0: the head.
    device: u8,
    status: u8,
    control: u8,
    /// The heads and the sectors a track the DOS counts by (it may say others).
    shape: (u32, u32),
    transfer: Transfer,
    buffer: Vec<u8>,
    position: usize,
    /// The byte a read under way gets.
    answer: Option<u8>,
}

impl Default for Registers {
    /// After a reset: all is well, and the signature of a disc (a CD drive has another).
    fn default() -> Self {
        Self {
            error: 1,
            count: 1,
            sector: 1,
            cylinder: 0,
            device: 0,
            status: status::IDLE,
            control: 0,
            shape: (HEADS, SECTORS_A_TRACK),
            transfer: Transfer::None,
            buffer: vec![0; SECTOR],
            position: 0,
            answer: None,
        }
    }
}

pub struct XMass {
    path: PathBuf,
    /// Its file, once there is one.
    file: Option<File>,
    sectors: u32,
    registers: Registers,
    /// The sectors written so far, and whether the machine runs again what it ran.
    writes: u64,
    replaying: bool,
    /// The file could not be read or written.
    error: Option<String>,
}

impl XMass {
    /// The card, its disc in `path`: 512 MB, or as long as the file if it is longer. The file is
    /// made when the first sector is written.
    pub fn open(path: &Path) -> Result<Self, String> {
        let error = |e: std::io::Error| format!("{}: {e}", path.display());
        let file = match File::options().read(true).write(true).open(path) {
            Ok(file) => Some(file),
            Err(e) if e.kind() == ErrorKind::NotFound => None,
            Err(e) => return Err(error(e)),
        };
        let length = file.as_ref().map_or(Ok(0), |file| file.metadata().map(|about| about.len())).map_err(error)?;
        let sectors = (length / SECTOR as u64).clamp(u64::from(MODULE_SECTORS), MOST_SECTORS) as u32;
        Ok(Self {
            path: path.to_owned(),
            file,
            sectors,
            registers: Registers::default(),
            writes: 0,
            replaying: false,
            error: None,
        })
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    pub fn sectors(&self) -> u32 {
        self.sectors
    }

    pub fn error(&self) -> Option<&str> {
        self.error.as_deref()
    }

    /// The master is spoken to, the only one there is.
    fn chosen(&self) -> bool {
        self.registers.device & 0x10 == 0
    }

    /// Register `register` (0-7) read.
    fn read(&mut self, register: u8) -> u8 {
        if !self.chosen() {
            return 0;
        }
        let r = &mut self.registers;
        match register {
            0 if matches!(r.transfer, Transfer::Identify | Transfer::Read) => {
                let byte = r.buffer[r.position];
                r.position += 1;
                if r.position == SECTOR {
                    self.sector_done();
                }
                byte
            }
            0 => 0,
            1 => r.error,
            2 => r.count,
            3 => r.sector,
            4 => r.cylinder as u8,
            5 => (r.cylinder >> 8) as u8,
            6 => r.device,
            _ => r.status,
        }
    }

    fn write(&mut self, register: u8, value: u8) {
        let chosen = self.chosen();
        let r = &mut self.registers;
        match register {
            0 if chosen && r.transfer == Transfer::Write => {
                r.buffer[r.position] = value;
                r.position += 1;
                if r.position == SECTOR {
                    self.sector_done();
                }
            }
            0 | 1 => {}
            2 => r.count = value,
            3 => r.sector = value,
            4 => r.cylinder = r.cylinder & 0xff00 | u16::from(value),
            5 => r.cylinder = r.cylinder & 0x00ff | u16::from(value) << 8,
            6 => r.device = value,
            _ if chosen => self.command(value),
            _ => {}
        }
    }

    /// The control register: bit 2 resets the disc as it rises.
    fn write_control(&mut self, value: u8) {
        if value & 4 != 0 && self.registers.control & 4 == 0 {
            self.registers = Registers::default();
        }
        self.registers.control = value;
    }

    fn command(&mut self, command: u8) {
        self.registers.error = 0;
        self.registers.status = status::IDLE;
        self.registers.transfer = Transfer::None;
        match command {
            // identify
            0xec => {
                self.registers.buffer = self.identity();
                self.start(Transfer::Identify);
            }
            // read, write (alone, with retries or not, or several at a time)
            0x20 | 0x21 | 0xc4 => self.load(),
            0x30 | 0x31 | 0xc5 => match self.address() {
                Some(_) => self.start(Transfer::Write),
                None => self.fail(error::NOT_FOUND),
            },
            // verify, seek
            0x40 | 0x41 | 0x70..=0x7f if self.address().is_none() => self.fail(error::NOT_FOUND),
            0x40 | 0x41 | 0x70..=0x7f => {}
            // the disc's own check: all is well
            0x90 => self.registers.error = 1,
            // the shape to count by
            0x91 if self.registers.count == 0 => self.fail(error::ABORTED),
            0x91 => {
                let r = &mut self.registers;
                r.shape = (u32::from(r.device & 0x0f) + 1, u32::from(r.count));
            }
            // recalibrate, sectors at a time, features, power, the cache written
            0x10..=0x1f | 0xc6 | 0xef | 0x94..=0x99 | 0xe0..=0xe7 => {}
            _ => self.fail(error::ABORTED),
        }
    }

    fn start(&mut self, transfer: Transfer) {
        self.registers.transfer = transfer;
        self.registers.position = 0;
        self.registers.status = status::IDLE | status::DATA;
    }

    fn fail(&mut self, error: u8) {
        self.registers.error = error;
        self.registers.status = status::IDLE | status::ERROR;
        self.registers.transfer = Transfer::None;
    }

    /// The number of the sector the registers say, if the disc has it.
    fn address(&self) -> Option<u32> {
        let r = &self.registers;
        let (head, cylinder, sector) = (u32::from(r.device & 0x0f), u32::from(r.cylinder), u32::from(r.sector));
        let number = if r.device & 0x40 != 0 {
            head << 24 | cylinder << 8 | sector
        } else {
            let (heads, sectors) = r.shape;
            if head >= heads || !(1..=sectors).contains(&sector) {
                return None;
            }
            (cylinder * heads + head) * sectors + sector - 1
        };
        (number < self.sectors).then_some(number)
    }

    /// The registers on the sector after.
    fn advance(&mut self) {
        let r = &mut self.registers;
        if r.device & 0x40 != 0 {
            let number = u32::from(r.device & 0x0f) << 24 | u32::from(r.cylinder) << 8 | u32::from(r.sector);
            let next = number.wrapping_add(1);
            r.sector = next as u8;
            r.cylinder = (next >> 8) as u16;
            r.device = r.device & 0xf0 | (next >> 24) as u8 & 0x0f;
            return;
        }
        let (heads, sectors) = r.shape;
        if u32::from(r.sector) < sectors {
            r.sector += 1;
            return;
        }
        r.sector = 1;
        let head = u32::from(r.device & 0x0f) + 1;
        r.device = r.device & 0xf0 | if head < heads { head as u8 } else { 0 };
        if head >= heads {
            r.cylinder = r.cylinder.wrapping_add(1);
        }
    }

    /// The sector of the registers in the buffer, to be read.
    fn load(&mut self) {
        let Some(number) = self.address() else {
            return self.fail(error::NOT_FOUND);
        };
        match self.read_sector(number) {
            Ok(sector) => {
                self.registers.buffer = sector;
                self.start(Transfer::Read);
            }
            Err(e) => {
                self.error = Some(format!("{}: {e}", self.path.display()));
                self.fail(error::BAD_SECTOR);
            }
        }
    }

    /// The last byte of a sector has gone through the data register.
    fn sector_done(&mut self) {
        let transfer = std::mem::take(&mut self.registers.transfer);
        self.registers.status = status::IDLE;
        if transfer == Transfer::Identify {
            return;
        }
        if transfer == Transfer::Write {
            let Some(number) = self.address() else {
                return self.fail(error::NOT_FOUND);
            };
            if let Err(e) = self.write_sector(number) {
                self.error = Some(format!("{}: {e}", self.path.display()));
                return self.fail(error::ABORTED);
            }
        }
        // (a count of 0 is 256)
        self.registers.count = self.registers.count.wrapping_sub(1);
        if self.registers.count == 0 {
            return;
        }
        self.advance();
        match transfer {
            Transfer::Read => self.load(),
            _ if self.address().is_none() => self.fail(error::NOT_FOUND),
            _ => self.start(Transfer::Write),
        }
    }

    fn read_sector(&mut self, number: u32) -> std::io::Result<Vec<u8>> {
        let mut sector = Vec::with_capacity(SECTOR);
        if let Some(file) = &mut self.file {
            file.seek(SeekFrom::Start(u64::from(number) * SECTOR as u64))?;
            file.take(SECTOR as u64).read_to_end(&mut sector)?;
        }
        sector.resize(SECTOR, 0);
        Ok(sector)
    }

    fn write_sector(&mut self, number: u32) -> std::io::Result<()> {
        // (what is run again is written already)
        if self.replaying {
            return Ok(());
        }
        self.writes += 1;
        let file = match &mut self.file {
            Some(file) => file,
            none => none.insert(File::options().read(true).write(true).create(true).truncate(false).open(&self.path)?),
        };
        file.seek(SeekFrom::Start(u64::from(number) * SECTOR as u64))?;
        file.write_all(&self.registers.buffer)
    }

    /// The 256 words of the disc's name and shape.
    fn identity(&self) -> Vec<u8> {
        let cylinders = (self.sectors / (HEADS * SECTORS_A_TRACK)).min(16_383);
        let (heads, sectors) = self.registers.shape;
        let by_shape = cylinders * HEADS * SECTORS_A_TRACK;
        let mut words = [0u16; 256];
        // a fixed disc
        words[0] = 0x0040;
        words[1] = cylinders as u16;
        words[3] = HEADS as u16;
        words[6] = SECTORS_A_TRACK as u16;
        // text: two characters a word, the first in the high byte
        let mut text = |from: usize, length: usize, text: &str| {
            let text = format!("{text:length$}");
            for (word, pair) in words[from..].iter_mut().zip(text.as_bytes().chunks(2)) {
                *word = u16::from_be_bytes([pair[0], pair[1]]);
            }
        };
        text(10, 20, "BEMU0001");
        text(23, 8, "1.0");
        text(27, 40, MODEL);
        // sectors by their number; the words 54 to 58 say the shape counted by
        words[49] = 0x0200;
        words[53] = 1;
        words[54] = (self.sectors / (heads * sectors)).min(16_383) as u16;
        words[55] = heads as u16;
        words[56] = sectors as u16;
        words[57] = by_shape as u16;
        words[58] = (by_shape >> 16) as u16;
        words[60] = self.sectors as u16;
        words[61] = (self.sectors >> 16) as u16;
        words.iter().flat_map(|word| word.to_le_bytes()).collect()
    }
}

impl DeviceState for XMass {
    fn state_code(&self) -> [u8; 4] {
        *b"XMAS"
    }

    fn save_state(&self) -> Vec<u8> {
        encode_state(&self.registers)
    }

    fn restore_state(&mut self, state: &[u8]) -> Result<(), String> {
        let registers: Registers = decode_state(state)?;
        let (heads, sectors) = registers.shape;
        if registers.buffer.len() != SECTOR || registers.position > SECTOR ||
            (registers.transfer != Transfer::None && registers.position == SECTOR) || heads == 0 || sectors == 0 {
            return Err("a damaged state of the X-MASS".to_owned());
        }
        self.registers = registers;
        Ok(())
    }

    fn host_writes(&self) -> u64 {
        self.writes
    }
}

impl ExpansionDevice for XMass {
    fn name(&self) -> &'static str {
        "X-MASS"
    }

    bemu_chips::device_state_hooks!();

    /// It only answers its ports (the byte of an IN let go).
    ///
    /// SHORTCUT: only at the precision of a NOP, never on the ticks.
    fn shortcut_rests(&self, _permit: Shortcuts, _upper_rom: bool) -> bool {
        self.registers.answer.is_none()
    }

    fn set_replaying(&mut self, replaying: bool) {
        self.replaying = replaying;
    }

    fn tick(&mut self, port: &mut ExpansionPort) {
        if let Some((address, value)) = port.io_write_started() {
            match address {
                0xfd06 => self.write_control(value),
                0xfd08..=0xfd0f => self.write((address & 7) as u8, value),
                _ => {}
            }
        }
        let Some(address) = port.io_read() else {
            self.registers.answer = None;
            return;
        };
        // the byte is taken as the read starts, and held until it ends
        if port.io_read_started() {
            self.registers.answer = match address {
                // (the status read without an effect)
                0xfd06 => Some(if self.chosen() { self.registers.status } else { 0 }),
                0xfd08..=0xfd0f => Some(self.read((address & 7) as u8)),
                _ => None,
            };
        }
        if let Some(byte) = self.registers.answer {
            port.drive_data(byte);
        }
    }

    fn reset(&mut self) {
        self.registers = Registers::default();
    }

    fn device_name(&self) -> &'static str {
        "the X-MASS"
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

    struct Disc(XMass, PathBuf);

    impl Disc {
        fn new(name: &str) -> Self {
            let path = std::env::temp_dir().join(format!("bemu_xmass_{name}_{}.img", std::process::id()));
            let _ = std::fs::remove_file(&path);
            Self(XMass::open(&path).unwrap(), path)
        }

        fn ask(&mut self, count: u8, number: u32, command: u8) {
            let [low, middle, high, top] = number.to_le_bytes();
            for (register, value) in [(2, count), (3, low), (4, middle), (5, high), (6, 0xe0 | top), (7, command)] {
                self.0.write(register, value);
            }
        }

        fn sector(&mut self) -> Vec<u8> {
            assert_eq!(self.0.read(7), 0x58);
            (0..SECTOR).map(|_| self.0.read(0)).collect()
        }

        fn fill(&mut self, byte: u8) {
            assert_eq!(self.0.read(7), 0x58);
            (0..SECTOR).for_each(|_| self.0.write(0, byte));
        }
    }

    impl Drop for Disc {
        fn drop(&mut self) {
            let _ = std::fs::remove_file(&self.1);
        }
    }

    #[test]
    fn it_says_what_it_is() {
        let mut disc = Disc::new("identify");
        disc.ask(1, 0, 0xec);
        let name = disc.sector();
        let word = |n: usize| u32::from(name[2 * n]) | u32::from(name[2 * n + 1]) << 8;
        assert_eq!((word(1), word(3), word(6)), (1015, 16, 63));
        assert_eq!(word(60) | word(61) << 16, MODULE_SECTORS);
        let text: String = name[54..94].chunks(2).flat_map(|p| [p[1] as char, p[0] as char]).collect();
        assert_eq!(text.trim(), MODEL);
        assert_eq!(disc.0.read(7), 0x50);
        assert!(!disc.1.exists(), "no file for that");
    }

    #[test]
    fn sectors_are_written_and_read_back() {
        let mut disc = Disc::new("sectors");
        disc.ask(1, 5, 0x20);
        assert_eq!(disc.sector(), [0; SECTOR], "nothing there yet");
        disc.ask(3, 0x1_00fe, 0x30);
        [1, 2, 3].into_iter().for_each(|byte| disc.fill(byte));
        assert_eq!(disc.0.read(7), 0x50);
        assert_eq!(std::fs::metadata(&disc.1).unwrap().len(), 0x1_0101 * 512);
        disc.ask(2, 0x1_00ff, 0xc4);
        assert_eq!((disc.sector()[511], disc.sector()[0]), (2, 3));
        assert_eq!(disc.0.read(7), 0x50);
        // the same by cylinder, head and sector: 65791 = (65 * 16 + 4) * 63 + 19
        for (register, value) in [(2, 1), (3, 20), (4, 65), (5, 0), (6, 0xa4), (7, 0x20)] {
            disc.0.write(register, value);
        }
        assert_eq!(disc.sector()[0], 2);
        assert_eq!(disc.0.host_writes(), 3);
        // run again, nothing is written
        disc.0.set_replaying(true);
        disc.ask(1, 0x1_00fe, 0x30);
        disc.fill(9);
        disc.ask(1, 0x1_00fe, 0x20);
        assert_eq!(disc.sector()[0], 1);
    }

    #[test]
    fn the_sectors_by_shape_go_from_a_track_to_the_next() {
        let mut disc = Disc::new("shape");
        // 2 heads of 3 sectors
        disc.0.write(2, 3);
        disc.0.write(6, 0xa1);
        disc.0.write(7, 0x91);
        for (register, value) in [(2, 6), (3, 2), (4, 0), (5, 0), (6, 0xa0), (7, 0x30)] {
            disc.0.write(register, value);
        }
        (1..=6).for_each(|byte| disc.fill(byte));
        assert_eq!((disc.0.read(3), disc.0.read(4), disc.0.read(6)), (1, 1, 0xa0));
        disc.ask(6, 1, 0x20);
        assert_eq!((0..6).map(|_| disc.sector()[0]).collect::<Vec<_>>(), [1, 2, 3, 4, 5, 6]);
    }

    #[test]
    fn what_it_has_not_is_an_error() {
        let mut disc = Disc::new("errors");
        for command in [0x20, 0x30, 0x40, 0x70] {
            disc.ask(1, MODULE_SECTORS, command);
            assert_eq!((disc.0.read(7), disc.0.read(1)), (0x51, error::NOT_FOUND), "{command:02x}");
        }
        disc.ask(1, 0, 0x08);
        assert_eq!((disc.0.read(7), disc.0.read(1)), (0x51, error::ABORTED));
        // the sector 0 of a track does not exist
        for (register, value) in [(3, 0), (6, 0xa0), (7, 0x20)] {
            disc.0.write(register, value);
        }
        assert_eq!(disc.0.read(7), 0x51);
        // the last sector, then the one after
        disc.ask(2, MODULE_SECTORS - 1, 0x20);
        disc.sector();
        assert_eq!(disc.0.read(7), 0x51);
        // the slave is not there
        disc.0.write(6, 0xf0);
        assert_eq!(disc.0.read(7), 0);
        disc.0.write_control(4);
        assert_eq!((disc.0.read(7), disc.0.read(1)), (0x50, 1));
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
    fn a_byte_is_read_once_an_in() {
        let path = std::env::temp_dir().join(format!("bemu_xmass_port_{}.img", std::process::id()));
        let mut port = ExpansionPort::default();
        port.plug(Box::new(XMass::open(&path).unwrap()));
        let out = |port: &mut ExpansionPort, address, data| {
            for _ in 0..12 {
                port.tick_with(CpcSide { address, data, iorq: false, wr: false, ..idle() });
            }
            port.tick_with(idle());
        };
        let input = |port: &mut ExpansionPort, address| {
            let mut byte = 0;
            for _ in 0..12 {
                port.tick_with(CpcSide { address, iorq: false, rd: false, data: 0xff, ..idle() });
                byte = port.data();
            }
            port.tick_with(idle());
            byte
        };
        out(&mut port, 0xfd0f, 0xec);
        assert_eq!((input(&mut port, 0xfd06), input(&mut port, 0xfd0f)), (0x58, 0x58));
        assert_eq!([0; 4].map(|_| input(&mut port, 0xfd08)), [0x40, 0, 0xf7, 0x03]);
        assert_eq!(input(&mut port, 0xfd10), 0xff, "not the card's");
        // its state, in the middle of a sector
        let state = port.device::<XMass>().unwrap().save_state();
        input(&mut port, 0xfd08);
        port.device_mut::<XMass>().unwrap().restore_state(&state).unwrap();
        for _ in 0..508 {
            input(&mut port, 0xfd08);
        }
        assert_eq!(input(&mut port, 0xfd0f), 0x50);
    }
}
