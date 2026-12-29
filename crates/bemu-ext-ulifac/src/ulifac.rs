//! The ULIfAC (ikonsgr, 2023): the "Ultimate Interface for Amstrad CPC", a card of the expansion
//! port with 512K of static RAM that is a RAM expansion, a ROM board or both, and a serial port
//! behind a PIC microcontroller, with a CH376 and its USB key on that port.
//!
//! The card's Z80 ROM is the real one and runs as it is. The microcontroller is not emulated: what
//! its program does for the Z80 is done here, as read in the program's disassembly.
//!
//! - **Its modes** ([`crate::board`]). 512K of RAM (as it starts); 32 ROMs of 16K; or both
//!   ("dual"): 256K of RAM and 16 ROMs on a 664 or a 6128, 192K and 16 ROMs on a 464. The RAM/ROM
//!   button, and |SW, go from the RAM to the ROM mode chosen and back, and reset the CPC.
//! - **Its RAM** is a standard expansion's (&7Fxx, &C4 to &FF): the machine's own
//!   ([`ram_kb`] tells how much each mode brings, and who plugs the card fits it). The slots are
//!   that RAM, 16K each: what the Z80 writes in it goes to the slot too, which is how |MROM and
//!   |6128 fill them before the card is switched to its ROM mode.
//! - **Port &EFxx** configures the board, and gives the programs of the second chip
//!   ([`crate::streams`]): the three games, the firmware and the BASIC of the 6128.
//! - **Its ROM** ([`crate::rom`]) is upper ROM 5 unless told otherwise, whatever the mode; in
//!   direct mode the card answers for upper ROM 7 too, with AMSDOS or PARADOS patched so that the
//!   cassette vectors read and write the files of the key.
//! - **Its ports &FBD0 to &FBDF and &FBC0 to &FBC8** ([`crate::pic`]): the serial port and its
//!   ring of 2900 bytes, the control codes, the folder and the names, the EEPROM.
//! - **The USB key** is a CH376's, the same chip as the Albireo's
//!   ([`bemu_ext_albireo::serial`]), talked to by the ROM itself through the serial port: a folder
//!   of the host or a FAT image.
//! - **The FDC emulation** (|FDC, with the disc image |MG names): on the real card the PIC answers
//!   the FDC's ports with the sectors of the image. Here the image is put in drive A of the
//!   machine, whose own FDC reads and writes it ([`Request::Disc`]); what is written goes back to
//!   the file of the key ([`Ulifac::store_image`]). When the emulation is turned off the drive is
//!   left empty.
//! - **The other end of the serial port** while the USB mode is off ([`FarEnd`]): the utility of the
//!   author's PC and its folder ([`crate::pc`]), the WiFi module ([`crate::wifi`]), a TCP socket for
//!   the real ones, or nothing.
//! - **A reset** of the CPC restarts the PIC: the USB mode, the direct mode once the key was
//!   found, the folder, the names of the images stay; the board stays as it was configured.
//!
//! From the firmware (the Z80 ROM and the PIC's program, revision 5): all of the PIC's side, the
//! board's commands 74, 75, 80 to 84, 90, 189 and 196, the decoding of &EFxx by its high byte,
//! the slots being the RAM. From the user guide (v5, January 2025): the board's modes and the
//! other commands of &EFxx, the defaults (ROM 5, 1065600 bps, the key looked for at start).
//!
//! Assumed, where neither says:
//! - the EEPROM of a new card is erased, which gives the guide's defaults (the host keeps what is
//!   written in it: [`Ulifac::eeprom_text`]);
//! - &FBxx is compared whole (the PIC's program checks A8 to A13 for &FBD2 only);
//! - the PIC's ROM comes before a slot of the board with the same number;
//! - the card starts with the 32 ROMs as the ROM mode chosen, every slot off but those the host
//!   fills, the lower ROM off, upper ROM 0 mapped to slot 1; 71 and 72 only choose where the
//!   button goes next; 70 (the "CPR mode") does nothing; 90 does nothing in dual mode (the guide:
//!   |SW "doesn't function in Dual mode");
//! - in dual mode the RAM is the upper half of the 512K, the slots the lower: the Z80 does not
//!   write in them;
//! - an upper ROM whose number is above the slots of the mode, or mapped above them, is the
//!   CPC's; a slot enabled and never filled reads &FF;
//! - a read of &EFxx gives the answer to the last question, 0 before any; 196 gives 3 in dual
//!   mode; 194 gives 0 with the 32 ROMs; 191 gives the slot upper ROM 0 is read from (0 with the
//!   lower ROM off), 192 gives 1;
//! - the board's BASIC mode (189) starts as the machine's (who plugs the card says it);
//! - 40 and 41 are kept and read back (194), no more;
//! - the real PIC holds the Z80 (/WAIT) while it works, and for good where a read of &FBD0 waits
//!   for a byte that does not come: here the network is waited for a moment ([`NETWORK`]), and such
//!   a read gives 0;
//! - control &C8 resets the CPC: the card holds the Z80 (it reads DI and HALT wherever it reads)
//!   until the machine it is plugged in does it ([`Request::Reset`]);
//! - with nothing at the other end, what the Z80 sends is kept for who takes it
//!   ([`Ulifac::take_sent`]), and what is to be received is given ([`Ulifac::receive`]);
//! - the speed of the port is not there: a byte comes as soon as it is sent, whatever the speed of
//!   what is at the other end, and only while the ring has the room for it.

use std::any::Any;
use std::collections::VecDeque;
use std::sync::Arc;
use std::time::{Duration, Instant};

use bemu_base::chip::Chip;
use bemu_base::serial_link::SerialLink;
use bemu_base::shortcut::Shortcuts;
use bemu_chips::expansion_port::{decode_state, decode_with_memory, encode_state, encode_with_memory};
use bemu_chips::expansion_port::{DeviceState, ExpansionDevice, ExpansionPin, ExpansionPort};
use bemu_ext_albireo::serial::SerialCh376;
use bemu_media::disc_image::{load_disc_bytes, DiscImage};
use bemu_media::volume::Volume;

