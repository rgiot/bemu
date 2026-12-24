//! The CPC+ ASIC (Amstrad 40489), apart from its CRTC (`crtc/asic.rs`, CRTC type 3), its PPI
//! (`ppi.rs`, set up for it by the motherboard) and the classic part of its Gate Array (`ga.rs`):
//! the cartridge, the lock of the new features, the register page mapped at &4000-&7FFF, the
//! programmable raster interrupt, the screen split, the vectored interrupts, the 3 sound "DMA"
//! channels, and on the pixel side ([`AsicVideo`], owned by the Gate Array) the 4096 colour
//! palette, the 16 hardware sprites and the soft scroll.
//!
//! References: the "Arnold V" specification issue 1.5 (Amstrad, 1990), Kevin Thacker's
//! "Extra CPC Plus Hardware Information" (tests on a real 6128+), Quasar CPC's ASIC articles
//! (OffseT, SNN, Zik).

use bemu_base::chip::{Chip, PinsBuffer, ReadAddressChip, ReadDataChip};
use bemu_base::shortcut::Shortcuts;

use crate::memory::Bank;
use crate::z80::{Z80Pin, Z80};

/// A ROM cartridge: up to 32 pages of 16K (a 512K EPROM). A smaller EPROM leaves its upper
/// address lines unconnected: its pages repeat.
#[derive(Clone, serde::Serialize, serde::Deserialize)]
pub struct Cartridge {
    pages: Vec<Box<Bank>>,
    /// The CPR's chunks other than its pages, `(code, data)`: the debug information an assembler
    /// wrote (REMU, BRKC...), as in a snapshot.
    chunks: Vec<(String, Vec<u8>)>,
}

impl std::fmt::Debug for Cartridge {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "Cartridge({} pages)", self.pages.len())
    }
}

impl Cartridge {
    /// A cartridge image (`.cpr`: a RIFF "AMS!" file of `cbNN` chunks).
    pub(crate) fn from_cpr(bytes: &[u8]) -> Result<Self, String> {
        let cpr = cpclib_cpr::Cpr::from_buffer(bytes.to_vec())?;
        let count = cpr
            .banks()
            .iter()
            .map(|bank| usize::from(bank.number()) + 1)
            .max()
            .unwrap_or(0);
        if count == 0 {
            return Err("a cartridge without any page".to_owned());
        }
        // the EPROMs are 2^n pages: the missing pages of the image read as erased
        let mut pages = vec![Box::new(Bank::from_bytes(&[])); count.next_power_of_two()];
        for bank in cpr.banks() {
            *pages[usize::from(bank.number())] = Bank::from_bytes(bank.data());
        }
        let chunks = cpr
            .extra()
            .iter()
            .map(|chunk| (chunk.code().as_str().to_owned(), chunk.data().to_vec()))
            .collect();
        Ok(Self { pages, chunks })
    }

    /// A cartridge as the bytes of its ROM, page after page (`.bin`).
    pub fn from_rom(bytes: &[u8]) -> Result<Self, String> {
        if bytes.is_empty() {
            return Err("an empty cartridge".to_owned());
        }
        let pages = bytes.chunks(0x4000).map(|page| Box::new(Bank::from_bytes(page))).collect();
        Ok(Self { pages, chunks: Vec::new() })
    }

    /// The cartridge copied to a cartridge of 512K of RAM: what it leaves of it is erased, where
    /// a smaller EPROM would show its pages again.
    pub fn in_ram(mut self) -> Self {
        self.pages.resize_with(32, || Box::new(Bank::from_bytes(&[])));
        self
    }

    /// `bytes` written from `address` (page * &4000 + offset) of a cartridge whose memory is RAM;
    /// what goes past its end is lost.
    pub fn write(&mut self, address: u32, bytes: &[u8]) {
        use crate::memory::Writeable;
        for (address, &byte) in (address as usize..).zip(bytes) {
            if let Some(page) = self.pages.get_mut(address >> 14) {
                page.write((address & 0x3fff) as u16, byte);
            }
        }
    }

    /// A cartridge image, or the first one (or `entry`) of a zip archive.
    pub fn from_bytes(bytes: &[u8], name: &str, entry: Option<&str>) -> Result<Self, String> {
        if bytes.starts_with(b"PK\x03\x04") {
            let (entry_name, data) =
                bemu_media::disc_image::zip_entry_with(bytes, entry, &["cpr"], "cartridge (.cpr)")
                    .map_err(|e| format!("{name}: {e}"))?;
            return Self::from_cpr(&data).map_err(|e| format!("{name}#{entry_name}: {e}"));
        }
        Self::from_cpr(bytes).map_err(|e| format!("{name}: {e}"))
    }

    /// A cartridge file: `game.cpr`, `games.zip` (its first cartridge) or `games.zip#game.cpr`.
    #[cfg(not(target_arch = "wasm32"))]
    pub fn load_file(spec: &str) -> Result<Self, String> {
        let (path, entry) = bemu_media::disc_image::split_disc_spec(spec);
        let bytes = std::fs::read(path).map_err(|e| format!("{path}: {e}"))?;
        Self::from_bytes(&bytes, path, entry)
    }

    /// The system cartridge of the 6128+ and 464+ (firmware, BASIC, AMSDOS, Burnin' Rubber),
    /// in the language of `layout`: English, French (AZERTY firmware) or Spanish (English for a
    /// language Amstrad made no cartridge in).
    pub fn system(layout: bemu_input::keyboard::KeyboardLayout) -> Self {
        use bemu_input::keyboard::KeyboardLayout;
        let image: &[u8] = match layout {
            KeyboardLayout::French => bemu_base::roms::PLUS_SYSTEM_FR.get(),
            KeyboardLayout::Spanish => bemu_base::roms::PLUS_SYSTEM_ES.get(),
            KeyboardLayout::Uk | KeyboardLayout::Danish => bemu_base::roms::PLUS_SYSTEM_UK.get(),
        };
        Self::from_cpr(image).expect("the embedded system cartridge")
    }

    /// Page `number` as the cartridge's address lines see it.
    /// The CPR's chunks other than its pages, `(code, data)`: REMU, BRKC... (see
    /// `bemu_snapshot::snapshot::breakpoints_of_cartridge`).
    pub fn chunks(&self) -> &[(String, Vec<u8>)] {
        &self.chunks
    }

    pub fn page(&self, number: u8) -> &Bank {
        &self.pages[usize::from(number) % self.pages.len()]
    }

    pub fn page_count(&self) -> usize {
        self.pages.len()
    }
}

/// The sequence written to the CRTC's select register (&BCxx) that opens the lock, after a
/// non-zero byte then a zero (Arnold V 2.11): 13 bytes the ASIC's shift registers check, then the
/// "STATE" byte, &CD to open the lock and any other value to close it, then the "EOK" byte, any
/// value, which takes the ASIC out of the sequence and gives the CRTC's register selection back
/// (the user's notes on RMR2; Roudoudou's atboot cartridge sends &87 there and the real 6128+
/// opens, as ACE-DL does). The usual &EE is kept here as the EOK byte the sequence is written with.
const UNLOCK_SEQUENCE: [u8; 15] = [
    0xff, 0x77, 0xb3, 0x51, 0xa8, 0xd4, 0x62, 0x39, 0x9c, 0x46, 0x2b, 0x15, 0x8a, 0xcd, 0xee,
];

#[derive(Debug, Clone, Copy, PartialEq, serde::Serialize, serde::Deserialize)]
enum LockSequence {
    /// Waiting for a non-zero byte.
    Idle,
    /// A non-zero byte: a zero then starts the sequence.
    NonZero,
    /// That many bytes of the sequence matched.
    Matched(usize),
}

/// What the analogue inputs read with nothing plugged (Kevin Thacker's 6128+).
const ADC_IDLE: [u8; 8] = [0x3f, 0x3f, 0x3f, 0x3f, 0x3f, 0x00, 0x3f, 0x00];

/// The size of a snapshot's "CPC+" chunk (Kevin Thacker's snapshot format, version 3).
pub(crate) const SNAPSHOT_CHUNK_LEN: usize = 0x8f8;

/// Microseconds from the moment the line is PRI's while HSYNC is on to the programmable raster
/// interrupt, whatever the HSYNC's width. ACE-DL and AMSpiriT agree (a HALT on PRI 1 with R2=46
/// wakes into &0038 at C0=52 of line 1 for widths 3, 6 and 14); CPCSE's min(width, 7) and the
/// "10 us" of "Extra CPC Plus Hardware Information" ("to be checked") are later.
const RASTER_INTERRUPT_DELAY: u8 = 2;

/// Microseconds added between the last fetch of a line and the executions. The user's real 6128+
/// shows the DMA's flags and interrupts 3 us later than the fetches alone put them, the raster
/// interrupt being where it was (PLUSDMA: the first flag 40 us after the PRI interrupt with one
/// channel, 42-44 with three; PLUSDMA2: the DMA interrupt's rectangle 3 us right of the PRI's).
const DMA_EXECUTE_DELAY_US: u8 = 3;

/// Microseconds a DMA LOAD lasts (Arnold V 2.6: "at least 8 cycles").
const DMA_LOAD_US: u8 = 8;

/// Microseconds a CPU access to the PPI that starts with a LOAD's hold of the PSG delays it.
const PSG_ACCESS_FIRST_US: u8 = 2;

/// Ticks (mode 2 pixels) between a write to a sprite's magnification and the sprite drawn with
/// it (a write to its position or pixels acts at once). Roudoudou's stress test, against ACE-DL:
/// a sprite switched off and on again during the line by its magnification is cut 4 pixels (a
/// read of the ASIC) right of where the same writes to its Y cut it (3 or 5 leave a pixel either
/// way).
const MAGNIFICATION_WRITE_DELAY_TICKS: u8 = 4;

/// FITTED: ticks (mode 2 pixels) between a write to the ASIC's palette registers (&6400-&643F)
/// and the colours displayed with it, further than the Gate Array's lookup
/// (`PALETTE_LOOKUP_LAG_TICKS` less `PLUS_PIXELS_SOONER_TICKS` on the Plus). Roudoudou's
/// atboot, dma, split and stress tests, against ACE-DL, have every such colour change where ACE
/// has it with 2 (1 or 3 leave them a pixel off; it was 1 on the older board, which counted it
/// from another step of its tick). A write through the Gate Array's port goes its own way (see
/// `ga40010::PLUS_INK_TICKS`).
const PALETTE_WRITE_DELAY_TICKS: u8 = 2;

/// Ticks between the Z80 taking the data of a read of a sprite's pixels and the ASIC losing its
/// own read of them to it (a write loses it as it lands): with two test cartridges in ACE-DL, the
/// slot of 4 pixels lost is the one after the one bemu lost without it, and whole.
const SPRITE_READ_TAKEN_DELAY_TICKS: u8 = 3;

/// A DMA channel seen from outside (see [`Asic::dma_channels`]).
#[derive(Debug, Clone, Copy, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct DmaState {
    /// SAR: the next instruction's address.
    pub address: u16,
    /// PPR: a PAUSE tick is this + 1 HSYNCs.
    pub prescaler: u8,
    pub enabled: bool,
    /// PAUSE ticks left.
    pub pause: u16,
    /// REPEAT's counter.
    pub loop_count: u16,
    /// The channel requests an interrupt.
    pub interrupt: bool,
}

/// A hardware sprite seen from outside (see [`AsicVideo::sprite`]).
#[derive(Debug, Clone, Copy)]
pub struct SpriteState<'a> {
    /// Its position, in the ASIC's coordinates (X 10 bits, Y 9 bits).
    pub x: u16,
    pub y: u16,
    /// The magnification: 0 hides it, 1 / 2 / 3 make each pixel 1 / 2 / 4 wide or high.
    pub zoom_x: u8,
    pub zoom_y: u8,
    /// Its 16 x 16 pens (0: transparent, n: sprite colour n, palette entry 16 + n).
    pub pixels: &'a [u8; 256],
}

impl SpriteState<'_> {
    /// Shown: neither magnification is 0.
    pub fn shown(&self) -> bool {
        self.zoom_x != 0 && self.zoom_y != 0
    }
}

/// One sound "DMA" channel (Arnold V 2.6).
#[derive(Debug, Clone, Copy, Default, serde::Serialize, serde::Deserialize)]
struct DmaChannel {
    /// SAR: the next instruction (in the base 64K, word aligned).
    address: u16,
    /// PPR: a pause tick is this + 1 HSYNCs.
    prescaler: u8,
    enabled: bool,
    /// Ticks of PAUSE left, and HSYNCs left in the current tick.
    pause: u16,
    pause_hsyncs: u8,
    /// REPEAT's counter and the instruction after it.
    loop_count: u16,
    loop_address: u16,
    /// The instruction fetched this line, and the microsecond it is executed at.
    fetched: Option<u16>,
    execute_at: u8,
}

/// The CPC+ ASIC's own registers and machinery (the cartridge is fitted to the memory, the video
/// side is the Gate Array's [`AsicVideo`]).
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct Asic {
    lock: LockSequence,
    last_select: u8,
    unlocked: bool,
    /// PRI: the raster interrupt line (0: the Gate Array's interrupts instead).
    pri: u8,
    /// SPLT, SSA: the screen split line (0: none) and the address after it.
    splt: u8,
    ssa: u16,
    /// IVR: bits 7-3 of the interrupt vector; bit 0 clear, the DMA interrupts are cleared by the
    /// acknowledge.
    ivr: u8,
    dma: [DmaChannel; 3],
    /// DMA interrupt requests, bit n for channel n.
    dma_interrupts: u8,
    /// The last acknowledge was for the raster interrupt (DCSR bit 7).
    raster_acknowledged: bool,
    /// The Gate Array's interrupt request (R52 or PRI), as last seen outside an acknowledge.
    ga_interrupt: bool,
    /// The Z80's last bus cycle was an opcode fetch (/M1 low), of a prefix byte, and came
    /// after the fetch of a prefix byte: what the ASIC saw on the bus (see [`Self::bus_cycle`]).
    #[serde(default)]
    last_fetch: (bool, bool, bool),
    /// The CRTC's HSYNC at the previous microsecond.
    hsync: bool,
    /// The line was PRI's while HSYNC was on, at the previous microsecond.
    raster_match: bool,
    /// HSYNC was on during the last character (C0=R0) of the line that just ended.
    hsync_at_line_end: bool,
    /// Microseconds before the programmable raster interrupt.
    raster_countdown: Option<u8>,
    /// Microseconds since the HSYNC started, while the DMA channels work.
    dma_us: Option<u8>,
    /// The channels active on this line, and the microsecond their last execution ends.
    dma_active: [bool; 3],
    dma_end: u8,
    /// The microseconds of the DMA's line (bit n: `dma_us` n) a LOAD holds the PSG in, and the
    /// first of each LOAD's.
    psg_busy: u64,
    psg_busy_first: u64,
    /// The last byte latched as the PSG's address through the PPI's lines (the PPI of a CPC+ is
    /// a part of the ASIC): what a DMA LOAD puts back. &FF (no register) until one is latched.
    #[serde(default = "no_psg_address")]
    psg_address: u8,
    /// The analogue inputs (6 bits each).
    adc: [u8; 8],
    /// The Z80 clocks the ASIC has held /WAIT low on an I/O cycle to its PPI (0: not holding),
    /// whether it has seen the PSG busy since it began, and whether /IORQ was low on the clock
    /// before (see [`Self::watch_io`]).
    #[serde(default)]
    io_hold_ticks: u32,
    #[serde(default)]
    io_hold_seen_busy: bool,
    #[serde(default)]
    iorq_seen: bool,
    /// The DMA's microsecond (`dma_us`) as the ASIC latched it on the Z80's clock before (see
    /// [`Self::watch_io`]).
    #[serde(default)]
    dma_us_latched: Option<u8>,
    /// The Z80's control and address pins as the ASIC sampled them on the Z80's last clock
    /// (see [`Self::watch_bus`]): all high until it first sees them.
    #[serde(default = "idle_z80_bus")]
    z80_bus: u64,
    /// Its own output pins (see [`AsicPin`]): the byte it answers a read with on D0-D7, /INT,
    /// /WAIT.
    #[serde(default = "idle_pins")]
    pins: PinsBuffer,
    /// The ASIC drives D0-D7: the Z80 cycle on its pins is one it answers (see
    /// [`Self::drive_data`]).
    #[serde(default)]
    data_driven: bool,
    /// The byte it drives is DCSR, which the DMA changes without the Z80 (see
    /// [`Self::microsecond`]).
    #[serde(default)]
    dcsr_driven: bool,
    /// A write of the Z80 to the register page, taken from its pins and not done yet: the
    /// address, the byte, the clocks left (see [`Self::clock`]).
    #[serde(default)]
    page_write: Option<(u16, u8, u8)>,
    /// The Z80 cycle on its pins is a read of data (not of an opcode): the sprite whose pixels
    /// it reads, if it reads some (see [`Self::data_read`]).
    #[serde(default)]
    data_read: Option<Option<usize>>,
    /// The upper ROM's number, as the ASIC latched it from a write to &DFxx: its own copy (a
    /// CPC has a latch on its board for it; a ROM board on the expansion port has another).
    #[serde(default)]
    rom_number: u8,
    /// A strap of the board: the machine has a disc drive, and ROM 7 is the cartridge's AMSDOS
    /// (see [`Self::cartridge_page_of_rom`]). Not a register: a reset keeps it.
    #[serde(default)]
    disc_rom: bool,
}

