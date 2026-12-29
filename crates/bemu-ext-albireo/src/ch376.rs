//! The Albireo: a CH376 USB host controller on the expansion port (&FE80 data, &FE81 command
//! written, status read: bit 7 low while an interrupt is pending), its USB key a folder of the host's or a
//! FAT image file ([`bemu_media::volume`]).
//!
//! The CH376 does the file system itself (its "file mode": open, enumerate, read and write
//! bytes, create, erase, directory entries) or gives the raw sectors (DISK_READ/DISK_WRITE, 64
//! bytes at a time), as its datasheet describes. The sectors of a folder are read only.
//!
//! `BEMU_CH376_TRACE=1` prints the commands and their parameters as they come.
//!
//! The chip's other interface, its serial link, is [`crate::serial`].

use std::any::Any;
use std::collections::VecDeque;
use std::io::{self, SeekFrom};
use std::path::Path;

use bemu_base::shortcut::Shortcuts;
use bemu_chips::expansion_port::{ExpansionDevice, ExpansionPort};
use bemu_input::joystick_port::Pointer;
use crate::usb_mouse::UsbMouse;
use bemu_media::volume::{self, short_bytes, Volume};

const CMD_GET_IC_VER: u8 = 0x01;
const CMD_SET_BAUDRATE: u8 = 0x02;
const CMD_RESET_ALL: u8 = 0x05;
const CMD_CHECK_EXIST: u8 = 0x06;
const CMD_READ_VAR8: u8 = 0x0a;
const CMD_SET_RETRY: u8 = 0x0b;
const CMD_GET_FILE_SIZE: u8 = 0x0c;
const CMD_SET_USB_ADDR: u8 = 0x13;
const CMD_SET_USB_MODE: u8 = 0x15;
const CMD_GET_STATUS: u8 = 0x22;
const CMD_RD_USB_DATA0: u8 = 0x27;
const CMD_RD_USB_DATA: u8 = 0x28;
const CMD_WR_HOST_DATA: u8 = 0x2c;
const CMD_WR_REQ_DATA: u8 = 0x2d;
const CMD_WR_OFS_DATA: u8 = 0x2e;
const CMD_SET_FILE_NAME: u8 = 0x2f;
const CMD_DISK_CONNECT: u8 = 0x30;
const CMD_DISK_MOUNT: u8 = 0x31;
const CMD_FILE_OPEN: u8 = 0x32;
const CMD_FILE_ENUM_GO: u8 = 0x33;
const CMD_FILE_CREATE: u8 = 0x34;
const CMD_FILE_ERASE: u8 = 0x35;
const CMD_FILE_CLOSE: u8 = 0x36;
const CMD_DIR_INFO_READ: u8 = 0x37;
const CMD_DIR_INFO_SAVE: u8 = 0x38;
const CMD_BYTE_LOCATE: u8 = 0x39;
const CMD_BYTE_READ: u8 = 0x3a;
const CMD_BYTE_RD_GO: u8 = 0x3b;
const CMD_BYTE_WRITE: u8 = 0x3c;
const CMD_BYTE_WR_GO: u8 = 0x3d;
const CMD_DISK_CAPACITY: u8 = 0x3e;
const CMD_DISK_QUERY: u8 = 0x3f;
const CMD_DIR_CREATE: u8 = 0x40;
const CMD_SET_ADDRESS: u8 = 0x45;
const CMD_SET_CONFIG: u8 = 0x49;
const CMD_ISSUE_TKN_X: u8 = 0x4e;
const CMD_DISK_READ: u8 = 0x54;
const CMD_DISK_RD_GO: u8 = 0x55;
const CMD_DISK_WRITE: u8 = 0x56;
const CMD_DISK_WR_GO: u8 = 0x57;

pub(crate) const USB_INT_SUCCESS: u8 = 0x14;
pub(crate) const USB_INT_CONNECT: u8 = 0x15;
pub(crate) const USB_INT_DISK_READ: u8 = 0x1d;
pub(crate) const USB_INT_DISK_WRITE: u8 = 0x1e;
pub(crate) const USB_INT_DISK_ERR: u8 = 0x1f;
pub(crate) const ERR_OPEN_DIR: u8 = 0x41;
pub(crate) const ERR_MISS_FILE: u8 = 0x42;
pub(crate) const ERR_FOUND_NAME: u8 = 0x43;
pub(crate) const ERR_DISK_FULL: u8 = 0xb1;
/// The device had nothing to say, or knows no such request.
const USB_INT_NAK: u8 = 0x2a;
const USB_INT_STALL: u8 = 0x2e;
/// SET_RETRY's after a reset: a device with nothing to say is asked again.
const RETRY: u8 = 0x8f;
const CMD_RET_SUCCESS: u8 = 0x51;

/// The chip's own version (GET_IC_VER).
const IC_VERSION: u8 = 0x43;
/// What a file transfer gives at a time, and a sector transfer.
const CHUNK: usize = 64;
/// What the chip's buffer holds: the most a file transfer gives at a time ([`Ch376::whole_chunks`]).
const BUFFER: usize = 255;
const SECTOR: u64 = 512;

/// A transfer under way.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
enum Transfer {
    None,
    /// BYTE_READ: bytes left, the size of the chunk given.
    ByteRead {
        left: u32,
        chunk: u32,
    },
    /// BYTE_WRITE: bytes left.
    ByteWrite {
        left: u32,
    },
    /// DISK_READ/DISK_WRITE: the sector, sectors left, the offset in the sector.
    Disk {
        lba: u64,
        left: u32,
        offset: u64,
        write: bool,
    },
    /// The sectors given could not be written: said at the next step.
    Refused,
}

/// The file or directory open.
#[derive(Debug, Clone, Default, serde::Serialize, serde::Deserialize)]
struct OpenEntry {
    /// From the root, the names as on the volume.
    path: Vec<String>,
    directory: bool,
    position: u64,
}

/// The CH376.
#[derive(serde::Serialize, serde::Deserialize)]
pub struct Ch376 {
    /// The USB key plugged.
    /// The card or the disc it reads: media, kept as it is.
    #[serde(skip)]
    volume: Option<Box<dyn Volume>>,
    /// SET_USB_MODE's: the key answers in USB host mode (5-7), not as an SD card (3).
    mode: u8,
    command: u8,
    /// The parameters written since the command.
    input: Vec<u8>,
    output: VecDeque<u8>,
    /// The chip's data buffer (RD_USB_DATA0, WR_OFS_DATA, DIR_INFO_SAVE).
    buffer: Vec<u8>,
    /// What WR_REQ_DATA asked for and is being written.
    requested: usize,
    interrupt: Option<u8>,
    /// The last interrupt status (GET_STATUS).
    status: u8,
    file_name: String,
    /// The directory names are relative to.
    directory: Vec<String>,
    open: Option<OpenEntry>,
    /// FILE_OPEN with a wildcard: the entries matching, the next one.
    #[serde(with = "enumeration")]
    enumeration: Option<(Vec<[u8; 32]>, usize)>,
    transfer: Transfer,
    /// The changes made to the key's files (written, made, erased, renamed): a replay over one
    /// would do it again (see `DeviceState::host_writes`). Not in the state.
    #[serde(skip)]
    host_writes: u64,
    /// What was not written, for the user to know, and that it was said.
    #[serde(skip)]
    notice: Option<String>,
    #[serde(skip)]
    refused: bool,
    /// The mouse in the USB port, in place of a key.
    mouse: Option<UsbMouse>,
    /// The second byte of SET_RETRY: what to do when the device has nothing to say.
    retry: u8,
    /// A question to the device that waits for its answer.
    asked: bool,
    /// See [`Self::whole_chunks`]: how the chip is used, not a state.
    #[serde(skip)]
    whole: bool,
}

impl Ch376 {
    /// The chip with `volume` as its USB key (none: no key plugged).
    pub fn new(volume: Option<Box<dyn Volume>>) -> Self {
        let mut chip = Self {
            volume: None,
            mode: 0,
            command: 0,
            input: Vec::new(),
            output: VecDeque::new(),
            buffer: Vec::new(),
            requested: 0,
            interrupt: None,
            status: 0,
            file_name: String::new(),
            directory: Vec::new(),
            open: None,
            enumeration: None,
            transfer: Transfer::None,
            host_writes: 0,
            notice: None,
            refused: false,
            mouse: None,
            retry: RETRY,
            asked: false,
            whole: false,
        };
        chip.plug(volume);
        chip
    }