use crate::board::Board;
pub use crate::board::{is_464_mode, ram_kb, Mode, RomMode, ROM_SIZE, SLOTS};
use crate::firmware::Firmware;
pub use crate::pic::{DEFAULT_ROM_NUMBER, DEFAULT_SPEED, RING};
use crate::pc::Pc;
use crate::pic::{control, port, Asked, Pic};
use crate::wifi::Wifi;

/// The bytes sent that are kept for who takes them: the oldest go first.
pub const SENT_KEPT: usize = 0x1_0000;

/// The code of the card's ROM that |EN2 puts in RAM.
const DIRECT_MODE_2: std::ops::Range<usize> = 0x03cc..0x0538;

/// The high bytes of the card's ports: the board's, the PIC's.
const BOARD_PORTS: u8 = 0xef;
const PIC_PORTS: u8 = 0xfb;

/// What the Z80 reads while the card holds it for a reset: DI, then HALT.
const HELD: [u8; 2] = [0xf3, 0x76];

/// What the card asks of the machine it is plugged in ([`Ulifac::take_requests`]).
pub enum Request {
    /// The CPC is reset, with the RAM of the card's mode ([`ram_kb`]).
    Reset,
    /// The card went to another mode: the RAM is that mode's.
    Ram,
    /// The disc image of the FDC emulation goes in drive A (none: it leaves it).
    Disc(Option<Box<DiscImage>>),
}

/// How long the network is waited for where the card holds the Z80 for a byte. It is not waited for
/// again until something comes.
pub const NETWORK: Duration = Duration::from_millis(300);

/// The byte the PIC sends to have [`RING`] of them.
const NEXT_BLOCK: u8 = 0x02;

/// What is at the other end of the serial port while the USB mode is off.
#[derive(Default)]
pub enum FarEnd {
    #[default]
    Nothing,
    /// The author's PC utility, and a folder.
    Pc(Pc),
    /// The ESP8266 module, on the host's network.
    Wifi(Box<Wifi>),
    /// A socket: the real utility, a terminal.
    Socket(Box<dyn SerialLink>),
}

impl FarEnd {
    /// What comes of it for the CPC, `room` bytes at most.
    fn take(&mut self, room: usize) -> Vec<u8> {
        match self {
            FarEnd::Nothing => Vec::new(),
            FarEnd::Pc(pc) => pc.take(room),
            FarEnd::Wifi(wifi) => wifi.take(room),
            FarEnd::Socket(socket) => std::iter::from_fn(|| socket.receive()).take(room).collect(),
        }
    }

    /// `count` bytes of it, waited for a moment where they come from the network.
    fn wait(&mut self, count: usize) -> Vec<u8> {
        if let FarEnd::Wifi(wifi) = self {
            wifi.wait(count, NETWORK);
        }
        let mut came = self.take(count);
        if let FarEnd::Socket(socket) = self {
            let mut end = Instant::now() + NETWORK;
            while came.len() < count && Instant::now() < end {
                match socket.receive() {
                    Some(byte) => {
                        came.push(byte);
                        end = Instant::now() + NETWORK;
                    }
                    None => std::thread::sleep(Duration::from_millis(1)),
                }
            }
        }
        came
    }
}

/// What is neither the board's nor the PIC's.
#[derive(Clone, Debug, Default, serde::Serialize, serde::Deserialize)]
struct Link {
    /// What the Z80 sent with no key at the other end.
    sent: VecDeque<u8>,
    /// The byte an IN under way reads.
    read_latch: u8,
    /// The memory read under way, and what the card answers to it.
    served: Option<(u16, Option<u8>)>,
    /// The Z80 is held until the machine is reset, and how many bytes it read so.
    held: Option<u8>,
    /// The file of the key that is in drive A, and the count of the discs put in the drives when
    /// it went in: another disc put there since is not the card's.
    mounted: Option<Vec<String>>,
    given: u64,
    /// The file is one of the PC at the other end of the serial port, not of the key.
    of_the_pc: bool,
    /// The file that was not found, or is no disc image: not tried again as it is.
    refused: Option<Vec<String>>,
}

pub struct Ulifac {
    board: Board,
    pic: Pic,
    usb: SerialCh376,
    firmware: Arc<Firmware>,
    link: Link,
    far: FarEnd,
    /// The network was waited for in vain, and nothing came since.
    silent: bool,
    requests: Vec<Request>,
    notices: Vec<String>,
    /// The disc image the PIC opened, to go in drive A once the FDC emulation is on.
    opened: Option<Opened>,
    /// The writes to the discs when the image could not be given back: not tried again before
    /// another.
    unstored: Option<u64>,
}

/// A disc image opened: its path, whether it is on the PC of the serial port, not the key.
struct Opened {
    path: Vec<String>,
    of_the_pc: bool,
    disc: Box<DiscImage>,
}

impl Ulifac {
    pub const NAME: &'static str = "ULIfAC";

    /// The card with the firmware bemu has, its slots empty, no key: `chosen` is the ROM mode its
    /// button goes to, `board` whether it is in it (else in RAM mode).
    pub fn new(chosen: RomMode, board: bool) -> Self {
        let mut usb = SerialCh376::new(None);
        usb.chip.whole_chunks(true);
        Self {
            board: Board::new(chosen, board),
            pic: Pic::new(),
            usb,
            firmware: Firmware::embedded(),
            link: Link::default(),
            far: FarEnd::Nothing,
            silent: false,
            requests: Vec::new(),
            notices: Vec::new(),
            opened: None,
            unstored: None,
        }
    }

    /// Another program for the PIC (a HEX file of the same layout, see [`Firmware::from_hex`]).
    pub fn set_firmware(&mut self, firmware: Arc<Firmware>) {
        self.firmware = firmware;
    }