/// FITTED: the period of the Gate Array's sequencer on which a read of data by the Z80 counts
/// for the sprites (see `AsicVideo::cpu_data_access`): the one the board's memory answers the
/// Z80 on (its `MEMORY_READ_PERIOD`), where the older board told the ASIC of the read.
pub const DATA_READ_PERIOD: u8 = 10;

/// FITTED, NOT FROM A SCHEMATIC: the 16 MHz clocks between the Z80's clock on which the ASIC
/// finds /WR low on a write to its register page and the register's change, which comes on the
/// clock after them (5 clocks after that Z80 clock: a Z80 clock later, on the next 16 MHz clock).
/// The RAM takes a write on /MWE, a clock sooner. With this the palette and sprite registers
/// change on the pixels they change on in ACE-DL (Roudoudou's tests).
const PAGE_WRITE_CLOCKS: u8 = 4;

/// The ASIC's own outputs, as pins. (Its inputs are the Z80's pins, which it samples on each of
/// the Z80's clocks: see [`Asic::watch_bus`] and [`Asic::watch_io`]. The Gate Array, the CRTC
/// and the PPI of a CPC+ are inside the same chip and keep their own pin words.)
#[allow(non_camel_case_types)]
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
#[repr(u64)]
pub enum AsicPin {
    /// D0-D7: driven while the Z80 reads the ASIC (see [`Asic::drive_data`]): the vector of an
    /// interrupt acknowledge, a register of its page, its answer to an IN from its Gate Array's
    /// and CRTC's write-only ports.
    D0 = 1 << 0,
    D1 = 1 << 1,
    D2 = 1 << 2,
    D3 = 1 << 3,
    D4 = 1 << 4,
    D5 = 1 << 5,
    D6 = 1 << 6,
    D7 = 1 << 7,
    /// Low while a DMA channel requests an interrupt (wired with the Gate Array's /INT).
    Neg_INT = 1 << 8,
    /// Low while the ASIC holds an I/O cycle to its PPI (wired with the Gate Array's READY).
    Neg_WAIT = 1 << 9,
    /// The cartridge's five high address pins: which of its 32 pages of 16K the Z80 reads (the
    /// cartridge has the Z80's A0-A13 for the rest). The ASIC drives them from the Z80's A15
    /// and A14 and from its own registers:
    /// - in the last quarter (A15 and A14 high), the page of the upper ROM, out of its own
    ///   copy of the ROM number (see [`Asic::cartridge_page_of_rom`]);
    /// - elsewhere, the page of the lower ROM: RMR2's bits 2-0.
    ///
    /// Whether a ROM is read at all is the Gate Array's /ROMEN, as on the other CPCs.
    CART_A14 = 1 << 10,
    CART_A15 = 1 << 11,
    CART_A16 = 1 << 12,
    CART_A17 = 1 << 13,
    CART_A18 = 1 << 14,
}

impl From<AsicPin> for u64 {
    #[inline(always)]
    fn from(pin: AsicPin) -> Self {
        pin as u64
    }
}

/// The Z80 addresses the last quarter, the upper ROM's (A15 and A14 high).
const UPPER_QUARTER: u64 = Z80Pin::A15 as u64 | Z80Pin::A14 as u64;
/// Where CART_A14 is in the ASIC's pin word.
const CART_SHIFT: u32 = (AsicPin::CART_A14 as u64).trailing_zeros();

/// /INT and /WAIT high: nothing asked, nothing held.
fn idle_pins() -> PinsBuffer {
    const IDLE: u64 = AsicPin::Neg_INT as u64 | AsicPin::Neg_WAIT as u64;
    PinsBuffer(IDLE, IDLE)
}

impl Chip for Asic {
    type PinType = AsicPin;

    #[inline(always)]
    fn pins_buffer_mut(&mut self) -> &mut PinsBuffer {
        &mut self.pins
    }

    #[inline(always)]
    fn pins_buffer(&self) -> &PinsBuffer {
        &self.pins
    }

    /// /INT and /WAIT always; D0-D7 while the Z80 cycle the ASIC last sampled is a read it
    /// answers (see [`Asic::drive_data`]).
    #[inline(always)]
    fn driven_pins(&self) -> u64 {
        const D: u64 = 0xff;
        !D | if self.data_driven { D } else { 0 }
    }

    /// The ASIC has no clock of its own on the board: it works on the Z80's clocks
    /// ([`Asic::watch_bus`], [`Asic::watch_io`]) and on the CRTC's characters
    /// ([`Asic::microsecond`]), which the chip it is a part of gives it.
    fn must_execute_tick(&self) -> bool {
        false
    }

    fn execute_tick(&mut self) {}

    fn reset(&mut self) {
        Asic::reset(self);
    }
}

impl Default for Asic {
    fn default() -> Self {
        Self {
            lock: LockSequence::Idle,
            last_select: 0,
            unlocked: false,
            pri: 0,
            splt: 0,
            ssa: 0,
            // Arnold V has it "undefined at reset except that bit 0 will be set to 1", but ACE-DL
            // starts with that bit clear (&F0), and Kevin Thacker noted &FE on the bus after a
            // reset ("pritest"). Its other bits are left at 0: in interrupt mode 0 the vector is an
            // instruction, and the Z80 here does not run the ones with an operand (OR n, CP n) in
            // the program's place; it takes them for a RST &38, which Roudoudou's atboot sees.
            ivr: 0x00,
            dma: Default::default(),
            dma_interrupts: 0,
            raster_acknowledged: false,
            ga_interrupt: false,
            last_fetch: (false, false, false),
            hsync: false,
            raster_match: false,
            hsync_at_line_end: false,
            raster_countdown: None,
            dma_us: None,
            dma_active: [false; 3],
            dma_end: 0,
            psg_busy: 0,
            psg_busy_first: 0,
            psg_address: no_psg_address(),
            adc: ADC_IDLE,
            io_hold_ticks: 0,
            io_hold_seen_busy: false,
            iorq_seen: false,
            dma_us_latched: None,
            z80_bus: idle_z80_bus(),
            pins: idle_pins(),
            data_driven: false,
            dcsr_driven: false,
            page_write: None,
            data_read: None,
            rom_number: 0,
            disc_rom: false,
        }
    }
}

/// The line number the ASIC compares with PRI: C4 and C9's 3 bits, not wrapped at 256 (CPCSE
/// and AMSpiriT agree; "Extra CPC Plus Hardware Information" has 5 bits of C4, so a line n also
/// matched at n + 256). Prehistorik II (Plus) has R4=38 and PRI=40: the wrap gave it a second
/// raster interrupt at line 296, twice its handlers, and its text-box drawer was then
/// interrupted in the middle of its A' counter.
fn line_number(vcc: u8, vlc: u8) -> u16 {
    (u16::from(vcc & 0x3f) << 3) | u16::from(vlc & 7)
}

impl Asic {
    /// The reset line: the lock closes, the registers with a power-on reset are cleared (Arnold
    /// V appendix I), the DMA channels stop.
    pub fn reset(&mut self) {
        *self = Self {
            disc_rom: self.disc_rom,
            ..Self::default()
        };
    }

    /// The cartridge page the ASIC gives upper ROM `number`: 128-159 are the cartridge's 32
    /// pages, ROM 7 is AMSDOS (page 3) on a machine with a disc drive, any other number is
    /// BASIC (page 1). (Arnold V 2.8. How the ASIC of a 6128 Plus knows it has a drive was
    /// not traced: `disc_rom` stands for it.)
    #[inline]
    pub fn cartridge_page_of_rom(&self, number: u8) -> u8 {
        match number {
            0x80.. => number & 0x1f,
            7 if self.disc_rom => 3,
            _ => 1,
        }
    }

    /// The upper ROM's number, as the ASIC latched it.
    pub fn rom_number(&self) -> u8 {
        self.rom_number
    }

    /// The upper ROM's number set by no write of the Z80 (a snapshot, a debugger). The
    /// cartridge's address pins follow at once where the Z80 addresses the upper ROM.
    pub fn load_rom_number(&mut self, number: u8) {
        self.rom_number = number;
        if self.z80_bus & UPPER_QUARTER == UPPER_QUARTER {
            self.set_cartridge_page(self.cartridge_page_of_rom(number));
        }
    }

    /// The board's strap: the machine has a disc drive (see [`Self::cartridge_page_of_rom`]).
    pub fn set_disc_rom(&mut self, fitted: bool) {
        self.disc_rom = fitted;
    }

    /// See [`Self::set_disc_rom`].
    pub fn disc_rom(&self) -> bool {
        self.disc_rom
    }

    /// The cartridge page on CART_A14-CART_A18.
    #[inline(always)]
    pub fn cartridge_page(&self) -> u8 {
        (self.pins.1 >> CART_SHIFT) as u8 & 0x1f
    }

    #[inline(always)]
    fn set_cartridge_page(&mut self, page: u8) {
        self.pins.1 = (self.pins.1 & !(0x1f << CART_SHIFT)) | (u64::from(page & 0x1f) << CART_SHIFT);
    }

    /// The ROM number's latch and the cartridge's address pins, for the Z80's pins as just
    /// sampled (see [`AsicPin::CART_A14`]).
    ///
    /// The latch is open while the Z80 writes to &DFxx (/IORQ and /WR low, /M1 high, A13
    /// low), as the 74LS174 of a CPC's board or of a ROM board is. A ROM board keeps its own
    /// latch and takes the read over from the cartridge with ROMDIS: the board's concern
    /// (`Memory`), the ASIC drives its pins all the same.
    #[inline(always)]
    fn watch_rom_select(&mut self, cpu: &Z80, video: &AsicVideo) {
        const WRITE: u64 =
            Z80Pin::Neg_IORQ as u64 | Z80Pin::Neg_WR as u64 | Z80Pin::A13 as u64;
        let now = self.z80_bus;
        if now & WRITE == 0 && now & Z80Pin::Neg_M1 as u64 != 0 {
            self.rom_number = cpu.get_data_from_pins();
        }
        self.follow_cartridge_page(video);
    }

    /// The cartridge's address pins for the quarter of its memory the Z80 addresses, on its
    /// pins as just sampled (see [`AsicPin::CART_A14`]).
    #[inline(always)]
    fn follow_cartridge_page(&mut self, video: &AsicVideo) {
        let page = if self.z80_bus & UPPER_QUARTER == UPPER_QUARTER {
            self.cartridge_page_of_rom(self.rom_number)
        } else {
            video.rmr2 & 7
        };
        self.set_cartridge_page(page);
    }

    /// The new features are unlocked (RMR2 exists).
    pub fn unlocked(&self) -> bool {
        self.unlocked
    }

    /// A byte written to the CRTC's select register (&BCxx): the lock watches the sequence.
    /// Returns whether the lock changed.
    pub fn crtc_select_written(&mut self, value: u8) -> bool {
        let was = self.unlocked;
        let restart = |value: u8, last: u8| match (value, last) {
            (0, 0) => LockSequence::Idle,
            (0, _) => LockSequence::Matched(0),
            _ => LockSequence::NonZero,
        };
        self.lock = match self.lock {
            // the EOK byte, any value, ends the sequence: the lock opens with it, not before
            // (Kevin Thacker's acid test "asic RMR2 lock")
            LockSequence::Matched(n) if n + 1 == UNLOCK_SEQUENCE.len() => {
                self.unlocked |= self.last_select == UNLOCK_SEQUENCE[n - 1];
                restart(value, self.last_select)
            }
            // the STATE byte: &CD will open the lock, anything else closes it at once
            LockSequence::Matched(n) if n + 2 == UNLOCK_SEQUENCE.len() => {
                self.unlocked &= value == UNLOCK_SEQUENCE[n];
                LockSequence::Matched(n + 1)
            }
            LockSequence::Matched(n) if value == UNLOCK_SEQUENCE[n] => LockSequence::Matched(n + 1),
            _ => restart(value, self.last_select),
        };
        self.last_select = value;
        was != self.unlocked
    }

    /// The screen split as programmed: the line after which the display goes on from SSA.
    pub fn split(&self) -> Option<(u8, u16)> {
        (self.splt != 0).then_some((self.splt, self.ssa))
    }

    /// Analogue input `channel` (0-7) reads `value` (0-&3F; the joysticks and paddles of the
    /// analogue port, &3F or 0 with nothing plugged).
    pub fn set_analogue_input(&mut self, channel: usize, value: u8) {
        self.adc[channel & 7] = value & 0x3f;
    }

    /// A DMA LOAD holds the PSG: a CPU access to the PPI waits until it is free (Roudoudou's
    /// atboot and dma cartridges, ACE-DL and a real 6128+: atboot's wait-state loop locks onto the
    /// LOADs, dma's bars end where the LOAD lets their OUTs go). (The ASIC itself goes by the
    /// microsecond it latched, see [`Self::watch_io`].)
    #[cfg(test)]
    fn psg_busy(&self) -> bool {
        self.psg_busy_in(self.dma_us)
    }

    /// A LOAD holds the PSG in this microsecond of the DMA's line.
    fn psg_busy_in(&self, us: Option<u8>) -> bool {
        us.is_some_and(|us| us < 64 && self.psg_busy & (1u64 << us) != 0)
    }

    /// The ASIC watches the Z80's pins after each of its clocks: an I/O cycle to the PPI
    /// (/IORQ falling with /M1 high and A11 low) while a DMA LOAD has the PSG is held, /WAIT low
    /// and the PPI not selected (see [`Self::holds_io`]), until the LOAD lets the PSG go, in
    /// whole microseconds from the cycle's /IORQ. The Z80 looks at /WAIT on the cycle's wait state,
    /// its next clock, and stays on it while the pin is low. (/WAIT is wired: the Gate Array's
    /// READY pulls it too.)
    ///
    /// FITTED: the ASIC acts on the DMA's microsecond as it latched it on the Z80's clock
    /// before, the cycle's T1, while /IORQ falls on its T2. Taken on the clock /IORQ falls,
    /// the holds of Roudoudou's atboot and dma cartridges end a microsecond sooner than ACE-DL
    /// and a real 6128+ show (0.8 % of their pictures off): on their lines the LOAD lets the
    /// PSG go between the two clocks. Latched, each of dma's 32708 holds starts and ends on the
    /// clock it did when the board stopped the Z80 on that T1 (the cheat this replaces).
    pub fn watch_io(&mut self, iorq_n: bool, m1_n: bool, a11: bool) {
        // (a clock of the Z80: the levels before it, for `io_hold_changed`)
        self.save_pins_state();
        let starts = !iorq_n && !self.iorq_seen && m1_n && !a11;
        self.iorq_seen = !iorq_n;
        let us = self.dma_us_latched;
        self.dma_us_latched = self.dma_us;
        let busy = self.psg_busy_in(us);
        let held = self.io_hold_ticks != 0;
        let hold = if held {
            self.io_hold_seen_busy |= busy;
            // (an access in a LOAD's first microsecond has put the LOADs later: it waits for
            // them, if one is still to come on the line)
            busy || (!self.io_hold_seen_busy && self.psg_busy_ahead(us))
                || !self.io_hold_ticks.is_multiple_of(4)
        } else {
            let hold = busy && starts;
            if hold {
                self.psg_access_starts(us);
            }
            self.io_hold_seen_busy = self.psg_busy_in(us);
            hold
        };
        if hold {
            self.io_hold_ticks += 1;
        } else if held {
            self.io_hold_ticks = 0;
        }
        self.set_pin(AsicPin::Neg_WAIT, !hold);
    }

