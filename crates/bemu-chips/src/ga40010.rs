//! The Amstrad Gate Array 40010 as its schematic draws it: every flip-flop, latch and counter of
//! Gerald's reverse engineering of the die (`doc/40010-simplified_V03.pdf`, sheet and gate numbers
//! are quoted along the code), stepped at 16 MHz and talking through its pins only.
//!
//! The sequencer's sixteen states are numbered as the periods of Gerald's measured chronogram
//! (`doc/gerald/GA_Timings.png`): RAS rises on period 0. On that scale:
//!
//! | signal            | high during periods                     |
//! |-------------------|-----------------------------------------|
//! | PHI (Z80 clock)   | 1-2, 5-6, 9-10, 13-14                   |
//! | CCLK              | 6-10                                    |
//! | /CPU              | 0-9                                     |
//! | READY             | 12.5-16.5                               |
//! | /RAS              | 0-1, 10-11                              |
//! | /CAS              | 1-3.5, 6-7.5, 11-13.5                   |
//!
//! A video byte is latched when /CAS rises on periods 6 and 11, loaded in the shift register on
//! periods 8 and 0, and its first pixel is on the RGB pins on periods 10 and 2.
//!
//! How time is cut: the pins are given once per period ([`Ga::pins`]: what moved since the
//! period before, the asynchronous parts of the chip react at once), then the clock runs one
//! period ([`Ga::clock`]: the rising edge every flip-flop takes, then the falling edge that
//! READY and /CASAD take half a period later).
//!
//! How it is made fast: the flip-flops that read the sequencer only, and those of the video
//! control, are the bits of two bytes (`clocks`, `control`) that a clock loads from tables made
//! of the sheets' equations (`edges`, `CONTROL`, `PENS`); the gates settle by parts, each where
//! something it reads moved (`Ga::settle`). `examples/ga_speed.rs` times the chip alone.
//!
//! Not drawn here: the RESET pin (it only presets the border, the ROM bits and the mode).
//!
//! The schematic is the 40010's. The other Gate Arrays (the 40007 and 40008, and those inside
//! the ASICs of the cost-down CPC and of the CPC+) are this chip with another [`GaKind`]: its
//! constants are all a Gate Array changes, each FITTED (not drawn on the schematic) and saying
//! where its value comes from. `Ga<K>` is built once per kind with them as constants.
//!
//! CRTC and Gate Array emulation based on the specifications of the Amstrad CPC CRTC Compendium,
//! by Longshot (CC BY-NC-ND 4.0).

mod characters;
mod kinds;
mod plus;
mod shortcuts;

pub use characters::*;
pub use kinds::*;
pub use plus::*;

use crate::ga::RgbLevels;
use bemu_base::chip::{Chip, PinsBuffer};
use bemu_base::shortcut::{OnTheTicks, Shortcuts, Stepping};
use std::marker::PhantomData;

/// The colours kept for [`GaKind::COLOUR_TICKS`]: a byte each of a 64-bit word.
pub const COLOUR_RING: usize = 8;

/// In [`Outputs::colours`]: the chip has not been clocked that long ago.
const NO_COLOUR: u8 = 0xff;

/// FITTED, NOT FROM THE SCHEMATIC: the next monitor's HSYNC goes out one tick sooner than
/// [`GaKind::SYNC_TICKS`] says, both edges. Two events ask for it, both read on the pins, and
/// both copied from the older automaton (former behaviour):
///
/// - the HS pin low for a single tick between two highs: a CRTC 1 ended an HSYNC and started
///   another on the same character (ACCC 15.3.4). The chip of the schematic sends a second
///   monitor's HSYNC, as the older automaton did, 6 characters after the first; the older
///   automaton's came a tick sooner. That tick decides whether the monitor follows it: the
///   text under the stripes of Shaker DH B1 and B2 is bent on the real CPC's photo (CRTC 1)
///   and with the older automaton, straight without this;
/// - the VS pin rising: the older automaton started its HSYNC count again there, and the next
///   HSYNC counted from one. Nothing in the schematic does so and no photo shows it (one
///   scanline, one pixel to the left, in Shaker D3 D1 to D11): kept for the pictures to be the
///   older automaton's, the first thing to drop.
const EARLY_HSYNC: u8 = 1;
/// The monitor's HSYNC that [`EARLY_HSYNC`] moves has started.
const EARLY_HSYNC_RUNS: u8 = 2;

/// FITTED, NOT FROM THE SCHEMATIC: what happens between the chip's logic and its pins, see
/// [`GaKind::SYNC_TICKS`]. [`Ga::tick`] keeps it.
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(default)]
pub struct Outputs {
    /// /INT on the last periods, newest in bit 0 (see [`GaKind::INTERRUPT_RIPPLE_PERIODS`]).
    int: u8,
    /// The colour numbers of the last ticks, a byte each, newest in the low one (see
    /// [`GaKind::COLOUR_TICKS`]); [`NO_COLOUR`] where the chip was not clocked yet.
    colours: u64,
    /// The vertical blanking on the last ticks, newest in bit 0.
    vblank: u32,
    /// The HSYNC pin on the last ticks, newest in bit 0 (see [`GaKind::HSYNC_BLACK_TICKS`]).
    black: u32,
    /// The HSYNC taken in on the last ticks, newest in bit 0 (see
    /// [`GaKind::HSYNC_SAMPLE_PERIOD`]).
    hsync: u8,
    /// The monitor's HSYNC on the last ticks, newest in bit 0 (see [`GaKind::SYNC_TICKS`]).
    monitor: u8,
    /// The HS pin on the last two ticks (bits 0 and 1, newest in bit 0) and the VS pin on the
    /// last one (bit 2).
    pins: u8,
    /// Whether the next monitor's HSYNC goes out a tick sooner: [`EARLY_HSYNC`],
    /// then [`EARLY_HSYNC_RUNS`] while that HSYNC lasts.
    early: u8,
    /// /CAS on the last tick, and what its fall asked of the video RAM (see
    /// [`Ga::video_fetch`]).
    cas_n: bool,
    fetch: Option<bool>,
    /// The VSYNC sent to the monitor.
    vsync: bool,
    /// The colour on the RGB pins, `None` for black.
    shown: Option<u8>,
}

/// The levels that go into the histories of [`Outputs`].
struct HistoryLevels {
    hsync: bool,
    monitor: bool,
    lines: bool,
    int: bool,
}

impl Default for Outputs {
    fn default() -> Self {
        Self {
            int: 0xff,
            colours: u64::from_ne_bytes([NO_COLOUR; COLOUR_RING]),
            vblank: 0,
            black: 0,
            hsync: 0,
            monitor: 0,
            pins: 0,
            early: 0,
            cas_n: true,
            fetch: None,
            vsync: false,
            shown: None,
        }
    }
}

/// The chip's pins (the board's side of them: the RGB outputs go to the monitor, see
/// [`Ga::rgb_levels`]). `Neg_` pins are active low.
///
/// D0-D7 are on the RAM's side of the data bus: the 74LS244 of the board puts the Z80's byte
/// there while /244E is low, the RAM's otherwise (the video byte).
#[allow(non_camel_case_types)]
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
#[repr(u64)]
pub enum GaPin {
    // inputs
    D0 = 1 << 0,
    D1 = 1 << 1,
    D2 = 1 << 2,
    D3 = 1 << 3,
    D4 = 1 << 4,
    D5 = 1 << 5,
    D6 = 1 << 6,
    D7 = 1 << 7,
    Neg_M1 = 1 << 8,
    Neg_IORQ = 1 << 9,
    Neg_RD = 1 << 10,
    Neg_MREQ = 1 << 11,
    A14 = 1 << 12,
    A15 = 1 << 13,
    /// The CRTC's HSYNC, VSYNC and DISPEN.
    HSYNC = 1 << 14,
    VSYNC = 1 << 15,
    DISPEN = 1 << 16,
    /// The level of the HSYNC pin where the chip's clock finds it (no other pin of the chip, see
    /// `CrtcPin::HS_AT_CLOCK`): the black follows it. No gate reads it, see [`INPUT_PINS`].
    HSYNC_AT_CLOCK = 1 << 17,

    // outputs
    /// The CRTC's clock.
    CCLK = 1 << 20,
    /// The Z80's clock (the chip's pin carries its inverse to the board's inverter).
    PHI = 1 << 21,
    /// The Z80's /WAIT.
    READY = 1 << 22,
    /// See [`Ga::int_pin_n`].
    Neg_INT = 1 << 23,
    /// The RAM's write strobe.
    Neg_MWE = 1 << 24,
    Neg_ROMEN = 1 << 25,
    Neg_RAMRD = 1 << 26,
    Neg_CAS = 1 << 27,
    Neg_RAS = 1 << 28,
    Neg_CASAD = 1 << 29,
    /// Low while the Z80 owns the RAM's address.
    Neg_CPU = 1 << 30,
    /// Enables the 74LS244: the Z80's data on the RAM's side of the bus.
    Neg_244E = 1 << 31,
    /// The monitor's composite sync.
    Neg_SYNC = 1 << 32,
}

impl From<GaPin> for u64 {
    fn from(pin: GaPin) -> Self {
        pin as u64
    }
}

/// The mode the chip showed on each of the two periods before, 2 bits a period, the last one in
/// the low bits.
#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
struct ModesBefore(u8);

impl ModesBefore {
    const fn steady(mode: u8) -> Self {
        Self(mode & 3 | (mode & 3) << 2)
    }

    /// A period of a chip that shows the mode `shown`: the modes its pixels are clocked with.
    #[inline(always)]
    fn clocked<V: GaKind>(&mut self, shown: u8) -> PixelModes {
        let (last, before_last) = (self.0 & 3, self.0 >> 2 & 3);
        self.0 = last << 2 | shown & 3;
        if V::RATE_LATE {
            return PixelModes { pens: shown, control: before_last, rate_2: before_last == 2 };
        }
        PixelModes {
            pens: if V::PENS_LATE { last } else { shown },
            control: if V::MODE_2_LATE && last != 2 { last } else { shown },
            rate_2: shown == 2,
        }
    }
}