    /// A USB key plugged (a folder of the host, a FAT image), or taken out. The disc image open on
    /// the one before is forgotten: who plugs the key has taken it out of the drive.
    pub fn plug_key(&mut self, key: Option<Box<dyn Volume>>) {
        (self.link.refused, self.opened) = (None, None);
        if !self.image_is_the_pcs() {
            (self.link.mounted, self.pic.image_open) = (None, false);
        }
        self.usb.chip.plug(key);
    }

    /// What is at the other end of the serial port while the USB mode is off.
    pub fn connect(&mut self, mut far: FarEnd) {
        if let FarEnd::Pc(pc) = &mut far {
            pc.set_direct_mode_2(&self.firmware.rom()[DIRECT_MODE_2]);
        }
        self.opened = None;
        if self.image_is_the_pcs() {
            (self.link.mounted, self.pic.image_open) = (None, false);
        }
        (self.far, self.silent) = (far, false);
    }

    pub fn far_end(&self) -> &FarEnd {
        &self.far
    }

    /// The PC of the serial port, when it is what is there.
    pub fn pc_mut(&mut self) -> Option<&mut Pc> {
        match &mut self.far {
            FarEnd::Pc(pc) => Some(pc),
            _ => None,
        }
    }

    /// What was written in the EEPROM, to give it back to the next card
    /// ([`Self::set_eeprom_text`]).
    pub fn eeprom_text(&self) -> String {
        self.pic.eeprom_text()
    }

    /// The EEPROM of another card, before the CPC starts with this one.
    pub fn set_eeprom_text(&mut self, text: &str) -> Result<(), String> {
        self.pic.set_eeprom_text(text)
    }

    pub fn has_key(&self) -> bool {
        self.usb.chip.has_volume()
    }

    pub fn mode(&self) -> Mode {
        self.board.mode()
    }

    /// The ROM mode the RAM/ROM button goes to.
    pub fn rom_mode(&self) -> RomMode {
        self.board.rom_mode()
    }

    pub fn set_rom_mode(&mut self, chosen: RomMode) {
        self.board.set_rom_mode(chosen);
    }

    /// The RAM/ROM button: from the RAM mode to the ROM mode chosen, and back. (The CPC is reset
    /// with it, and its RAM is the machine's to fit: [`ram_kb`].)
    pub fn press_ram_rom(&mut self) -> Mode {
        self.board.press_ram_rom()
    }

    /// The disc swap button: the next of the four disc images that has a name is the one the FDC
    /// emulation reads. None: there is no other.
    pub fn press_disc_swap(&mut self) -> Option<(u8, String)> {
        let swapped = self.pic.next_image();
        self.link.refused = None;
        swapped.then(|| self.pic.image())
    }

    /// The 16K of a slot (0-31).
    pub fn rom(&self, slot: u8) -> &[u8] {
        self.board.rom(slot)
    }

    /// A ROM file put in a slot, which is enabled, as |MROM does (16K at most; an AMSDOS header
    /// before it is skipped). `None` empties the slot and turns it off.
    pub fn set_rom(&mut self, slot: u8, rom: Option<&[u8]>) -> Result<(), String> {
        self.board.set_rom(slot, rom)
    }

    /// Whether the upper ROM `number` is the board's.
    pub fn enabled(&self, number: u8) -> bool {
        self.board.enabled(number)
    }

    /// Slot 0 is the lower ROM.
    pub fn lower(&self) -> bool {
        self.board.lower()
    }

    pub fn set_lower(&mut self, on: bool) {
        self.board.set_lower(on);
    }

    /// The slot upper ROM 0 is read from while the lower ROM is on.
    pub fn mapping(&self) -> u8 {
        self.board.mapping()
    }

    /// 41 was the last of 40 and 41 (the RAM itself is the machine's).
    pub fn ram_enabled(&self) -> bool {
        self.board.ram_enabled()
    }

    /// The board's BASIC mode is the 464's (|SM,2).
    pub fn set_basic_464(&mut self, basic_464: bool) {
        self.board.set_basic_464(basic_464);
    }

    /// The speed of the serial port, in bps.
    pub fn speed(&self) -> u32 {
        self.pic.speed()
    }

    pub fn burst(&self) -> bool {
        self.pic.burst()
    }

    /// The direct mode: the cassette vectors are the key's.
    pub fn direct(&self) -> bool {
        self.pic.direct
    }

    /// The key was found (|USB) and is at the other end of the serial port.
    pub fn usb(&self) -> bool {
        self.pic.usb
    }

    /// The FDC emulation (|FDC).
    pub fn fdc(&self) -> bool {
        self.pic.fdc
    }

    /// Back to the root folder after a reset.
    pub fn returns_to_root(&self) -> bool {
        self.pic.returns_to_root()
    }

    /// The USB key looked for when the CPC starts.
    pub fn auto_usb(&self) -> bool {
        self.pic.auto_usb()
    }

    /// The number of the card's own ROM.
    pub fn rom_number(&self) -> u8 {
        self.pic.rom_number()
    }

    /// The folder of the key the card is in (`/DIR/SUB`, empty at the root).
    pub fn folder(&self) -> String {
        self.pic.path()
    }

    /// The disc image chosen (1 to 4) and its name.
    pub fn image(&self) -> (u8, String) {
        self.pic.image()
    }

    /// Bytes come to the serial port from what is at its other end, and are counted: the ring
    /// takes them all (it goes round).
    pub fn receive(&mut self, bytes: &[u8]) -> usize {
        bytes.iter().for_each(|&byte| self.pic.receive(byte));
        bytes.len()
    }

    /// The bytes received that the CPC has not read yet.
    pub fn waiting(&self) -> usize {
        self.pic.waiting()
    }

    /// The bytes the CPC sent since the last call, with no key at the other end.
    pub fn take_sent(&mut self) -> Vec<u8> {
        std::mem::take(&mut self.link.sent).into()
    }