    /// /WAIT moved on the Z80's last clock: the hold of an I/O cycle began or ended (see
    /// [`Self::holds_io`]).
    #[inline(always)]
    pub fn io_hold_changed(&self) -> bool {
        (self.pins.0 ^ self.pins.1) & AsicPin::Neg_WAIT as u64 != 0
    }

    /// The ASIC holds an I/O cycle to its PPI (its /WAIT pin low): the PPI, a part of the ASIC
    /// on a CPC+, is not selected until it lets the cycle go.
    #[inline(always)]
    pub fn holds_io(&self) -> bool {
        !self.get_pin(AsicPin::Neg_WAIT)
    }

    /// /INT follows the DMA channels' requests.
    #[inline]
    fn drive_int(&mut self) {
        let requested = self.dma_interrupts != 0;
        self.set_pin(AsicPin::Neg_INT, !requested);
    }

    /// A LOAD holds the PSG in this microsecond of the DMA's line or a later one.
    fn psg_busy_ahead(&self, us: Option<u8>) -> bool {
        us.is_some_and(|us| us < 64 && self.psg_busy >> us != 0)
    }

    /// A CPU access to the PPI starts: in a LOAD's first microsecond it goes first and that
    /// LOAD and the ones after it wait 2 us, the access waiting for them (dma: the first bar of
    /// each step is 2 us longer, the second channel's LOAD later too, as ACE-DL draws them).
    fn psg_access_starts(&mut self, us: Option<u8>) {
        let Some(us) = us.filter(|&us| us < 64) else {
            return;
        };
        if self.psg_busy_first & (1u64 << us) == 0 {
            return;
        }
        let before = (1u64 << us) - 1;
        let later = |mask: u64| (mask & before) | ((mask & !before) << PSG_ACCESS_FIRST_US);
        self.psg_busy = later(self.psg_busy);
        self.psg_busy_first = later(self.psg_busy_first);
        self.dma_end += PSG_ACCESS_FIRST_US;
    }

    /// A DMA channel requests an interrupt (the /INT pin low).
    #[inline(always)]
    pub fn dma_interrupt(&self) -> bool {
        !self.get_pin(AsicPin::Neg_INT)
    }

    /// PRI: the line of the programmable raster interrupt (0: none, the Gate Array's).
    pub fn pri(&self) -> u8 {
        self.pri
    }

    /// SPLT: the line of the split screen (0: none).
    pub fn splt(&self) -> u8 {
        self.splt
    }

    /// IVR: the interrupt vector's bits 7-3, bit 0 the DMA interrupts' automatic clear.
    pub fn ivr(&self) -> u8 {
        self.ivr
    }

    /// The DMA channels as they stand (the debugger's ASIC window).
    pub fn dma_channels(&self) -> [DmaState; 3] {
        std::array::from_fn(|n| {
            let channel = &self.dma[n];
            DmaState {
                address: channel.address,
                prescaler: channel.prescaler,
                enabled: channel.enabled,
                pause: channel.pause,
                loop_count: channel.loop_count,
                interrupt: self.dma_interrupts & (1 << n) != 0,
            }
        })
    }

    /// The ASIC watches the Z80's pins after each of its clocks (it is wired to all of them on a
    /// CPC+) and finds the Z80's bus cycles there itself, comparing them with its sample of the
    /// clock before:
    /// - a cycle ends when /MREQ or /IORQ rises: an opcode fetch (/M1 low, /RFSH high, its byte
    ///   still on the data bus: the Z80 drives nothing there in the refresh that follows), a
    ///   memory read or write, an I/O (see [`Self::bus_cycle`]). A refresh (/RFSH low) and an
    ///   acknowledge (/IORQ with /M1) are not cycles to it;
    /// - an acknowledge begins when /IORQ falls with /M1 low: the ASIC works out its vector
    ///   then, from the address bus (the Z80's PC) and the cycles before, and drives it on its
    ///   D0-D7 until /IORQ rises (see [`AsicPin`] and [`Chip::driven_byte`]);
    /// - an I/O to the CRTC's select register (A14, A9 and A8 low) ends: the lock hears the
    ///   byte, the Z80's for an OUT, what is on the bus for an IN (see [`Self::drive_data`]);
    /// - a read it answers is on the pins: it drives its D0-D7 (see [`Self::drive_data`]);
    /// - /WR falls on a memory write in the register page (mapped at &4000-&7FFF by RMR2's bits
    ///   4-3): it latches the address and the byte, and does the write some clocks later (see
    ///   [`Self::clock`]). The RAM below is not written: the chip keeps its /MWE high (see
    ///   `ga40010::Ga::mwe_n`).
    ///
    /// `video` is the Gate Array's side of the same chip (the sprites, the palette, RMR2).
    ///
    /// Returns whether the lock changed. (The board used to tell the ASIC each cycle as it
    /// served it: the cycles come in the same order, a T-state or two later, which nothing of
    /// the ASIC times.)
    pub fn watch_bus(&mut self, cpu: &Z80, video: &AsicVideo) -> bool {
        const MREQ: u64 = Z80Pin::Neg_MREQ as u64;
        const IORQ: u64 = Z80Pin::Neg_IORQ as u64;
        const M1: u64 = Z80Pin::Neg_M1 as u64;
        const RFSH: u64 = Z80Pin::Neg_RFSH as u64;
        const WR: u64 = Z80Pin::Neg_WR as u64;
        const RD: u64 = Z80Pin::Neg_RD as u64;
        const CRTC_SELECT: u64 = Z80Pin::A14 as u64 | Z80Pin::A9 as u64 | Z80Pin::A8 as u64;
        let (before, now) = (self.z80_bus, cpu.pins_buffer().1);
        self.z80_bus = now;
        let rose = !before & now;
        let fell = before & !now;
        let mut lock_changed = false;
        if fell & IORQ != 0 && now & M1 == 0 {
            // (driven from now until /IORQ rises: see `drive_data`)
            let vector = self.acknowledge(now & Z80Pin::A13 as u64 != 0);
            self.set_byte_on_pins(AsicPin::D0, vector);
        }
        if rose & MREQ != 0 && before & RFSH != 0 {
            let opcode = before & M1 == 0;
            self.bus_cycle(opcode.then(|| cpu.get_data_from_pins()));
        } else if rose & IORQ != 0 && before & M1 != 0 {
            self.bus_cycle(None);
            if before & CRTC_SELECT == 0 {
                if before & WR == 0 || before & RD == 0 {
                    lock_changed = self.crtc_select_written(cpu.get_data_from_pins());
                }
            }
        }
        if fell & WR != 0 && now & MREQ == 0 && video.rmr2 & 0x18 == 0x18 {
            self.page_written(cpu);
        }
        self.watch_rom_select(cpu, video);
        self.drive_data(cpu, video);
        lock_changed
    }

    /// [`Self::watch_io`] and [`Self::watch_bus`] on a Z80's clock with no I/O cycle on its
    /// pins, nor on the clock before (`false`, and nothing done, if there was one), of an ASIC
    /// that [`Self::shortcut_is_idle`]: what is left of them is the memory's. No cycle is held
    /// nor starts to be, no acknowledge begins, the lock hears nothing, the ROM's latch is shut.
    ///
    /// SHORTCUT: only at the precision of a NOP, never on the ticks.
    #[inline(always)]
    pub fn shortcut_watch_memory(&mut self, _permit: Shortcuts, cpu: &Z80, video: &AsicVideo) -> bool {
        const IORQ: u64 = Z80Pin::Neg_IORQ as u64;
        const MREQ: u64 = Z80Pin::Neg_MREQ as u64;
        const M1: u64 = Z80Pin::Neg_M1 as u64;
        const RFSH: u64 = Z80Pin::Neg_RFSH as u64;
        const WR: u64 = Z80Pin::Neg_WR as u64;
        const RD: u64 = Z80Pin::Neg_RD as u64;
        let (before, now) = (self.z80_bus, cpu.pins_buffer().1);
        if before & now & IORQ == 0 {
            return false;
        }
        // (`watch_io`)
        self.save_pins_state();
        self.iorq_seen = false;
        let latched = std::mem::replace(&mut self.dma_us_latched, self.dma_us);
        self.io_hold_seen_busy = self.psg_busy_in(latched);
        // (`watch_bus`)
        self.z80_bus = now;
        if !before & now & MREQ != 0 && before & RFSH != 0 {
            let opcode = before & M1 == 0;
            self.bus_cycle(opcode.then(|| cpu.get_data_from_pins()));
        }
        let page_mapped = video.rmr2 & 0x18 == 0x18;
        if page_mapped && now & (MREQ | RD) == 0 {
            self.drive_data(cpu, video);
        } else {
            // (a read of the memory at most, which the ASIC does not answer)
            self.data_driven = false;
            self.dcsr_driven = false;
            self.data_read = (now & (MREQ | RD) == 0 && now & M1 != 0).then_some(None);
            if page_mapped && before & !now & WR != 0 && now & MREQ == 0 {
                self.page_written(cpu);
            }
        }
        self.follow_cartridge_page(video);
        true
    }

    /// The Z80 writes memory, on its pins as last sampled.
    #[inline(always)]
    pub fn z80_writes_memory(&self) -> bool {
        self.z80_bus & (Z80Pin::Neg_MREQ as u64 | Z80Pin::Neg_WR as u64) == 0
    }

    /// The Z80 reads data (/MREQ and /RD low, /M1 high), on its pins as last sampled: the
    /// sprite whose pixels it reads (&4000-&4FFF with the register page mapped), if any.
    #[inline(always)]
    pub fn data_read(&self) -> Option<Option<usize>> {
        self.data_read
    }

    /// Whether the ASIC leaves the board alone but on the Z80's clocks and on its own
    /// microsecond: no write to its register page waits for its clocks, it holds no I/O cycle
    /// and has just let none go, and its DMA does not load the PSG in it.
    ///
    /// SHORTCUT: only at the precision of a NOP, never on the ticks.
    #[inline(always)]
    pub fn shortcut_is_idle(&self, permit: Shortcuts) -> bool {
        self.page_write.is_none()
            && self.io_hold_ticks == 0
            && !self.holds_io()
            && !self.io_hold_changed()
            && !self.shortcut_dma_loads_next(permit)
    }

    /// Whether the DMA drives the PSG's pins in the microsecond that comes: a LOAD is due. Its
    /// fetches, its waits, its pauses and its loops stay inside the ASIC, and an interrupt it
    /// asks for is on /INT, wired to the Z80 before each T-state.
    ///
    /// SHORTCUT: only at the precision of a NOP, never on the ticks.
    #[inline(always)]
    pub fn shortcut_dma_loads_next(&self, _permit: Shortcuts) -> bool {
        let Some(us) = self.dma_us else {
            return false;
        };
        self.dma.iter().any(|dma| {
            dma.execute_at == us + 1
                && dma.fetched.is_some_and(|instruction| instruction & 0x7000 == 0)
        })
    }

    /// A write to the register page waits for its clock (see [`Self::clock`]).
    #[inline(always)]
    pub fn page_write_waits(&self) -> bool {
        self.page_write.is_some()
    }

    /// One 16 MHz clock of the ASIC, before its Gate Array's: the write to the register page it
    /// took from the Z80's pins (see [`Self::watch_bus`]) is done once its clocks have passed
    /// (see [`PAGE_WRITE_CLOCKS`]). Returns the address and the byte of a write just done.
    pub fn clock(&mut self, video: &mut AsicVideo) -> Option<(u16, u8)> {
        let (address, byte, left) = self.page_write.take()?;
        if left > 0 {
            self.page_write = Some((address, byte, left - 1));
            return None;
        }
        self.write(video, address, byte);
        Some((address, byte))
    }

    /// The ASIC's D0-D7 for the Z80 cycle on its pins (`cpu`, as just sampled), driven while
    /// the cycle is a read it answers:
    /// - an interrupt acknowledge (/M1 and /IORQ low): the vector, put on the pins when the
    ///   acknowledge began;
    /// - an IN (/IORQ and /RD low) from the Gate Array's port (A15 low, A14 high) or from the
    ///   CRTC's select and write ports (A14 and A9 low), which are write-only: nothing answers,
    ///   and the bus keeps the last byte it carried, the last one of the instruction (Kevin
    ///   Thacker's acid test "IN set colour": the operand of IN A,(n), the second byte of
    ///   IN r,(C)). The register written takes it, as from an OUT;
    /// - a memory read (/MREQ and /RD low) in the register page, mapped at &4000-&7FFF by
    ///   RMR2's bits 4-3, where a register answers (see [`Self::read`]; elsewhere the RAM
    ///   below does, and the ASIC leaves the bus).
    ///
    /// The board reads the byte with [`Chip::driven_byte`], a clock of the Z80 or more after
    /// the cycle began. DCSR, the one register that changes meanwhile without a write of the
    /// Z80, is put again on the pins after each microsecond of the DMA.
    fn drive_data(&mut self, cpu: &Z80, video: &AsicVideo) {
        const MREQ: u64 = Z80Pin::Neg_MREQ as u64;
        const IORQ: u64 = Z80Pin::Neg_IORQ as u64;
        const M1: u64 = Z80Pin::Neg_M1 as u64;
        const RD: u64 = Z80Pin::Neg_RD as u64;
        const A15: u64 = Z80Pin::A15 as u64;
        const A14: u64 = Z80Pin::A14 as u64;
        const A11: u64 = Z80Pin::A11 as u64;
        const A9: u64 = Z80Pin::A9 as u64;
        let now = self.z80_bus;
        self.dcsr_driven = false;
        self.data_read = (now & (MREQ | RD) == 0 && now & M1 != 0).then(|| {
            let address = cpu.get_address_from_pins();
            (video.rmr2 & 0x18 == 0x18 && (0x4000..0x5000).contains(&address))
                .then(|| usize::from(address >> 8 & 0x0f))
        });
        if now & (M1 | IORQ) == 0 {
            self.data_driven = true;
            return;
        }
        let byte = if now & (IORQ | RD) == 0 {
            let ga_port = now & (A15 | A14) == A14;
            let crtc_write_port = now & (A14 | A9) == 0;
            // (the PPI answers where it is addressed too)
            let ppi = now & A11 == 0;
            ((ga_port || crtc_write_port) && !ppi).then(|| cpu.get_data_from_pins())
        } else if now & (MREQ | RD) == 0 && video.rmr2 & 0x18 == 0x18 {
            let address = cpu.get_address_from_pins();
            self.dcsr_driven = (0x6c00..=0x6c0f).contains(&address);
            (0x4000..0x8000)
                .contains(&address)
                .then(|| self.read(video, address))
                .flatten()
        } else {
            None
        };
        self.data_driven = byte.is_some();
        if let Some(byte) = byte {
            self.set_byte_on_pins(AsicPin::D0, byte);
        }
    }


    /// /WR fell on a memory write with the register page mapped: the ASIC latches the address
    /// and the byte, if they are the page's (see [`Self::clock`]).
    #[inline(always)]
    fn page_written(&mut self, cpu: &Z80) {
        let address = cpu.get_address_from_pins();
        if (0x4000..0x8000).contains(&address) {
            self.page_write = Some((address, cpu.get_data_from_pins(), PAGE_WRITE_CLOCKS));
        }
    }