/// The mode, for each part of the pixels' path: the same one, but for some periods after a mode is
/// taken (see [`GaKind::PENS_LATE`], [`GaKind::MODE_2_LATE`] and
/// [`GaKind::RATE_LATE`]).
#[derive(Clone, Copy)]
struct PixelModes {
    /// The one the pens are decoded in (sheet 13).
    pens: u8,
    /// The one the video control reads (sheet 10).
    control: u8,
    /// The shift register may go at the rate of mode 2.
    rate_2: bool,
}

/// The input pins (D0-D7 and the control lines): bits 0-16.
const INPUT_PINS: u64 = ((GaPin::DISPEN as u64) << 1) - 1;

/// The input pins as the chip takes them in: a view of its pin word.
#[derive(Clone, Copy)]
struct Inputs(u64);

bemu_base::pin_view!(Inputs, GaPin;
    m1_n: Neg_M1, iorq_n: Neg_IORQ, rd_n: Neg_RD, mreq_n: Neg_MREQ, a15: A15, a14: A14,
    hsync: HSYNC, hsync_at_clock: HSYNC_AT_CLOCK, vsync: VSYNC, dispen: DISPEN);

impl Inputs {
    /// D0-D7.
    #[inline(always)]
    fn d(self) -> u8 {
        (self.0 >> (GaPin::D0 as u64).trailing_zeros()) as u8
    }
}

/// The input pins, as the chip takes them in on its clock (inside the chip: see [`GaPin`] for
/// its pins). The control lines are levels: `true` is the high (inactive) level of an active-low
/// line.
#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct Pins {
    pub m1_n: bool,
    pub iorq_n: bool,
    pub rd_n: bool,
    pub mreq_n: bool,
    pub a15: bool,
    pub a14: bool,
    pub d: u8,
    pub hsync: bool,
    pub vsync: bool,
    pub dispen: bool,
}

impl Default for Pins {
    fn default() -> Self {
        Self {
            m1_n: true,
            iorq_n: true,
            rd_n: true,
            mreq_n: true,
            a15: true,
            a14: true,
            d: 0xff,
            hsync: false,
            vsync: false,
            dispen: false,
        }
    }
}

/// The states of the sequencer in their order (sheet 2): a Johnson counter, S0 is bit 0.
const SEQUENCE: [u8; 16] = [
    0xff, 0xfe, 0xfc, 0xf8, 0xf0, 0xe0, 0xc0, 0x80, 0x00, 0x01, 0x03, 0x07, 0x0f, 0x1f, 0x3f, 0x7f,
];

/// The registers of sheet 4 are latches, open while the sequencer is on this period with a
/// register write on the bus.
pub const REGISTER_PERIOD: u8 = 0;

/// The flip-flops the sequencer drives ([`clocks`]) as each period finds them, once the
/// sequencer has gone round: what [`Ga::clock_edges`] makes of them, edge after edge (`edges`:
/// see [`edges`]).
const fn clocks_by_period(edges: &[u16; 16]) -> [u8; 16] {
    let mut table = [0; 16];
    let mut was = clocks::RAS_N | clocks::CASAD_N;
    let mut period = 8;
    let mut done = 0;
    while done < 64 {
        table[period] = was;
        let edge = edges[period];
        let rise = edge as u8 & clocks::LOADED
            | was & clocks::LATE
            | (!was & clocks::PHI_PIXELS_N) << 1;
        let ready = edge & EDGE_READY != 0
            || (rise & clocks::RAS_N == 0 && rise & clocks::READY != 0);
        was = rise & !clocks::LATE
            | (rise & (clocks::RAS_N | clocks::VIDEO_CAS)) << 1
            | if ready { clocks::READY } else { 0 };
        period = (period + 1) & 15;
        done += 1;
    }
    table
}

/// `S<bit>` of the sequencer on `period`. Past S7, the Johnson counter's next bits: what
/// `S<bit - n>` was `n` periods before is `S<bit>`, inverted from 8 on.
const fn sequencer(period: usize, bit: u8) -> bool {
    if bit < 8 {
        SEQUENCE[period] & (1 << bit) != 0
    } else {
        SEQUENCE[period] & (1 << (bit - 8)) == 0
    }
}

/// The flip-flops that read the sequencer only, a bit each of [`Ga::clocks`]: the clock's
/// rising edge loads them from a table ([`edges`]), its falling edge moves the late ones.
mod clocks {
    /// /PHI (sheet 3).
    pub const PHI_N: u8 = 1 << 0;
    /// /RAS (sheet 3), and /CASAD: /RAS as the falling edge takes it.
    pub const RAS_N: u8 = 1 << 1;
    pub const CASAD_N: u8 = RAS_N << 1;
    /// The /CAS of the video accesses (U706, sheet 7), and the same as the falling edge takes
    /// it (U709).
    pub const VIDEO_CAS: u8 = 1 << 3;
    pub const VIDEO_CAS_LATE: u8 = VIDEO_CAS << 1;
    /// READY (sheet 3), which the falling edge sets and /RAS keeps.
    pub const READY: u8 = 1 << 5;
    /// /PHI on the pixels' periods (see [`super::GaKind::PIXELS_LATE`]), and PHI one period
    /// late (U1007, sheet 10): the former, inverted, as the next rising edge takes it.
    pub const PHI_PIXELS_N: u8 = 1 << 6;
    pub const PHI_LATE: u8 = PHI_PIXELS_N << 1;

    /// Those the rising edge loads from the sequencer.
    pub const LOADED: u8 = PHI_N | RAS_N | VIDEO_CAS | PHI_PIXELS_N;
    /// Those the falling edge moves.
    pub const LATE: u8 = CASAD_N | VIDEO_CAS_LATE | READY;
}

/// In an entry of [`edges`], above the flip-flops of [`clocks`]: the load of the shift register
/// (sheet 10: `control::LOAD` takes it); READY is set on the falling edge (sheet 3); CCLK
/// falls.
const EDGE_LOAD: u16 = 1 << 8;
const EDGE_READY: u16 = 1 << 9;
const EDGE_CCLK_FELL: u16 = 1 << 10;

/// What a rising edge of the clock makes of the sequencer, for each period it finds it on:
/// the flip-flops of [`clocks::LOADED`] as they come out of it, and the three bits above. The
/// pixels' clocks are `pixels_late` periods late (see [`GaKind::PIXELS_LATE`]).
const fn edges(pixels_late: u8) -> [u16; 16] {
    let mut table = [0; 16];
    let mut period = 0;
    while period < 16 {
        let (s0, s1, s2, s3) =
            (sequencer(period, 0), sequencer(period, 1), sequencer(period, 2), sequencer(period, 3));
        let (s4, s5, s6, s7) =
            (sequencer(period, 4), sequencer(period, 5), sequencer(period, 6), sequencer(period, 7));
        let mut word = 0;
        // sheet 3
        if (s1 ^ s3) || (s5 ^ s7) {
            word |= clocks::PHI_N as u16;
        }
        if (s6 || !s2) && s0 {
            word |= clocks::RAS_N as u16;
        }
        // sheet 7
        if (!s4 && s5) || (!s3 && s1) || (s1 && s7) {
            word |= clocks::VIDEO_CAS as u16;
        }
        // sheet 10 (later on the 40007, 40008 and the cost-down ASIC)
        let late = pixels_late;
        if (sequencer(period, 1 + late) ^ sequencer(period, 3 + late))
            || (sequencer(period, 5 + late) ^ sequencer(period, 7 + late))
        {
            word |= clocks::PHI_PIXELS_N as u16;
        }
        if sequencer(period, 5 + late) ^ sequencer(period, 6 + late) {
            word |= EDGE_LOAD;
        }
        // the period the edge leads to
        let next = (period + 1) & 15;
        if sequencer(next, 3) && !sequencer(next, 6) {
            word |= EDGE_READY;
        }
        let cclk = !(s2 || s5);
        let cclk_next = !(sequencer(next, 2) || sequencer(next, 5));
        if cclk && !cclk_next {
            word |= EDGE_CCLK_FELL;
        }
        table[period] = word;
        period += 1;
    }
    table
}

/// The flip-flops of the video control (sheet 10), a bit each of [`Ga::control`]: a clock
/// gives them all from a table ([`CONTROL`]).
mod control {
    /// What the colour's flip-flops take (sheet 13): themselves, the pen's ink, the border.
    pub const COLOUR_KEEP: u8 = 1 << 0;
    pub const INK_SEL: u8 = 1 << 1;
    pub const BORDER_SEL: u8 = 1 << 2;
    /// What the shift register takes (sheet 11): itself shifted, itself, or with
    /// [`LOAD`] the video buffer.
    pub const SHIFT: u8 = 1 << 3;
    pub const KEEP: u8 = 1 << 4;
    /// The 8 MHz clock aligned on the loads (U1013).
    pub const HALF_RATE: u8 = 1 << 5;
    /// DISPEN as the last load saw it (U1005/U1008).
    pub const DISPEN_LOADED: u8 = 1 << 6;
    pub const LOAD: u8 = 1 << 7;

    /// Where the three a clock reads start (see [`super::CONTROL`]).
    pub const READ_SHIFT: u8 = 5;
    const _: () = assert!((HALF_RATE | DISPEN_LOADED | LOAD) >> READ_SHIFT == 0b111);
}

/// Sheet 10, the video control: what a clock gives the flip-flops of [`control`], for all it
/// reads. The index, from bit 0: [`control::HALF_RATE`], [`control::DISPEN_LOADED`],
/// [`control::LOAD`]; DISPEN in the video buffer; [`clocks::PHI_LATE`]; the next load
/// ([`EDGE_LOAD`]); the control's mode (2 bits); the mode taken is 2 (the rate
/// of mode 2). See [`PixelModes`].
const CONTROL: [u8; 512] = {
    let mut table = [0; 512];
    let mut index = 0;
    while index < 512 {
        let (half_rate, dispen_loaded, load) = (index & 1 != 0, index & 2 != 0, index & 4 != 0);
        let (buffered_dispen, phi_late, next_load) =
            (index & 8 != 0, index & 16 != 0, index & 32 != 0);
        let mode = index >> 6 & 3;
        let (mode_2, rate_2) = (mode == 2, index & 256 != 0);
        let dispen = if load { buffered_dispen } else { dispen_loaded };
        let advance = (mode_2 && rate_2) || (mode == 1 && half_rate) || (half_rate && phi_late);
        let pixel = half_rate || mode_2;
        let mut next = 0;
        if !pixel {
            next |= control::COLOUR_KEEP;
        }
        if pixel && dispen {
            next |= control::INK_SEL;
        }
        if pixel && !dispen {
            next |= control::BORDER_SEL;
        }
        if advance && !next_load {
            next |= control::SHIFT;
        }
        if !advance {
            next |= control::KEEP;
        }
        if load || !half_rate {
            next |= control::HALF_RATE;
        }
        if dispen {
            next |= control::DISPEN_LOADED;
        }
        if next_load {
            next |= control::LOAD;
        }
        table[index] = next;
        index += 1;
    }
    table
};