    /// What the card asks of its machine since the last call. To be called from time to time (a
    /// frame): the disc image of the FDC emulation is looked for here, as the PIC does at the
    /// first access to the FDC.
    pub fn take_requests(&mut self) -> Vec<Request> {
        if !self.pic.usb {
            self.poll_far_end();
        }
        if self.pic.fdc {
            let there = self.pic.image_open && (self.link.mounted.is_some() || self.opened.is_some());
            if !there && (self.pic.usb || self.pc_image().is_some()) {
                self.open_image();
            }
            if let Some(Opened { path, of_the_pc, disc }) = self.opened.take().filter(|_| self.pic.image_open) {
                (self.link.mounted, self.link.of_the_pc, self.unstored) = (Some(path), of_the_pc, None);
                self.requests.push(Request::Disc(Some(disc)));
            }
        }
        if !self.pic.fdc && self.link.mounted.take().is_some() {
            self.requests.push(Request::Disc(None));
        }
        std::mem::take(&mut self.requests)
    }

    /// Whether a disc image of the key is in drive A.
    pub fn has_image_mounted(&self) -> bool {
        self.link.mounted.is_some()
    }

    /// Whether it is one of the PC of the serial port, not of the key.
    pub fn image_is_the_pcs(&self) -> bool {
        self.link.mounted.is_some() && self.link.of_the_pc
    }

    /// The image asked in drive A is there: `swaps` discs were put in the drives so far.
    pub fn image_given(&mut self, swaps: u64) {
        self.link.given = swaps;
    }

    /// Whether the disc of drive A is still the image the card gave, to be given back when
    /// written ([`Self::store_image`]): no other disc was put in a drive since (`swaps`, as for
    /// [`Self::image_given`]).
    pub fn image_mounted(&self, swaps: u64) -> bool {
        self.link.mounted.is_some() && self.link.given == swaps
    }

    /// Whether the image stays in the drive: the FDC emulation is on, the image open and no other
    /// one waits for its place.
    pub fn keeps_image(&self) -> bool {
        self.pic.fdc && self.pic.image_open && self.opened.is_none()
    }

    /// Whether the disc of drive A, as `writes` writes to the discs left it, was refused by its
    /// file.
    pub fn refused_to_store(&self, writes: u64) -> bool {
        self.unstored == Some(writes)
    }

    /// Something for the user, told by the machine ([`ExpansionDevice::take_notice`]).
    pub fn notice(&mut self, text: String) {
        self.notices.push(text);
    }

    /// Whether slot 0 has something to be the lower ROM.
    pub fn has_lower_rom(&self) -> bool {
        self.board.rom(0).iter().any(|&byte| byte != 0xff)
    }

    /// The disc of drive A, written by the FDC (`writes` writes to the discs so far), goes back to
    /// its file. One that cannot is told once ([`Self::refused_to_store`]).
    pub fn store_image(&mut self, disc: &DiscImage, writes: u64) -> Result<(), String> {
        let stored = self.write_image(disc);
        self.unstored = stored.is_err().then_some(writes);
        if let Err(error) = &stored {
            self.notices.push(error.clone());
        }
        stored
    }

    fn write_image(&mut self, disc: &DiscImage) -> Result<(), String> {
        let files = match &mut self.far {
            FarEnd::Pc(pc) if self.link.of_the_pc => Some(pc.volume_mut()),
            _ => self.usb.chip.volume_mut(),
        };
        let (Some(path), Some(files)) = (&self.link.mounted, files) else {
            return Err("the ULIfAC has no disc image in the drive".to_owned());
        };
        files.replace(path, &disc.to_bytes()).map_err(|e| format!("the ULIfAC: {}: {e}", path.join("/")))?;
        self.usb.chip.count_host_write();
        Ok(())
    }

    /// The file the PIC's folder and name say, as the key has it.
    fn image_path(&self) -> Vec<String> {
        let name: String = self.pic.name().chars().filter(|&c| c != ' ').collect();
        self.pic.path().split('/').filter(|part| !part.is_empty()).map(str::to_owned).chain([name]).collect()
    }

    /// The disc image chosen on the PC.
    fn pc_image(&self) -> Option<&Vec<String>> {
        match &self.far {
            FarEnd::Pc(pc) => pc.image(),
            _ => None,
        }
    }

    /// The PIC opens the disc image named (a read of &FBC2, the first access to the FDC): found
    /// and a disc image, it is the one the FDC reads while its emulation is on. The ring is emptied
    /// by it. The one in the drive stays there: what was written on it may not be in its file yet.
    fn open_image(&mut self) {
        if self.keeps_image() && self.link.mounted.is_some() {
            self.pic.control(control::EMPTY);
            return;
        }
        (self.opened, self.pic.image_open) = (None, false);
        let usb = self.pic.usb;
        let path = if usb { self.image_path() } else { self.pc_image().cloned().unwrap_or_default() };
        if self.link.refused.as_ref() == Some(&path) {
            return;
        }
        self.pic.control(control::EMPTY);
        let files = match &mut self.far {
            _ if usb => self.usb.chip.volume_mut(),
            FarEnd::Pc(pc) => Some(pc.volume_mut()),
            _ => None,
        };
        let file = files.and_then(|files| files.read_all(&path).ok());
        let name = path.last().cloned().unwrap_or_default();
        match file.map(|bytes| load_disc_bytes(&bytes, &name, None)) {
            Some(Ok(image)) => {
                self.opened = Some(Opened { path, of_the_pc: !usb, disc: Box::new(image) });
                self.pic.image_open = true;
            }
            refused => {
                if let Some(Err(error)) = refused {
                    self.notices.push(format!("the ULIfAC: {name}: {error}"));
                }
                self.link.refused = Some(path);
            }
        }
    }

    /// The PIC starts again.
    fn restart_pic(&mut self) {
        self.pic.reset();
        self.usb.resync();
        self.link.refused = None;
    }

    /// What the other end of the serial port sent comes in the ring, as far as there is room.
    fn hear_far_end(&mut self) {
        let came = self.far.take(self.pic.room());
        self.silent &= came.is_empty();
        came.into_iter().for_each(|byte| self.pic.receive(byte));
    }