    /// The Gate Array's interrupt request, sampled outside the acknowledge cycles (the Gate
    /// Array drops it as soon as the acknowledge begins).
    pub fn note_ga_interrupt(&mut self, requested: bool) {
        self.ga_interrupt = requested;
    }

    /// A bus cycle of the Z80 as the ASIC sees it on its pins: `Some(byte)` for an opcode fetch
    /// (/M1, /MREQ and /RD low, the byte on the data bus), `None` for a memory read or write and
    /// for an I/O. The refresh and the acknowledge are not told.
    fn bus_cycle(&mut self, fetched: Option<u8>) {
        self.last_fetch = match fetched {
            Some(byte) => (
                true,
                matches!(byte, 0xcb | 0xdd | 0xed | 0xfd),
                self.last_fetch.0 && self.last_fetch.1,
            ),
            None => (false, false, false),
        };
    }

    /// An interrupt acknowledge: the vector the ASIC puts on the bus (IVR's bits 7-3, then the
    /// source: raster 6, DMA 0 4, DMA 1 2, DMA 2 0 - "Extra CPC Plus Hardware Information"), the
    /// raster first, then DMA 2 down to 0. A DMA interrupt is cleared by it when IVR's bit 0 is
    /// clear.
    ///
    /// The vectored interrupt bug (CPCWiki "Plus Vectored Interrupt Bug", gerald's logic analyser):
    /// with the interrupted code where A13=0, the ASIC sees two acknowledges and the second one
    /// gets DMA channel 0's vector (4) instead of the raster's; with A13=1 it
    /// does not happen, nor after a one-byte instruction without a memory access, HALT included.
    /// FlowLIB (the CRTC 3 demo) checks all three to tell a real Plus from an emulator.
    /// Not modelled, from the same page: with IVR bit 0 clear it can hit DMA interrupts too.
    ///
    /// `a13` is the address bus's A13 during the acknowledge (the Z80 puts its PC there). The ASIC
    /// knows the one-byte instruction from the bus alone: the cycle before the acknowledge was
    /// an opcode fetch, not preceded by the fetch of a prefix (see [`Self::bus_cycle`]).
    fn acknowledge(&mut self, a13: bool) -> u8 {
        let spared = self.last_fetch.0 && !self.last_fetch.2;
        let source = if self.ga_interrupt {
            self.raster_acknowledged = true;
            if spared || a13 {
                6
            } else {
                4
            }
        } else {
            self.raster_acknowledged = false;
            match (0..3)
                .rev()
                .find(|&channel| self.dma_interrupts & (1 << channel) != 0)
            {
                Some(channel) => {
                    if self.ivr & 1 == 0 {
                        self.dma_interrupts &= !(1 << channel);
                    }
                    (2 - channel) * 2
                }
                None => 6,
            }
        };
        // (a DMA request the acknowledge cleared lets /INT go)
        self.drive_int();
        (self.ivr & 0xf8) | source
    }

    /// DCSR as read: the last acknowledge was the raster's, the DMA interrupts (channel 0 on
    /// bit 6, 1 on 5, 2 on 4), the channels enabled.
    fn dcsr(&self) -> u8 {
        let interrupts = (0..3).fold(0, |bits, channel| {
            bits | if self.dma_interrupts & (1 << channel) != 0 {
                0x40 >> channel
            } else {
                0
            }
        });
        let enabled = (0..3).fold(0, |bits, channel| {
            bits | (u8::from(self.dma[channel].enabled) << channel)
        });
        (u8::from(self.raster_acknowledged) << 7) | interrupts | enabled
    }

    /// A read of the register page (&4000-&7FFF mapped by RMR2), `None` where no register
    /// answers: the RAM below is read there. Kevin Thacker read changing data (&B0/&B1, &7E/&7F)
    /// in those areas on his 6128+, but Barbar (Benediction, 2016) fills its sprites from a table
    /// in the RAM at &7800 with the page mapped, and shows them as on the real machine.
    pub fn read(&self, video: &AsicVideo, address: u16) -> Option<u8> {
        Some(match address {
            0x4000..=0x4fff => {
                video.sprite_data[usize::from(address >> 8 & 0x0f)][usize::from(address & 0xff)]
            }
            0x6000..=0x607f => video.read_sprite_register(address),
            0x6400..=0x643f => video.read_palette(address),
            0x6808..=0x680f => self.adc[usize::from(address & 7)],
            0x6c00..=0x6c0f => self.dcsr(),
            _ => return None,
        })
    }

    /// A write to the register page: what is not a register is lost (it does not reach the RAM
    /// below either).
    pub fn write(&mut self, video: &mut AsicVideo, address: u16, value: u8) {
        match address {
            0x4000..=0x4fff => video.write_sprite_data(address, value),
            0x6000..=0x607f => video.write_sprite_register(address, value),
            0x6400..=0x643f => video.write_palette(address, value),
            0x6800 => {
                self.pri = value;
                video.pri_active = value != 0;
            }
            0x6801 => self.splt = value,
            0x6802 => self.ssa = (self.ssa & 0x00ff) | (u16::from(value) << 8),
            0x6803 => self.ssa = (self.ssa & 0xff00) | u16::from(value),
            0x6804 => video.sscr = value,
            0x6805 => self.ivr = value,
            0x6c00..=0x6c0b => {
                let channel = &mut self.dma[usize::from((address >> 2) & 3)];
                match address & 3 {
                    0 => channel.address = (channel.address & 0xff00) | u16::from(value & 0xfe),
                    1 => channel.address = (channel.address & 0x00ff) | (u16::from(value) << 8),
                    // taken at once: the count in progress wraps at the next HSYNC ("L'unité de
                    // pause est prise en compte immédiatement", ASMtrad, DMA son)
                    2 => {
                        channel.prescaler = value;
                        channel.pause_hsyncs = 0;
                    }
                    _ => {}
                }
            }
            0x6c0f => {
                for channel in 0..3 {
                    let enable = value & (1 << channel) != 0;
                    let dma = &mut self.dma[channel];
                    // (the pause of a channel stopped goes on when it is enabled again: Kevin
                    // Thacker's acid test "dma pause (force stop)", which ACE-DL passes)
                    if !enable {
                        // a channel disabled between its fetch and its execution does not execute
                        dma.fetched = None;
                    }
                    dma.enabled = enable;
                    // a 1 written to an interrupt bit clears it
                    if value & (0x40 >> channel) != 0 {
                        self.dma_interrupts &= !(1 << channel);
                    }
                }
                self.drive_int();
            }
            _ => {}
        }
    }

    /// The snapshot's "CPC+" chunk ([`SNAPSHOT_CHUNK_LEN`] bytes): the register page as last
    /// written, the DMA channels' counters, RMR2, the lock and its sequence.
    pub fn snapshot_chunk(&self, video: &AsicVideo) -> Vec<u8> {
        let mut chunk = vec![0u8; SNAPSHOT_CHUNK_LEN];
        // the sprites, two pixels a byte
        for (sprite, data) in video.sprite_data.iter().enumerate() {
            for (pair, pixels) in data.chunks(2).enumerate() {
                chunk[sprite * 128 + pair] = (pixels[0] << 4) | (pixels[1] & 0x0f);
            }
        }
        for sprite in 0..16 {
            chunk[0x800 + sprite * 8..][..4].copy_from_slice(&video.sprite_position[sprite]);
            chunk[0x800 + sprite * 8 + 4] = video.sprite_magnification[sprite];
        }
        for (index, entry) in video.palette.iter().enumerate() {
            chunk[0x880 + index * 2] = *entry as u8;
            chunk[0x881 + index * 2] = (*entry >> 8) as u8;
        }
        chunk[0x8c0] = self.pri;
        chunk[0x8c1] = self.splt;
        chunk[0x8c2] = (self.ssa >> 8) as u8;
        chunk[0x8c3] = self.ssa as u8;
        chunk[0x8c4] = video.sscr;
        chunk[0x8c5] = self.ivr;
        chunk[0x8c8..0x8d0].copy_from_slice(&self.adc);
        for (channel, dma) in self.dma.iter().enumerate() {
            chunk[0x8d0 + channel * 4..][..2].copy_from_slice(&dma.address.to_le_bytes());
            chunk[0x8d2 + channel * 4] = dma.prescaler;
            let internal = &mut chunk[0x8e0 + channel * 7..][..7];
            internal[0..2].copy_from_slice(&dma.loop_count.to_le_bytes());
            internal[2..4].copy_from_slice(&dma.loop_address.to_le_bytes());
            internal[4..6].copy_from_slice(&dma.pause.to_le_bytes());
            internal[6] = dma.pause_hsyncs;
        }
        chunk[0x8df] = self.dcsr();
        chunk[0x8f5] = 0xa0 | video.rmr2;
        chunk[0x8f6] = u8::from(self.unlocked);
        chunk[0x8f7] = match self.lock {
            LockSequence::Idle => 0,
            LockSequence::NonZero => 1,
            LockSequence::Matched(n) => n as u8 + 2,
        };
        chunk
    }

    /// Restore the ASIC from a snapshot's "CPC+" chunk (see [`Self::snapshot_chunk`]).
    pub fn restore_snapshot_chunk(
        &mut self,
        video: &mut AsicVideo,
        chunk: &[u8],
    ) -> Result<(), String> {
        if chunk.len() < SNAPSHOT_CHUNK_LEN {
            return Err(format!(
                "a CPC+ chunk of {} bytes, not {SNAPSHOT_CHUNK_LEN}",
                chunk.len()
            ));
        }
        for (sprite, data) in video.sprite_data.iter_mut().enumerate() {
            for (pair, pixels) in data.chunks_mut(2).enumerate() {
                let byte = chunk[sprite * 128 + pair];
                pixels[0] = byte >> 4;
                pixels[1] = byte & 0x0f;
            }
        }
        for sprite in 0..16 {
            video.sprite_position[sprite].copy_from_slice(&chunk[0x800 + sprite * 8..][..4]);
            video.sprite_magnification[sprite] = chunk[0x800 + sprite * 8 + 4] & 0x0f;
        }
        video.shown_magnification = video.sprite_magnification;
        video.magnification_due = [0; 16];
        for (index, entry) in video.palette.iter_mut().enumerate() {
            *entry = u16::from(chunk[0x880 + index * 2])
                | (u16::from(chunk[0x881 + index * 2] & 0x0f) << 8);
        }
        video.shown_palette = video.palette;
        video.palette_due = [0; 32];
        self.pri = chunk[0x8c0];
        video.pri_active = self.pri != 0;
        self.splt = chunk[0x8c1];
        self.ssa = (u16::from(chunk[0x8c2]) << 8) | u16::from(chunk[0x8c3]);
        video.sscr = chunk[0x8c4];
        self.ivr = chunk[0x8c5];
        for (channel, value) in chunk[0x8c8..0x8d0].iter().enumerate() {
            self.adc[channel] = value & 0x3f;
        }
        let dcsr = chunk[0x8df];
        self.raster_acknowledged = dcsr & 0x80 != 0;
        self.dma_interrupts = 0;
        for (channel, dma) in self.dma.iter_mut().enumerate() {
            dma.address =
                u16::from_le_bytes([chunk[0x8d0 + channel * 4], chunk[0x8d1 + channel * 4]])
                    & 0xfffe;
            dma.prescaler = chunk[0x8d2 + channel * 4];
            let internal = &chunk[0x8e0 + channel * 7..][..7];
            dma.loop_count = u16::from_le_bytes([internal[0], internal[1]]) & 0x0fff;
            dma.loop_address = u16::from_le_bytes([internal[2], internal[3]]);
            dma.pause = u16::from_le_bytes([internal[4], internal[5]]) & 0x0fff;
            dma.pause_hsyncs = internal[6];
            dma.enabled = dcsr & (1 << channel) != 0;
            dma.fetched = None;
            if dcsr & (0x40 >> channel) != 0 {
                self.dma_interrupts |= 1 << channel;
            }
        }
        self.drive_int();
        self.dma_us = None;
        self.psg_busy = 0;
        self.psg_busy_first = 0;
        video.rmr2 = chunk[0x8f5] & 0x1f;
        self.unlocked = chunk[0x8f6] != 0;
        video.unlocked = self.unlocked;
        self.lock = match chunk[0x8f7] {
            0 => LockSequence::Idle,
            1 => LockSequence::NonZero,
            state => LockSequence::Matched(usize::from(state - 2).min(UNLOCK_SEQUENCE.len() - 1)),
        };
        video.line = None;
        Ok(())
    }

    /// One microsecond, after the CRTC counted its character: the HSYNC start (raster
    /// interrupt, DMA), the DMA channels' work.
    /// `read_ram` reads the base 64K, as the DMA does whatever the CPU maps.
    ///
    /// Says whether the raster interrupt is raised now: the board raises it on its Gate Array
    /// (the ASIC's, whose /INT it is).
    #[must_use]
    pub fn microsecond<C: crate::crtc::CrtcChip>(
        &mut self,
        crtc: &crate::crtc::Crtc<C>,
        psg: &mut crate::psg::Psg,
        read_ram: impl Fn(u16) -> u8,
    ) -> bool {

        let counters = crtc.counters();
        // (the ASIC holds the CRTC: its HSYNC is read inside the chip, not on a pin)
        let hsync = crtc.hsync();
        if hsync && !self.hsync {
            self.start_dma_line();
        }
        self.hsync = hsync;

        // the raster interrupt is asked when the line is PRI's while HSYNC is on: from the HSYNC
        // start on that line, or from the line start when the previous line's HSYNC runs over
        // into it (ACE-DL: R2=51 and a width of 14, the HSYNC ending on C0=0; RE-WIRED, Benediction
        // 2026, writes its split line for each line just after this interrupt and relies on it).
        // An HSYNC that ends on the line's last character (C0=R0) still meets the next line at
        // its start: CRTC 3 (Benediction 2017) has R2=50 and a width of 14, and its PRI=2 must
        // bring its per-line split loop (SPLT, SSA, and the scroll that makes up for C9) into line
        // 2, as its source says ("split screen ligne 2+1->3"). A line later, every line showed the
        // row one RA further on (its spheres, its wobbler, its plasma's first line, its Wolverine
        // picture), where ACE-DL shows them right.
        let regs = crtc.registers();
        let at_line_start = counters.hcc == 0 && self.hsync_at_line_end;
        if counters.hcc == regs[0] {
            self.hsync_at_line_end = hsync;
        } else if counters.hcc == 0 {
            self.hsync_at_line_end = false;
        }
        let matches = (hsync || at_line_start)
            && self.pri != 0
            && line_number(counters.vcc, counters.vlc) == u16::from(self.pri);
        if matches && !self.raster_match {
            self.raster_countdown = Some(RASTER_INTERRUPT_DELAY);
        }
        self.raster_match = matches;

        let mut raster = false;
        if let Some(left) = self.raster_countdown {
            if left <= 1 {
                self.raster_countdown = None;
                raster = true;
            } else {
                self.raster_countdown = Some(left - 1);
            }
        }

        if let Some(us) = self.dma_us {
            let us = us + 1;
            self.dma_us = Some(us);
            self.dma_microsecond(us, psg, read_ram);
            if self.dcsr_driven {
                // (the Z80 is reading DCSR: the DMA's interrupt bits as they are now)
                let dcsr = self.dcsr();
                self.set_byte_on_pins(AsicPin::D0, dcsr);
            }
        }
        raster
    }

    /// The HSYNC starts: the pauses count down, the channels left active fetch an instruction
    /// each (Arnold V 2.6: one dead cycle, then one fetch per active channel, then the
    /// executions).
    fn start_dma_line(&mut self) {
        for (channel, active) in self.dma.iter_mut().zip(self.dma_active.iter_mut()) {
            *active = false;
            channel.fetched = None;
            if !channel.enabled {
                continue;
            }
            if channel.pause > 0 {
                if channel.pause_hsyncs == 0 {
                    channel.pause -= 1;
                    channel.pause_hsyncs = channel.prescaler;
                } else {
                    channel.pause_hsyncs -= 1;
                }
                if channel.pause > 0 {
                    continue;
                }
            }
            *active = true;
        }
        self.dma_us = self.dma_active.iter().any(|&active| active).then_some(0);
    }