/// Sheet 13: the pen of the pixel at the left of the shift register, per mode. Mode 0 reads
/// four of its bits, modes 1 and 3 two, mode 2 one.
const PENS: [[u8; 256]; 4] = {
    let mut table = [[0; 256]; 4];
    let mut mode = 0;
    while mode < 4 {
        let mut x = 0;
        while x < 256 {
            let mut pen = x >> 7 & 1;
            if mode != 2 {
                pen |= (x >> 3 & 1) << 1;
            }
            if mode == 0 {
                pen |= (x >> 5 & 1) << 2 | (x >> 1 & 1) << 3;
            }
            table[mode][x] = pen as u8;
            x += 1;
        }
        mode += 1;
    }
    table
};

/// The border's colour number when the chip is powered.
const RESET_BORDER: u8 = 0x10;
/// The ticks of a pixel in each mode, as a shift: the shift register moves once per pixel.
const MODE_SHIFTS: [usize; 4] = [2, 1, 0, 2];

#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(bound = "")]
pub struct Ga<V: GaKind> {
    /// The chip's pins (see [`GaPin`]).
    #[serde(default)]
    pins: PinsBuffer,
    /// The period of the sequencer: an index in [`SEQUENCE`].
    period: u8,

    /// The flip-flops only the sequencer drives (sheets 3, 7 and 10): see [`clocks`].
    clocks: u8,

    // sheet 7: CAS generation
    /// /M1 as the last rising edge of /PHI saw it (U705).
    m1_seen: bool,
    /// Low from the end of an opcode fetch to the end of its refresh /MREQ (U708): the refresh
    /// must not strobe the RAM.
    not_refresh: bool,
    /// Keeps /CAS high until the Z80 asks for memory (U711/U712).
    cpu_cas_wait: bool,
    cas_n: bool,

    // sheet 4 and 5: registers
    pen: u8,
    border: u8,
    inks: [u8; 16],
    upper_rom_off: bool,
    lower_rom_off: bool,
    mode: u8,
    irq_reset: bool,

    // sheet 8: sync and interrupt
    /// The six bits of the interrupt counter (U815..U835), clocked by the fall of HSYNC.
    int_count: u8,
    /// Holds the counter at zero from its 52nd HSYNC to the next (U811/U816).
    int_clear_52: bool,
    /// The five ripple bits that count HSYNCs after a VSYNC (U809..U829): not a binary count,
    /// see [`Ga::lines_after_vsync`].
    vcount: u8,
    /// The four ripple bits that count CCLKs in an HSYNC (U808..U824).
    hcount: u8,
    /// VSYNC as the last fall of CCLK saw it (U803).
    vsync_seen: bool,
    /// The VS pin rose on the last period (see [`GaKind::VSYNC_COUNT_SETTLES`]).
    #[serde(default)]
    vsync_rose: bool,
    /// The monitor's VSYNC as the last fall of CCLK saw it (U812).
    monitor_vsync_seen: bool,
    /// The Z80 acknowledges the interrupt (U819/U823/U827).
    int_ack: bool,
    int_n: bool,

    // sheet 9: video data buffer
    buffer_clock: bool,
    video: u8,
    dispen: bool,

    // sheet 10: video control
    /// The mode the pixels are decoded in (U1003/U1004, see [`GaKind::MODE_TICKS`]).
    shown_mode: u8,
    /// [`Self::shown_mode`] on the two periods before, for the pixels (see [`PixelModes`]).
    modes_before: ModesBefore,
    /// The inks of a period before (see [`GaKind::INKS_LATE`]).
    inks_late: [u8; 16],
    mode_sync: bool,
    /// The ticks to go before the mode's latches open, or close (see [`GaKind::MODE_TICKS`]); 0:
    /// none.
    mode_wait: u8,
    /// The flip-flops that steer the pixels: see [`control`].
    control: u8,

    // sheet 11: shift register; sheet 13: colour; sheet 18: RGB
    shifter: u8,
    colour: u8,
    /// The colour number the RGB flip-flops (sheet 18) were loaded from; `None` while they
    /// are held reset. The pins' levels are made of it when asked (see [`Self::rgb`]).
    shown_colour: Option<u8>,
    /// The colour number the RGB flip-flops were clocked with, held reset or not.
    loaded_colour: u8,
    /// See [`Outputs`].
    #[serde(default)]
    out: Outputs,
    /// The interrupt asked last is the CPC+'s raster interrupt, not the counter's.
    #[serde(default)]
    raster_interrupt: bool,
    /// The CPC+'s video (see [`GaKind::Plus`]).
    #[serde(default)]
    plus: V::Plus,
    /// For the tests: the whole settle wherever a part of it is enough (see
    /// [`Self::settles_whole`]).
    /// The picture made a character at a time (see [`Self::shortcut_tick_without_pixels`]): not a part
    /// of the chip.
    #[serde(skip)]
    characters: Characters,
    #[cfg(test)]
    #[serde(skip)]
    whole_settles: bool,
    #[serde(skip)]
    kind: PhantomData<V>,
}

impl<V: GaKind> Default for Ga<V> {
    fn default() -> Self {
        let mut ga = Self {
            pins: PinsBuffer::default(),
            period: 8,
            clocks: clocks::RAS_N | clocks::CASAD_N,
            m1_seen: true,
            not_refresh: true,
            cpu_cas_wait: false,
            cas_n: true,
            pen: 0,
            border: RESET_BORDER,
            inks: [0; 16],
            upper_rom_off: false,
            lower_rom_off: false,
            mode: 1,
            irq_reset: false,
            int_count: 0,
            int_clear_52: false,
            vcount: 0b11100,
            hcount: 0,
            vsync_seen: false,
            vsync_rose: false,
            monitor_vsync_seen: false,
            int_ack: false,
            int_n: true,
            buffer_clock: false,
            video: 0,
            dispen: false,
            shown_mode: 1,
            modes_before: ModesBefore::steady(1),
            inks_late: [0; 16],
            mode_sync: true,
            mode_wait: 0,
            control: 0,
            shifter: 0,
            colour: 0,
            shown_colour: None,
            loaded_colour: 0,
            out: Outputs::default(),
            raster_interrupt: false,
            plus: Default::default(),
            #[cfg(test)]
            whole_settles: false,
            characters: Characters::default(),
            kind: PhantomData,
        };
        ga.give_inputs(Pins::default());
        ga.drive_outputs();
        ga.save_pins_state();
        ga
    }
}

/// The count of CCLKs in an HSYNC (U808..U824, four ripple bits) a CCLK later: bit 0 toggles,
/// its fall toggles bit 1, whose rise toggles bit 2, whose fall sets bit 3, which stops it.
#[inline(always)]
fn hcount_after_cclk(mut hcount: u8) -> u8 {
    if hcount & 8 == 0 && toggle(&mut hcount, 0) {
        let rose = !toggle(&mut hcount, 1);
        if rose && toggle(&mut hcount, 2) {
            toggle(&mut hcount, 3);
        }
    }
    hcount
}

/// One bit of a ripple counter toggles; says whether it fell.
fn toggle(bits: &mut u8, bit: u8) -> bool {
    *bits ^= 1 << bit;
    *bits & (1 << bit) == 0
}

/// The sequencer's share of the output pins, per period: CCLK and /CPU (U306, U305), which
/// only the sequencer drives, and the two gates /MWE and /244E open (U307, U308) when the
/// Z80's /RD is high, its /IORQ low (see [`Ga::drive_outputs`]).
const SEQUENCER_OUTPUTS: [u64; 16] = {
    let mut table = [0; 16];
    let mut period = 0;
    while period < 16 {
        let bits = SEQUENCE[period];
        let mut word = 0;
        if !((bits & 1 << 2 != 0) || (bits & 1 << 5 != 0)) {
            word |= GaPin::CCLK as u64;
        }
        if !((bits & 1 << 1 != 0) && !(bits & 1 << 7 != 0)) {
            word |= GaPin::Neg_CPU as u64;
        }
        if (bits & 1 << 0 != 0) && (bits & 1 << 5 != 0) {
            word |= GaPin::Neg_MWE as u64;
        }
        if (bits & 1 << 2 != 0) && (bits & 1 << 3 != 0) {
            word |= GaPin::Neg_244E as u64;
        }
        table[period] = word;
        period += 1;
    }
    table
};

impl Outputs {
    /// The black of the HSYNC and of the vertical blanking: the video is blanked on this tick.
    #[inline(always)]
    fn is_black<V: GaKind>(&self) -> bool {
        self.black >> V::HSYNC_BLACK_TICKS & 1 != 0 || self.vblank >> V::VBLANK_BLACK_TICKS & 1 != 0
    }
}

impl<V: GaKind> Ga<V> {
    #[inline(always)]
    fn s(&self, bit: u8) -> bool {
        SEQUENCE[self.period as usize] & (1 << bit) != 0
    }

    /// What the clock's rising edge makes of the sequencer on this kind of chip.
    const EDGES: [u16; 16] = edges(V::PIXELS_LATE);

    /// [`Self::clocks`] as each period finds it: the sequencer goes round, and the flip-flops
    /// it drives with it (see `clocks_by_period`).
    const CLOCKS: [u8; 16] = clocks_by_period(&Self::EDGES);

    // ---- outputs ----

    /// The period of the sequencer, on the scale of the module's table.
    pub fn period(&self) -> u8 {
        self.period
    }