    /// A frame passes for the other end of the serial port.
    fn poll_far_end(&mut self) {
        match &mut self.far {
            FarEnd::Nothing => return,
            FarEnd::Pc(pc) => {
                pc.poll(self.pic.waiting() == 0);
                self.notices.extend(pc.take_notice());
            }
            FarEnd::Wifi(wifi) => wifi.poll(),
            FarEnd::Socket(_) => {}
        }
        self.hear_far_end();
    }

    /// The Z80 is to read a byte of the serial port, or whether there is one.
    fn listen(&mut self, reads: bool) {
        self.hear_far_end();
        if reads && self.pic.waits_for_a_block() {
            self.send(NEXT_BLOCK);
            // (given in answer to it, when it was at once)
            let mut block = self.pic.take_waiting();
            if !self.silent && block.len() < usize::from(RING) {
                block.extend(self.far.wait(usize::from(RING) - block.len()));
                self.silent = block.is_empty();
            }
            self.pic.receive_block(&block);
        } else if reads && self.pic.waits_for_a_byte() && !self.silent {
            let byte = self.far.wait(1);
            self.silent = byte.is_empty();
            byte.into_iter().for_each(|byte| self.pic.receive(byte));
        }
    }

    /// A byte for the serial port: the CH376 takes it and answers at once, what else is at the
    /// other end takes it, or it is kept.
    fn send(&mut self, byte: u8) {
        if self.pic.usb {
            let answer = self.usb.send(byte);
            answer.into_iter().for_each(|byte| self.pic.receive(byte));
            return;
        }
        match &mut self.far {
            FarEnd::Nothing => {
                if self.link.sent.len() == SENT_KEPT {
                    self.link.sent.pop_front();
                }
                self.link.sent.push_back(byte);
            }
            FarEnd::Pc(pc) => {
                pc.send(byte);
                if pc.take_image_chosen() {
                    (self.pic.image_open, self.link.refused) = (false, None);
                }
            }
            FarEnd::Wifi(wifi) => wifi.send(byte),
            FarEnd::Socket(socket) => socket.send(byte),
        }
        self.hear_far_end();
    }

    /// An output of the Z80: the card's own ports, the upper ROM selected, the RAM chosen.
    fn output(&mut self, address: u16, value: u8) {
        let [low, high] = address.to_le_bytes();
        match high {
            BOARD_PORTS => {
                if self.board.configure(value) {
                    self.requests.push(Request::Ram);
                }
            }
            PIC_PORTS if low == port::DATA => self.send(value),
            PIC_PORTS if Pic::answers(low) => {
                self.link.refused = None;
                match self.pic.write(low, value) {
                    Asked::Nothing => {}
                    Asked::Reset => self.restart_pic(),
                    Asked::ResetCpc => {
                        self.restart_pic();
                        self.link.held = Some(0);
                        self.requests.push(Request::Reset);
                    }
                }
            }
            _ => {}
        }
        if address & 0x2000 == 0 {
            self.board.select_rom(value);
            self.pic.select_rom(value);
        }
        if address & 0x8000 == 0 && value >= 0xc0 {
            self.board.bank(value);
        }
    }

    /// Whether the card answers an IN from `address`.
    fn answers(address: u16) -> bool {
        let [low, high] = address.to_le_bytes();
        high == BOARD_PORTS || high == PIC_PORTS && Pic::answers(low)
    }

    /// The byte an IN from `address` reads ([`Self::answers`]).
    fn input(&mut self, address: u16) -> u8 {
        let [low, high] = address.to_le_bytes();
        if high == BOARD_PORTS {
            return self.board.input();
        }
        if low == port::IMAGE_OPEN {
            self.link.refused = None;
            self.open_image();
        }
        if !self.pic.usb && matches!(low, port::DATA | port::CONTROL) && !matches!(self.far, FarEnd::Nothing) {
            self.listen(low == port::DATA);
        }
        self.pic.read(low, &self.firmware)
    }

    /// What a read of a ROM at `address` gets from the card: the PIC's ROM, a slot of the board.
    fn rom_at(&mut self, address: u16) -> Option<u8> {
        if address >= 0xc000 && self.pic.answers_rom() {
            return Some(self.pic.read_rom(&self.firmware, address & 0x3fff));
        }
        self.board.rom_at(address)
    }

    /// The memory read under way at `address` (`rom`: of a ROM): what the card answers, worked
    /// out once per read, as a read of the PIC's ROM changes what the next one gets.
    fn memory_read(&mut self, address: u16, rom: bool) -> Option<u8> {
        if let Some((served, byte)) = self.link.served {
            if served == address {
                return byte;
            }
        }
        let byte = match &mut self.link.held {
            Some(read) => {
                *read = read.saturating_add(1);
                Some(HELD[usize::from(*read > 1)])
            }
            None if rom => self.rom_at(address),
            // (not a read of a ROM yet, if it is to be one)
            None => return None,
        };
        self.link.served = Some((address, byte));
        byte
    }

    /// Whether the Z80's writes go to the RAM that is the slots.
    fn mirrors(&self) -> bool {
        self.board.ram_chosen() && self.mode() != Mode::Rom32
    }

    /// It only looks for the I/O of the Z80, but while one of its ROMs is where the Z80 may read
    /// one (`upper_rom`: the upper ROM is paged in), while the Z80 may write in the RAM that is
    /// its slots, and while it holds it.
    fn rests(&self, upper_rom: bool) -> bool {
        self.link.held.is_none()
            && !self.mirrors()
            && !(upper_rom && self.pic.answers_rom())
            && self.board.rests(upper_rom)
    }
}

impl DeviceState for Ulifac {
    fn state_code(&self) -> [u8; 4] {
        *b"ULIF"
    }

    fn save_state(&self) -> Vec<u8> {
        encode_with_memory(&self.save_registers(), self.board.memory())
    }

    fn restore_state(&mut self, state: &[u8]) -> Result<(), String> {
        let (registers, memory): (Vec<u8>, _) = decode_with_memory(state, self.board.memory().len())?;
        self.restore_registers(&registers)?;
        self.board.memory_mut().copy_from_slice(memory);
        Ok(())
    }

    fn memory(&self) -> Option<&[u8]> {
        Some(self.board.memory())
    }