    fn dma_microsecond(&mut self, us: u8, psg: &mut crate::psg::Psg, read_ram: impl Fn(u16) -> u8) {
        let active: Vec<usize> = (0..3).filter(|&channel| self.dma_active[channel]).collect();
        let fetches = active.len() as u8;
        if us <= fetches {
            let dma = &mut self.dma[active[usize::from(us) - 1]];
            let address = dma.address & 0xfffe;
            dma.fetched = Some(
                u16::from(read_ram(address)) | (u16::from(read_ram(address.wrapping_add(1))) << 8),
            );
            dma.address = address.wrapping_add(2);
        }
        if us == fetches {
            // all fetched: the executions follow, one after the other
            let mut at = fetches + 1 + DMA_EXECUTE_DELAY_US;
            self.psg_busy = 0;
            self.psg_busy_first = 0;
            for &channel in &active {
                let dma = &mut self.dma[channel];
                dma.execute_at = at;
                at += match dma.fetched {
                    Some(instruction) if instruction & 0x7000 == 0 => {
                        // the PSG is the LOAD's for the last 7 us of its 8 counted from the end
                        // of the fetches, without the delay the flags and interrupts show
                        // (atboot's lock and dma's steps, against ACE-DL)
                        let first = dma.execute_at - DMA_EXECUTE_DELAY_US + 1;
                        self.psg_busy |= ((1u64 << (DMA_LOAD_US - 1)) - 1) << first;
                        self.psg_busy_first |= 1u64 << first;
                        DMA_LOAD_US
                    }
                    _ => 1,
                };
            }
            self.dma_end = at - 1;
            return;
        }
        if us < fetches {
            return;
        }
        for &channel in &active {
            let dma = self.dma[channel];
            if let Some(instruction) = dma.fetched.filter(|_| dma.execute_at == us) {
                self.dma[channel].fetched = None;
                self.execute_dma(channel, instruction, psg);
            }
        }
        if us >= self.dma_end {
            self.dma_us = None;
        }
    }

    /// The PPI's lines latched `address` into the PSG (see the `psg_address` field).
    pub fn psg_address_latched(&mut self, address: u8) {
        self.psg_address = address;
    }

    /// One DMA instruction (Arnold V 2.6; Quasar CPC 20 for the combinations: bit 15 is
    /// ignored, LOAD when bits 14-12 are 0, else bit 12 PAUSE, 13 REPEAT, 14 the control group
    /// whose bit 0 is LOOP, 4 INT and 5 STOP).
    fn execute_dma(&mut self, channel: usize, instruction: u16, psg: &mut crate::psg::Psg) {
        let dma = &mut self.dma[channel];
        let kind = (instruction >> 12) & 7;
        if kind == 0 {
            // the ASIC drives the PSG's pins (its PPI's, which the CPU's cycles go through too):
            // the register's address, the value, then the address the CPU had latched (its
            // selection stays), the bus left inactive. The four cycles take the PSG in the
            // microsecond the instruction runs in: it acts on each as its pins move (the board
            // drives the PPI's lines again on its next tick, see `Motherboard::sync_psg`).
            drive_psg(psg, true, true, (instruction >> 8) as u8 & 0x0f);
            drive_psg(psg, true, false, instruction as u8);
            drive_psg(psg, true, true, self.psg_address);
            drive_psg(psg, false, false, 0xff);
            return;
        }
        let argument = instruction & 0x0fff;
        if kind & 1 != 0 && argument != 0 {
            dma.pause = argument;
            dma.pause_hsyncs = dma.prescaler;
        }
        // REPEAT n goes through what follows n times in all, the first one included, and REPEAT 0
        // ends the loop in progress (Kevin Thacker's acid tests "dma repeat" and "dma repeat (with
        // repeat 0 in inner loop)", which ACE-DL passes; Arnold V 2.6 makes it a NOP)
        if kind & 2 != 0 {
            dma.loop_count = argument;
            dma.loop_address = dma.address;
        }
        if kind & 4 != 0 {
            if instruction & 0x0001 != 0 {
                dma.loop_count = dma.loop_count.saturating_sub(1);
                if dma.loop_count != 0 {
                    dma.address = dma.loop_address;
                }
            }
            if instruction & 0x0010 != 0 {
                self.dma_interrupts |= 1 << channel;
            }
            if instruction & 0x0020 != 0 {
                dma.enabled = false;
            }
        }
        self.drive_int();
    }
}

/// What the Gate Array's colour logic turns a hardware ink number into on the CPC+: levels of
/// red, green and blue out of 15 ("Extra CPC Plus Hardware Information", measured).
pub(crate) const INK_LEVELS: [(u8, u8, u8); 32] = [
    (6, 6, 6),
    (6, 6, 6),
    (0, 15, 6),
    (15, 15, 6),
    (0, 0, 6),
    (15, 0, 6),
    (0, 6, 6),
    (15, 6, 6),
    (15, 0, 6),
    (15, 15, 6),
    (15, 15, 0),
    (15, 15, 15),
    (15, 0, 0),
    (15, 0, 15),
    (15, 6, 0),
    (15, 6, 15),
    (0, 0, 6),
    (0, 15, 6),
    (0, 15, 0),
    (0, 15, 15),
    (0, 0, 0),
    (0, 0, 15),
    (0, 6, 0),
    (0, 6, 15),
    (6, 0, 6),
    (6, 15, 6),
    (6, 15, 0),
    (6, 15, 15),
    (6, 0, 0),
    (6, 0, 15),
    (6, 6, 0),
    (6, 6, 15),
];

/// A palette entry as the register page holds it: red in bits 7-4, blue in 3-0, green in 11-8.
fn palette_entry((red, green, blue): (u8, u8, u8)) -> u16 {
    (u16::from(green) << 8) | (u16::from(red) << 4) | u16::from(blue)
}

/// The pixel side of the ASIC, which replaces the Gate Array's: the 32 entry palette of 4096
/// colours (16 pens, the border, 15 sprite colours), the 16 sprites, the soft scroll; and RMR2,
/// written through the Gate Array's port.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct AsicVideo {
    /// RMR2 can be written (the lock is open).
    pub unlocked: bool,
    /// RMR2: bits 4-3 where the lower ROM is (and the register page), bits 2-0 its page.
    pub rmr2: u8,
    pub palette: [u16; 32],
    /// The palette the colours are displayed with: a write reaches it
    /// [`PALETTE_WRITE_DELAY_TICKS`] after the register (`palette_due`, the ticks to go for each
    /// entry, 0 for none).
    shown_palette: [u16; 32],
    palette_due: [u8; 32],
    #[serde(with = "bemu_base::serde_arrays::array2")]
    sprite_data: [[u8; 256]; 16],
    /// The position registers as written (X, Y: low then high byte).
    sprite_position: [[u8; 4]; 16],
    sprite_magnification: [u8; 16],
    /// The magnifications the sprites are drawn with: a write reaches them
    /// [`MAGNIFICATION_WRITE_DELAY_TICKS`] after the register (`magnification_due`, the ticks to
    /// go for each sprite, 0 for none).
    shown_magnification: [u8; 16],
    magnification_due: [u8; 16],
    /// SSCR (its vertical scroll goes to the CRTC).
    pub sscr: u8,
    /// PRI is not 0: the R52 interrupts are off.
    pub(crate) pri_active: bool,
    /// The sprite pens of the line being drawn (0: none), by X (10 bits), and that line.
    #[serde(with = "bemu_base::serde_arrays::boxed")]
    line_pens: Box<[u8; 1024]>,
    line: Option<u16>,
    /// The screen pens of the last 16 ticks, four bits each, newest in the low ones, for the
    /// horizontal soft scroll.
    scroll_ring: u64,
    /// Where the byte being displayed is: X of its first pixel, Y of its line.
    byte_x: u16,
    byte_y: u16,
    /// Pixels displayed since the border ended on this line (for the extended border).
    displayed: u16,
    /// The sprite whose pixels the CPU accessed (taking the ASIC's read) since the GA last
    /// asked: see `sprite_read_lost`.
    sprite_ram_accessed: Option<usize>,
    /// The sprite whose pixels the CPU's last data access (a memory read or write, not an
    /// opcode fetch) read, if it read sprite pixels: see `cpu_data_access`.
    cpu_reading_sprite: Option<usize>,
    /// A read of a sprite's pixels that takes the ASIC's read, and the ticks before it does (see
    /// [`SPRITE_READ_TAKEN_DELAY_TICKS`]).
    sprite_read_due: Option<(usize, u8)>,
    /// A sprite pixel lost to a CPU write on a line: (Y, first X, last X + 1).
    lost: Option<(u16, u16, u16)>,
}

impl Default for AsicVideo {
    fn default() -> Self {
        Self {
            unlocked: false,
            rmr2: 0,
            palette: [palette_entry(INK_LEVELS[20]); 32],
            shown_palette: [palette_entry(INK_LEVELS[20]); 32],
            palette_due: [0; 32],
            sprite_data: [[0; 256]; 16],
            sprite_position: [[0; 4]; 16],
            sprite_magnification: [0; 16],
            shown_magnification: [0; 16],
            magnification_due: [0; 16],
            sscr: 0,
            pri_active: false,
            line_pens: Box::new([0; 1024]),
            line: None,
            scroll_ring: 0,
            byte_x: 0,
            byte_y: 0,
            displayed: 0,
            sprite_ram_accessed: None,
            cpu_reading_sprite: None,
            sprite_read_due: None,
            lost: None,
        }
    }
}

impl AsicVideo {
    /// The reset: the registers with a power-on reset (Arnold V appendix I: the magnifications,
    /// SSCR, PRI; RMR2 back to the first page at &0000).
    pub fn reset(&mut self) {
        self.unlocked = false;
        self.rmr2 = 0;
        self.sprite_magnification = [0; 16];
        self.shown_magnification = [0; 16];
        self.magnification_due = [0; 16];
        self.sscr = 0;
        self.pri_active = false;
        self.line = None;
    }

    /// The Gate Array's port sets pen `pen` (16: the border) to the hardware ink `ink`.
    pub fn set_ink(&mut self, pen: u8, ink: u8) {
        // (at once: see PALETTE_WRITE_DELAY_TICKS)
        let entry = palette_entry(INK_LEVELS[usize::from(ink & 0x1f)]);
        self.palette[usize::from(pen)] = entry;
        self.shown_palette[usize::from(pen)] = entry;
        self.palette_due[usize::from(pen)] = 0;
    }

    /// The same, the colour shown from `ticks` ticks on (the pixels of the tick after the write
    /// with 0, see [`Self::pixel_tick`]).
    pub fn set_ink_in(&mut self, pen: u8, ink: u8, ticks: u8) {
        let index = usize::from(pen);
        self.palette[index] = palette_entry(INK_LEVELS[usize::from(ink & 0x1f)]);
        self.palette_due[index] = ticks + 1;
    }