    /// Plug a USB key (or unplug it).
    pub fn plug(&mut self, volume: Option<Box<dyn Volume>>) {
        self.volume = volume;
        self.reset();
    }

    /// The state of `saved` in place of this one's. The key stays: it is the host's, and so is
    /// what was written on it since.
    pub fn restore_from(&mut self, mut saved: Ch376) {
        saved.volume = self.volume.take();
        (saved.host_writes, saved.whole) = (self.host_writes, self.whole);
        *self = saved;
    }

    /// A file of the key is open: what a replay reads or writes in it is no more what the run
    /// did.
    pub fn has_file_open(&self) -> bool {
        self.open.as_ref().is_some_and(|entry| !entry.directory)
    }

    /// The key plugged, for the card around the chip that reads it itself (the ULIfAC's disc
    /// images).
    pub fn volume_mut(&mut self) -> Option<&mut (dyn Volume + 'static)> {
        self.volume.as_deref_mut()
    }

    pub fn has_volume(&self) -> bool {
        self.volume.is_some()
    }

    /// The changes made to the key's files (see `DeviceState::host_writes`).
    pub fn host_writes(&self) -> u64 {
        self.host_writes
    }

    /// One more change, made around the chip.
    pub fn count_host_write(&mut self) {
        self.host_writes += 1;
    }

    /// What was not written, for the user to know, said once.
    pub fn take_notice(&mut self) -> Option<String> {
        self.notice.take()
    }

    pub fn reset(&mut self) {
        self.mode = 0;
        self.retry = RETRY;
        self.asked = false;
        self.command = 0;
        self.input.clear();
        self.output.clear();
        self.buffer.clear();
        self.requested = 0;
        self.interrupt = None;
        self.status = 0;
        self.file_name.clear();
        self.directory.clear();
        self.open = None;
        self.enumeration = None;
        self.transfer = Transfer::None;
    }

    /// A file transfer gives all that fits the chip's buffer at a time (255 bytes), not 64: a
    /// program that asks for 128 bytes and reads them in one go, as the ULIfAC's ROM, gets them.
    pub fn whole_chunks(&mut self, whole: bool) {
        self.whole = whole;
    }

    fn chunk(&self) -> usize {
        if self.whole {
            BUFFER
        } else {
            CHUNK
        }
    }

    /// Whether the command under way still takes bytes: its parameters, a name, the data asked
    /// for. (The serial link tells so a byte of the next command from one of this one.)
    pub(crate) fn expects_data(&self) -> bool {
        let got = self.input.len();
        match self.command {
            CMD_READ_VAR8 | CMD_CHECK_EXIST | CMD_GET_FILE_SIZE | CMD_SET_USB_MODE | CMD_SET_USB_ADDR
            | CMD_SET_ADDRESS | CMD_SET_CONFIG | CMD_FILE_CLOSE | CMD_DIR_INFO_READ => got < 1,
            CMD_SET_BAUDRATE | CMD_SET_RETRY | CMD_ISSUE_TKN_X | CMD_BYTE_READ | CMD_BYTE_WRITE => got < 2,
            CMD_BYTE_LOCATE => got < 4,
            CMD_DISK_READ | CMD_DISK_WRITE => got < 5,
            CMD_SET_FILE_NAME => self.input.last() != Some(&0) && got <= 14,
            CMD_WR_REQ_DATA => self.buffer.len() < self.requested,
            CMD_WR_HOST_DATA => got == 0 || got < 1 + usize::from(self.input[0]),
            CMD_WR_OFS_DATA => got < 2 || got < 2 + usize::from(self.input[1]),
            _ => false,
        }
    }

    /// What the chip has to give, taken: the answer of the command, then the status of the
    /// interrupt it raised. (A serial link sends both by itself.)
    pub(crate) fn take_answer(&mut self) -> Vec<u8> {
        let mut answer: Vec<u8> = self.output.drain(..).collect();
        answer.extend(self.interrupt.take());
        answer
    }

    /// The status port: bit 7 low while an interrupt is pending (INT#).
    pub fn read_status(&self) -> u8 {
        if self.interrupt.is_some() {
            0x00
        } else {
            0x80
        }
    }

    /// The data port.
    pub fn read_data(&mut self) -> u8 {
        let value = self.output.pop_front().unwrap_or(0);
        if self.command == CMD_GET_STATUS {
            self.interrupt = None;
        }
        value
    }

    /// A command written.
    pub fn write_command(&mut self, command: u8) {
        self.command = command;
        self.input.clear();
        self.output.clear();
        self.parameters_complete();
    }

    /// Whether what comes ends a file name with the first byte of the serial link's sync.
    pub(crate) fn name_ends_with(&self, byte: u8) -> bool {
        self.command == CMD_SET_FILE_NAME && self.expects_data() && self.input.last() == Some(&byte)
    }

    /// The command under way is forgotten.
    pub(crate) fn abandon_command(&mut self) {
        self.command = 0;
        self.input.clear();
    }

    /// A data byte written.
    pub fn write_data(&mut self, value: u8) {
        self.input.push(value);
        self.parameters_complete();
    }

    fn raise(&mut self, status: u8) {
        self.status = status;
        self.interrupt = Some(status);
    }

    fn give(&mut self, bytes: &[u8]) {
        self.output.extend(bytes.iter().copied());
    }