    fn memory_mut(&mut self) -> Option<&mut [u8]> {
        Some(self.board.memory_mut())
    }

    fn save_registers(&self) -> Vec<u8> {
        encode_state(&(self.board.save_registers(), &self.pic, &self.usb, &self.link))
    }

    /// The key stays: what was written on it since is not taken back.
    fn restore_registers(&mut self, state: &[u8]) -> Result<(), String> {
        let (board, pic, usb, link): (Vec<u8>, Pic, SerialCh376, Link) = decode_state(state)?;
        if !pic.is_sound() {
            return Err("the ULIfAC: not a state of its microcontroller".to_owned());
        }
        self.board.restore_registers(&board)?;
        (self.pic, self.link, self.opened, self.unstored) = (pic, link, None, None);
        self.usb.restore_from(usb);
        Ok(())
    }

    /// The key is the host's: what a replay reads or writes in a file open on it is no more what
    /// the run did, as the run wrote on it. So is what is exchanged by the serial port.
    fn replayable(&self) -> Result<(), String> {
        let far_rests = match &self.far {
            FarEnd::Nothing => true,
            FarEnd::Pc(pc) => pc.rests(),
            FarEnd::Wifi(wifi) => wifi.rests(),
            FarEnd::Socket(_) => false,
        };
        match (self.usb.chip.has_file_open(), far_rests) {
            (true, _) => Err("the ULIfAC has a file open on its key".to_owned()),
            (_, false) => Err("what the ULIfAC's serial port is connected to is the host's".to_owned()),
            _ => Ok(()),
        }
    }

    fn host_writes(&self) -> u64 {
        self.usb.chip.host_writes()
    }
}