    /// The Z80's clock (the pin carries its inverse to the inverter of the board).
    #[inline(always)]
    fn phi(&self) -> bool {
        self.clocks & clocks::PHI_N == 0
    }

    /// The CRTC's clock (U306).
    #[inline(always)]
    fn cclk(&self) -> bool {
        !(self.s(2) || self.s(5))
    }

    /// Low while the Z80 owns the RAM address (U305).
    #[inline(always)]
    pub(crate) fn cpu_n(&self) -> bool {
        !(self.s(1) && !self.s(7))
    }

    /// READY, the Z80's /WAIT.
    #[inline(always)]
    fn ready(&self) -> bool {
        self.clocks & clocks::READY != 0
    }

    /// (The nets the conformance vectors compare; the board reads the pins.)
    #[cfg(test)]
    pub(crate) fn ras_n(&self) -> bool {
        self.clocks & clocks::RAS_N != 0
    }

    /// (The nets the conformance vectors compare; the board reads the pins.)
    #[cfg(test)]
    pub(crate) fn cas_n(&self) -> bool {
        self.cas_n
    }

    /// (The nets the conformance vectors compare; the board reads the pins.)
    #[cfg(test)]
    pub(crate) fn casad_n(&self) -> bool {
        self.clocks & clocks::CASAD_N != 0
    }

    /// The RAM's write strobe (U307). On the CPC+ it stays high where the ASIC's register page
    /// is (see [`Self::register_page`]): the RAM below is not written.
    #[inline(always)]
    fn mwe_n(&self) -> bool {
        !(self.s(0) && self.s(5) && self.inputs().rd_n() && !self.register_page())
    }

    /// The CPC+: the Z80's address is in the ASIC's register page (&4000-&7FFF: A15 low, A14
    /// high) and RMR2's bits 4-3 map it there. Never on the other CPCs.
    #[inline(always)]
    fn register_page(&self) -> bool {
        self.plus.get().is_some_and(|plus| plus.video.rmr2 & 0x18 == 0x18)
            && !self.inputs().a15()
            && self.inputs().a14()
    }

    /// Low when the 74LS244 puts the Z80's data on the RAM's side of the bus (U308).
    #[inline(always)]
    fn e244_n(&self) -> bool {
        !(self.s(2) && self.s(3) && !self.inputs().iorq_n())
    }

    /// /ROMEN and /RAMRD: a ROM or the RAM answers the Z80's read (both high out of one).
    #[inline(always)]
    fn memory_pins(&self) -> (bool, bool) {
        let p = self.inputs();
        let (memory, rom) = (p.mreq_n() || p.rd_n(), self.rom());
        (!rom || memory, rom || memory)
    }

    /// The interrupt latch, before the counter's ripple delays it to the pin (the schematic's
    /// net, which the conformance vectors compare).
    #[cfg(test)]
    pub(crate) fn int_n(&self) -> bool {
        self.int_n
    }

    /// The monitor's HSYNC: from the 2nd to the 6th fall of CCLK in the CRTC's HSYNC.
    #[inline(always)]
    pub(crate) fn monitor_hsync(&self) -> bool {
        self.hcount & 4 != 0
    }

    /// The monitor's VSYNC: from the 2nd to the 6th HSYNC after the CRTC's VSYNC rose (U806).
    #[inline(always)]
    pub(crate) fn monitor_vsync(&self) -> bool {
        self.vcount & 0b11100 == 0b00100
    }

    /// The composite sync pin (U828/U822).
    #[inline(always)]
    pub(crate) fn sync_n(&self) -> bool {
        !(self.monitor_vsync() ^ self.monitor_hsync())
    }

    /// Red, green, blue: 0, 1 (the pin is not driven: half level) or 2.
    pub fn rgb(&self) -> [u8; 3] {
        self.shown_colour.map_or([0; 3], rgb_of)
    }

    /// A ROM is paged at the Z80's address: the lower one in its quarter (the first, or on
    /// the CPC+ the one RMR2's bits 4-3 give, 3 meaning the first), the upper one in the last.
    #[inline(always)]
    fn rom(&self) -> bool {
        self.rom_in(u8::from(self.inputs().a15()) << 1 | u8::from(self.inputs().a14()))
    }

    /// [`Self::rom`] for an address in this `quarter` of the memory.
    #[inline(always)]
    fn rom_in(&self, quarter: u8) -> bool {
        let lower_quarter = self.plus.get().map_or(0, |plus| crate::asic::lower_rom_quarter(plus.video.rmr2));
        (!self.lower_rom_off && quarter == lower_quarter)
            || (!self.upper_rom_off && quarter == 3)
    }

    /// Whether the lower and the upper ROMs are paged in (the RMR's bits 2 and 3, as latched).
    pub fn roms_paged(&self) -> (bool, bool) {
        (!self.lower_rom_off, !self.upper_rom_off)
    }

    /// Sets the two ROM bits of the RMR without a write of the Z80 (reset of the board, a
    /// snapshot, the debugger).
    pub fn load_roms_paged(&mut self, lower: Option<bool>, upper: Option<bool>) {
        if let Some(lower) = lower {
            self.lower_rom_off = !lower;
        }
        if let Some(upper) = upper {
            self.upper_rom_off = !upper;
        }
        self.drive_outputs();
    }

    /// (The nets the conformance vectors compare; the board reads the pins.)
    #[cfg(test)]
    pub(crate) fn romen_n(&self) -> bool {
        !self.rom() || self.inputs().mreq_n() || self.inputs().rd_n()
    }

    /// (The nets the conformance vectors compare; the board reads the pins.)
    #[cfg(test)]
    pub(crate) fn ramrd_n(&self) -> bool {
        self.rom() || self.inputs().mreq_n() || self.inputs().rd_n()
    }

    /// The colour number on the RGB pins (the pins only carry its three levels per gun); `None`
    /// for the black of the HSYNC and of the vertical blanking.
    pub fn shown_colour(&self) -> Option<u8> {
        self.shown_colour
    }

    /// The colour number the RGB flip-flops were last clocked with, as if no reset held them.
    pub fn loaded_colour(&self) -> u8 {
        self.loaded_colour
    }

    /// The vertical blanking: the RGB flip-flops held reset for the lines after a VSYNC.
    pub fn vertical_blanking(&self) -> bool {
        self.lines_after_vsync()
    }

    /// The sixteen inks then the border, as colour numbers (the five bits written to the chip).
    pub fn palette(&self) -> [u8; 17] {
        std::array::from_fn(|pen| if pen < 16 { self.inks[pen] } else { self.border })
    }

    /// The mode the pixels are decoded in.
    pub fn shown_mode(&self) -> u8 {
        self.shown_mode
    }

    // ---- the board's tick: the chip and its outputs (FITTED, see `Outputs`) ----

    /// One period on the board, its input pins as they are now (see [`Chip::execute_tick`]).
    /// On the ticks, with the chip's picture; with the short cuts, the colour of the tick is the
    /// one of the characters the board gave (see [`Self::shortcut_tick_without_pixels`]).
    #[inline(always)]
    fn clock_with<S: Stepping>(&mut self, stepping: S) {
        const { assert!(V::COLOUR_TICKS < COLOUR_RING && V::HSYNC_BLACK_TICKS < 32) };
        let cpu = self.inputs();
        self.inputs_moved();
        self.clock_edges(stepping);
        // /CAS falls for the video (the Z80 does not own the RAM address): the RAM puts a byte
        // out, at the address whose bit 0 is CCLK
        let (cas_n, cpu_n, cclk) = (self.cas_n, self.cpu_n(), self.cclk());
        let out = &mut self.out;
        if !S::SHORTCUTS {
            out.fetch = (out.cas_n && !cas_n && cpu_n).then_some(cclk);
            out.cas_n = cas_n;
        } else {
            out.fetch = None;
        }
        out.int = out.int << 1 | u8::from(self.int_n);
        // the colours (see `GaKind::COLOUR_TICKS`)
        if !S::SHORTCUTS {
            out.colours = out.colours << 8 | u64::from(self.loaded_colour);
        }
        out.vblank = out.vblank << 1 | u32::from(self.vcount & 0b11100 != 0b11100);
        // (the HSYNC taken in once per cycle of the Z80's clock, on the step the older automaton
        // took it on)
        let taken = if self.period % crate::ga::HSYNC_SAMPLE_PERIOD == V::HSYNC_SAMPLE_PERIOD
        {
            cpu.hsync()
        } else {
            out.hsync & 1 != 0
        };
        out.hsync = out.hsync << 1 | u8::from(taken);
        out.black = out.black << 1 | u32::from(cpu.hsync_at_clock());
        // (FITTED: the monitor's HSYNC a tick sooner, see `EARLY_HSYNC`)
        let pins = out.pins;
        let restarted = cpu.hsync() && pins & 0b011 == 0b010;
        let vsync_rose = cpu.vsync() && pins & 0b100 == 0;
        out.pins = (pins << 1 & 0b010) | u8::from(cpu.hsync()) | u8::from(cpu.vsync()) << 2;
        if restarted || vsync_rose {
            out.early = EARLY_HSYNC;
        }
        let monitor = self.hcount & 4 != 0;
        let was = out.monitor & 1 != 0;
        let mut history = out.monitor << 1 | u8::from(monitor);
        if out.early == EARLY_HSYNC && monitor && !was {
            out.early = EARLY_HSYNC_RUNS;
        }
        if out.early == EARLY_HSYNC_RUNS {
            // (the level is written a tick deeper in the history)
            history = history & !2 | u8::from(monitor) << 1;
            if !monitor {
                out.early = 0;
            }
        }
        if restarted {
            // (FITTED: the monitor's HSYNC that was running ends a tick sooner)
            history &= !V::RESTART_CUT;
            // (the low of a tick between two HSYNCs that chain is not seen: "an invisible end of
            // HSYNC", ACCC 15.3.4, CRTC 1)
            out.black |= 2;
        }
        out.monitor = history;
        // (FITTED: the monitor's VSYNC, a tick after the HSYNC so taken in has ended)
        if out.hsync >> 1 & 3 == 0b10 {
            out.vsync = self.vcount & 0b11100 == 0b00100;
        }
        let black = out.is_black::<V>();
        let colour = match stepping.shortcuts() {
            None => (out.colours >> (8 * V::COLOUR_TICKS)) as u8,
            Some(permit) => self.shortcut_colour_of_period(permit, true),
        };
        let shown = Self::shown_of(colour, black);
        self.out.shown = shown;
        if let Some(plus) = self.plus.get_mut() {
            match stepping.shortcuts() {
                None => plus.tick(black),
                Some(permit) => plus.shortcut_shown(permit, shown),
            }
        }
    }