    /// Run the command once its parameters are in.
    fn parameters_complete(&mut self) {
        let input = self.input.clone();
        if std::env::var_os("BEMU_CH376_TRACE").is_some() {
            eprintln!(
                "CH376 {:02X} {:02X?} name={:?} int={:?}",
                self.command, input, self.file_name, self.interrupt
            );
        }
        let needs = |n: usize| input.len() == n;
        match self.command {
            CMD_GET_IC_VER if needs(0) => self.give(&[IC_VERSION]),
            CMD_RESET_ALL if needs(0) => self.reset(),
            // (the speed of its serial link: the answer comes at the new one)
            CMD_SET_BAUDRATE if needs(2) => self.give(&[CMD_RET_SUCCESS]),
            CMD_READ_VAR8 if needs(1) => self.give(&[0]),
            CMD_CHECK_EXIST if needs(1) => self.give(&[!input[0]]),
            // (it writes a variable of the chip: &25 is this one, &17 the speed of the USB)
            CMD_SET_RETRY if needs(2) => {
                if input[0] == 0x25 {
                    self.retry = input[1];
                }
            }
            CMD_GET_FILE_SIZE if needs(1) => {
                let size = self.open_size().unwrap_or(0) as u32;
                self.give(&size.to_le_bytes());
            }
            CMD_SET_USB_MODE if needs(1) => {
                self.mode = input[0];
                self.give(&[CMD_RET_SUCCESS]);
                self.asked = false;
                if matches!(input[0], 6 | 7) && self.device_in_port() {
                    self.raise(USB_INT_CONNECT);
                }
            }
            CMD_GET_STATUS if needs(0) => self.give(&[self.status]),
            CMD_RD_USB_DATA0 | CMD_RD_USB_DATA if needs(0) => {
                let buffer = std::mem::take(&mut self.buffer);
                self.give(&[buffer.len() as u8]);
                self.give(&buffer);
            }
            CMD_WR_REQ_DATA if needs(0) => {
                self.requested = self.request_size();
                self.give(&[self.requested as u8]);
                self.buffer.clear();
            }
            CMD_WR_REQ_DATA => {
                // the bytes asked for
                self.buffer.push(*input.last().unwrap());
                if self.buffer.len() == self.requested {
                    self.store_written();
                    self.requested = 0;
                }
            }
            CMD_WR_HOST_DATA if !input.is_empty() && input.len() == 1 + usize::from(input[0]) => {
                self.buffer = input[1..].to_vec();
                self.store_written();
            }
            CMD_WR_OFS_DATA if input.len() >= 2 && input.len() == 2 + usize::from(input[1]) => {
                let offset = usize::from(input[0]);
                if self.buffer.len() < offset + input.len() - 2 {
                    self.buffer.resize(offset + input.len() - 2, 0);
                }
                self.buffer[offset..offset + input.len() - 2].copy_from_slice(&input[2..]);
            }
            CMD_SET_FILE_NAME if input.last() == Some(&0) || input.len() > 14 => {
                let end = input.iter().position(|&b| b == 0).unwrap_or(input.len());
                // 8.3 names may come padded, as a directory entry holds them ("NAME    .EXT")
                self.file_name = String::from_utf8_lossy(&input[..end]).replace(' ', "");
            }
            CMD_DISK_CONNECT | CMD_DISK_MOUNT if needs(0) => {
                let usb = matches!(self.mode, 3 | 5..=7); // 3: the SD card slot of the board (UniDOS's "SD:" device)
                let command = self.command;
                let mounted = usb
                    && self.volume.as_mut().is_some_and(|volume| {
                        command == CMD_DISK_CONNECT || volume.query().is_ok()
                    });
                if mounted {
                    if self.command == CMD_DISK_MOUNT {
                        // a disc just mounted: at its root, nothing open
                        self.directory.clear();
                        self.open = None;
                        self.enumeration = None;
                        self.transfer = Transfer::None;
                        // (the host may have changed the folder)
                        if let Some(Err(e)) = self.volume.as_mut().map(|volume| volume.refresh()) {
                            eprintln!("the Albireo's key: {e}");
                        }
                        // the key's INQUIRY data
                        let mut inquiry = vec![0, 0x80, 2, 2, 31, 0, 0, 0];
                        inquiry.extend_from_slice(b"bemu    USB key         1.00");
                        self.buffer = inquiry;
                    }
                    self.raise(USB_INT_SUCCESS);
                } else {
                    self.raise(USB_INT_DISK_ERR);
                }
            }
            // a program sets the USB device up itself, then talks to it: SymbOS, for a mouse. A key is
            // not one: it knows none of its requests, and has no move to say.
            CMD_SET_USB_ADDR if needs(1) => {}
            CMD_SET_ADDRESS | CMD_SET_CONFIG if needs(1) => {
                self.raise(if self.device_in_port() { USB_INT_SUCCESS } else { USB_INT_DISK_ERR });
            }
            CMD_ISSUE_TKN_X if needs(2) => {
                const IN: u8 = 0x09;
                if input[1] & 0x0f == IN {
                    self.asked = true;
                    self.answer();
                } else {
                    self.raise(if self.mouse.is_some() { USB_INT_SUCCESS } else { USB_INT_STALL });
                }
            }
            CMD_FILE_OPEN if needs(0) => self.file_open(),
            CMD_FILE_ENUM_GO if needs(0) => self.next_entry(),
            CMD_FILE_CREATE if needs(0) => self.file_create(),
            CMD_FILE_ERASE if needs(0) => self.file_erase(),
            CMD_FILE_CLOSE if needs(1) => {
                self.open = None;
                self.transfer = Transfer::None;
                self.raise(USB_INT_SUCCESS);
            }
            CMD_DIR_INFO_READ if needs(1) => match self.open_entry_info() {
                Some(entry) => {
                    self.buffer = entry.to_vec();
                    self.raise(USB_INT_SUCCESS);
                }
                None => self.raise(ERR_MISS_FILE),
            },
            CMD_DIR_INFO_SAVE if needs(0) => self.dir_info_save(),
            CMD_BYTE_LOCATE if needs(4) => {
                let offset = u32::from_le_bytes([input[0], input[1], input[2], input[3]]);
                let size = self.open_size();
                match (&mut self.open, size) {
                    (Some(open), Some(size)) if !open.directory => {
                        open.position = if offset == u32::MAX {
                            size
                        } else {
                            u64::from(offset).min(size)
                        };
                        self.raise(USB_INT_SUCCESS);
                    }
                    _ => self.raise(ERR_MISS_FILE),
                }
            }
            CMD_BYTE_READ if needs(2) => {
                self.transfer = Transfer::ByteRead {
                    left: u16::from_le_bytes([input[0], input[1]]).into(),
                    chunk: 0,
                };
                self.byte_read_chunk();
            }
            CMD_BYTE_RD_GO if needs(0) => self.byte_read_chunk(),
            CMD_BYTE_WRITE if needs(2) => {
                let left = u16::from_le_bytes([input[0], input[1]]).into();
                self.transfer = Transfer::ByteWrite { left };
                self.raise(if left == 0 {
                    USB_INT_SUCCESS
                } else {
                    USB_INT_DISK_WRITE
                });
            }
            CMD_BYTE_WR_GO if needs(0) => match self.transfer {
                Transfer::ByteWrite { left } if left > 0 => self.raise(USB_INT_DISK_WRITE),
                _ => {
                    self.transfer = Transfer::None;
                    self.raise(USB_INT_SUCCESS);
                }
            },
            CMD_DISK_CAPACITY if needs(0) => {
                match self.volume.as_mut().map(|volume| volume.capacity()) {
                    Some(sectors) => {
                        self.buffer = (sectors as u32).to_le_bytes().to_vec();
                        self.raise(USB_INT_SUCCESS);
                    }
                    None => self.raise(USB_INT_DISK_ERR),
                }
            }
            CMD_DISK_QUERY if needs(0) => match self.volume.as_mut().map(|volume| volume.query()) {
                Some(Ok((total, free, kind))) => {
                    let mut query = total.to_le_bytes().to_vec();
                    query.extend_from_slice(&free.to_le_bytes());
                    query.push(kind);
                    self.buffer = query;
                    self.raise(USB_INT_SUCCESS);
                }
                _ => self.raise(USB_INT_DISK_ERR),
            },
            CMD_DIR_CREATE if needs(0) => self.dir_create(),
            CMD_DISK_READ | CMD_DISK_WRITE if needs(5) => {
                let lba = u32::from_le_bytes([input[0], input[1], input[2], input[3]]);
                let write = self.command == CMD_DISK_WRITE;
                self.transfer = Transfer::Disk {
                    lba: lba.into(),
                    left: input[4].into(),
                    offset: 0,
                    write,
                };
                self.disk_step(false);
            }
            CMD_DISK_RD_GO | CMD_DISK_WR_GO if needs(0) => self.disk_step(true),
            _ => {}
        }
    }

    /// Something is in the USB port.
    fn device_in_port(&self) -> bool {
        self.mouse.is_some() || self.volume.is_some()
    }

    /// The device's answer to the question asked. When it has nothing to say, the chip asks again
    /// by itself (bit 7 of SET_RETRY's second byte; for ever here, 3 seconds at most in one of its two
    /// ways), or says so.
    fn answer(&mut self) {
        if !self.asked {
            return;
        }
        match self.mouse.as_mut().and_then(UsbMouse::report) {
            Some(report) => {
                self.buffer = report.to_vec();
                self.raise(USB_INT_SUCCESS);
            }
            None if self.retry & 0x80 == 0 => self.raise(USB_INT_NAK),
            None => return,
        }
        self.asked = false;
    }

    /// The host's mouse moved, or its buttons.
    pub(crate) fn pointer(&mut self, pointer: &Pointer) {
        if let Some(mouse) = &mut self.mouse {
            mouse.update(pointer);
            self.answer();
        }
    }

    fn volume(&mut self) -> io::Result<&mut Box<dyn Volume>> {
        self.volume
            .as_mut()
            .ok_or_else(|| io::Error::new(io::ErrorKind::NotFound, "no USB key"))
    }

    /// `name` (CH376: `/` from the root, else from the directory open) as a path.
    fn resolve(&self, name: &str) -> Vec<String> {
        let mut path = if name.starts_with('/') || name.starts_with('\\') {
            Vec::new()
        } else {
            self.directory.clone()
        };
        for part in name.split(['/', '\\']).filter(|part| !part.is_empty()) {
            match part {
                "." => {}
                ".." => {
                    path.pop();
                }
                // an 8.3 name with no extension ends with its dot (UniDOS opens folders so)
                part => path.push(part.strip_suffix('.').unwrap_or(part).to_owned()),
            }
        }
        path
    }