    /// Palette entry `index` (0-15 pens, 16 border, 17-31 sprite colours 1-15) as levels for the
    /// monitor (0 to 100).
    /// Hardware sprite `n` (0-15).
    pub fn sprite(&self, n: usize) -> SpriteState<'_> {
        let magnification = self.sprite_magnification[n & 15];
        SpriteState {
            x: self.sprite_x(n & 15),
            y: self.sprite_y(n & 15),
            zoom_x: magnification >> 2,
            zoom_y: magnification & 3,
            pixels: &self.sprite_data[n & 15],
        }
    }

    /// RMR2: bits 4-3 where the lower ROM is (or the register page at &4000), bits 2-0 its
    /// cartridge page.
    pub fn rmr2(&self) -> u8 {
        self.rmr2
    }

    /// SSCR: bit 7 the border extended over the first byte, bits 6-4 the vertical scroll (in
    /// lines), bits 3-0 the horizontal one (in mode 2 pixels).
    pub fn sscr(&self) -> u8 {
        self.sscr
    }

    /// Palette entry `index` as its 12 bits (&GRB).
    pub fn palette_entry(&self, index: usize) -> u16 {
        self.palette[index & 31]
    }

    /// The colour palette entry `index` is displayed with now (see
    /// [`PALETTE_WRITE_DELAY_TICKS`]).
    pub fn rgb(&self, index: usize) -> crate::ga::RgbLevels {
        /// The 16 levels of a gun, as `RgbLevels::of_nibbles` has them.
        const LEVELS: [f32; 16] = {
            let mut levels = [0.0; 16];
            let mut nibble = 0;
            while nibble < 16 {
                levels[nibble] = nibble as f32 * 100.0 / 15.0;
                nibble += 1;
            }
            levels
        };
        let entry = self.shown_palette[index];
        let level = |nibble: u16| LEVELS[usize::from(nibble & 0x0f)];
        (level(entry >> 4), level(entry >> 8), level(entry)).into()
    }

    fn read_palette(&self, address: u16) -> u8 {
        let entry = self.palette[usize::from((address >> 1) & 0x1f)];
        if address & 1 == 0 {
            entry as u8
        } else {
            (entry >> 8) as u8 & 0x0f
        }
    }

    fn write_palette(&mut self, address: u16, value: u8) {
        let index = usize::from((address >> 1) & 0x1f);
        let entry = &mut self.palette[index];
        *entry = if address & 1 == 0 {
            (*entry & 0x0f00) | u16::from(value)
        } else {
            (*entry & 0x00ff) | (u16::from(value & 0x0f) << 8)
        };
        self.palette_due[index] = PALETTE_WRITE_DELAY_TICKS + 1;
    }

    /// Sprite data keeps the 4 low bits ("Extra CPC Plus Hardware Information").
    fn write_sprite_data(&mut self, address: u16, value: u8) {
        let sprite = usize::from(address >> 8 & 0x0f);
        self.sprite_data[sprite][usize::from(address & 0xff)] = value & 0x0f;
        self.sprite_ram_accessed = Some(sprite);
        self.line = None;
    }

    /// The position (X 10 bits, Y 9 bits, two's complement) and the magnification (bits 3-2 X,
    /// 1-0 Y: 0 off, then x1, x2, x4), at offsets 0-3 and 4 (5-7 mirror 4) of each 8 bytes.
    fn write_sprite_register(&mut self, address: u16, value: u8) {
        let sprite = usize::from((address >> 3) & 0x0f);
        match address & 7 {
            offset @ 0..=3 => self.sprite_position[sprite][usize::from(offset)] = value,
            _ => {
                self.sprite_magnification[sprite] = value & 0x0f;
                self.magnification_due[sprite] = MAGNIFICATION_WRITE_DELAY_TICKS + 1;
            }
        }
        self.line = None;
    }

    /// Offsets 4-7 read as 0-3; the high bytes as their sign extension.
    fn read_sprite_register(&self, address: u16) -> u8 {
        let position = self.sprite_position[usize::from((address >> 3) & 0x0f)];
        match address & 3 {
            1 => {
                if position[1] & 3 == 3 {
                    0xff
                } else {
                    position[1] & 3
                }
            }
            3 => {
                if position[3] & 1 == 1 {
                    0xff
                } else {
                    position[3] & 1
                }
            }
            offset => position[usize::from(offset)],
        }
    }

    fn sprite_x(&self, sprite: usize) -> u16 {
        let position = self.sprite_position[sprite];
        (u16::from(position[0]) | (u16::from(position[1] & 3) << 8)) & 0x3ff
    }

    fn sprite_y(&self, sprite: usize) -> u16 {
        let position = self.sprite_position[sprite];
        (u16::from(position[2]) | (u16::from(position[3] & 1) << 8)) & 0x1ff
    }

    /// The sprite pens of line `y`: sprite 0 in front of 1... (Arnold V 2.1).
    fn draw_line(&mut self, y: u16) {
        // (a pixel lost on another line is back)
        if self.lost.is_some_and(|(lost_y, ..)| lost_y != y) {
            self.lost = None;
        }
        self.line_pens.fill(0);
        for sprite in (0..16).rev() {
            let magnification = self.shown_magnification[sprite];
            let (mx, my) = (magnification >> 2, magnification & 3);
            if mx == 0 || my == 0 {
                continue;
            }
            let (zoom_x, zoom_y) = (1u16 << (mx - 1), 1u16 << (my - 1));
            let dy = y.wrapping_sub(self.sprite_y(sprite)) & 0x1ff;
            if dy >= 16 * zoom_y {
                continue;
            }
            let row = &self.sprite_data[sprite][usize::from(dy / zoom_y) * 16..][..16];
            let x0 = self.sprite_x(sprite);
            for (column, &pen) in row.iter().enumerate() {
                if pen == 0 {
                    continue;
                }
                for k in 0..zoom_x {
                    let x = x0.wrapping_add(column as u16 * zoom_x + k) & 0x3ff;
                    self.line_pens[usize::from(x)] = pen;
                }
            }
        }
        if let Some((_, x0, x1)) = self.lost.filter(|&(lost_y, ..)| lost_y == y) {
            for x in x0..x1 {
                self.line_pens[usize::from(x & 0x3ff)] = 0;
            }
        }
        self.line = Some(y);
    }

    /// A tick (a mode 2 pixel) begins: the magnifications written
    /// [`MAGNIFICATION_WRITE_DELAY_TICKS`] ticks ago reach the sprites, the palette entries
    /// written [`PALETTE_WRITE_DELAY_TICKS`] ticks ago the display (a write the tick before acts
    /// on this tick without a delay: the countdowns start one higher).
    pub(crate) fn pixel_tick(&mut self) {
        match self.sprite_read_due {
            Some((sprite, 1)) => {
                self.sprite_read_due = None;
                self.sprite_ram_accessed = Some(sprite);
            }
            Some((sprite, due)) => self.sprite_read_due = Some((sprite, due - 1)),
            None => {}
        }
        // (no write is on its way on most ticks: the countdowns are looked at as a whole first)
        if self.palette_due != [0; 32] {
            for index in 0..32 {
                match self.palette_due[index] {
                    0 => {}
                    1 => {
                        self.palette_due[index] = 0;
                        self.shown_palette[index] = self.palette[index];
                    }
                    due => self.palette_due[index] = due - 1,
                }
            }
        }
        if self.magnification_due != [0; 16] {
            for sprite in 0..16 {
                match self.magnification_due[sprite] {
                    0 => {}
                    1 => {
                        self.magnification_due[sprite] = 0;
                        self.shown_magnification[sprite] = self.sprite_magnification[sprite];
                        self.line = None;
                    }
                    due => self.magnification_due[sprite] = due - 1,
                }
            }
        }
    }

    /// Whether a sprite is shown, or was written or read by the CPU (which may take the pixels
    /// the ASIC reads): a pen of the screen may then have one in front of it.
    #[inline(always)]
    pub(crate) fn sprites_shown(&self) -> bool {
        self.shown_magnification != [0; 16] || self.sprite_ram_accessed.is_some()
    }

    /// Whether something [`Self::pixel_tick`] counts is on its way: a write to the palette
    /// shown or to a sprite's magnification, a CPU read of a sprite's pixels to the ASIC's own
    /// read. False: a tick of the video changes nothing.
    #[inline(always)]
    pub(crate) fn on_its_way(&self) -> bool {
        self.palette_due != [0; 32]
            || self.magnification_due != [0; 16]
            || self.sprite_read_due.is_some()
    }

    /// The registers without what only the pixels on their way read: the sprites' line as
    /// drawn, the soft scroll's pens, the place of the byte displayed, the sprite reads the
    /// CPU takes. (Two machines that ran the same program, one of which makes its picture a
    /// character at a time, are then equal: see `ga40010::Ga::without_pixels`.)
    pub(crate) fn without_pixels(&self) -> Self {
        Self {
            line_pens: Box::new([0; 1024]),
            line: None,
            scroll_ring: 0,
            byte_x: 0,
            byte_y: 0,
            displayed: 0,
            sprite_ram_accessed: None,
            cpu_reading_sprite: None,
            sprite_read_due: None,
            lost: None,
            ..self.clone()
        }
    }

    /// The sprite whose pixels the CPU accessed since the last call (then forgotten).
    pub(crate) fn take_sprite_ram_accessed(&mut self) -> Option<usize> {
        self.sprite_ram_accessed.take()
    }

    /// The CPU makes a data access to memory (a read or a write, not an opcode fetch), which the
    /// ASIC finds on the Z80's pins (see `Asic::data_read` and `Asic::z80_writes_memory`):
    /// `sprite_read` the sprite whose pixels it reads, if it reads sprite pixels (a write to them
    /// takes the ASIC's read itself, see `write_sprite_data`). A read of a sprite's pixels takes
    /// the ASIC's read of that sprite, unless the access before was already a read of that
    /// sprite's pixels. Two test cartridges in ACE-DL: of 4 reads in a row of one sprite's pixels,
    /// at any addresses, one takes it; reads with a read of the RAM between them all do; every
    /// write does; the 4 pixels lost are those bemu loses. Where ACE takes it in a run of reads is
    /// the last read, 6 us after the first: that needs to know the next access, which the ASIC
    /// cannot (nor bemu, the pixel being out by then), so the first one takes it here.
    pub fn cpu_data_access(&mut self, sprite_read: Option<usize>) {
        if let Some(sprite) = sprite_read.filter(|&s| self.cpu_reading_sprite != Some(s)) {
            self.sprite_read_due = Some((sprite, SPRITE_READ_TAKEN_DELAY_TICKS + 1));
        }
        self.cpu_reading_sprite = sprite_read;
    }

    /// [`Self::cpu_data_access`], told `sooner` ticks of the video ([`Self::pixel_tick`])
    /// before the one it follows on the ticks: by a board whose quiet quarters count the
    /// access where they start, and may have left ticks of the picture to make.
    ///
    /// SHORTCUT: only at the precision of a NOP, never on the ticks.
    #[inline(always)]
    pub fn shortcut_cpu_data_access(
        &mut self,
        _permit: Shortcuts,
        sprite_read: Option<usize>,
        sooner: u8,
    ) {
        let takes = sprite_read.is_some_and(|sprite| self.cpu_reading_sprite != Some(sprite));
        self.cpu_data_access(sprite_read);
        if let Some((_, due)) = self.sprite_read_due.as_mut().filter(|_| takes) {
            *due += sooner;
        }
    }

    /// The ASIC's sprite read for position (`x`, `y`) is lost to a CPU access to the pixels of
    /// sprite `written` (see `cpu_data_access`): if that sprite is at (`x`, `y`), the 4 pixels of that read (the ASIC
    /// reads the sprites 4 pixels at a time, on the beam's grid) are transparent on that line.
    /// Roudoudou's stress test, against ACE-DL: a column of each yellow sprite, rewritten while it
    /// is displayed, shows the screen, but where another sprite is displayed; the green sprite,
    /// rewritten as it moves 3 pixels a line, has its gaps of 4 pixels at the same X on every
    /// line.
    pub(crate) fn sprite_read_lost(&mut self, written: usize, x: u16, y: u16) {
        let magnification = self.shown_magnification[written];
        let (mx, my) = (magnification >> 2, magnification & 3);
        if mx == 0 || my == 0 {
            return;
        }
        let (zoom_x, zoom_y) = (1u16 << (mx - 1), 1u16 << (my - 1));
        let dy = y.wrapping_sub(self.sprite_y(written)) & 0x1ff;
        let dx = x.wrapping_sub(self.sprite_x(written)) & 0x3ff;
        if dy < 16 * zoom_y && dx < 16 * zoom_x {
            let x0 = x & !3;
            self.lost = Some((y, x0, x0 + 4));
            self.line = None;
        }
    }

    /// The byte about to be displayed was fetched for character `hcc` (its 2nd byte with
    /// `second`) on row `vcc`, line `vlc` of the CRTC: sprites are placed on the CRTC's counters
    /// ("Extra CPC Plus Hardware Information"), one X per mode 2 pixel, one Y per line.
    pub fn byte_fetched(&mut self, hcc: u8, second: bool, vcc: u8, vlc: u8) {
        (self.byte_x, self.byte_y) = Self::beam_position(hcc, second, vcc, vlc);
    }

    /// The sprite position (x, y) of the first pixel of the byte fetched for character `hcc`
    /// (its 2nd byte with `second`) on row `vcc`, line `vlc` (see [`Self::byte_fetched`]).
    pub fn beam_position(hcc: u8, second: bool, vcc: u8, vlc: u8) -> (u16, u16) {
        (
            (u16::from(hcc) * 16 + if second { 8 } else { 0 }) & 0x3ff,
            ((u16::from(vcc) << 3) | u16::from(vlc & 7)) & 0x1ff,
        )
    }

    /// The horizontal soft scroll (SSCR bits 3-0): the screen pens come that many mode 2 pixels
    /// late. `pen` is the screen pen of this tick; the one to show is returned.
    pub fn scroll(&mut self, pen: u8) -> u8 {
        self.scroll_ring = self.scroll_ring << 4 | u64::from(pen & 0x0f);
        (self.scroll_ring >> (4 * (self.sscr & 0x0f))) as u8 & 0x0f
    }

    /// SSCR bit 7: the border covers the first 2 bytes (16 mode 2 pixels) of each line, counted
    /// from where the display starts. Called for every pixel, `display` the display enable as
    /// the Gate Array shows it (the character fetched is a character ahead of the one shown: by
    /// C0 the mask fell on border and Eerie Forest showed its 2 bytes of garbage on the left,
    /// which AMSpiriT masks).
    pub(crate) fn extended_border(&mut self, display: bool) -> bool {
        if !display {
            self.displayed = 0;
            return false;
        }
        self.displayed = self.displayed.saturating_add(1);
        self.sscr & 0x80 != 0 && self.displayed <= 16
    }

    /// [`Self::scroll`] and [`Self::extended_border`] on the 16 pixels of a character, all of
    /// them `displayed` or none, in one step: the screen's pens to show (those of a border
    /// are the border's, whatever is given back for them). `None`, and nothing done, where the
    /// extended border ends inside or after this character: a pixel at a time then.
    ///
    /// SHORTCUT: only at the precision of a NOP, never on the ticks.
    #[inline(always)]
    pub(crate) fn shortcut_scroll_character(
        &mut self,
        _permit: Shortcuts,
        pens: &[u8; 16],
        displayed: bool,
    ) -> Option<[u8; 16]> {
        if !displayed {
            self.scroll_ring = 0;
            self.displayed = 0;
            return Some([0; 16]);
        }
        if self.sscr & 0x80 != 0 && self.displayed < 16 {
            return None;
        }
        self.displayed = self.displayed.saturating_add(16);
        // (four bits a pen, the last in the low ones, as the ring has them)
        let given = pens.iter().fold(0, |ring, pen| ring << 4 | u64::from(pen & 0x0f));
        let late = self.sscr & 0x0f;
        let shown = if late == 0 {
            given
        } else {
            // (the last pens of the character before, then this one's first)
            (self.scroll_ring & ((1 << (4 * late)) - 1)) << (64 - 4 * late) | given >> (4 * late)
        };
        self.scroll_ring = given;
        Some(std::array::from_fn(|tick| (shown >> (60 - 4 * tick)) as u8 & 0x0f))
    }

    /// What [`Self::shortcut_scrolled_to`] leaves: the screen's last 16 pens, the last one at
    /// the end, and how many pixels were displayed since the border ended.
    ///
    /// SHORTCUT: only at the precision of a NOP, never on the ticks.
    pub(crate) fn shortcut_scrolled(&self, _permit: Shortcuts) -> ([u8; 16], u16) {
        let pens = std::array::from_fn(|tick| (self.scroll_ring >> (60 - 4 * tick)) as u8 & 0x0f);
        (pens, self.displayed)
    }

    /// What the next pixel finds in the soft scroll and the extended border: the `pens` of
    /// the last 16 ones (the screen's, under the border too) and how many were `displayed`
    /// since the border ended.
    ///
    /// SHORTCUT: only at the precision of a NOP, never on the ticks.
    pub(crate) fn shortcut_scrolled_to(&mut self, _permit: Shortcuts, pens: [u8; 16], displayed: u16) {
        self.scroll_ring = pens.iter().fold(0, |ring, pen| ring << 4 | u64::from(pen & 0x0f));
        self.displayed = displayed;
    }

    /// The sprite pens of `pixels` pixels in a row from position (`x`, `y`), the first ones of
    /// what is given back, with the sprites as they are now ([`Self::sprite_pen_at`]).
    /// `None` where the row leaves the line's 1024 positions.
    ///
    /// SHORTCUT: only at the precision of a NOP, never on the ticks.
    #[inline(always)]
    pub(crate) fn shortcut_sprite_pens(
        &mut self,
        _permit: Shortcuts,
        (x, y): (u16, u16),
        pixels: usize,
    ) -> Option<[u8; 16]> {
        if self.line != Some(y) {
            self.draw_line(y);
        }
        let x = usize::from(x);
        if x + 16 <= self.line_pens.len() {
            return Some(self.line_pens[x..x + 16].try_into().expect("16 pens"));
        }
        let mut pens = [0; 16];
        pens[..pixels].copy_from_slice(self.line_pens.get(x..x + pixels)?);
        Some(pens)
    }

    /// Whether a CPU access to a sprite's pixels has not met the ASIC's own read yet (see
    /// [`Self::take_sprite_ram_accessed`]).
    #[inline(always)]
    pub(crate) fn sprite_ram_was_accessed(&self) -> bool {
        self.sprite_ram_accessed.is_some()
    }

    /// The sprite pen at pixel `pixel` of the byte being displayed, with the sprites as they are.
    #[cfg(test)]
    fn sprite_pen(&mut self, pixel: usize) -> u8 {
        let (x, y) = self.sprite_position(pixel);
        self.sprite_pen_at(x, y)
    }

    /// The sprite position (x, y) of pixel `pixel` of the byte being displayed.
    #[cfg(test)]
    fn sprite_position(&self, pixel: usize) -> (u16, u16) {
        ((self.byte_x + pixel as u16) & 0x3ff, self.byte_y)
    }

    /// The sprite pen (1-15, 0 for none) at sprite position (`x`, `y`), with the sprites as
    /// they are now.
    pub(crate) fn sprite_pen_at(&mut self, x: u16, y: u16) -> u8 {
        if self.line != Some(y) {
            self.draw_line(y);
        }
        self.line_pens[usize::from(x & 0x3ff)]
    }
}

#[cfg(test)]
mod test {
    use super::*;

    fn write_sequence(asic: &mut Asic, bytes: &[u8]) {
        for &byte in bytes {
            asic.crtc_select_written(byte);
        }
    }

    #[test]
    fn the_lock_opens_with_the_sequence_and_closes_with_another_state_byte() {
        let mut asic = Asic::default();
        write_sequence(
            &mut asic,
            &[
                0xff, 0x00, 0xff, 0x77, 0xb3, 0x51, 0xa8, 0xd4, 0x62, 0x39, 0x9c, 0x46, 0x2b, 0x15,
                0x8a, 0xcd, 0xee,
            ],
        );
        assert!(asic.unlocked());
        write_sequence(
            &mut asic,
            &[
                0x01, 0x00, 0xff, 0x77, 0xb3, 0x51, 0xa8, 0xd4, 0x62, 0x39, 0x9c, 0x46, 0x2b, 0x15,
                0x8a, 0xa5, 0xee,
            ],
        );
        assert!(!asic.unlocked());
        // any EOK byte (Roudoudou's atboot: &87), but there must be one: the lock opens with it
        write_sequence(
            &mut asic,
            &[
                0x05, 0x00, 0xff, 0x77, 0xb3, 0x51, 0xa8, 0xd4, 0x62, 0x39, 0x9c, 0x46, 0x2b, 0x15,
                0x8a, 0xcd,
            ],
        );
        assert!(!asic.unlocked());
        write_sequence(&mut asic, &[0x87]);
        assert!(asic.unlocked());
        write_sequence(
            &mut asic,
            &[
                0x01, 0x00, 0xff, 0x77, 0xb3, 0x51, 0xa8, 0xd4, 0x62, 0x39, 0x9c, 0x46, 0x2b, 0x15,
                0x8a, 0x00,
            ],
        );
        assert!(!asic.unlocked());
        // a wrong byte, then the sequence again
        write_sequence(
            &mut asic,
            &[
                0xff, 0x00, 0xff, 0x77, 0x00, 0xff, 0x77, 0xb3, 0x51, 0xa8, 0xd4, 0x62, 0x39, 0x9c,
                0x46, 0x2b, 0x15, 0x8a, 0xcd, 0xee,
            ],
        );
        assert!(asic.unlocked());
        // a register selection alone does nothing
        write_sequence(&mut asic, &[12, 13, 0, 1]);
        assert!(asic.unlocked());
    }