    /// The output pins from the chip's state. Done after its clock, and after any change no
    /// pin made (a snapshot, the debugger, the CPC+'s raster interrupt).
    #[inline(always)]
    fn drive_outputs(&mut self) {
        // the sequencer's pins from the period's word; /MWE and /244E are low where the word
        // opens their gate and the Z80 asks (/RD high: a write; /IORQ low)
        let p = self.inputs();
        let sequencer = SEQUENCER_OUTPUTS[self.period as usize];
        let asks = (if p.rd_n() && !self.register_page() { GaPin::Neg_MWE as u64 } else { 0 })
            | (if p.iorq_n() { 0 } else { GaPin::Neg_244E as u64 });
        const GATES: u64 = GaPin::Neg_MWE as u64 | GaPin::Neg_244E as u64;
        let sequencer = (sequencer & !GATES) | (GATES & !(sequencer & asks));
        const SEQUENCER: u64 = GaPin::CCLK as u64 | GaPin::Neg_CPU as u64 | GATES;
        let (romen_n, ramrd_n) = self.memory_pins();
        let clocks = self.clocks;
        bemu_base::set_pins!(self, GaPin;
            PHI => self.phi(),
            READY => self.ready(),
            Neg_INT => self.int_pin_n(),
            Neg_ROMEN => romen_n,
            Neg_RAMRD => ramrd_n,
            Neg_CAS => self.cas_n,
            Neg_RAS => clocks & clocks::RAS_N != 0,
            Neg_CASAD => clocks & clocks::CASAD_N != 0,
            Neg_SYNC => self.sync_n(),
        );
        let word = &mut self.pins.1;
        *word = (*word & !SEQUENCER) | sequencer;
        debug_assert!(
            self.get_pin(GaPin::CCLK) == self.cclk()
                && self.get_pin(GaPin::Neg_CPU) == self.cpu_n()
                && self.get_pin(GaPin::Neg_MWE) == self.mwe_n()
                && self.get_pin(GaPin::Neg_244E) == self.e244_n()
        );
    }

    /// The /INT pin: it falls once the interrupt counter has rippled (see
    /// [`GaKind::INTERRUPT_RIPPLE_PERIODS`]), and rises at once.
    ///
    /// FITTED, NOT FROM THE SCHEMATIC: the CPC+'s raster interrupt does not come through the
    /// counter, and pulls the pin at once, as the older automaton had it (its own delay is the
    /// ASIC's, `asic::RASTER_INTERRUPT_DELAY`).
    #[inline(always)]
    fn int_pin_n(&self) -> bool {
        self.int_n
            || (!self.raster_interrupt && self.out.int >> V::INTERRUPT_RIPPLE_PERIODS & 1 != 0)
    }

    /// The colour on the RGB pins, `None` for black.
    pub fn colour_out(&self) -> Option<u8> {
        self.out.shown
    }

    /// What the monitor shows of the RGB pins (see [`GaKind::INKS`]).
    #[inline]
    pub fn rgb_levels(&self) -> RgbLevels {
        if let Some(plus) = self.plus.get() {
            return match plus.shown {
                Some(entry) => plus.video.rgb(usize::from(entry)),
                None => RgbLevels::BLACK,
            };
        }
        Self::levels_of(self.out.shown)
    }

    /// The black of the HSYNC and of the vertical blanking: the video is blanked on this tick.
    #[inline(always)]
    fn is_black(&self) -> bool {
        self.out.is_black::<V>()
    }

    /// What goes out for a `colour` number (`None`: nothing, the video is blanked or the chip
    /// has not been clocked long enough to have one).
    #[inline(always)]
    fn shown_of(colour: u8, black: bool) -> Option<u8> {
        (!black && colour != NO_COLOUR).then_some(colour)
    }

    /// The levels on the RGB pins for what goes out (see [`GaKind::INKS`]).
    #[inline(always)]
    fn levels_of(shown: Option<u8>) -> RgbLevels {
        match shown {
            Some(colour) => V::INKS[usize::from(colour & 31)],
            None => RgbLevels::BLACK,
        }
    }

    /// The monitor's HSYNC and VSYNC, as they go out.
    pub fn monitor_sync(&self) -> (bool, bool) {
        let history = self.out.monitor;
        let on = history >> V::SYNC_TICKS & 1 != 0;
        // An HSYNC of 2 usec ends just after the fall of CCLK that is the second one the chip counts,
        // and which starts the monitor's HSYNC until the CRTC has let go of its pin: a spike of 1 to 3
        // ticks, as late as the CRTC is (see `CrtcChip::hs_output_delay_ticks`). It goes out whole.
        // DEDUCED, NOT MEASURED: the capture of Horny Bytes Lovers shows something on a flat panel at
        // such an HSYNC, and this wire is all a panel has to know of it.
        let ticks = (history >> V::SYNC_TICKS).trailing_ones()
            + (history << (u8::BITS as u8 - V::SYNC_TICKS)).leading_ones();
        // (a longer one is cut short by the HSYNC, see `GaKind::SYNC_TICKS`)
        let hsync = on && (ticks <= 3 || self.out.hsync & 2 != 0);
        (hsync, self.out.vsync)
    }

    /// The video RAM's strobe on the last tick: `Some` when /CAS fell for a video byte, with
    /// the bit 0 of the byte's address (CCLK).
    pub fn video_fetch(&self) -> Option<bool> {
        self.out.fetch
    }

    /// The vertical blanking: black for 26 HSYNCs after the CRTC's VSYNC rose (U802).
    fn lines_after_vsync(&self) -> bool {
        self.vcount & 0b11100 != 0b11100
    }

    /// The byte on the data bus goes in the register its two top bits name (sheet 4).
    fn write(&mut self, d: u8) {
        let pen = self.selected_pen();
        if let Some(plus) = self.plus.get_mut() {
            // the CPC+'s palette takes the ink; with the lock open, RMR2 takes &A0-&BF
            match d >> 6 {
                1 => plus.video.set_ink_in(pen, d & 0x1f, PLUS_INK_TICKS),
                2 if plus.video.unlocked && d & 0xe0 == 0xa0 => {
                    plus.video.rmr2 = d & 0x1f;
                    return;
                }
                _ => {}
            }
        }
        match d >> 6 {
            0 => self.pen = d & 0x1f,
            1 if self.pen & 0x10 != 0 => self.border = d & 0x1f,
            1 => self.inks[(self.pen & 0x0f) as usize] = d & 0x1f,
            2 => {
                self.upper_rom_off = d & 8 != 0;
                self.lower_rom_off = d & 4 != 0;
                self.mode = d & 3;
                if self.mode_is_open() {
                    self.shown_mode = self.mode;
                }
                self.irq_reset = d & 0x10 != 0;
            }
            _ => {}
        }
    }

    /// A register as a snapshot or a debugger sets it, by no pin: the byte an `OUT` would
    /// have written. The mode is shown at once (no HSYNC to wait for), and the interrupt
    /// counter is left alone (see [`Self::load_interrupt_count`]).
    pub fn load_register(&mut self, d: u8) {
        self.write(d);
        self.irq_reset = false;
        if d >> 6 == 2 {
            self.shown_mode = self.mode;
            self.modes_before = ModesBefore::steady(self.mode);
        }
        self.inks_late = self.inks;
        self.drive_outputs();
    }

    /// The count of HSYNCs since the last interrupt (0-51), as a snapshot holds it.
    pub fn load_interrupt_count(&mut self, count: u8) {
        self.int_count = count & 0x3f;
        // (a count the chip cannot hold, 52 or with the counter held clear, goes at once)
        self.settle();
        self.drive_outputs();
    }

    /// The count of HSYNCs since the last interrupt (0-51).
    pub fn interrupt_count(&self) -> u8 {
        self.int_count
    }

    /// The pen the next ink write sets: 0-15, or 16 for the border.
    pub fn selected_pen(&self) -> u8 {
        if self.pen & 0x10 != 0 {
            16
        } else {
            self.pen & 0x0f
        }
    }

    /// The RMR as its latches hold it (`0x80` | interrupt reset | ROM disables | mode).
    pub fn rmr(&self) -> u8 {
        0x80 | u8::from(self.irq_reset) << 4
            | u8::from(self.upper_rom_off) << 3
            | u8::from(self.lower_rom_off) << 2
            | self.mode
    }

    /// The mode the next line takes (the RMR's).
    pub fn mode(&self) -> u8 {
        self.mode
    }

    /// Clocks the chip alone until its sequencer is on `period` (a board built or reset: see
    /// `ga::RESET_CLOCK`).
    pub fn align(&mut self, period: u8) {
        while self.period != period % 16 {
            self.clock();
        }
        self.drive_outputs();
    }

    // ---- the pins move ----

    /// The input pins as they are now: the parts of the chip no clock drives react at once.
    pub(crate) fn give_inputs(&mut self, pins: Pins) {
        self.save_pins_state();
        bemu_base::set_pins!(self, GaPin;
            Neg_M1 => pins.m1_n, Neg_IORQ => pins.iorq_n, Neg_RD => pins.rd_n,
            Neg_MREQ => pins.mreq_n, A15 => pins.a15, A14 => pins.a14,
            HSYNC => pins.hsync, HSYNC_AT_CLOCK => pins.hsync, VSYNC => pins.vsync,
            DISPEN => pins.dispen);
        self.set_byte_on_pins(GaPin::D0, pins.d);
        self.inputs_moved();
    }