    /// What `path` is: a directory, a file and its size, or nothing.
    fn lookup(&mut self, path: &[String]) -> Option<(bool, u64)> {
        if path.is_empty() {
            return self.volume.is_some().then_some((true, 0));
        }
        self.volume.as_mut()?.lookup(path)
    }

    fn file_open(&mut self) {
        self.transfer = Transfer::None;
        let name = self.file_name.clone();
        if name.contains(['*', '?']) {
            let (directory, pattern) = match name.rsplit_once(['/', '\\']) {
                Some((directory, pattern)) => (
                    self.resolve(if directory.is_empty() { "/" } else { directory }),
                    pattern.to_owned(),
                ),
                None => (self.directory.clone(), name.clone()),
            };
            let entries = self.entries(&directory).unwrap_or_default();
            let matching = entries
                .into_iter()
                .filter(|entry| wildcard(&pattern, &entry_name(entry)))
                .collect();
            self.enumeration = Some((matching, 0));
            self.next_entry();
            return;
        }
        let path = self.resolve(&name);
        match self.lookup(&path) {
            Some((true, _)) => {
                self.directory = path.clone();
                self.open = Some(OpenEntry {
                    path,
                    directory: true,
                    position: 0,
                });
                self.raise(ERR_OPEN_DIR);
            }
            Some((false, _)) => {
                self.open = Some(OpenEntry {
                    path,
                    directory: false,
                    position: 0,
                });
                self.raise(USB_INT_SUCCESS);
            }
            None => {
                self.open = None;
                self.raise(ERR_MISS_FILE);
            }
        }
    }

    /// The next entry of an enumeration: its directory entry in the buffer.
    fn next_entry(&mut self) {
        match &mut self.enumeration {
            Some((entries, next)) if *next < entries.len() => {
                self.buffer = entries[*next].to_vec();
                *next += 1;
                self.raise(USB_INT_DISK_READ);
            }
            _ => {
                self.enumeration = None;
                self.raise(ERR_MISS_FILE);
            }
        }
    }

    /// The directory entries of `path`, as the CH376 gives them (32 bytes, FAT's).
    fn entries(&mut self, path: &[String]) -> io::Result<Vec<[u8; 32]>> {
        self.volume()?.entries(path)
    }

    fn open_size(&mut self) -> Option<u64> {
        let open = self.open.clone()?;
        self.lookup(&open.path).map(|(_, size)| size)
    }

    /// The directory entry of the file open.
    fn open_entry_info(&mut self) -> Option<[u8; 32]> {
        let open = self.open.clone()?;
        let (parent, name) = open
            .path
            .split_last()
            .map(|(name, parent)| (parent.to_vec(), name.clone()))?;
        self.entries(&parent)
            .ok()?
            .into_iter()
            .find(|entry| {
                entry_name(entry).eq_ignore_ascii_case(&name)
                    || entry_name(entry)
                        .trim_end_matches('.')
                        .eq_ignore_ascii_case(&name)
            })
            .or_else(|| {
                // a long name: the volume's own lookup
                self.lookup(&open.path).map(|(directory, size)| {
                    let mut entry = [0u8; 32];
                    entry[..11].copy_from_slice(&short_bytes(&name));
                    entry[11] = if directory { 0x10 } else { 0x20 };
                    entry[28..32].copy_from_slice(&(size as u32).to_le_bytes());
                    entry
                })
            })
    }

    /// DIR_INFO_SAVE: the entry in the buffer written back; here, a new name renames the file.
    fn dir_info_save(&mut self) {
        let (Some(open), Some(current)) = (self.open.clone(), self.open_entry_info()) else {
            return self.raise(ERR_MISS_FILE);
        };
        if self.buffer.len() >= 11 && self.buffer[..11] != current[..11] {
            let mut new_name = [0u8; 32];
            new_name[..11].copy_from_slice(&self.buffer[..11]);
            let new_name = entry_name(&new_name);
            let mut to = open.path.clone();
            *to.last_mut().unwrap() = new_name.clone();
            self.host_writes += 1;
            let renamed = self
                .volume()
                .and_then(|volume| volume.rename(&open.path, &to));
            if renamed.is_err() {
                return self.raise(USB_INT_DISK_ERR);
            }
            let mut path = open.path.clone();
            *path.last_mut().unwrap() = new_name;
            self.open = Some(OpenEntry { path, ..open });
        }
        self.raise(USB_INT_SUCCESS);
    }

    fn file_create(&mut self) {
        let path = self.resolve(&self.file_name.clone());
        self.host_writes += 1;
        let created = self.volume().and_then(|volume| volume.create(&path));
        match created {
            Ok(()) => {
                self.open = Some(OpenEntry {
                    path,
                    directory: false,
                    position: 0,
                });
                self.raise(USB_INT_SUCCESS);
            }
            Err(_) => self.raise(ERR_DISK_FULL),
        }
    }

    fn dir_create(&mut self) {
        let path = self.resolve(&self.file_name.clone());
        if let Some((directory, _)) = self.lookup(&path) {
            if !directory {
                return self.raise(ERR_FOUND_NAME);
            }
        } else {
            self.host_writes += 1;
            if self
                .volume()
                .and_then(|volume| volume.create_dir(&path))
                .is_err()
            {
                return self.raise(ERR_DISK_FULL);
            }
        }
        self.directory = path.clone();
        self.open = Some(OpenEntry {
            path,
            directory: true,
            position: 0,
        });
        self.raise(USB_INT_SUCCESS);
    }

    fn file_erase(&mut self) {
        // the file open (closed first by the driver), or the name given
        let path = match &self.open {
            Some(open) => open.path.clone(),
            None => self.resolve(&self.file_name.clone()),
        };
        self.host_writes += 1;
        match self.volume().and_then(|volume| volume.remove(&path)) {
            Ok(()) => {
                self.open = None;
                self.raise(USB_INT_SUCCESS);
            }
            Err(_) => self.raise(ERR_MISS_FILE),
        }
    }

    /// BYTE_READ/BYTE_RD_GO: the next chunk of the file, or the end.
    fn byte_read_chunk(&mut self) {
        let Transfer::ByteRead { left, chunk } = self.transfer else {
            return self.raise(USB_INT_SUCCESS);
        };
        let left = left - chunk.min(left);
        let Some(open) = self.open.clone().filter(|open| !open.directory) else {
            self.transfer = Transfer::None;
            return self.raise(USB_INT_SUCCESS);
        };
        let size = self.open_size().unwrap_or(0);
        let count = u64::from(left)
            .min(self.chunk() as u64)
            .min(size.saturating_sub(open.position));
        if count == 0 {
            self.transfer = Transfer::None;
            return self.raise(USB_INT_SUCCESS);
        }
        let data = self
            .volume()
            .and_then(|volume| volume.read(&open.path, open.position, count as usize));
        match data {
            Ok(data) => {
                if let Some(open) = &mut self.open {
                    open.position += data.len() as u64;
                }
                self.transfer = Transfer::ByteRead {
                    left,
                    chunk: data.len() as u32,
                };
                self.buffer = data;
                self.raise(USB_INT_DISK_READ);
            }
            Err(_) => {
                self.transfer = Transfer::None;
                self.raise(USB_INT_DISK_ERR);
            }
        }
    }

    /// How many bytes WR_REQ_DATA asks for.
    fn request_size(&self) -> usize {
        match self.transfer {
            Transfer::ByteWrite { left } => (left as usize).min(self.chunk()),
            Transfer::Disk { write: true, .. } => CHUNK,
            _ => 0,
        }
    }