    #[test]
    fn the_register_page_reads_back_as_the_real_asic() {
        let mut asic = Asic::default();
        let mut video = AsicVideo::default();
        asic.write(&mut video, 0x4123, 0xa7);
        assert_eq!(
            asic.read(&video, 0x4123),
            Some(0x07),
            "sprite data keeps 4 bits"
        );
        asic.write(&mut video, 0x6008, 0x34);
        asic.write(&mut video, 0x6009, 0x03);
        asic.write(&mut video, 0x600b, 0x01);
        assert_eq!(
            asic.read(&video, 0x6009),
            Some(0xff),
            "X's high byte sign extended"
        );
        assert_eq!(
            asic.read(&video, 0x600c),
            Some(0x34),
            "the magnification reads X"
        );
        assert_eq!(asic.read(&video, 0x600b), Some(0xff));
        asic.write(&mut video, 0x6402, 0x5a);
        asic.write(&mut video, 0x6403, 0xf3);
        assert_eq!(
            (asic.read(&video, 0x6402), asic.read(&video, 0x6403)),
            (Some(0x5a), Some(0x03))
        );
        assert_eq!(asic.read(&video, 0x6808), Some(0x3f));
        asic.write(&mut video, 0x6c0f, 0x05);
        assert_eq!(
            asic.read(&video, 0x6c03),
            Some(0x05),
            "the DMA registers read as DCSR"
        );
        assert_eq!(
            asic.read(&video, 0x7820),
            None,
            "the RAM below is read where no register is"
        );
    }

    #[test]
    fn the_gate_array_inks_reach_the_new_palette() {
        let mut video = AsicVideo::default();
        video.set_ink(16, 0x14); // the border black
        video.set_ink(1, 0x0a); // bright yellow
        assert_eq!(video.palette[16], 0x000);
        assert_eq!(video.palette[1], 0xff0, "green 15, red 15, blue 0");
    }

    #[test]
    fn sprites_are_drawn_with_their_magnification_and_priority() {
        let mut asic = Asic::default();
        let mut video = AsicVideo::default();
        for offset in 0..256 {
            asic.write(&mut video, 0x4000 + offset, 1);
            asic.write(&mut video, 0x4100 + offset, 2);
        }
        // sprite 0 at (32, 8) x2 in X, sprite 1 at (40, 8) x1
        for (sprite, x) in [(0u16, 32u8), (1, 40)] {
            asic.write(&mut video, 0x6000 + sprite * 8, x);
            asic.write(&mut video, 0x6001 + sprite * 8, 0);
            asic.write(&mut video, 0x6002 + sprite * 8, 8);
            asic.write(&mut video, 0x6003 + sprite * 8, 0);
        }
        asic.write(&mut video, 0x6004, 0b1001);
        asic.write(&mut video, 0x600c, 0b0101);
        video.byte_fetched(2, false, 1, 0); // line 8, X 32
        for tick in 0..=MAGNIFICATION_WRITE_DELAY_TICKS {
            assert_eq!(video.sprite_pen(0), 0, "the magnifications are not there yet ({tick})");
            video.pixel_tick();
        }
        assert_eq!(video.sprite_pen(0), 1);
        video.byte_fetched(2, true, 1, 0); // X 40: sprite 0 in front
        assert_eq!(video.sprite_pen(0), 1);
        video.byte_fetched(4, false, 1, 0); // X 64: sprite 0 (32 wide) ends, sprite 1 goes on
        assert_eq!(video.sprite_pen(0), 0, "sprite 1 ends at 56");
        video.byte_fetched(3, true, 1, 0); // X 56
        assert_eq!(video.sprite_pen(0), 1);
        video.byte_fetched(3, true, 3, 0); // line 24: both are 16 lines high
        assert_eq!(video.sprite_pen(0), 0);
    }

    #[test]
    fn dma_instructions_load_pause_repeat_and_stop() {
        let mut asic = Asic::default();
        let mut video = AsicVideo::default();
        let mut psg = crate::psg::Psg::default();
        // LOAD R8,&0F; REPEAT 2; LOAD R0,n; LOOP; INT|STOP
        let program: [u16; 5] = [0x080f, 0x2002, 0x0042, 0x4001, 0x4030];
        let ram: Vec<u8> = program.iter().flat_map(|w| w.to_le_bytes()).collect();
        let read = |address: u16| ram.get(usize::from(address) - 0x100).copied().unwrap_or(0);
        asic.write(&mut video, 0x6805, 0x00);
        asic.write(&mut video, 0x6c00, 0x00);
        asic.write(&mut video, 0x6c01, 0x01);
        asic.write(&mut video, 0x6c0f, 0x01);
        let mut lines = 0;
        while asic.dma[0].enabled && lines < 20 {
            asic.start_dma_line();
            for us in 1..40 {
                if asic.dma_us.is_some() {
                    asic.dma_microsecond(us, &mut psg, read);
                }
            }
            lines += 1;
        }
        assert_eq!(psg.register(8), 0x0f);
        assert_eq!(psg.register(0), 0x42);
        assert_eq!(lines, 7, "LOAD, REPEAT, (LOAD, LOOP) twice, INT|STOP");
        assert!(asic.dma_interrupt());
        assert_eq!(asic.acknowledge(true) & 7, 4, "channel 0's vector");
        assert!(
            !asic.dma_interrupt(),
            "cleared by the acknowledge, IVR bit 0 being clear"
        );
    }

    /// Runs one DMA line of channel 0 (one INT instruction) and tells the microsecond of its
    /// execution, `None` if it never happened; `disable_at` writes DCSR=0 at that microsecond.
    fn int_executed_at(disable_at: Option<u8>) -> Option<u8> {
        let mut asic = Asic::default();
        let mut video = AsicVideo::default();
        let mut psg = crate::psg::Psg::default();
        let ram: Vec<u8> = 0x4010u16.to_le_bytes().to_vec();
        let read = |address: u16| ram.get(usize::from(address) - 0x100).copied().unwrap_or(0);
        asic.write(&mut video, 0x6c00, 0x00);
        asic.write(&mut video, 0x6c01, 0x01);
        asic.write(&mut video, 0x6c0f, 0x01);
        asic.start_dma_line();
        for us in 1..20 {
            if disable_at == Some(us) {
                asic.write(&mut video, 0x6c0f, 0x00);
            }
            if asic.dma_us.is_some() {
                asic.dma_microsecond(us, &mut psg, read);
            }
            if asic.dma_interrupt() {
                return Some(us);
            }
        }
        None
    }

    /// Runs one DMA line of channels 0 and 1 (a LOAD each) and gives the microseconds the PSG is
    /// held in; a CPU access to the PPI starts at `access_at`.
    fn psg_held(access_at: Option<u8>) -> Vec<u8> {
        let mut asic = Asic::default();
        let mut video = AsicVideo::default();
        let mut psg = crate::psg::Psg::default();
        let read = |_| 0;
        for sar in [0x6c00, 0x6c04] {
            asic.write(&mut video, sar, 0x00);
            asic.write(&mut video, sar + 1, 0x01);
        }
        asic.write(&mut video, 0x6c0f, 0x03);
        asic.start_dma_line();
        let mut held = Vec::new();
        for us in 1..30 {
            if asic.dma_us.is_none() {
                break;
            }
            asic.dma_us = Some(us);
            asic.dma_microsecond(us, &mut psg, read);
            if access_at == Some(us) {
                asic.psg_access_starts(asic.dma_us);
            }
            if asic.psg_busy() {
                held.push(us);
            }
        }
        held
    }

    #[test]
    fn a_dma_load_holds_the_psg_for_7_us_from_the_end_of_the_fetches() {
        // fetches at 1 and 2, the LOADs' 8 us from 3 and 11, the PSG held for their last 7
        let expected: Vec<u8> = (4..11).chain(12..19).collect();
        assert_eq!(psg_held(None), expected);
        // an access later than a LOAD's first microsecond waits for it, the LOADs as they were
        assert_eq!(psg_held(Some(5)), expected);
    }

    #[test]
    fn an_access_in_a_loads_first_microsecond_delays_the_loads_from_there() {
        let delayed: Vec<u8> = (6..13).chain(14..21).collect();
        assert_eq!(psg_held(Some(4)), delayed);
        let second: Vec<u8> = (4..11).chain(14..21).collect();
        assert_eq!(psg_held(Some(12)), second);
    }

    #[test]
    fn a_dma_instruction_executes_after_its_fetch_and_the_extra_delay() {
        // fetch at 1, then the executions: the delay and one more microsecond
        assert_eq!(int_executed_at(None), Some(2 + DMA_EXECUTE_DELAY_US));
    }

    #[test]
    fn a_channel_disabled_before_its_execution_does_not_execute() {
        assert_eq!(int_executed_at(Some(2)), None);
        assert_eq!(
            int_executed_at(Some(2 + DMA_EXECUTE_DELAY_US + 1)),
            Some(2 + DMA_EXECUTE_DELAY_US),
            "already executed"
        );
    }

    #[test]
    fn the_snapshot_chunk_gives_the_asic_back() {
        let mut asic = Asic::default();
        let mut video = AsicVideo::default();
        write_sequence(
            &mut asic,
            &[
                0xff, 0x00, 0xff, 0x77, 0xb3, 0x51, 0xa8, 0xd4, 0x62, 0x39, 0x9c, 0x46, 0x2b, 0x15,
                0x8a, 0xcd, 0xee,
            ],
        );
        video.unlocked = true;
        video.rmr2 = 0x18;
        for (address, value) in [
            (0x4001, 0x0c),
            (0x4f00, 0x03),
            (0x6008, 0x40),
            (0x6009, 0x01),
            (0x600c, 0x0f),
            (0x6402, 0x5a),
            (0x6403, 0x0f),
            (0x6800, 0x80),
            (0x6801, 0x20),
            (0x6802, 0x30),
            (0x6803, 0x40),
            (0x6804, 0x8c),
            (0x6805, 0x40),
            (0x6c04, 0x20),
            (0x6c05, 0x81),
            (0x6c06, 0x07),
            (0x6c0f, 0x02),
        ] {
            asic.write(&mut video, address, value);
        }
        asic.set_analogue_input(2, 0x21);
        let chunk = asic.snapshot_chunk(&video);
        assert_eq!(chunk.len(), SNAPSHOT_CHUNK_LEN);
        assert_eq!(
            chunk[0], 0x0c,
            "the first two pixels of sprite 0 in one byte"
        );

        let mut restored = Asic::default();
        let mut restored_video = AsicVideo::default();
        restored
            .restore_snapshot_chunk(&mut restored_video, &chunk)
            .unwrap();
        assert_eq!(restored.snapshot_chunk(&restored_video), chunk);
        assert!(restored.unlocked() && restored_video.unlocked);
        assert_eq!(restored.read(&restored_video, 0x4001), Some(0x0c));
        assert_eq!(restored.read(&restored_video, 0x6009), Some(0x01));
        assert_eq!(restored.read(&restored_video, 0x680a), Some(0x21));
        assert_eq!(restored.read(&restored_video, 0x6c00), Some(0x02));
        assert_eq!(restored.split(), Some((0x20, 0x3040)));
    }

    #[test]
    fn the_raster_line_does_not_wrap_at_256() {
        // Prehistorik II (Plus): R4=38, PRI=40: line 296 is not line 40
        assert_eq!(line_number(5, 0), 40);
        assert_eq!(line_number(37, 0), 296);
    }

    #[test]
    fn a_raster_interrupt_takes_dma_0s_vector_in_the_lower_half_of_8k() {
        let mut asic = Asic::default();
        let mut video = AsicVideo::default();
        asic.write(&mut video, 0x6805, 0x40);
        asic.note_ga_interrupt(true);
        asic.bus_cycle(None);
        assert_eq!(asic.acknowledge(true), 0x46);
        assert_eq!(asic.acknowledge(false), 0x44);
        asic.bus_cycle(Some(0x76));
        assert_eq!(asic.acknowledge(false), 0x46, "after a HALT");
        asic.bus_cycle(Some(0xed));
        asic.bus_cycle(Some(0x44));
        assert_eq!(asic.acknowledge(false), 0x44, "after a NEG: two bytes");
        asic.bus_cycle(Some(0x3e));
        asic.bus_cycle(None);
        assert_eq!(asic.acknowledge(false), 0x44, "after a LD A,n: an operand read");
    }

    use bemu_base::chip::{WriteAddressChip, WriteDataChip};

    /// One clock of the Z80 as the ASIC sees it: the control pins in `low` low (the others
    /// high), `a` on the address bus's A8, A9, A13 and A14, `data` on the data bus.
    fn z80_clock(asic: &mut Asic, cpu: &mut Z80, low: &[Z80Pin], a: u16, data: u8) -> bool {
        use Z80Pin::*;
        for pin in [Neg_MREQ, Neg_IORQ, Neg_M1, Neg_RFSH, Neg_RD, Neg_WR] {
            cpu.set_pin(pin, !low.contains(&pin));
        }
        for (pin, bit) in [(A8, 8), (A9, 9), (A13, 13), (A14, 14)] {
            cpu.set_pin(pin, a >> bit & 1 != 0);
        }
        cpu.set_data_on_pins(data);
        asic.watch_bus(cpu, &AsicVideo::default())
    }

    /// An opcode fetch and its refresh.
    fn fetch(asic: &mut Asic, cpu: &mut Z80, opcode: u8) {
        use Z80Pin::*;
        z80_clock(asic, cpu, &[Neg_M1, Neg_MREQ, Neg_RD], 0, opcode);
        z80_clock(asic, cpu, &[Neg_RFSH], 0, opcode);
        z80_clock(asic, cpu, &[Neg_RFSH, Neg_MREQ], 0, opcode);
        z80_clock(asic, cpu, &[], 0, opcode);
    }

    /// An interrupt acknowledge with `pc` on the address bus: the vector the ASIC drives.
    fn acknowledge(asic: &mut Asic, cpu: &mut Z80, pc: u16) -> u8 {
        use Z80Pin::*;
        z80_clock(asic, cpu, &[Neg_M1], pc, 0xff);
        assert_eq!(asic.driven_byte(AsicPin::D0), None, "not before /IORQ");
        z80_clock(asic, cpu, &[Neg_M1, Neg_IORQ], pc, 0xff);
        let vector = asic.driven_byte(AsicPin::D0).expect("the ASIC drives its vector");
        z80_clock(asic, cpu, &[], pc, 0xff);
        assert_eq!(asic.driven_byte(AsicPin::D0), None, "nor after it");
        vector
    }