    /// The input pins of this period, against those of the last one (kept in the pin word's
    /// previous state): the parts of the chip no clock drives react at once.
    fn inputs_moved(&mut self) {
        let (old, new) = (Inputs(self.pins.0), self.inputs());
        let moved = (old.0 ^ new.0) & INPUT_PINS;
        let vsync_rose = std::mem::replace(&mut self.vsync_rose, new.vsync() && !old.vsync());
        // The inputs as they were on the last period's settle, which reached the state the
        // gates and latches keep with them (the period has not moved since): nothing to do.
        // The same for the pins no gate of the settle follows: the data bus and DISPEN, which
        // a clock takes (the buffer of sheet 9), and /RD, which only the output gates read.
        // With them, /MREQ is only read by /CAS (sheet 7), and the address by the registers'
        // latches.
        //
        // Except while those latches are open on a write, or were: they follow the data bus,
        // and the CPC+'s palette restarts an ink's delay on each write the latch takes
        // (`AsicVideo::set_ink_in`); the write is taken again on this settle, a tick after
        // the last (skipping it moved the CPC+'s picture a tick).
        const NO_GATE: u64 =
            (0xff * GaPin::D0 as u64) | GaPin::DISPEN as u64 | GaPin::Neg_RD as u64;
        const CAS_ONLY: u64 =
            NO_GATE | GaPin::Neg_MREQ as u64 | GaPin::A14 as u64 | GaPin::A15 as u64;
        let registers = self.register_written(old) || self.register_written(new);
        if moved == 0 && !registers {
            return;
        }
        if moved & !CAS_ONLY == 0 && !registers && !self.settles_whole() {
            if moved & GaPin::Neg_MREQ as u64 != 0 {
                self.mreq_moved(old, new);
                self.settle_refresh(new);
                self.settle_cas(new);
            }
            return;
        }
        if old.hsync() && !new.hsync() {
            self.hsync_fell(V::VSYNC_COUNT_SETTLES && vsync_rose);
        }
        self.mreq_moved(old, new);
        self.settle();
    }

    /// Sheet 7: U708 is clocked by the end of /MREQ, unless U707 holds it low.
    #[inline(always)]
    fn mreq_moved(&mut self, old: Inputs, new: Inputs) {
        if !old.mreq_n() && new.mreq_n() && (!new.m1_n() || self.m1_seen) {
            self.not_refresh = true;
        }
    }

    /// Sheet 7: U707 resets U708 between the rise of /M1 and the next rise of /PHI.
    #[inline(always)]
    fn settle_refresh(&mut self, p: Inputs) {
        if p.m1_n() && !self.m1_seen {
            self.not_refresh = false;
        }
    }

    /// The input pins as they are now.
    #[inline(always)]
    fn inputs(&self) -> Inputs {
        Inputs(self.pins.1)
    }

    /// The fall of HSYNC clocks the interrupt counter and the count of lines after a VSYNC
    /// (not that one with `vsync_settling`: the VSYNC rose a period ago, and the count's first
    /// bit is not free yet, see [`GaKind::VSYNC_COUNT_SETTLES`]).
    fn hsync_fell(&mut self, vsync_settling: bool) {
        let held = self.int_clear_52 || self.vsync_clear() || self.irq_reset;
        if !held {
            self.count_interrupt_line();
        }
        // U809: bit 0, then each bit clocks the next; bit 2 counts the rises of bit 1
        if self.lines_after_vsync() && !vsync_settling && toggle(&mut self.vcount, 0) {
            let rose = !toggle(&mut self.vcount, 1);
            if rose && toggle(&mut self.vcount, 2) && toggle(&mut self.vcount, 3) {
                toggle(&mut self.vcount, 4);
            }
        }
    }

    fn count_interrupt_line(&mut self) {
        let before = self.int_count;
        self.int_count = (self.int_count + 1) & 0x3f;
        if self.int_ack {
            self.int_count &= 0x1f;
        }
        if before & 0x20 != 0 && self.int_count & 0x20 == 0 {
            self.counter_interrupt();
        }
    }

    /// Bit 5 of the counter fell: the interrupt, at once, or with the line's end on the CPC+
    /// (see [`PLUS_LINE_END_INTERRUPT_PERIODS`]).
    fn counter_interrupt(&mut self) {
        // (not when the counter falls with an acknowledge or a reset: no interrupt then)
        let given = !(self.irq_reset || self.int_ack);
        if let Some(plus) = self.plus.get_mut().filter(|plus| given && plus.hsync_ends_with_line) {
            plus.interrupt_wait = PLUS_LINE_END_INTERRUPT_PERIODS;
        } else {
            self.interrupt();
        }
    }

    /// Bit 5 of the counter fell: this clocks the interrupt's flip-flop (U836).
    fn interrupt(&mut self) {
        // (the CPC+: not while PRI is set, its raster interrupt replaces it)
        let off = self.plus.get().is_some_and(|plus| plus.video.pri_active);
        if !(self.irq_reset || self.int_ack || off) {
            self.int_n = false;
            self.raster_interrupt = false;
        }
    }

    /// The CPC+'s raster interrupt pulls /INT, and clears bit 5 of the counter ("Extra CPC Plus
    /// Hardware Information": the next interrupt of the counter is 32 lines away at least).
    pub fn raise_raster_interrupt(&mut self) {
        self.int_count &= 0x1f;
        self.int_n = false;
        self.raster_interrupt = true;
        self.settle();
        self.drive_outputs();
    }

    /// PRI is set to a line on the CPC+: the counter's interrupt asked and not acknowledged is
    /// cancelled, not the raster's ("Lorsqu'une interruption raster est mise, les interruptions
    /// GA sont annulées", Asic: interruptions raster et DMA). Eerie Forest (Logon System, 2017)
    /// keeps the interrupts disabled for 0.76 s with PRI at 0, then sets PRI to 1 and enables
    /// them: it must get its first interrupt at line 1, not the counter's at once.
    pub fn cancel_r52_interrupt(&mut self) {
        if !self.raster_interrupt {
            self.int_n = true;
        }
        self.drive_outputs();
    }

    /// The CPC+'s video, on its ASIC.
    pub fn plus(&self) -> Option<&PlusVideo> {
        self.plus.get()
    }

    pub fn plus_mut(&mut self) -> Option<&mut PlusVideo> {
        self.plus.get_mut()
    }

    /// U817: from the rise of the monitor's VSYNC to the next fall of CCLK.
    fn vsync_clear(&self) -> bool {
        self.monitor_vsync() && !self.monitor_vsync_seen
    }

    /// Everything gates, latches and asynchronous resets do, until nothing moves any more.
    ///
    /// One pass goes down the chain of what depends on what. The only way back up is /INT, which
    /// the acknowledge latch at the top of the pass reads: a second pass when it moved.
    ///
    /// It leaves the chip where another settle would change nothing, as long as no pin and no
    /// flip-flop moves: the clock's two edges, which move a few flip-flops, only settle what
    /// reads them ([`Self::settle_after_rise`], [`Self::settle_after_fall`]).
    fn settle(&mut self) {
        let int_n = self.int_n;
        self.settle_once();
        if self.int_n != int_n {
            self.settle_once();
        }
    }

    /// Never, but in the test that compares a chip with one that settles the whole chain
    /// each time (`test::the_parts_of_the_settle_are_enough`).
    #[inline(always)]
    fn settles_whole(&self) -> bool {
        #[cfg(test)]
        return self.whole_settles;
        #[cfg(not(test))]
        false
    }

    fn settle_once(&mut self) {
        let p = self.inputs();

        // sheet 8, U819/U823/U827: set by INT, IORQ and M1 low together, kept until M1 rises
        self.int_ack = !p.m1_n() && (self.int_ack || !(self.int_n || p.iorq_n()));

        // sheet 4: the registers are open latches while U401 is high
        self.irq_reset = false;
        if self.register_written(p) {
            self.write(p.d());
        }

        self.settle_refresh(p);
        self.settle_cas(p);

        // sheet 8: the VSYNC's rise resets the count of lines, bit 0 apart (U810), until the
        // next fall of CCLK; the count stops on its last state by holding bit 0 low (U805)
        if p.vsync() && !self.vsync_seen {
            self.vcount &= 1;
        }
        if !self.lines_after_vsync() {
            self.vcount &= !1;
        }

        // the interrupt counter's resets (U831, U833)
        if p.hsync() {
            self.int_clear_52 = false;
        } else if self.int_count & 0x34 == 0x34 {
            self.int_clear_52 = true;
        }
        let clear = self.int_clear_52 || self.vsync_clear() || self.irq_reset;
        if clear || self.int_ack {
            let fell = self.int_count & 0x20 != 0;
            self.int_count = if clear { 0 } else { self.int_count & 0x1f };
            if fell {
                self.counter_interrupt();
            }
        }
        if self.irq_reset || self.int_ack {
            self.int_n = true;
            // (an interrupt waiting for the line's end on the CPC+ is cancelled with the rest)
            if let Some(plus) = self.plus.get_mut() {
                plus.interrupt_wait = 0;
            }
        }

        self.settle_hsync_count(p);

        // sheet 18: the RGB flip-flops are held reset in the HSYNC and the vertical blanking
        if p.hsync() || self.lines_after_vsync() {
            self.shown_colour = None;
        }
    }

    /// The latches of the mode shown are open: they follow the register (see
    /// [`GaKind::MODE_TICKS`]).
    #[inline(always)]
    fn mode_is_open(&self) -> bool {
        self.monitor_hsync() && self.mode_wait == 0
    }

    /// Sheet 4, U401: the Z80 writes a register (an I/O request that is no interrupt
    /// acknowledge, at the chip's address) and the sequencer opens the latches.
    #[inline(always)]
    fn register_written(&self, p: Inputs) -> bool {
        self.period == V::REGISTER_PERIOD
            && self.is_addressed(p)
    }

    /// An I/O request that is no interrupt acknowledge, at the chip's address.
    #[inline(always)]
    fn is_addressed(&self, p: Inputs) -> bool {
        p.m1_n() && p.a14() && !p.a15() && !p.iorq_n()
    }