    /// The bytes the CPU wrote (WR_REQ_DATA, WR_HOST_DATA): to the file, or to the sector.
    fn store_written(&mut self) {
        let data = std::mem::take(&mut self.buffer);
        self.host_writes += 1;
        match self.transfer {
            Transfer::ByteWrite { left } => {
                let Some(open) = self.open.clone() else {
                    return;
                };
                let written = self
                    .volume()
                    .and_then(|volume| volume.write(&open.path, open.position, &data));
                if written.is_ok() {
                    if let Some(open) = &mut self.open {
                        open.position += data.len() as u64;
                    }
                    self.transfer = Transfer::ByteWrite {
                        left: left.saturating_sub(data.len() as u32),
                    };
                }
            }
            Transfer::Disk {
                lba,
                offset,
                write: true,
                ..
            } => {
                let written = self.volume.as_mut().map_or(Ok(()), |volume| {
                    let storage = volume.sectors();
                    storage.seek(SeekFrom::Start(lba * SECTOR + offset))?;
                    storage.write_all(&data)
                });
                if let Err(e) = written {
                    // (the program tries again, maybe: said once)
                    if !std::mem::replace(&mut self.refused, true) {
                        self.notice = Some(format!("the Albireo: {e}"));
                    }
                    self.transfer = Transfer::Refused;
                }
                if let Transfer::Disk { offset, .. } = &mut self.transfer {
                    *offset += data.len() as u64;
                }
            }
            _ => {}
        }
    }

    /// DISK_READ/DISK_WRITE and their GOs: the next 64 bytes, the next sector, or the end.
    fn disk_step(&mut self, go: bool) {
        if matches!(self.transfer, Transfer::Refused) {
            self.transfer = Transfer::None;
            return self.raise(USB_INT_DISK_ERR);
        }
        let Transfer::Disk {
            mut lba,
            mut left,
            mut offset,
            write,
        } = self.transfer
        else {
            return self.raise(USB_INT_SUCCESS);
        };
        if go && !write {
            offset += CHUNK as u64;
        }
        if offset >= SECTOR {
            offset = 0;
            lba += 1;
            left = left.saturating_sub(1);
        }
        if left == 0 {
            self.transfer = Transfer::None;
            if let Some(storage) = self.volume.as_mut().map(|volume| volume.sectors()) {
                let _ = storage.flush();
            }
            return self.raise(USB_INT_SUCCESS);
        }
        self.transfer = Transfer::Disk {
            lba,
            left,
            offset,
            write,
        };
        if write {
            return self.raise(USB_INT_DISK_WRITE);
        }
        let mut data = vec![0u8; CHUNK];
        let read = self
            .volume
            .as_mut()
            .map(|volume| volume.sectors())
            .is_some_and(|storage| {
                storage.seek(SeekFrom::Start(lba * SECTOR + offset)).is_ok()
                    && storage.read_exact(&mut data).is_ok()
            });
        if read {
            self.buffer = data;
            self.raise(USB_INT_DISK_READ);
        } else {
            self.transfer = Transfer::None;
            self.raise(USB_INT_DISK_ERR);
        }
    }
}

/// The name of a directory entry, "NAME.EXT" ("NAME" without extension).
fn entry_name(entry: &[u8; 32]) -> String {
    let base = String::from_utf8_lossy(&entry[..8]).trim_end().to_owned();
    let extension = String::from_utf8_lossy(&entry[8..11]).trim_end().to_owned();
    if extension.is_empty() {
        base
    } else {
        format!("{base}.{extension}")
    }
}

/// `*` and `?`, ignoring case; `*` alone matches all.
fn wildcard(pattern: &str, name: &str) -> bool {
    fn matches(pattern: &[u8], name: &[u8]) -> bool {
        match (pattern.first(), name.first()) {
            (None, None) => true,
            (Some(b'*'), _) => {
                matches(&pattern[1..], name) || (!name.is_empty() && matches(pattern, &name[1..]))
            }
            (Some(b'?'), Some(_)) => matches(&pattern[1..], &name[1..]),
            (Some(p), Some(n)) => p.eq_ignore_ascii_case(n) && matches(&pattern[1..], &name[1..]),
            _ => false,
        }
    }
    matches(pattern.as_bytes(), name.as_bytes())
        || (pattern.ends_with(".*")
            && matches(&pattern.as_bytes()[..pattern.len() - 2], name.as_bytes()))
}

/// The Albireo: its CH376 at &FE80 (data) and &FE81 (command, status). A second board goes beside it
/// at &FE40, by its solder jumpers: a chip has a mouse or a key, both need two.
#[derive(serde::Serialize, serde::Deserialize)]
pub struct Albireo {
    pub ch376: Ch376,
    second: Option<Ch376>,
    /// The data byte read by the IN under way.
    read_latch: u8,
}

impl Albireo {
    pub fn new(volume: Option<Box<dyn Volume>>) -> Self {
        Self {
            ch376: Ch376::new(volume),
            second: None,
            read_latch: 0,
        }
    }

    fn chips(&self) -> impl Iterator<Item = &Ch376> {
        std::iter::once(&self.ch376).chain(&self.second)
    }

    fn chips_mut(&mut self) -> impl Iterator<Item = &mut Ch376> {
        std::iter::once(&mut self.ch376).chain(&mut self.second)
    }

    /// A USB mouse put in the board at &FE80, where SymbOS looks for one, or taken out. The key or
    /// the card, if there is one, is then on a second board.
    pub fn plug_mouse(&mut self, plugged: bool) {
        if plugged == self.has_mouse() {
            return;
        }
        let volume = self.chips_mut().find_map(|chip| chip.volume.take());
        self.ch376.mouse = plugged.then(UsbMouse::default);
        self.second = None;
        if plugged {
            self.ch376.plug(None);
            self.second = volume.map(|volume| Ch376::new(Some(volume)));
        } else {
            self.ch376.plug(volume);
        }
    }

    pub fn has_mouse(&self) -> bool {
        self.ch376.mouse.is_some()
    }

    /// A folder or an image is in one of the boards.
    pub fn has_volume(&self) -> bool {
        self.chips().any(|chip| chip.volume.is_some())
    }

    /// The key taken out; the board at &FE80 stays.
    pub fn eject(&mut self) {
        self.second = None;
        self.ch376.plug(None);
    }

    /// The board with `path` as its USB key: a folder of the host, or a FAT image file.
    pub fn open(path: &Path) -> Result<Self, String> {
        let volume = volume::open(path, volume::FolderWrites::Refused)?;
        Ok(Self::new(Some(volume)))
    }

    /// The board with a FAT image given as bytes as its USB key (a page's upload): what the CPC
    /// writes stays in memory.
    pub fn with_image(image: Vec<u8>) -> Self {
        Self::new(Some(volume::from_image(image)))
    }
}

/// serde for the directory entries listed: 32 bytes each.
mod enumeration {
    use serde::{Deserialize, Deserializer, Serialize, Serializer};

    type Entries = Option<(Vec<[u8; 32]>, usize)>;

    pub fn serialize<S: Serializer>(entries: &Entries, s: S) -> Result<S::Ok, S::Error> {
        entries
            .as_ref()
            .map(|(list, at)| (list.iter().map(|e| e.to_vec()).collect::<Vec<_>>(), *at))
            .serialize(s)
    }

    pub fn deserialize<'de, D: Deserializer<'de>>(d: D) -> Result<Entries, D::Error> {
        let entries: Option<(Vec<Vec<u8>>, usize)> = Deserialize::deserialize(d)?;
        entries
            .map(|(list, at)| {
                let list = list
                    .into_iter()
                    .map(|e| <[u8; 32]>::try_from(e).map_err(|_| serde::de::Error::custom("an entry")))
                    .collect::<Result<Vec<_>, _>>()?;
                Ok((list, at))
            })
            .transpose()
    }
}

impl bemu_chips::expansion_port::DeviceState for Albireo {
    fn state_code(&self) -> [u8; 4] {
        *b"ALBI"
    }

    fn save_state(&self) -> Vec<u8> {
        bemu_chips::expansion_port::encode_state(self)
    }

    /// The card (or the disc) stays: what was written on it since is not taken back.
    fn restore_state(&mut self, state: &[u8]) -> Result<(), String> {
        let mut saved: Albireo = bemu_chips::expansion_port::decode_state(state)?;
        // (what is plugged is the host's: the boards, the mouse, the key)
        saved.second = self.second.is_some().then(|| saved.second.unwrap_or_else(|| Ch376::new(None)));
        for (saved, own) in saved.chips_mut().zip(self.chips_mut()) {
            saved.volume = own.volume.take();
            saved.host_writes = own.host_writes;
            saved.mouse = own.mouse.take().map(|own| saved.mouse.take().unwrap_or(own));
        }
        *self = saved;
        Ok(())
    }