impl ExpansionDevice for Ulifac {
    fn name(&self) -> &'static str {
        Self::NAME
    }

    bemu_chips::device_state_hooks!();

    fn take_notice(&mut self) -> Option<String> {
        self.usb.chip.take_notice().or_else(|| self.notices.pop())
    }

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
                self.link.read_latch = self.input(address);
            }
            port.drive_data(self.link.read_latch);
        }
        if let Some((address, value)) = port.memory_write_started().filter(|_| self.mirrors()) {
            self.board.ram_written(address, value);
        }
        match port.memory_read() {
            Some(address) => {
                let rom = !port.get_pin(ExpansionPin::Neg_ROMEN);
                if let Some(byte) = self.memory_read(address, rom) {
                    port.replace_memory(byte);
                }
            }
            None => self.link.served = None,
        }
    }

    /// The PIC starts again with the CPC; the board stays as it was configured.
    fn reset(&mut self) {
        self.restart_pic();
        self.board.select_rom(0);
        self.board.bank(0xc0);
        (self.link.held, self.link.served) = (None, None);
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
    use bemu_media::volume;

    /// A card in `mode` whose slot `n` is full of `n`, every slot enabled.
    fn card(chosen: RomMode, board: bool) -> Ulifac {
        let mut card = Ulifac::new(chosen, board);
        for slot in 0..SLOTS {
            card.set_rom(slot, Some(&[slot; ROM_SIZE])).unwrap();
        }
        card
    }

    /// A folder of the host with `files`, as the key.
    fn key(name: &str, files: &[(&str, &[u8])]) -> (std::path::PathBuf, Box<dyn Volume>) {
        let folder = std::env::temp_dir().join(format!("bemu-ulifac-{}-{name}", std::process::id()));
        let _ = std::fs::remove_dir_all(&folder);
        std::fs::create_dir_all(&folder).unwrap();
        for (file, content) in files {
            std::fs::write(folder.join(file), content).unwrap();
        }
        let key = volume::open(&folder, volume::FolderWrites::Kept).unwrap();
        (folder, key)
    }

    fn sent(card: &mut Ulifac, bytes: &[u8]) {
        bytes.iter().for_each(|&byte| card.output(0xfbd0, byte));
    }

    fn received(card: &mut Ulifac) -> Vec<u8> {
        std::iter::from_fn(|| (card.input(0xfbd1) == 0xff).then(|| card.input(0xfbd0))).collect()
    }

    /// The utility of the PC at the other end: its commands go out by the port, what it answers is
    /// read there, and a program's bytes come by whole rings, asked by the reads themselves.
    #[test]
    fn a_pc_serves_its_folder() {
        let program: Vec<u8> = (0..3_000_u32).map(|at| (at % 251) as u8).collect();
        let disc = DiscImage::formatted_data();
        let (folder, files) = key("far-pc", &[("PROG", &program), ("GAME.DSK", &disc.to_bytes())]);
        let mut card = Ulifac::new(RomMode::Rom32, false);
        card.connect(FarEnd::Pc(Pc::new(files)));
        assert!(card.replayable().is_ok());
        sent(&mut card, b"\x5a\x04PROG");
        let opened = received(&mut card);
        assert_eq!((opened.len(), opened[0], &opened[129..]), (132, 0, &[0, 0xb8, 0x0b][..]));
        card.output(0xfbd1, control::BURST);
        let read: Vec<u8> = (0..3_000).map(|_| card.input(0xfbd0)).collect();
        assert!(read == program);
        // the code of direct mode 2 is the ROM's
        card.output(0xfbd1, control::BURST_OFF);
        sent(&mut card, &[0x62]);
        let code = received(&mut card);
        assert_eq!((code.len(), &code[..]), (0x16c, &Firmware::embedded().rom()[DIRECT_MODE_2]));
        // the disc image it chose is the FDC's
        sent(&mut card, b"\x67\x08GAME.DSK");
        assert_eq!(received(&mut card), [0]);
        assert!(card.take_requests().is_empty());
        card.output(0xfbd1, control::FDC_TOGGLE);
        assert!(matches!(&card.take_requests()[..], [Request::Disc(Some(_))]));
        std::fs::remove_file(folder.join("GAME.DSK")).unwrap();
        card.store_image(&disc, 0).unwrap();
        assert!(folder.join("GAME.DSK").exists());
        // once the USB key is what the port has, the PC hears nothing
        card.output(0xfbd1, control::USB_TOGGLE);
        sent(&mut card, &[0x62]);
        assert!(received(&mut card).is_empty());
        std::fs::remove_dir_all(folder).unwrap();
    }

    /// A real network: the reads that wait wait for it, and give up on one that says nothing.
    #[test]
    fn a_socket_is_waited_for() {
        use bemu_base::serial_link::TcpLink;
        use std::io::{Read, Write};
        let server = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let mut card = Ulifac::new(RomMode::Rom32, false);
        card.connect(FarEnd::Socket(Box::new(TcpLink::connect(server.local_addr().unwrap()).unwrap())));
        assert!(card.replayable().is_err());
        let (mut peer, _) = server.accept().unwrap();
        let answering = std::thread::spawn(move || {
            let mut asked = [0; 2];
            peer.read_exact(&mut asked).unwrap();
            peer.write_all(&[asked[0] + 1]).unwrap();
            peer.write_all(&[7; RING as usize]).unwrap();
            (asked, peer)
        });
        card.output(0xfbd1, control::WAITING_READS);
        sent(&mut card, b"a");
        card.output(0xfbd1, control::BURST);
        assert_eq!(card.input(0xfbd0), b'b');
        let (asked, _peer) = answering.join().unwrap();
        assert_eq!(asked, [b'a', NEXT_BLOCK]);
        assert!((1..2_899).all(|_| card.input(0xfbd0) == 7));
        card.output(0xfbd1, control::WAITING_READS);
        let start = Instant::now();
        // (the one byte of the answers left over, then nothing)
        assert_eq!([(); 3].map(|()| card.input(0xfbd0))[1..], [0, 0]);
        assert!((NETWORK..NETWORK * 5).contains(&start.elapsed()));
        let start = Instant::now();
        assert!((0..100).all(|_| card.input(0xfbd0) == 0));
        assert!(start.elapsed() < NETWORK, "not waited for again");
    }

    #[test]
    fn the_ports_are_the_boards_and_the_pics() {
        let mut card = Ulifac::new(RomMode::Rom32, false);
        // the board's by their high byte, as the ROM writes them (OUT (C),C)
        for port in [0xef00_u16, 0xefc4, 0xefff] {
            card.output(port, 51);
            assert!(card.lower() && Ulifac::answers(port), "{port:04X}");
            card.output(port, 50);
        }
        // the Gate Array, the CRTC, the ROM number, the FDC
        for port in [0xee00_u16, 0x7f00, 0xbc00, 0xdf00, 0xfb7e, 0xfad0, 0xfbe0] {
            card.output(port, 51);
            assert!(!card.lower() && !Ulifac::answers(port), "{port:04X}");
        }
        assert!(Ulifac::answers(0xfbd0) && Ulifac::answers(0xfbdf) && Ulifac::answers(0xfbc8));
        card.output(0xefc4, 196);
        assert_eq!(card.input(0xef00), 1, "the RAM mode");
        card.output(0xfbd2, 6);
        assert_eq!((card.rom_number(), card.input(0xfbd8)), (6, 6));
    }

    #[test]
    fn without_a_key_the_serial_port_is_for_who_takes_it() {
        let mut card = Ulifac::new(RomMode::Rom32, false);
        assert_eq!((card.input(0xfbd1), card.waiting()), (1, 0));
        assert_eq!(card.receive(b"ok"), 2);
        assert_eq!(received(&mut card), b"ok");
        sent(&mut card, b"AT\r\n");
        assert_eq!(card.take_sent(), b"AT\r\n");
        assert_eq!(card.take_sent(), b"");
        for byte in 0..=SENT_KEPT {
            card.output(0xfbd0, byte as u8);
        }
        let sent = card.take_sent();
        assert_eq!((sent.len(), sent[0], sent[SENT_KEPT - 1]), (SENT_KEPT, 1, 0), "the oldest went");
    }

    #[test]
    fn with_a_key_the_ch376_answers_in_the_ring() {
        let (folder, key) = key("ch376", &[("HELLO.BAS", b"10 PRINT")]);
        let mut card = Ulifac::new(RomMode::Rom32, false);
        card.plug_key(Some(key));
        assert!(card.has_key() && !card.usb());
        // |USB: the mode, then the chip is asked
        card.output(0xfbd1, control::USB_TOGGLE);
        card.output(0xfbd1, control::EMPTY);
        sent(&mut card, &[0x57, 0xab, 0x15, 0x06]);
        assert_eq!(received(&mut card), [0x51, 0x15], "done, and the key is there");
        sent(&mut card, &[0x57, 0xab, 0x31]);
        assert_eq!(received(&mut card), [0x14]);
        sent(&mut card, b"\x57\xab\x2f/HELLO.BAS\0");
        sent(&mut card, &[0x57, 0xab, 0x32]);
        assert_eq!(received(&mut card), [0x14]);
        // 128 bytes asked: what the file has, in one go
        sent(&mut card, &[0x57, 0xab, 0x3a, 0x80, 0x00]);
        assert_eq!(received(&mut card), [0x1d]);
        sent(&mut card, &[0x57, 0xab, 0x27]);
        assert_eq!(received(&mut card), b"\x0810 PRINT");
        assert!(card.usb() && card.take_sent().is_empty());
        std::fs::remove_dir_all(folder).unwrap();
    }

    #[test]
    fn the_disc_image_named_goes_in_the_drive_and_comes_back_written() {
        let disc = bemu_media::disc_image::DiscImage::formatted_data();
        let (folder, key) = key("image", &[("GAME.DSK", &disc.to_bytes()), ("NOT.DSK", b"no disc")]);
        let mut card = Ulifac::new(RomMode::Rom32, false);
        card.plug_key(Some(key));
        card.output(0xfbd1, control::USB_TOGGLE);
        let name = |card: &mut Ulifac, name: &[u8]| {
            card.output(0xfbd9, 1);
            name.iter().chain(&[0]).for_each(|&byte| card.output(0xfbd5, byte));
        };
        // |MG then |FDC
        name(&mut card, b"NONE.DSK");
        card.output(0xfbd1, control::FDC_TOGGLE);
        assert_eq!(card.input(0xfbc2), 0, "not found");
        assert!(card.take_requests().is_empty());
        name(&mut card, b"NOT.DSK");
        assert_eq!(card.input(0xfbc2), 0);
        assert!(card.take_notice().is_some_and(|notice| notice.starts_with("the ULIfAC: NOT.DSK: ")));
        name(&mut card, b"GAME.DSK");
        assert_eq!(card.input(0xfbc2), 1);
        assert!(matches!(card.take_requests()[..], [Request::Disc(Some(_))]));
        assert!(card.has_image_mounted() && card.take_requests().is_empty());
        // read again, it stays as it is in the drive
        assert_eq!(card.input(0xfbc2), 1);
        assert!(card.take_requests().is_empty() && card.keeps_image());
        // the image forgotten (a file was written): looked for again by itself
        card.output(0xfbd1, control::FORGET_IMAGE);
        assert!(matches!(card.take_requests()[..], [Request::Disc(Some(_))]));
        let mut written = disc.clone();
        written.write_sector_bytes(0, 0, 0, 0, 0, &[0x42]).unwrap();
        card.store_image(&written, 1).unwrap();
        assert_eq!(std::fs::read(folder.join("GAME.DSK")).unwrap(), written.to_bytes());
        assert_eq!(card.host_writes(), 1);
        // the emulation off: the drive is left empty
        card.output(0xfbd1, control::FDC_OFF);
        assert!(matches!(card.take_requests()[..], [Request::Disc(None)]));
        assert!(!card.has_image_mounted() && card.store_image(&written, 2).is_err());
        assert!(card.take_notice().is_some() && card.refused_to_store(2) && !card.refused_to_store(3), "told once");
        // a program opens it with the emulation off: the drive has it once it is on
        card.output(0xfbd1, control::FORGET_IMAGE);
        assert_eq!(card.input(0xfbc2), 1);
        assert!(card.take_requests().is_empty());
        card.output(0xfbd1, control::FDC_TOGGLE);
        assert!(matches!(card.take_requests()[..], [Request::Disc(Some(_))]));
        std::fs::remove_dir_all(folder).unwrap();
    }

    #[test]
    fn a_reset_restarts_the_pic_and_leaves_the_board() {
        let mut card = card(RomMode::Dual, true);
        card.output(0xef00, 51);
        card.output(0xef00, 153);
        card.output(0xdf00, 9);
        card.output(0x7f00, 0xc4);
        card.receive(b"z");
        card.output(0xfbd1, 14);
        card.output(0xfbd2, 6);
        card.reset();
        assert_eq!((card.mode(), card.lower(), card.mapping(), card.waiting()), (Mode::Dual, true, 3, 0));
        assert_eq!((card.speed(), card.rom_number()), (1_065_600, 6), "what the EEPROM keeps");
        assert_eq!(card.rom_at(0xc000), Some(3), "upper ROM 0, mapped");
        assert!(!card.mirrors());
    }

    #[test]
    fn control_c8_holds_the_z80_until_the_machine_is_reset() {
        let mut card = Ulifac::new(RomMode::Rom32, false);
        // |SW: the button, then the reset
        card.output(0xef5a, 90);
        card.output(0xfbd1, control::RESET_ALL);
        assert!(matches!(card.take_requests()[..], [Request::Ram, Request::Reset]));
        assert_eq!(card.mode(), Mode::Rom32);
        assert!(!card.rests(false));
        assert_eq!([0x4000, 0x4001, 0x0038].map(|address| card.memory_read(address, false)), [Some(0xf3), Some(0x76), Some(0x76)]);
        card.reset();
        assert_eq!(card.memory_read(0x4000, false), None);
    }

    #[test]
    fn it_rests_while_nothing_of_it_is_read_or_written() {
        let mut card = Ulifac::new(RomMode::Rom32, false);
        assert!(card.rests(true) && card.rests(false));
        card.output(0xdf00, 5);
        assert!(card.rests(false) && !card.rests(true), "its own ROM");
        card.output(0xdf00, 0);
        card.output(0x7f00, 0xc4);
        assert!(!card.rests(false), "the RAM that is its slots");
        card.output(0x7f00, 0xc0);
        assert!(card.rests(true));
    }

    #[test]
    fn its_state_comes_back() {
        let mut card = card(RomMode::Dual, true);
        card.output(0xef00, 51);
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
        let read = |port: &mut ExpansionPort, address, rom: bool| {
            let side = CpcSide { address, mreq: false, rd: false, romen: !rom, ramrd: rom, ..idle() };
            // (a read lasts: the byte is worked out once)
            port.tick_with(side);
            port.tick_with(side);
            let read = port.get_pin(ExpansionPin::ROMDIS).then(|| port.data());
            port.tick_with(idle());
            read
        };
        assert_eq!(read(&mut port, 0xc000, true), Some(9));
        assert_eq!(read(&mut port, 0xc000, false), None, "the RAM under the ROM");
        assert_eq!(read(&mut port, 0x0038, true), None, "the CPC's firmware");
        // the PIC's ROM: the jump of |HELP brings its overlay, read once per read
        let firmware = Firmware::embedded();
        out(&mut port, 0xdf00, 5);
        assert_eq!(read(&mut port, 0xc15d, true), Some(0xc0));
        assert_eq!(read(&mut port, 0xc000, true), Some(firmware.overlay(1)[0]));
        // a write in the RAM chosen goes to the slot
        let mut port = ExpansionPort::default();
        port.plug(Box::new(Ulifac::new(RomMode::Rom32, false)));
        out(&mut port, 0x7f00, 0xc5);
        port.tick_with(CpcSide { address: 0x4001, data: 0x77, mreq: false, wr: false, ..idle() });
        port.tick_with(idle());
        assert_eq!(port.device_mut::<Ulifac>().unwrap().rom(1)[1], 0x77);
    }
}