    /// Sheet 7, /CAS, and sheet 9, the buffer it clocks.
    #[inline(always)]
    fn settle_cas(&mut self, p: Inputs) {
        // (gates with no order between them: `&` and `|`, which make no branch)
        let (s2, s3, s4, s5) = (self.s(2), self.s(3), self.s(4), self.s(5));
        // U710: the Z80 asks for memory on period 13; U711/U712 keep /CAS high until then
        let cpu_wants = self.not_refresh & !p.mreq_n() & s4 & !s5;
        let video_cas = self.clocks & clocks::VIDEO_CAS != 0;
        self.cpu_cas_wait = !cpu_wants & s2 & (video_cas | self.cpu_cas_wait);
        self.cas_n =
            self.cpu_cas_wait | video_cas | (self.clocks & clocks::VIDEO_CAS_LATE != 0);

        // sheet 9: the buffer takes the data bus and DISPEN when S3 | /CAS rises
        let buffer_clock = s3 | self.cas_n;
        if buffer_clock & !self.buffer_clock {
            self.video = p.d();
            self.dispen = p.dispen();
            if let Some(plus) = self.plus.get_mut() {
                plus.buffered = plus.fetched;
            }
        }
        self.buffer_clock = buffer_clock;
    }

    /// Sheet 8, the count of CCLKs in an HSYNC, and sheet 10, the mode it has taken.
    #[inline(always)]
    fn settle_hsync_count(&mut self, p: Inputs) {
        // the count is reset out of the HSYNC, its first three bits also once the fourth is
        // set (U804)
        if !p.hsync() {
            self.hcount = 0;
        } else if self.hcount & 8 != 0 {
            self.hcount = 8;
        }
        // sheet 10: the latches of the mode are open while the monitor's HSYNC lasts (see
        // `GaKind::MODE_TICKS`), from some ticks after its start; on the ASICs to as long after
        // its end
        let mode_sync = !self.monitor_hsync();
        if mode_sync != self.mode_sync
            && self.mode_wait == 0
            && (!mode_sync || V::MODE_TICKS > Ga40010::MODE_TICKS)
        {
            self.mode_wait = V::MODE_TICKS;
        }
        self.mode_sync = mode_sync;
    }

    /// [`Self::settle`] after the clock's rising edge, the pins as the last settle had them.
    /// The edge moved the sequencer, the video's /CAS (sheet 7) and, when it made CCLK fall
    /// (`cclk_fell`), what that fall clocks (sheet 8): only /CAS with its buffer and the count
    /// of CCLKs with the mode read those. `given`: the edge gave an interrupt (the CPC+'s,
    /// late).
    ///
    /// With the short cuts, /CAS and its buffer are left where they are.
    #[inline(always)]
    fn settle_after_rise<S: Stepping>(&mut self, _stepping: S, p: Inputs, cclk_fell: bool, given: bool) {
        // (a register written: its latches open with this period, and what it writes goes
        // down the whole chain)
        if given || self.register_written(p) || self.settles_whole() {
            return self.settle();
        }
        // (they closed with the period before)
        self.irq_reset = false;
        if !S::SHORTCUTS {
            self.settle_cas(p);
        }
        if cclk_fell {
            self.settle_hsync_count(p);
        }
    }

    /// [`Self::settle`] after the clock's falling edge: it moved the late copy of the video's
    /// /CAS (U709), which only /CAS reads. That copy now is the video's /CAS itself: /CAS can
    /// only fall, and the clock of its buffer with it, which takes nothing.
    #[inline(always)]
    fn settle_after_fall(&mut self) {
        if self.settles_whole() {
            return self.settle();
        }
        debug_assert!(
            self.clocks & clocks::VIDEO_CAS_LATE != 0 || self.clocks & clocks::VIDEO_CAS == 0
        );
        self.cas_n = self.cpu_cas_wait | (self.clocks & clocks::VIDEO_CAS != 0);
        self.buffer_clock = self.s(3) | self.cas_n;
    }

    // ---- the clock ----

    /// One period with the input pins as they are (the board stabilises the clocks this way
    /// before the Z80 runs): the output pins follow.
    pub fn clock_alone(&mut self) {
        self.clock();
        self.drive_outputs();
    }

    /// The rising edge for the pixels: sheets 10, 11, 13 and 18 (see [`Self::clock_edges`],
    /// which gives the period's `edge` and the sequencer's flip-flops as they `was`).
    #[inline(always)]
    fn clock_pixels(&mut self, p: Inputs, edge: u16, was: u8) {
        let control = self.control;
        // (a byte of ones where a flip-flop of the video control is set)
        let on = |bit: u8| if control & bit != 0 { 0xff } else { 0u8 };

        // sheet 18: the RGB flip-flops take the colour number (unless held reset)
        self.loaded_colour = self.colour;
        if !(p.hsync() || self.lines_after_vsync()) {
            self.shown_colour = Some(self.colour);
        }

        // sheet 13: the colour of the pixel
        let modes = self.modes_before.clocked::<V>(self.shown_mode & 3);
        let mode_2 = modes.control == 2;
        let x = self.shifter;
        let pen = PENS[usize::from(modes.pens)][usize::from(x)];
        // (those of a period before on the cost-down ASIC, see `GaKind::INKS_LATE`)
        let inks = if V::INKS_LATE { &self.inks_late } else { &self.inks };
        // (the CPC+: pens, which its video colours; 16 for the border)
        let (ink, border) = if <V::Plus as PlusPart>::PLUS {
            (pen, 16)
        } else {
            (inks[usize::from(pen)], self.border)
        };
        self.colour = (self.colour & on(control::COLOUR_KEEP))
            | (border & on(control::BORDER_SEL))
            | (ink & on(control::INK_SEL));
        if let Some(plus) = self.plus.get_mut() {
            // (the screen's pen under the border too: the soft scroll delays it)
            let now = if control & control::COLOUR_KEEP != 0 {
                (plus.now.0, plus.now.1)
            } else {
                (pen, control & control::INK_SEL != 0)
            };
            // (a sprite position per tick, a mode 2 pixel)
            let (x, y) = plus.shifted;
            let at = (x.wrapping_add(plus.shifted_ticks) & 0x3ff, y);
            plus.shifted_ticks = plus.shifted_ticks.wrapping_add(1);
            // FITTED, NOT FROM THE SCHEMATIC: the CPC+ shows mode 2 a tick later than the
            // 40010, where its modes 0 and 1 are (the older automaton: (re)Wired's lines in
            // mode 2 have its bar where the others do). Its sprites are a tick later in every
            // mode: they do not depend on the screen's (Arnold 5's sprite tests, in mode 1,
            // against ACE-DL, and Roudoudou's).
            let taken = if mode_2 { plus.now } else { (now.0, now.1, plus.now.2) };
            plus.now = (now.0, now.1, at);
            (plus.pen, plus.display, plus.at) = taken;
        }
        if V::INKS_LATE {
            self.inks_late = self.inks;
        }

        // sheet 11: the shift register
        self.shifter = Self::shifted(control, x, self.video);
        if control & control::LOAD != 0 {
            if let Some(plus) = self.plus.get_mut() {
                plus.shifted = plus.buffered;
                plus.shifted_ticks = 0;
            }
        }

        // sheet 10: video control
        self.control = Self::control_after(control, self.dispen, was, edge, modes);
    }

    /// Sheet 11: the shift register after a clock, from what the video control (`control`,
    /// see [`control`]) has it take: itself shifted, the video buffer, or itself.
    #[inline(always)]
    fn shifted(control: u8, x: u8, video: u8) -> u8 {
        // (a byte of ones where a flip-flop of the video control is set)
        let on = |bit: u8| if control & bit != 0 { 0xff } else { 0u8 };
        ((x << 1 | V::SHIFTED_IN) & on(control::SHIFT))
            | (video & on(control::LOAD))
            | (x & on(control::KEEP))
    }

    /// Sheet 10: the video control after a clock, from all it reads (see [`CONTROL`]): itself,
    /// DISPEN in the video buffer, the sequencer's clocks as the edge finds them (`was`) and
    /// what it makes of them (`edge`), and the modes.
    #[inline(always)]
    fn control_after(control: u8, dispen: bool, was: u8, edge: u16, modes: PixelModes) -> u8 {
        CONTROL[usize::from(control >> control::READ_SHIFT)
            | usize::from(dispen) << 3
            | usize::from(was & clocks::PHI_LATE != 0) << 4
            | usize::from(edge & EDGE_LOAD != 0) << 5
            | usize::from(modes.control) << 6
            | usize::from(modes.rate_2) << 8]
    }

    /// One clock of the pixels off the chip, for the pens of the bytes on their way where a
    /// character at a time does not give them (a mode taken inside the display, a board that
    /// leaves the ticks): the video control, the shift register and the pen decoded
    /// (`pixels`) as [`Self::clock_pixels`] clocks them on `period`, in the `modes`. `buffer`: the video buffer (its byte, its DISPEN)
    /// when the shift register takes it.
    ///
    /// Gives what the colour's flip-flops take, as [`Characters::pens`] has it: a pen, the
    /// border, or with [`SAME_PIXEL`] the colour they hold.
    #[inline(always)]
    fn pixels_clocked(
        pixels: &mut (u8, u8, u8),
        period: usize,
        modes: PixelModes,
        buffer: impl FnOnce() -> (u8, bool),
    ) -> u8 {
        let (control, shifter, pen) = pixels;
        // sheet 13: what the colour's flip-flops take
        let taken = if *control & control::INK_SEL != 0 {
            *pen = PENS[usize::from(modes.pens)][usize::from(*shifter)];
            *pen
        } else if *control & control::BORDER_SEL != 0 {
            // (the CPC+: with the screen's pen under it, which its soft scroll may bring out)
            *pen = if <V::Plus as PlusPart>::PLUS {
                BORDER_PEN | PENS[usize::from(modes.pens)][usize::from(*shifter)]
            } else {
                BORDER_PEN
            };
            *pen
        } else {
            *pen | SAME_PIXEL
        };
        // (DISPEN is read with the byte, see `CONTROL`)
        let (video, dispen) =
            if *control & control::LOAD != 0 { buffer() } else { (0, false) };
        let was = *control;
        *shifter = Self::shifted(was, *shifter, video);
        *control =
            Self::control_after(was, dispen, Self::CLOCKS[period], Self::EDGES[period], modes);
        taken
    }