    /// The key is the host's: what a replay reads or writes in a file open on it is no more what
    /// the run did, as the run wrote on it.
    fn replayable(&self) -> Result<(), String> {
        let open = |chip: &Ch376| chip.open.as_ref().is_some_and(|entry| !entry.directory);
        match self.chips().any(open) {
            true => Err("the Albireo has a file open on its key".to_owned()),
            false => Ok(()),
        }
    }

    fn host_writes(&self) -> u64 {
        self.chips().map(|chip| chip.host_writes).sum()
    }
}

impl Albireo {
    /// The chip `address` is of, and whether it is its command port.
    fn at(&mut self, address: u16) -> Option<(&mut Ch376, bool)> {
        let chip = match address & !1 {
            0xfe80 => &mut self.ch376,
            0xfe40 => self.second.as_mut()?,
            _ => return None,
        };
        Some((chip, address & 1 != 0))
    }
}

impl ExpansionDevice for Albireo {
    fn name(&self) -> &'static str {
        "Albireo"
    }

    bemu_chips::device_state_hooks!();

    /// It only answers its ports.
    ///
    /// SHORTCUT: only at the precision of a NOP, never on the ticks.
    fn shortcut_rests(&self, _permit: Shortcuts, _upper_rom: bool) -> bool {
        true
    }

    fn tick(&mut self, port: &mut ExpansionPort) {
        if let Some((address, value)) = port.io_write_started() {
            if let Some((chip, command)) = self.at(address) {
                match command {
                    false => chip.write_data(value),
                    true => chip.write_command(value),
                }
            }
        }
        if let Some(address) = port.io_read() {
            // once per IN, when it begins, and held on the bus until the Z80 latches it
            let first = port.io_read_started();
            let Some((chip, status)) = self.at(address) else {
                return;
            };
            if status {
                return port.drive_data(chip.read_status());
            }
            if first {
                self.read_latch = chip.read_data();
            }
            port.drive_data(self.read_latch);
        }
    }

    fn pointer(&mut self, pointer: &Pointer) {
        self.ch376.pointer(pointer);
    }

    fn relative_pointer(&self) -> bool {
        self.has_mouse()
    }

    fn take_notice(&mut self) -> Option<String> {
        self.chips_mut().find_map(|chip| chip.notice.take())
    }

    fn reset(&mut self) {
        self.chips_mut().for_each(Ch376::reset);
    }

    fn as_any(&self) -> &dyn Any {
        self
    }

    fn as_any_mut(&mut self) -> &mut dyn Any {
        self
    }
}

#[cfg(test)]
mod test {
    use super::*;
    use std::io::Write;

    /// A FAT image of `size` bytes, in memory, with `files` (name, content) in its root.
    fn image(size: usize, files: &[(&str, &[u8])]) -> io::Cursor<Vec<u8>> {
        let mut disk = io::Cursor::new(vec![0u8; size]);
        fatfs::format_volume(&mut disk, fatfs::FormatVolumeOptions::new()).unwrap();
        {
            let fs = fatfs::FileSystem::new(&mut disk, fatfs::FsOptions::new()).unwrap();
            for (name, content) in files {
                fs.root_dir()
                    .create_file(name)
                    .unwrap()
                    .write_all(content)
                    .unwrap();
            }
        }
        disk.set_position(0);
        disk
    }

    fn chip(files: &[(&str, &[u8])]) -> Ch376 {
        Ch376::new(Some(volume::from_image(image(
            1440 * 1024,
            files,
        ).into_inner())))
    }

    /// A command and its parameters; the interrupt it raised, if any (cleared, as GET_STATUS
    /// does).
    fn command(chip: &mut Ch376, command: u8, parameters: &[u8]) -> Option<u8> {
        chip.write_command(command);
        for &byte in parameters {
            chip.write_data(byte);
        }
        let interrupt = chip.interrupt;
        if interrupt.is_some() {
            assert_eq!(chip.read_status() & 0x80, 0, "INT# low");
            chip.write_command(CMD_GET_STATUS);
            assert_eq!(Some(chip.read_data()), interrupt);
            assert_eq!(chip.read_status() & 0x80, 0x80, "INT# released");
        }
        interrupt
    }

    fn read_buffer(chip: &mut Ch376) -> Vec<u8> {
        chip.write_command(CMD_RD_USB_DATA0);
        let length = chip.read_data();
        (0..length).map(|_| chip.read_data()).collect()
    }

    fn set_name(chip: &mut Ch376, name: &str) {
        let mut bytes = name.as_bytes().to_vec();
        bytes.push(0);
        command(chip, CMD_SET_FILE_NAME, &bytes);
    }

    fn mount(chip: &mut Ch376) {
        chip.write_command(CMD_CHECK_EXIST);
        chip.write_data(0x57);
        assert_eq!(chip.read_data(), 0xa8);
        chip.write_command(CMD_SET_USB_MODE);
        chip.write_data(6);
        assert_eq!(chip.read_data(), CMD_RET_SUCCESS);
        assert_eq!(chip.interrupt, Some(USB_INT_CONNECT));
        command(chip, CMD_GET_STATUS, &[]);
        assert_eq!(command(chip, CMD_DISK_CONNECT, &[]), Some(USB_INT_SUCCESS));
        assert_eq!(command(chip, CMD_DISK_MOUNT, &[]), Some(USB_INT_SUCCESS));
    }

    #[test]
    fn files_are_read_and_written_in_chunks() {
        let content: Vec<u8> = (0..200u32).map(|i| i as u8).collect();
        let mut chip = chip(&[("GAME.BIN", &content)]);
        mount(&mut chip);

        set_name(&mut chip, "/GAME.BIN");
        assert_eq!(
            command(&mut chip, CMD_FILE_OPEN, &[]),
            Some(USB_INT_SUCCESS)
        );
        chip.write_command(CMD_GET_FILE_SIZE);
        chip.write_data(0x68);
        let size: Vec<u8> = (0..4).map(|_| chip.read_data()).collect();
        assert_eq!(size, 200u32.to_le_bytes());
        let mut read = Vec::new();
        let mut interrupt = command(&mut chip, CMD_BYTE_READ, &300u16.to_le_bytes());
        while interrupt == Some(USB_INT_DISK_READ) {
            let chunk = read_buffer(&mut chip);
            assert!(chunk.len() <= CHUNK);
            read.extend(chunk);
            interrupt = command(&mut chip, CMD_BYTE_RD_GO, &[]);
        }
        assert_eq!(interrupt, Some(USB_INT_SUCCESS));
        assert_eq!(read, content, "the whole file, the request being larger");
        assert_eq!(
            command(&mut chip, CMD_FILE_CLOSE, &[0]),
            Some(USB_INT_SUCCESS)
        );

        // a new file, 100 bytes through WR_REQ_DATA
        set_name(&mut chip, "/SAVE.DAT");
        assert_eq!(
            command(&mut chip, CMD_FILE_CREATE, &[]),
            Some(USB_INT_SUCCESS)
        );
        let mut interrupt = command(&mut chip, CMD_BYTE_WRITE, &100u16.to_le_bytes());
        let mut written = 0u8;
        while interrupt == Some(USB_INT_DISK_WRITE) {
            chip.write_command(CMD_WR_REQ_DATA);
            let asked = chip.read_data();
            for _ in 0..asked {
                chip.write_data(written);
                written += 1;
            }
            interrupt = command(&mut chip, CMD_BYTE_WR_GO, &[]);
        }
        assert_eq!((interrupt, written), (Some(USB_INT_SUCCESS), 100));
        command(&mut chip, CMD_FILE_CLOSE, &[1]);
        set_name(&mut chip, "/SAVE.DAT");
        command(&mut chip, CMD_FILE_OPEN, &[]);
        command(&mut chip, CMD_BYTE_LOCATE, &50u32.to_le_bytes());
        assert_eq!(
            command(&mut chip, CMD_BYTE_READ, &2u16.to_le_bytes()),
            Some(USB_INT_DISK_READ)
        );
        assert_eq!(read_buffer(&mut chip), vec![50, 51]);

        set_name(&mut chip, "/NOWHERE.TXT");
        assert_eq!(command(&mut chip, CMD_FILE_OPEN, &[]), Some(ERR_MISS_FILE));
    }