    /// The ASIC drives its data pins for the reads it answers, and for those only: a register
    /// of its page once RMR2 maps it, an IN from its Gate Array's port and from its CRTC's
    /// write-only ports.
    #[test]
    fn the_asic_drives_its_data_pins_for_the_reads_it_answers() {
        use Z80Pin::*;
        let mut asic = Asic::default();
        let mut video = AsicVideo::default();
        let mut cpu = Z80::default();
        // the last byte the bus carried
        const LAST: u8 = 0x78;
        cpu.set_data_on_pins(LAST);
        let mut cycle = |asic: &mut Asic, video: &AsicVideo, low: &[Z80Pin], address: u16| {
            for pin in [Neg_MREQ, Neg_IORQ, Neg_M1, Neg_RFSH, Neg_RD, Neg_WR] {
                cpu.set_pin(pin, !low.contains(&pin));
            }
            cpu.set_address_on_pins(address);
            asic.watch_bus(&cpu, video);
            asic.driven_byte(AsicPin::D0)
        };
        // the ADC's channel 0 reads &3F; nothing answers at &7800 (the RAM below does)
        const READ: [Z80Pin; 2] = [Neg_MREQ, Neg_RD];
        assert_eq!(cycle(&mut asic, &video, &READ, 0x6808), None, "the page is not mapped");
        video.rmr2 = 0x18;
        assert_eq!(cycle(&mut asic, &video, &READ, 0x6808), Some(asic.adc[0]));
        assert_eq!(cycle(&mut asic, &video, &READ, 0x7800), None, "no register there");
        assert_eq!(cycle(&mut asic, &video, &READ, 0x2808), None, "outside the page");
        assert_eq!(cycle(&mut asic, &video, &[Neg_MREQ, Neg_WR], 0x6808), None, "a write");
        assert_eq!(cycle(&mut asic, &video, &[], 0x6808), None, "no cycle");
        // the write-only ports: the bus keeps what it carried
        const IN: [Z80Pin; 2] = [Neg_IORQ, Neg_RD];
        assert_eq!(cycle(&mut asic, &video, &IN, 0x7f00), Some(LAST), "Gate Array");
        assert_eq!(cycle(&mut asic, &video, &IN, 0xbc00), Some(LAST), "CRTC select");
        assert_eq!(cycle(&mut asic, &video, &IN, 0xbd00), Some(LAST), "CRTC write");
        assert_eq!(cycle(&mut asic, &video, &IN, 0x7500), None, "the PPI answers there");
        assert_eq!(cycle(&mut asic, &video, &IN, 0xbf00), None, "the CRTC's own read port");
        assert_eq!(cycle(&mut asic, &video, &IN, 0xf400), None, "the PPI");
        assert_eq!(cycle(&mut asic, &video, &[Neg_IORQ, Neg_WR], 0x7f00), None, "an OUT");
    }

    /// The ASIC latches the ROM number from a write to &DFxx on the Z80's pins, and drives the
    /// cartridge's address pins with the page of the ROM the Z80 addresses: the upper one's
    /// in the last quarter, the lower one's (RMR2) elsewhere.
    #[test]
    fn the_asic_drives_the_cartridge_page_of_the_rom_addressed() {
        use Z80Pin::*;
        let mut asic = Asic::default();
        let mut video = AsicVideo::default();
        let mut cpu = Z80::default();
        // one clock of the Z80 with `low` low, `address` and `data` on its buses: the page
        // then on the ASIC's pins
        let mut z80_clock =
            |asic: &mut Asic, video: &AsicVideo, low: &[Z80Pin], address: u16, data: u8| {
                for pin in [Neg_MREQ, Neg_IORQ, Neg_M1, Neg_RFSH, Neg_RD, Neg_WR] {
                    cpu.set_pin(pin, !low.contains(&pin));
                }
                cpu.set_address_on_pins(address);
                cpu.set_data_on_pins(data);
                asic.watch_bus(&cpu, video);
                asic.cartridge_page()
            };
        const READ: [Z80Pin; 2] = [Neg_MREQ, Neg_RD];
        const OUT: [Z80Pin; 2] = [Neg_IORQ, Neg_WR];
        // after a reset: ROM 0 is BASIC (page 1), the lower ROM is page 0
        assert_eq!(z80_clock(&mut asic, &video, &READ, 0xc000, 0xff), 1);
        assert_eq!(z80_clock(&mut asic, &video, &READ, 0x0000, 0xff), 0);
        // RMR2's page, wherever the lower ROM is
        video.rmr2 = 0x0d;
        assert_eq!(z80_clock(&mut asic, &video, &READ, 0x4000, 0xff), 5);
        assert_eq!(z80_clock(&mut asic, &video, &READ, 0xc000, 0xff), 1, "not the upper ROM's");
        // &DFxx: 128-159 are the cartridge's pages
        z80_clock(&mut asic, &video, &OUT, 0xdf00, 0x9f);
        assert_eq!(asic.rom_number(), 0x9f);
        assert_eq!(z80_clock(&mut asic, &video, &READ, 0xffff, 0xff), 31);
        assert_eq!(z80_clock(&mut asic, &video, &READ, 0x8000, 0xff), 5, "the lower ROM's");
        // what is not a write to &DFxx leaves the latch alone
        z80_clock(&mut asic, &video, &OUT, 0x7f00, 0x84);
        z80_clock(&mut asic, &video, &[Neg_IORQ, Neg_RD], 0xdf00, 0x01);
        z80_clock(&mut asic, &video, &[Neg_IORQ, Neg_M1], 0xdf00, 0x02);
        z80_clock(&mut asic, &video, &[Neg_MREQ, Neg_WR], 0xdf00, 0x03);
        assert_eq!(asic.rom_number(), 0x9f);
        // ROM 7 is BASIC without a disc drive, AMSDOS (page 3) with one; the strap outlives
        // a reset, the number does not
        z80_clock(&mut asic, &video, &OUT, 0xdf00, 7);
        assert_eq!(z80_clock(&mut asic, &video, &READ, 0xc000, 0xff), 1);
        asic.set_disc_rom(true);
        assert_eq!(z80_clock(&mut asic, &video, &READ, 0xc000, 0xff), 3);
        z80_clock(&mut asic, &video, &OUT, 0xdf00, 0x0c);
        assert_eq!(z80_clock(&mut asic, &video, &READ, 0xc000, 0xff), 1, "any other: BASIC");
        z80_clock(&mut asic, &video, &OUT, 0xdf00, 7);
        asic.reset();
        assert_eq!(asic.rom_number(), 0);
        z80_clock(&mut asic, &video, &OUT, 0xdf00, 7);
        assert_eq!(z80_clock(&mut asic, &video, &READ, 0xc000, 0xff), 3);
        // a snapshot's number
        asic.load_rom_number(0x82);
        assert_eq!(asic.cartridge_page(), 2, "at once: the Z80 addresses the upper ROM");
    }

    /// The ASIC takes a write to its register page from the Z80's pins when /WR falls, and does
    /// it on its fifth 16 MHz clock after that; a write elsewhere, or with the page not mapped,
    /// is not its own.
    #[test]
    fn the_asic_takes_the_writes_to_its_register_page_from_the_pins() {
        use Z80Pin::*;
        let mut asic = Asic::default();
        let mut video = AsicVideo::default();
        let mut cpu = Z80::default();
        // one clock of the Z80 with `low` low, `address` and `data` on its buses
        let mut z80_clock =
            |asic: &mut Asic, video: &AsicVideo, low: &[Z80Pin], address: u16, data: u8| {
                for pin in [Neg_MREQ, Neg_IORQ, Neg_M1, Neg_RFSH, Neg_RD, Neg_WR] {
                    cpu.set_pin(pin, !low.contains(&pin));
                }
                cpu.set_address_on_pins(address);
                cpu.set_data_on_pins(data);
                asic.watch_bus(&cpu, video);
            };
        // a write cycle: T1 (/MREQ), T2 (/WR)
        let mut write = |asic: &mut Asic, video: &AsicVideo, address: u16, data: u8| {
            z80_clock(asic, video, &[], address, data);
            z80_clock(asic, video, &[Neg_MREQ], address, data);
            z80_clock(asic, video, &[Neg_MREQ, Neg_WR], address, data);
        };
        // (pen 1's red and blue, at &6402)
        write(&mut asic, &video, 0x6402, 0x5a);
        assert!(!asic.page_write_waits(), "the page is not mapped");
        video.rmr2 = 0x18;
        write(&mut asic, &video, 0x2402, 0x5a);
        assert!(!asic.page_write_waits(), "outside the page");
        write(&mut asic, &video, 0x6402, 0x5a);
        assert!(asic.page_write_waits());
        for clock in 1..=4 {
            assert_eq!(asic.clock(&mut video), None, "clock {clock}");
            assert_ne!(asic.read(&video, 0x6402), Some(0x5a), "clock {clock}");
        }
        assert_eq!(asic.clock(&mut video), Some((0x6402, 0x5a)));
        assert_eq!(asic.read(&video, 0x6402), Some(0x5a));
        assert!(!asic.page_write_waits(), "done once");
    }

    #[test]
    fn the_asic_finds_the_z80s_bus_cycles_on_its_pins() {
        use Z80Pin::*;
        let mut asic = Asic::default();
        let mut video = AsicVideo::default();
        let mut cpu = Z80::default();
        asic.write(&mut video, 0x6805, 0x40);
        asic.note_ga_interrupt(true);
        // a memory read (LD A,(HL)'s): not an opcode fetch
        z80_clock(&mut asic, &mut cpu, &[Neg_MREQ, Neg_RD], 0, 0x12);
        z80_clock(&mut asic, &mut cpu, &[], 0, 0x12);
        assert_eq!(acknowledge(&mut asic, &mut cpu, 0x2345), 0x46);
        assert_eq!(acknowledge(&mut asic, &mut cpu, 0x1345), 0x44);
        fetch(&mut asic, &mut cpu, 0x76);
        assert_eq!(acknowledge(&mut asic, &mut cpu, 0x1345), 0x46, "after a HALT");
        fetch(&mut asic, &mut cpu, 0xed);
        fetch(&mut asic, &mut cpu, 0x44);
        assert_eq!(acknowledge(&mut asic, &mut cpu, 0x1345), 0x44, "after a NEG: two bytes");
        fetch(&mut asic, &mut cpu, 0x00);
        // an OUT: an I/O cycle
        z80_clock(&mut asic, &mut cpu, &[Neg_IORQ, Neg_WR], 0x7f00, 0x8d);
        z80_clock(&mut asic, &mut cpu, &[], 0x7f00, 0x8d);
        assert_eq!(acknowledge(&mut asic, &mut cpu, 0x1345), 0x44, "after an OUT");
    }

    #[test]
    fn the_lock_hears_the_crtc_select_writes_on_the_z80s_pins() {
        use Z80Pin::*;
        let mut asic = Asic::default();
        let mut cpu = Z80::default();
        let mut changed = false;
        for byte in [0x00, 0x55, 0x00].into_iter().chain(UNLOCK_SEQUENCE) {
            // OUT (C),r to &BC00, then to the Gate Array (&7Fxx: A14 high), which it ignores
            z80_clock(&mut asic, &mut cpu, &[Neg_IORQ, Neg_WR], 0xbc00, byte);
            changed |= z80_clock(&mut asic, &mut cpu, &[], 0xbc00, byte);
            z80_clock(&mut asic, &mut cpu, &[Neg_IORQ, Neg_WR], 0x7f00, 0);
            z80_clock(&mut asic, &mut cpu, &[], 0x7f00, 0);
        }
        assert!(changed && asic.unlocked());
    }

    /// Kevin Thacker's acid test "dma pause (force stop)": a channel stopped in a pause goes on
    /// with it once it is enabled again.
    #[test]
    fn a_pause_outlives_a_stop_of_its_channel() {
        let mut asic = Asic::default();
        let mut video = AsicVideo::default();
        let mut psg = crate::psg::Psg::default();
        asic.write(&mut video, 0x6c0f, 0x01);
        asic.execute_dma(0, 0x1005, &mut psg); // PAUSE 5
        asic.start_dma_line();
        asic.write(&mut video, 0x6c0f, 0x00);
        asic.start_dma_line();
        assert_eq!(asic.dma[0].pause, 4, "it waits while the channel is stopped");
        asic.write(&mut video, 0x6c0f, 0x01);
        asic.start_dma_line();
        assert_eq!(asic.dma[0].pause, 3);
    }

    #[test]
    fn repeat_0_ends_the_loop_and_a_prescaler_write_restarts_the_pause_unit() {
        let mut asic = Asic::default();
        let mut video = AsicVideo::default();
        let mut psg = crate::psg::Psg::default();
        asic.write(&mut video, 0x6c0f, 0x01);
        asic.dma[0].address = 0x0102;
        asic.execute_dma(0, 0x2003, &mut psg); // REPEAT 3
        asic.dma[0].address = 0x0200;
        asic.execute_dma(0, 0x2000, &mut psg); // REPEAT 0
        assert_eq!(
            (asic.dma[0].loop_count, asic.dma[0].loop_address),
            (0, 0x0200),
            "REPEAT 0 ends the loop in progress"
        );

        asic.write(&mut video, 0x6c02, 5);
        asic.execute_dma(0, 0x1002, &mut psg); // PAUSE 2
        asic.start_dma_line();
        asic.start_dma_line();
        assert_eq!(asic.dma[0].pause_hsyncs, 3);
        asic.write(&mut video, 0x6c02, 1);
        asic.start_dma_line();
        assert_eq!(
            (asic.dma[0].pause, asic.dma[0].pause_hsyncs),
            (1, 1),
            "the count in progress wrapped at once"
        );
    }

    /// Where the raster interrupt is asked for PRI 1 (C4, C9, C0), with HSYNC at `r2` for 14
    /// characters on a 64 character line.
    fn raster_interrupt_position(r2: u8) -> (u8, u8, u8) {
        use crate::crtc::{Crtc, CrtcType};
        use crate::ga40010::{Ga, PlusAsicGa};
        use bemu_base::chip::Chip;
        let mut crtc = Crtc::with_chip(crate::crtc::Asic::new(CrtcType::Crtc3));
        for (register, value) in [
            (0, 63),
            (1, 40),
            (2, r2),
            (3, 0x8e),
            (4, 38),
            (6, 25),
            (7, 30),
            (9, 7),
        ] {
            crtc.do_write_register(register, value);
        }
        let mut ga = Ga::<PlusAsicGa>::default();
        let mut psg = crate::psg::Psg::default();
        let mut asic = Asic::default();
        let mut video = AsicVideo::default();
        asic.write(&mut video, 0x6800, 1);
        for _ in 0..40_000 {
            crtc.tick();
            if asic.microsecond(&crtc, &mut psg, |_| 0) {
                ga.raise_raster_interrupt();
            }
            if !ga.get_pin(crate::ga40010::GaPin::Neg_INT) {
                let c = crtc.counters();
                return (c.vcc, c.vlc, c.hcc);
            }
        }
        panic!("no raster interrupt");
    }

    #[test]
    fn the_raster_interrupt_is_asked_where_line_and_hsync_meet() {
        // INT on C0=47: the Z80 halted there is in &0038 on C0=52, as in ACE-DL and AMSpiriT
        assert_eq!(
            raster_interrupt_position(46),
            (0, 1, 47),
            "just after the HSYNC start of line 1"
        );
        let (vcc, vlc, hcc) = raster_interrupt_position(51);
        assert!(
            (vcc, vlc) == (0, 1) && hcc < 4,
            "line 0's HSYNC running over into line 1: {hcc}"
        );
        let (vcc, vlc, hcc) = raster_interrupt_position(50);
        assert!(
            (vcc, vlc) == (0, 1) && hcc < 4,
            "line 0's HSYNC ending on its last character still meets line 1: {hcc}"
        );
    }
}

/// One bus cycle of the PSG, by its pins: BDIR, BC1 and DA0-7, the PSG acting on them.
fn drive_psg(psg: &mut crate::psg::Psg, bdir: bool, bc1: bool, data: u8) {
    use crate::psg::PsgPin;
    psg.set_pin(PsgPin::BDIR, bdir);
    psg.set_pin(PsgPin::BC1, bc1);
    psg.set_byte_on_pins(PsgPin::DA0, data);
    psg.tick();
}

fn idle_z80_bus() -> u64 {
    u64::MAX
}

fn no_psg_address() -> u8 {
    0xff
}