    /// The fall of CCLK clocks the flip-flops that take the VSYNC in, and the count of CCLKs in
    /// an HSYNC (sheet 8).
    #[inline(always)]
    fn cclk_fell(&mut self, p: Inputs) {
        self.vsync_seen = p.vsync();
        self.monitor_vsync_seen = self.monitor_vsync();
        if p.hsync() {
            self.hcount = hcount_after_cclk(self.hcount);
        }
    }

    /// One period of the 16 MHz clock: its rising edge, then its falling edge. (The output
    /// pins are not moved: see [`Self::clock_alone`].)
    pub(crate) fn clock(&mut self) {
        self.clock_edges(OnTheTicks);
    }

    /// [`Self::clock`]. With the short cuts (see [`Self::shortcut_tick_without_pixels`]) what only the
    /// pixels read is left where it is: the shift register and the video control, the colour,
    /// /CAS and its buffer.
    #[inline(always)]
    fn clock_edges<S: Stepping>(&mut self, stepping: S) {
        let p = self.inputs();
        // (the CPC+: an interrupt given with the line's end, see `PLUS_LINE_END_INTERRUPT_PERIODS`)
        let mut given = false;
        if let Some(plus) = self.plus.get_mut().filter(|plus| plus.interrupt_wait > 0) {
            plus.interrupt_wait -= 1;
            if plus.interrupt_wait == 0 {
                self.interrupt();
                given = true;
            }
        }
        if self.mode_wait > 0 {
            self.mode_wait -= 1;
            if self.mode_wait == 0 {
                self.shown_mode = self.mode;
            }
        }
        let edge = Self::EDGES[usize::from(self.period)];
        let was = self.clocks;
        if !S::SHORTCUTS {
            self.clock_pixels(p, edge, was);
        }

        // sheets 3 and 7: the flip-flops the sequencer drives, the late ones as they were
        let rise = edge as u8 & clocks::LOADED
            | was & clocks::LATE
            | (!was & clocks::PHI_PIXELS_N) << 1;
        if rise & !was & clocks::PHI_N != 0 {
            self.m1_seen = p.m1_n();
        }
        self.clocks = rise;

        // sheet 2
        self.period = (self.period + 1) & 15;

        // the fall of CCLK clocks the sync counters
        let cclk_fell = edge & EDGE_CCLK_FELL != 0;
        if cclk_fell {
            self.cclk_fell(p);
        }
        self.settle_after_rise(stepping, p, cclk_fell, given);

        // the falling edge: /CASAD takes /RAS and U709 the video's /CAS; READY is set, or
        // kept while /RAS is low
        let ready = edge & EDGE_READY != 0
            || (rise & clocks::RAS_N == 0 && rise & clocks::READY != 0);
        self.clocks = rise & !clocks::LATE
            | (rise & (clocks::RAS_N | clocks::VIDEO_CAS)) << 1
            | if ready { clocks::READY } else { 0 };
        if !S::SHORTCUTS {
            self.settle_after_fall();
        }
    }
}


/// Sheet 18: the three levels of each gun for a colour number (0, 1 for a pin not driven, 2).
fn rgb_of(colour: u8) -> [u8; 3] {
    let c = |bit: u8| colour & (1 << bit) != 0;
    let level = |undriven: bool, high: bool| if undriven { 1 } else if high { 2 } else { 0 };
    let none = !(c(1) || c(2) || c(3) || c(4));
    [
        level(none || (c(3) && c(4)), (c(0) && !c(4)) || c(3)),
        level((c(1) && c(2)) || none, (!c(2) && c(0)) || c(1)),
        level(!((c(1) || c(2)) && (c(3) || c(4))), c(0)),
    ]
}

#[cfg(test)]
#[path = "ga_conformance.rs"]
mod conformance;

/// The chip on the board: its pins in, one period of its 16 MHz clock, its pins out.
impl<V: GaKind> Chip for Ga<V> {
    type PinType = GaPin;

    fn must_execute_tick(&self) -> bool {
        true
    }

    fn execute_tick(&mut self) {
        self.clock_with(OnTheTicks);
        self.drive_outputs();
        self.save_pins_state();
    }

    #[inline(always)]
    fn pins_buffer_mut(&mut self) -> &mut PinsBuffer {
        &mut self.pins
    }

    #[inline(always)]
    fn pins_buffer(&self) -> &PinsBuffer {
        &self.pins
    }

    /// The RESET line: the chip has no reset of its sequencer, the board clocks it alone to
    /// its period (see `video::RESET_PERIOD`).
    fn reset(&mut self) {
        self.align(crate::video::RESET_PERIOD);
    }
}

#[cfg(test)]
mod test {
    use super::*;

    /// The Z80 reads `address`: whether /ROMEN falls.
    fn romen_low<V: GaKind>(ga: &mut Ga<V>, address: u16) -> bool {
        ga.give_inputs(Pins {
            mreq_n: false,
            rd_n: false,
            a15: address & 0x8000 != 0,
            a14: address & 0x4000 != 0,
            ..Pins::default()
        });
        ga.drive_outputs();
        !ga.get_pin(GaPin::Neg_ROMEN)
    }

    /// The lower ROM is where RMR2 puts it on the CPC+ (bits 4-3: the quarter, 3 the first):
    /// /ROMEN falls there, not in the first quarter, which the RAM answers.
    #[test]
    fn the_lower_rom_is_in_the_quarter_rmr2_gives() {
        let mut ga = Ga::<PlusAsicGa>::default();
        ga.load_roms_paged(Some(true), Some(false));
        assert!(romen_low(&mut ga, 0x0000));
        assert!(!romen_low(&mut ga, 0x4000));
        ga.plus_mut().unwrap().video.rmr2 = 1 << 3;
        assert!(!romen_low(&mut ga, 0x0000));
        assert!(romen_low(&mut ga, 0x4000));
        ga.plus_mut().unwrap().video.rmr2 = 3 << 3;
        assert!(romen_low(&mut ga, 0x0000));
        // a CPC: the lower ROM is in the first quarter
        let mut ga = Ga::<Ga40010>::default();
        ga.load_roms_paged(Some(true), Some(false));
        assert!(romen_low(&mut ga, 0x0000) && !romen_low(&mut ga, 0x4000));
    }

    /// The pins of `ticks` periods: the control lines each moving now and then, each more or
    /// less often by stretches (an HSYNC that counts lines needs the others to keep still),
    /// the data bus at random.
    fn noise(ticks: usize, mut tick: impl FnMut(u64)) {
        let mut random = 0x9e37_79b9_7f4a_7c15u64;
        let mut next = move || {
            random ^= random >> 12;
            random ^= random << 25;
            random ^= random >> 27;
            random.wrapping_mul(0x2545_f491_4f6c_dd1d) >> 16
        };
        let control = INPUT_PINS & !0xff;
        let mut pins = control & !(GaPin::HSYNC as u64 | GaPin::VSYNC as u64);
        let mut rates = [8; 18];
        for t in 0..ticks {
            if t % 4096 == 0 {
                for rate in &mut rates[8..] {
                    *rate = [2, 4, 16, 64, 256, 4096, 65536][(next() % 7) as usize];
                }
            }
            for (bit, rate) in rates.iter().enumerate().skip(8) {
                if next() % rate == 0 {
                    pins ^= 1 << bit;
                }
            }
            tick(pins & control | next() & 0xff);
        }
    }

    /// The clock's edges and the pins that move only settle what reads them (see
    /// [`Ga::settle`]): a chip that settles the whole chain each time is the same after every
    /// period, to its last flip-flop. Whatever the pins do, on every kind of chip.
    #[test]
    fn the_parts_of_the_settle_are_enough() {
        fn check<V: GaKind>() {
            let mut ga = Ga::<V>::default();
            let mut whole = Ga::<V> { whole_settles: true, ..Default::default() };
            let mut ticks = 0u32;
            noise(1_000_000, |pins| {
                ticks += 1;
                for ga in [&mut ga, &mut whole] {
                    // (the CPC+: the interrupt given with the line's end, half of the time)
                    if let Some(plus) = ga.plus_mut() {
                        plus.hsync_ends_with_line = ticks & 0x8000 != 0;
                    }
                    let word = &mut ga.pins_buffer_mut().1;
                    *word = *word & !INPUT_PINS | pins;
                    ga.tick();
                }
                whole.whole_settles = false;
                assert!(ga == whole, "{:?}, period {ticks}:\n{ga:?}\n{whole:?}", V::default());
                whole.whole_settles = true;
            });
        }
        check::<Ga40010>();
        check::<Ga40007_8>();
        check::<CostDownAsicGa>();
        check::<PlusAsicGa>();
    }

    /// The Z80 writes at `address`: whether /MWE falls in one of the sequencer's 16 periods.
    fn mwe_falls<V: GaKind>(ga: &mut Ga<V>, address: u16) -> bool {
        ga.give_inputs(Pins {
            mreq_n: false,
            a15: address & 0x8000 != 0,
            a14: address & 0x4000 != 0,
            ..Pins::default()
        });
        (0..16).any(|_| {
            ga.clock();
            ga.drive_outputs();
            assert_eq!(ga.get_pin(GaPin::Neg_MWE), ga.mwe_n());
            !ga.get_pin(GaPin::Neg_MWE)
        })
    }

    /// The RAM is not written where the CPC+'s register page is mapped (RMR2's bits 4-3 at
    /// 3, &4000-&7FFF): /MWE stays high there.
    #[test]
    fn mwe_stays_high_in_the_register_page() {
        let mut ga = Ga::<PlusAsicGa>::default();
        assert!(mwe_falls(&mut ga, 0x4000), "the page is not mapped");
        ga.plus_mut().unwrap().video.rmr2 = 3 << 3;
        assert!(!mwe_falls(&mut ga, 0x4000) && !mwe_falls(&mut ga, 0x7fff));
        assert!(mwe_falls(&mut ga, 0x0000) && mwe_falls(&mut ga, 0x8000));
        assert!(mwe_falls(&mut ga, 0xc000));
        ga.plus_mut().unwrap().video.rmr2 = 1 << 3;
        assert!(mwe_falls(&mut ga, 0x4000), "the lower ROM there, not the page");
    }
}