    #[test]
    fn a_disc_mounted_again_is_at_its_root() {
        let mut chip = chip(&[("ONE.BAS", b"10")]);
        mount(&mut chip);
        set_name(&mut chip, "/GAMES");
        assert_eq!(command(&mut chip, CMD_DIR_CREATE, &[]), Some(USB_INT_SUCCESS));
        set_name(&mut chip, "ONE.BAS");
        assert_eq!(command(&mut chip, CMD_FILE_OPEN, &[]), Some(ERR_MISS_FILE), "in GAMES");
        mount(&mut chip);
        assert_eq!(command(&mut chip, CMD_FILE_OPEN, &[]), Some(USB_INT_SUCCESS));
        mount(&mut chip);
        assert_eq!(command(&mut chip, CMD_BYTE_LOCATE, &[0; 4]), Some(ERR_MISS_FILE), "nothing open");
    }

    #[test]
    fn directories_are_enumerated_and_entered() {
        let mut chip = chip(&[("ONE.BAS", b"10"), ("TWO.BIN", b"xx")]);
        mount(&mut chip);
        set_name(&mut chip, "/GAMES");
        assert_eq!(
            command(&mut chip, CMD_DIR_CREATE, &[]),
            Some(USB_INT_SUCCESS)
        );
        set_name(&mut chip, "/");
        assert_eq!(command(&mut chip, CMD_FILE_OPEN, &[]), Some(ERR_OPEN_DIR));

        set_name(&mut chip, "*");
        let mut names = Vec::new();
        let mut interrupt = command(&mut chip, CMD_FILE_OPEN, &[]);
        while interrupt == Some(USB_INT_DISK_READ) {
            let entry: [u8; 32] = read_buffer(&mut chip).try_into().unwrap();
            names.push((
                entry_name(&entry),
                entry[11] & 0x10 != 0,
                u32::from_le_bytes(entry[28..32].try_into().unwrap()),
            ));
            interrupt = command(&mut chip, CMD_FILE_ENUM_GO, &[]);
        }
        assert_eq!(interrupt, Some(ERR_MISS_FILE), "the end");
        assert!(names.contains(&("ONE.BAS".into(), false, 2)), "{names:?}");
        assert!(names.contains(&("GAMES".into(), true, 0)), "{names:?}");

        // into the directory: names are relative to it
        set_name(&mut chip, "GAMES");
        assert_eq!(command(&mut chip, CMD_FILE_OPEN, &[]), Some(ERR_OPEN_DIR));
        set_name(&mut chip, "NEW.TXT");
        command(&mut chip, CMD_FILE_CREATE, &[]);
        command(&mut chip, CMD_FILE_CLOSE, &[1]);
        set_name(&mut chip, "/GAMES/NEW.TXT");
        assert_eq!(
            command(&mut chip, CMD_FILE_OPEN, &[]),
            Some(USB_INT_SUCCESS)
        );
        assert_eq!(
            command(&mut chip, CMD_DIR_INFO_READ, &[0xff]),
            Some(USB_INT_SUCCESS)
        );
        let mut entry = read_buffer(&mut chip);
        assert_eq!(&entry[..11], b"NEW     TXT");
        // a rename through the directory entry
        entry[..11].copy_from_slice(b"OLD     TXT");
        chip.write_command(CMD_WR_OFS_DATA);
        for byte in [0u8, 11].into_iter().chain(entry[..11].iter().copied()) {
            chip.write_data(byte);
        }
        assert_eq!(
            command(&mut chip, CMD_DIR_INFO_SAVE, &[]),
            Some(USB_INT_SUCCESS)
        );
        command(&mut chip, CMD_FILE_CLOSE, &[0]);
        set_name(&mut chip, "/GAMES/OLD.TXT");
        assert_eq!(
            command(&mut chip, CMD_FILE_OPEN, &[]),
            Some(USB_INT_SUCCESS)
        );
        command(&mut chip, CMD_FILE_CLOSE, &[0]);
        assert_eq!(
            command(&mut chip, CMD_FILE_ERASE, &[]),
            Some(USB_INT_SUCCESS)
        );
        assert_eq!(command(&mut chip, CMD_FILE_OPEN, &[]), Some(ERR_MISS_FILE));
    }

    #[test]
    fn sectors_are_read_and_written_raw() {
        let disk = image(1440 * 1024, &[]);
        let boot = disk.get_ref()[..512].to_vec();
        let mut chip = Ch376::new(Some(volume::from_image(disk.into_inner())));
        mount(&mut chip);
        let mut parameters = 0u32.to_le_bytes().to_vec();
        parameters.push(1);
        let mut read = Vec::new();
        let mut interrupt = command(&mut chip, CMD_DISK_READ, &parameters);
        while interrupt == Some(USB_INT_DISK_READ) {
            read.extend(read_buffer(&mut chip));
            interrupt = command(&mut chip, CMD_DISK_RD_GO, &[]);
        }
        assert_eq!(interrupt, Some(USB_INT_SUCCESS));
        assert_eq!(read, boot, "sector 0, in 8 chunks");

        // write sector 100, then read it back
        let mut parameters = 100u32.to_le_bytes().to_vec();
        parameters.push(1);
        let mut interrupt = command(&mut chip, CMD_DISK_WRITE, &parameters);
        let mut chunks = 0u8;
        while interrupt == Some(USB_INT_DISK_WRITE) {
            chip.write_command(CMD_WR_HOST_DATA);
            chip.write_data(64);
            for _ in 0..64 {
                chip.write_data(chunks);
            }
            chunks += 1;
            interrupt = command(&mut chip, CMD_DISK_WR_GO, &[]);
        }
        assert_eq!((interrupt, chunks), (Some(USB_INT_SUCCESS), 8));
        let mut parameters = 100u32.to_le_bytes().to_vec();
        parameters.push(1);
        command(&mut chip, CMD_DISK_READ, &parameters);
        assert_eq!(read_buffer(&mut chip), vec![0; 64]);
        command(&mut chip, CMD_DISK_RD_GO, &[]);
        assert_eq!(read_buffer(&mut chip), vec![1; 64]);

        command(&mut chip, CMD_DISK_CAPACITY, &[]);
        assert_eq!(read_buffer(&mut chip), (1440u32 * 2).to_le_bytes());
    }

    #[test]
    fn a_host_folder_as_the_key() {
        let root = std::env::temp_dir().join(format!("bemu-ch376-folder-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(root.join("games")).unwrap();
        std::fs::write(root.join("A Long Name.text"), b"long").unwrap();
        std::fs::write(root.join("games/demo.bin"), vec![7u8; 100]).unwrap();
        let mut chip = Ch376::new(Some(volume::open(&root, volume::FolderWrites::Refused).unwrap()));
        mount(&mut chip);

        set_name(&mut chip, "/*");
        let mut names = Vec::new();
        let mut interrupt = command(&mut chip, CMD_FILE_OPEN, &[]);
        while interrupt == Some(USB_INT_DISK_READ) {
            let entry: [u8; 32] = read_buffer(&mut chip).try_into().unwrap();
            names.push(entry_name(&entry));
            interrupt = command(&mut chip, CMD_FILE_ENUM_GO, &[]);
        }
        assert_eq!(names, vec!["ALONGNAM.TEX".to_owned(), "GAMES".to_owned()]);

        // 8.3 names reach the host's
        set_name(&mut chip, "/GAMES/DEMO.BIN");
        assert_eq!(
            command(&mut chip, CMD_FILE_OPEN, &[]),
            Some(USB_INT_SUCCESS)
        );
        assert_eq!(
            command(&mut chip, CMD_BYTE_READ, &3u16.to_le_bytes()),
            Some(USB_INT_DISK_READ)
        );
        assert_eq!(read_buffer(&mut chip), vec![7, 7, 7]);
        command(&mut chip, CMD_FILE_CLOSE, &[0]);
        set_name(&mut chip, "/ALONGNAM.TEX");
        assert_eq!(
            command(&mut chip, CMD_FILE_OPEN, &[]),
            Some(USB_INT_SUCCESS)
        );
        command(&mut chip, CMD_FILE_CLOSE, &[0]);

        // UniDOS's way: the root, then the folder by its 8.3 name ("GAMES.": no extension),
        // then the file in it
        set_name(&mut chip, "/");
        assert_eq!(command(&mut chip, CMD_FILE_OPEN, &[]), Some(ERR_OPEN_DIR));
        set_name(&mut chip, "GAMES.");
        assert_eq!(
            command(&mut chip, CMD_FILE_OPEN, &[]),
            Some(ERR_OPEN_DIR),
            "the folder entered"
        );
        set_name(&mut chip, "DEMO.BIN");
        assert_eq!(
            command(&mut chip, CMD_FILE_OPEN, &[]),
            Some(USB_INT_SUCCESS)
        );
        command(&mut chip, CMD_FILE_CLOSE, &[0]);

        // a file written, then on the host
        set_name(&mut chip, "/SAVE.BAS");
        command(&mut chip, CMD_FILE_CREATE, &[]);
        command(&mut chip, CMD_BYTE_WRITE, &2u16.to_le_bytes());
        chip.write_command(CMD_WR_REQ_DATA);
        assert_eq!(chip.read_data(), 2);
        chip.write_data(b'O');
        chip.write_data(b'K');
        assert_eq!(
            command(&mut chip, CMD_BYTE_WR_GO, &[]),
            Some(USB_INT_SUCCESS)
        );
        command(&mut chip, CMD_FILE_CLOSE, &[1]);
        assert_eq!(std::fs::read(root.join("SAVE.BAS")).unwrap(), b"OK");

        // its sectors are read, those of a disc with a partition table, and not written
        let parameters = [&0u32.to_le_bytes()[..], &[1]].concat();
        let mut sector = Vec::new();
        let mut interrupt = command(&mut chip, CMD_DISK_READ, &parameters);
        while interrupt == Some(USB_INT_DISK_READ) {
            sector.extend(read_buffer(&mut chip));
            interrupt = command(&mut chip, CMD_DISK_RD_GO, &[]);
        }
        assert_eq!((interrupt, sector.len(), &sector[510..]), (Some(USB_INT_SUCCESS), 512, &[0x55, 0xaa][..]));
        assert_eq!(command(&mut chip, CMD_DISK_WRITE, &parameters), Some(USB_INT_DISK_WRITE));
        chip.write_command(CMD_WR_HOST_DATA);
        chip.write_data(64);
        (0..64).for_each(|_| chip.write_data(0));
        assert_eq!(command(&mut chip, CMD_DISK_WR_GO, &[]), Some(USB_INT_DISK_ERR));
        assert!(chip.notice.take().is_some_and(|notice| notice.contains("image")));
    }

    /// SymbOS looks for a USB mouse, and asks what is there to say until it moves: a key never does.
    #[test]
    fn a_mouse_in_the_usb_port() {
        let set_up = |chip: &mut Ch376| {
            command(chip, CMD_RESET_ALL, &[]);
            assert_eq!(command(chip, CMD_SET_USB_MODE, &[6]), Some(USB_INT_CONNECT));
            // (its speed)
            command(chip, CMD_SET_RETRY, &[0x17, 0x18]);
            assert_eq!(command(chip, CMD_SET_ADDRESS, &[1]), Some(USB_INT_SUCCESS));
            assert_eq!(command(chip, CMD_SET_CONFIG, &[1]), Some(USB_INT_SUCCESS));
        };
        const ASK: &[u8] = &[0x80, 0x19];
        let click = Pointer { buttons: [true, false, false], ..Default::default() };
        let mut chip = chip(&[]);
        set_up(&mut chip);
        assert_eq!(command(&mut chip, CMD_ISSUE_TKN_X, &[0x80, 0x0d]), Some(USB_INT_STALL));
        assert_eq!(command(&mut chip, CMD_ISSUE_TKN_X, ASK), None);
        chip.pointer(&click);
        assert_eq!(chip.read_status(), 0x80, "a key does not move");
        let mut chip = Ch376::new(None);
        chip.mouse = Some(UsbMouse::default());
        set_up(&mut chip);
        assert_eq!(command(&mut chip, CMD_ISSUE_TKN_X, &[0x80, 0x0d]), Some(USB_INT_SUCCESS));
        assert_eq!(command(&mut chip, CMD_ISSUE_TKN_X, ASK), None);
        chip.pointer(&click);
        assert_eq!(chip.read_status(), 0);
        chip.write_command(CMD_GET_STATUS);
        assert_eq!(chip.read_data(), USB_INT_SUCCESS);
        assert_eq!(read_buffer(&mut chip), [1, 0, 0, 0]);
        // without the chip's own patience, it says there is nothing
        command(&mut chip, CMD_SET_RETRY, &[0x25, 0x0f]);
        assert_eq!(command(&mut chip, CMD_ISSUE_TKN_X, ASK), Some(USB_INT_NAK));
    }

    /// A chip has a mouse or a key: with both, the key is on a second board.
    #[test]
    fn a_mouse_and_a_key_need_two_boards() {
        use bemu_chips::expansion_port::DeviceState;
        let key = || Albireo::with_image(image(1440 * 1024, &[("A.TXT", b"a")]).into_inner());
        let mut boards = key();
        let mounted = |chip: &mut Ch376| {
            command(chip, CMD_SET_USB_MODE, &[6]);
            command(chip, CMD_GET_STATUS, &[]);
            command(chip, CMD_DISK_MOUNT, &[]) == Some(USB_INT_SUCCESS)
        };
        assert!(boards.second.is_none() && mounted(&mut boards.ch376));
        boards.plug_mouse(true);
        assert!(!mounted(&mut boards.ch376) && mounted(boards.second.as_mut().unwrap()));
        assert!(boards.has_mouse() && boards.has_volume());
        // a state is of the chips: what is plugged in them stays
        let state = boards.save_state();
        let mut one = key();
        one.restore_state(&state).unwrap();
        assert!(one.second.is_none() && !one.has_mouse() && mounted(&mut one.ch376));
        boards.restore_state(&one.save_state()).unwrap();
        assert!(boards.has_mouse() && mounted(boards.second.as_mut().unwrap()));
        boards.plug_mouse(false);
        assert!(boards.second.is_none() && mounted(&mut boards.ch376));
        boards.eject();
        assert!(!boards.has_volume());
    }

    #[test]
    fn the_sd_mode_mounts_the_volume_too() {
        // mode 3, the board's SD slot (UniDOS's "SD:"), sees the same volume as the USB key
        let mut chip = chip(&[]);
        chip.write_command(CMD_SET_USB_MODE);
        chip.write_data(3);
        assert_eq!(chip.read_data(), CMD_RET_SUCCESS);
        assert_eq!(
            command(&mut chip, CMD_DISK_MOUNT, &[]),
            Some(USB_INT_SUCCESS)
        );
        // a mode without a device (0) still has nothing to mount
        chip.write_command(CMD_SET_USB_MODE);
        chip.write_data(0);
        assert_eq!(chip.read_data(), CMD_RET_SUCCESS);
        assert_eq!(
            command(&mut chip, CMD_DISK_MOUNT, &[]),
            Some(USB_INT_DISK_ERR)
        );
    }

    #[test]
    fn a_partitioned_key() {
        // an MBR whose first partition (FAT16, type 6) starts at sector 64
        let volume = image(1440 * 1024, &[("INSIDE.TXT", b"hi")]).into_inner();
        let mut disk = vec![0u8; 64 * 512];
        disk[446 + 4] = 0x06;
        disk[446 + 8..446 + 12].copy_from_slice(&64u32.to_le_bytes());
        disk[510] = 0x55;
        disk[511] = 0xaa;
        disk.extend(volume);
        let mut chip = Ch376::new(Some(volume::from_image(
            disk,
        )));
        mount(&mut chip);
        set_name(&mut chip, "/INSIDE.TXT");
        assert_eq!(
            command(&mut chip, CMD_FILE_OPEN, &[]),
            Some(USB_INT_SUCCESS)
        );
    }
}
