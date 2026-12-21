use std::ops::BitAndAssign;

use bemu_base::bits::*;
use bemu_base::chip::*;
use bemu_base::history::History;
use crate::memory::Flag;
use array_init::*;
use delegate::delegate;
use lazy_static::*;

// https://www.cpc-power.com/cpcarchives/index.php?page=articles&num=47
// https://www.grimware.org/doku.php/documentations/devices/gatearray

#[allow(non_camel_case_types)]
#[derive(Copy, Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
#[repr(u64)]
pub enum GateArrayPin {
    /// Specify if the pin is for CPU or CRTC. 1MHZ signal
    CPU_ADDR = 1 << 0,
    /// Request the CPU to wait
    READY = 1 << 1,
    /// Validate high byte of address
    CAS = 1 << 2,
    /// Activate data from cpu to ga
    TWO_FOR_FOR_EN = 1 << 3,
    /// Request write in RAM
    MWE = 1 << 4,
    /// ????
    CAS_ADDR = 1 << 5,
    /// Adress is line address
    RAS = 1 << 6,
    /// 16 Mhz signal
    XTAL = 1 << 7,
    VCC2 = 1 << 8,
    /// Request the CPU to interrupt
    INTERRUPT = 1 << 9,

    /*
    /// Synchronization for screen
    SYNC = 1 << 10,
    */
    /// Access to ROM
    ROMEN = 1 << 11,
    /// Request data send to CPU
    RAMRD = 1 << 12,
    /// Horizontal synchronisation from CRTC
    HSYNC = 1 << 13,
    /// Vertical synchronisation from CRTC
    VSYNC = 1 << 14,
    /// The CPU request an input/output (ignored if does not match)
    Neg_IORQ = 1 << 15,
    /// CPU received an interruption signal
    Neg_M1 = 1 << 16,
    /// CPU wants to access the memory
    Neg_MREQ = 1 << 17,
    /// CPU wants to read the memory
    Neg_RD = 1 << 18,

    A15 = 1 << 19,

    /// 1 Mhz for RAM refresh
    CCLK = 1 << 20,

    /// 4MHZ for CPU
    PHI = 1 << 21,
    VCC1 = 1 << 22,

    /// Reset of the GA
    RESET = 1 << 23,

    GND = 1 << 25,
    VCC3 = 1 << 27,

    D7 = 1 << 29,
    D6 = 1 << 30,
    D5 = 1 << 31,
    D4 = 1 << 32,
    D3 = 1 << 33,
    D2 = 1 << 34,
    D1 = 1 << 35,
    D0 = 1 << 36,

    /// CRTC request a display
    DISPEN = 1 << 37,
    VCC4 = 1 << 38,
    A14 = 1 << 39,

    NCPU = 1 << 40,
}

impl From<GateArrayPin> for u64 {
    fn from(val: GateArrayPin) -> Self {
        val as u64
    }
}

impl From<&GateArrayPin> for u64 {
    fn from(val: &GateArrayPin) -> Self {
        *val as u64
    }
}
const GA_PIN_DATA_BUS: [GateArrayPin; 8] = [
    GateArrayPin::D7,
    GateArrayPin::D6,
    GateArrayPin::D5,
    GateArrayPin::D4,
    GateArrayPin::D3,
    GateArrayPin::D2,
    GateArrayPin::D1,
    GateArrayPin::D0,
];

/// Content of the PENR register
#[derive(Debug, serde::Serialize, serde::Deserialize)]
pub struct PENR(u8);
#[derive(Debug, Copy, Clone, serde::Serialize, serde::Deserialize)]
pub enum Pen {
    Pen(u8),
    Border,
}
impl Default for Pen {
    fn default() -> Self {
        Pen::Pen(0)
    }
}

impl From<u8> for Pen {
    fn from(b: u8) -> Pen {
        match b {
            0..16 => Pen::Pen(b),
            16 => Pen::Border,
            _ => unreachable!(),
        }
    }
}

impl From<cpclib::image::ga::Pen> for Pen {
    fn from(p: cpclib::image::ga::Pen) -> Pen {
        p.number().into()
    }
}

impl From<&Pen> for u8 {
    fn from(val: &Pen) -> Self {
        val.value()
    }
}

impl From<Pen> for u8 {
    fn from(val: Pen) -> Self {
        val.value()
    }
}

impl Pen {
    pub fn value(&self) -> u8 {
        match self {
            Pen::Pen(nb) => *nb,
            Pen::Border => 16,
        }
    }
}

/// The 8 pens of a mode 2 byte.
type Mode2Pens = (Pen, Pen, Pen, Pen, Pen, Pen, Pen, Pen);

lazy_static! {
    /// LUT to retreive the pens in a given byte in mode 0
    static ref BYTE_TO_MODE0_PENS: [(Pen, Pen); 256] =
        array_init(|byte|{
            let pens = cpclib::image::pixels::mode0::byte_to_pens(byte as u8);
            (Pen::from(pens[0]), Pen::from(pens[1]))
        });

    /// LUT to retreive the pens in a given byte in mode 1
    static ref BYTE_TO_MODE1_PENS: [(Pen, Pen, Pen, Pen); 256] =
    array_init(|byte|{
        let pens = cpclib::image::pixels::mode1::byte_to_pens(byte as u8);
        (
            Pen::from(pens[0]),
            Pen::from(pens[1]),
            Pen::from(pens[2]),
            Pen::from(pens[3]),
        )
    });

    /// LUT to retreive the pens in a given byte in mode 2
    static ref BYTE_TO_MODE2_PENS: [Mode2Pens; 256] =
    array_init(|byte|{
        let pens = cpclib::image::pixels::mode2::byte_to_pens(byte as u8);
        (
            Pen::from(pens[0]),
            Pen::from(pens[1]),
            Pen::from(pens[2]),
            Pen::from(pens[3]),
            Pen::from(pens[4]),
            Pen::from(pens[5]),
            Pen::from(pens[6]),
            Pen::from(pens[7]),
        )
    });
}

/// Content of the INKR register
#[derive(Debug, serde::Serialize, serde::Deserialize)]
pub struct INKR(u8);
#[derive(Debug, Copy, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct Ink(u8);

impl Ink {
    /// The firmware ink number (0-26).
    pub fn number(&self) -> u8 {
        self.0
    }

    /// The hardware colour number: the 5 bits written to the gate array
    /// (`0x40 | n` selects it).
    pub fn hardware_number(&self) -> u8 {
        cpclib::image::ga::Ink::INKS[self.0 as usize].gate_array_value() & 0x1f
    }
}

impl From<u8> for Ink {
    fn from(b: u8) -> Ink {
        assert!(b < 27);
        Ink(b)
    }
}

impl From<cpclib::image::ga::Ink> for Ink {
    fn from(i: cpclib::image::ga::Ink) -> Ink {
        Ink(i.number())
    }
}

#[derive(Copy, Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct RgbLevels((f32, f32, f32));
impl RgbLevels {
    pub fn r(&self) -> f32 {
        self.0 .0
    }
    pub fn g(&self) -> f32 {
        self.0 .1
    }
    pub fn b(&self) -> f32 {
        self.0 .2
    }
}

impl From<(f32, f32, f32)> for RgbLevels {
    fn from(rgb: (f32, f32, f32)) -> Self {
        RgbLevels(rgb)
    }
}

impl From<Ink> for RgbLevels {
    fn from(ink: Ink) -> Self {
        ink.to_rgb_levels()
    }
}

// https://www.grimware.org/doku.php/documentations/devices/gatearray
const RGB_PERCENTAGE_LEVELS_PER_INK: [RgbLevels; 32] = [
    RgbLevels((0.0000, 0.9615, 0.4808)),
    RgbLevels((0.0000, 0.9615, 41.8269)),
    RgbLevels((4.8077, 0.9615, 95.6731)),
    RgbLevels((42.3077, 0.9615, 0.4808)),
    RgbLevels((41.3462, 0.9615, 40.8654)),
    RgbLevels((42.3077, 0.9615, 94.7115)),
    RgbLevels((95.1923, 1.9231, 2.4038)),
    RgbLevels((94.2308, 0.9615, 40.8654)),
    RgbLevels((95.1923, 0.9615, 95.6731)),
    RgbLevels((0.9615, 47.1154, 0.4808)),
    RgbLevels((0.0000, 47.1154, 40.8654)),
    RgbLevels((4.8077, 48.0769, 95.6731)),
    RgbLevels((43.2692, 48.0769, 0.4808)),
    RgbLevels((43.2692, 49.0385, 41.8269)),
    RgbLevels((43.2692, 48.0769, 96.6346)),
    RgbLevels((95.1923, 49.0385, 5.2885)),
    RgbLevels((95.1923, 49.0385, 41.8269)),
    RgbLevels((98.0769, 50.0000, 97.5962)),
    RgbLevels((0.9615, 94.2308, 0.4808)),
    RgbLevels((0.0000, 95.1923, 41.8269)),
    RgbLevels((5.7692, 95.1923, 94.7115)),
    RgbLevels((44.2308, 96.1538, 1.4423)),
    RgbLevels((44.2308, 95.1923, 41.8269)),
    RgbLevels((44.2308, 95.1923, 95.6731)),
    RgbLevels((95.1923, 95.1923, 5.2885)),
    RgbLevels((95.1923, 95.1923, 42.7885)),
    RgbLevels((100.000, 95.1923, 97.5962)),
    RgbLevels((43.2692, 48.0769, 42.7885)),
    RgbLevels((95.1923, 0.9615, 40.8654)),
    RgbLevels((95.1923, 95.1923, 41.8269)),
    RgbLevels((0.0000, 0.9615, 40.8654)),
    RgbLevels((0.9615, 95.1923, 41.8269)),
];

/// Specific trait to allow ink to provide their RGB voltage level
pub trait ToRGBLevels {
    /// Returne the RGB levels for the given ink
    fn to_rgb_levels(&self) -> RgbLevels;
}

impl ToRGBLevels for Ink {
    fn to_rgb_levels(&self) -> RgbLevels {
        RGB_PERCENTAGE_LEVELS_PER_INK[self.0 as usize]
    }
}

/// Content of the RMR register
#[derive(Debug, serde::Serialize, serde::Deserialize)]
pub struct RMR(u8);

#[derive(Clone, Copy, Debug, PartialEq, Default, serde::Serialize, serde::Deserialize)]
pub enum VideoMode {
    #[default]
    Mode0,
    Mode1,
    Mode2, // Pay attention to its 1 pixel shift
    Mode3,
}

impl From<u8> for VideoMode {
    fn from(u: u8) -> Self {
        match u {
            0 => VideoMode::Mode0,
            1 => VideoMode::Mode1,
            2 => VideoMode::Mode2,
            3 => VideoMode::Mode3,
            _ => unreachable!(),
        }
    }
}

trait IsAddressedBy {
    /// Check if the followgin code is addressed to the register
    fn is_addressed(u: u8) -> bool;
}

impl IsAddressedBy for PENR {
    fn is_addressed(u: u8) -> bool {
        (u & (0b11100000) == 0b000_00000) || (u & (0b11100000) == 0b001_00000)
    }
}

impl IsAddressedBy for INKR {
    fn is_addressed(u: u8) -> bool {
        (u & (0b111_00000) == 0b010_00000) || (u & (0b111_00000) == 0b011_00000)
    }
}

impl IsAddressedBy for RMR {
    fn is_addressed(u: u8) -> bool {
        (u & (0b111_00000) == 0b100_00000) || (u & (0b111_00000) == 0b101_00000)
    }
}

impl PENR {
    /// Get the encoded pen number
    fn pen(&self) -> Pen {
        if self.is_border() {
            Pen::Border
        } else {
            Pen::Pen(self.0 & 0b000_11111)
        }
    }

    fn is_border(&self) -> bool {
        self.0 & 0b000_10000 != 0
    }
}

impl INKR {
    fn ink(&self) -> Ink {
        // The gate array only wires 27 distinct colours to its 5-bit ink
        // selector; the 5 remaining codes are documented hardware
        // duplicates of an existing colour rather than new ones (the CPC's own
        // ROM ink table agrees): raw codes 1, 8, 9, 16, 17 give firmware inks
        // 13, 7, 25, 1, 19, the same as raw codes 0, 5, 3, 4, 2 respectively.
        // `Ink::from_hardware_color_number` only knows the 27 primary codes,
        // so the duplicates are resolved to their primary code here first.
        const DUPLICATES: [(u8, u8); 5] = [(1, 0), (8, 5), (9, 3), (16, 4), (17, 2)];
        let hard = self.0 & 0b000_11111;
        let hard = DUPLICATES
            .iter()
            .find(|(dup, _)| *dup == hard)
            .map_or(hard, |(_, primary)| *primary);
        cpclib::image::ga::Ink::from_hardware_color_number(hard).into()
    }
}

/// The Gate Array does not work from its HSYNC pin directly: it takes the pin in once per cycle
/// of the 4 MHz clock it makes for the Z80, on the steps of its 16-tick sequencer (`clock`) that
/// are this one modulo [`HSYNC_SAMPLE_PERIOD`]. What blanks the display, latches the mode,
/// counts the lines and makes the monitor's HSYNC is this re-timed HSYNC (`hsync_ga`).
///
/// With it the display resumes at the 4th pixel-M2 of a byte, as the ACCC describes (9.3.4.3.1
/// and 9.3.4.3.3, CRTC 0/1/2: "display resumes from the 4th Pixel-M2 of the 5th VRAM byte"; the
/// mode itself changes one pixel after the display is restored).
///
/// The CRTCs do not move their HS pin at the same instant (`CrtcChip::hs_output_delay_ticks`:
/// 0, 1 or 2 ticks after the character clock, steps 0, 1 and 2 of `clock`), and everything a
/// CRTC does to its HSYNC within a character (a register write) comes on a T-state of the Z80,
/// a multiple of 4 ticks later. The three pins are then taken in on the same step, and the
/// picture does not tell the chips apart; only what the Gate Array does from the pin itself
/// (its interrupt, see [`INTERRUPT_AFTER_HSYNC_TICKS`]) does.
///
/// FITTED: no measurement gives the step, nor shows that the 40010 re-times its HSYNC this way: it is
/// what puts the black of the HSYNC on the same pixel with the three chips, as the emulators the
/// pictures are checked against draw it (ACCC 14.7.1 says the black starts on the 4th, 5th or
/// 6th pixel with a CRTC 2, 0 or 1: a Gate Array that follows the pin to the tick).
pub(crate) const HSYNC_SAMPLE_CLOCK: u8 = 2;

/// See [`HSYNC_SAMPLE_CLOCK`].
pub(crate) const HSYNC_SAMPLE_PERIOD: u8 = 4;

/// Ticks (16 per microsecond) between the Gate Array knowing the pen of a pixel and the colour
/// being output: the video byte is read from RAM about a microsecond before it is displayed, and the
/// ink is looked up in the palette only on the way out. A palette write therefore acts on pixels
/// already fetched, mid-byte and even the microsecond before, not at the next video byte; how far
/// back depends on the chip, see [`GateArrayType::palette_write_delay_ticks`]: 19 ticks for the GA
/// 40010, 20 for the 40007/8, which process the bits of the VRAM byte 1/16 us ahead (ACCC 9.1).
/// Measured on Rhino-Raster (validation/demos/rhino: pen switches timed to the microsecond after an
/// EI+HALT, with the GA write latch of [`GA_WRITE_LATCH_CLOCK`]): 19 matches ACE-DL exactly (0 pixels
/// differ), 20 AMSpiriT Lite 1.13/1.16 (0 pixels
/// differ, its tiny black pixel included), with the interrupt timing left as it is (Dream End and
/// Shaker A3 rule out moving the interrupt or the CRTC writes instead).
pub const PALETTE_LOOKUP_LAG_TICKS: usize = 21;

/// Ticks between the CPC+'s pixel leaving the pen decoder and the ASIC choosing whether a sprite
/// covers it, with the sprite registers and data as they are then: later than the pen, earlier
/// than the palette lookup ([`PALETTE_LOOKUP_LAG_TICKS`]). Roudoudou's sprite tests, checked
/// against ACE-DL (and a real Plus: the "x2" stripes), move a sprite mid-line: its writes act
/// earlier against the beam than with the sprite chosen with the pen. 15 fits best (with
/// sprites, 0.9 % of the pixels where ACE's two captures agree differ at 0, 0.49 % at 10, 0.32 %
/// at 15, 0.37 % at 16, 0.57 % at 20; at 15, bemu has frames that match each capture to the
/// pixel).
pub const SPRITE_DECISION_LAG_TICKS: usize = 15;

/// Pushes of an unchanged palette after which every slot of the palette history is that palette
/// (the history is [`GateArrayType::palette_write_delay_ticks`] + 1 long at most).
const PALETTE_SETTLED_TICKS: u8 = 3;

/// Ticks into a video byte at which the Gate Array takes DISPEN for the whole byte: a CRTC write
/// that changes the display enable in the CRTC's sampling window (ACCC 4.4.4: from the start of the
/// microsecond to 1.5 T-state after) acts on the character it lands in. ACCC 17.5.1: an `OUT R1,0`
/// whose I/O microsecond is C0=0 (its write reaching the CRTC 4 ticks into the character) borders
/// the whole line, character 0 included (Shaker AO_H: we showed 4 pixels of it on every line).
/// The pixels go out [`PALETTE_LOOKUP_LAG_TICKS`] after their pen is known, so the first pens of a
/// byte are decided again at this point, before they leave.
pub const DISPEN_LATCH_TICKS: usize = 6;

/// What a tick of the video output shows, before the palette turns it into a colour.
#[derive(Clone, Copy, Debug, serde::Serialize, serde::Deserialize)]
enum Shown {
    /// Blanking: nothing, whatever the palette is.
    Black,
    Pen(Pen),
    /// A CPC+ hardware sprite's colour (1-15).
    Sprite(u8),
}

/// Ticks between the Gate Array hearing the CRTC's HSYNC (or starting the VSYNC's black) and the
/// black on its output. The sync black is applied on the way out, it does not travel with the pens
/// through [`PALETTE_LOOKUP_LAG_TICKS`]: ACCC 14.7.1, on CRTC 0 the black of an HSYNC starts from
/// the 5th pixel-M2 of the displayed character R2-1, the character C0=R2 "having not yet been
/// displayed by the Gate Array". Shaker BI on CRTC 0: AMSpiriT and the real CPC both show the
/// black a character before where it came through the pen pipeline. The black of an HSYNC of two
/// characters (R3l=2) is this one too, on every chip: 32 pixels with a CRTC 0 (ACCC 9.3.4.3; it
/// was once drawn a tick sooner there to match AMSpiriT Lite on HBL's black boxes, see
/// doc/R3-2-CRTC0.md).
pub const SYNC_BLACK_LAG_TICKS: usize = 7;

/// [`SYNC_BLACK_LAG_TICKS`] on the CRTC 3 and 4 ASICs, whose HSYNC black corresponds to the
/// character the Gate Array displays, later than on CRTC 0. ACCC 14.6.2: it starts on the 17th
/// pixel-M2 of the displayed character R2-1 on CRTC 3, on the 19th on CRTC 4, and these two values
/// put its edges where AMSpiriT Lite draws them (Shaker AT and AY). Longer, its tail also blackens
/// the picture's first two pixels. (Deferring the ASIC's HSYNC itself instead moves its interrupts
/// and its picture by 1 us: Shaker on CRTC 3 gets far worse.)
pub const CRTC3_SYNC_BLACK_LAG_TICKS: usize = 17;
pub const CRTC4_SYNC_BLACK_LAG_TICKS: usize = 19;

/// Ticks between the mode being latched and the pixels switching to it. The reconstruction of the
/// byte being displayed (ACCC 9.3.4.3) assumes the switch lands on its 5th pixel-M2 (a MODE 1 line
/// resumes on its 4th pixel-M2, then the new mode); applied one tick earlier, a MODE 2 -> 0 switch
/// padded one bit too few and a MODE 1 one was not reconstructed at all. Measured on HBL's girl
/// screen against AMSpiriT v2.04b's two Gate Arrays: with this tick, the five columns of pixels
/// that differ between the chips (x=516/500/484 in MODE 2 -> 0, 468/388 in MODE 1 -> 0, 4 pixels
/// wide, 6 to 36 lines, colours 10 and 8) are the ones AMSpiriT shows; the 40010's picture does
/// not change.
pub(crate) const MODE_SWITCH_DELAY_TICKS: u8 = 1;

/// Shortest HSYNC (in GA ticks, 16 per microsecond) that updates the video
/// mode: ACCC 9.3.1, "a HSYNC of at least 2 usec is required for the graphic
/// mode update" (R3 = 1 never changes the mode). The GA counts whole
/// characters: an R2.JIT HSYNC of R3=2 starts part-way through a character
/// and is 1.75 usec on the pin (28 ticks), yet updates the mode (Shaker AR),
/// while an R3=1 HSYNC stretched by an R3.JIT in its 2nd usec, 1.25 usec (20
/// ticks), does not (ACCC 9.3.4.1: "if this technique is used on the 2nd usec
/// of the HSYNC, the change of graphics mode does not take place"; Shaker BI
/// B on the real CPC 2, whose OUT (C),r8 write leaves the text in its mode).
pub(crate) const MODE_UPDATE_MIN_HSYNC_TICKS: u64 = 24;

/// The latch at the end of a short HSYNC (R3 below the 6 usec cap) misses the
/// mode writes of the last this many ticks: the Gate Array's own period is
/// "very slightly less than 2 usec" for R3=2 (ACCC 9.3.1), a little before the
/// CRTC's HSYNC ends. HBL's multi-mode lines write `OUT mode` 6 to 8 ticks
/// before that end and the real machine still latches the previous mode,
/// while Shaker AE (cap path, R3=14) puts the limit exactly on the cap.
/// Camenbert 4's plasma (RMR written 7 ticks before the latch of an R3=2
/// HSYNC, mode 0/1 every line) is a rainbow on AMSpiriT only if that write
/// is seen: 6, not 8 (Shaker A/B/C/D and the HBL screens do not change).
pub(crate) const MODE_WRITE_DELAY_TICKS: usize = 6;

/// The Gate Array takes the video mode when its HSYNC-GA period ends, which is
/// R3 usec after the HSYNC opens but "capped at 6 usec" (ACCC 9.3.1; the
/// chronogram of 9.3.2, R2=46/R3=14, has the last `OUT` landing on C0=51 win,
/// 6 usec after C0=46). Shaker AE agrees (see `latch_mode`).
pub const MODE_LATCH_CAP_TICKS: u64 = 6 * 16;

/// The cap of the CRTC 3 and 4 ASICs, a microsecond later: Shaker AE on the real 6128+ and
/// cost-down 6128 has the write of "marker 08" still taken (first readable marker 09).
pub const ASIC_MODE_LATCH_CAP_TICKS: u64 = 7 * 16;

// An HSYNC of two characters (R3l=2) has no rule of its own, whatever the CRTC: its mode is taken
// when it ends, like any HSYNC shorter than the cap (ACCC 9.3.4.1; 40010 schematic, sheets 8 and
// 10). doc/R3-2-CRTC0.md tells what used to be here for the CRTC 0 and how to get it back.

/// FITTED: the step of the sequencer on which the Gate Array takes in an interrupt acknowledge
/// (/M1 and /IORQ low). The Z80 lowers /IORQ in the first of the two wait states it adds to
/// the cycle, wherever that falls in the microsecond, and holds it until READY lets it go on:
/// this step always comes in between, once. It is where the acknowledge was seen when the Z80
/// of the emulator began the cycle with the microsecond.
pub(crate) const ACK_TAKEN_CLOCK: u8 = 15;

/// Ticks from the start of the acknowledge cycle (its /M1) to the /IORQ the Gate Array decodes it
/// by: the Z80 asserts it a T-state later, after its automatic wait states (Zilog Z80 CPU User
/// Manual, Interrupt Request/Acknowledge Cycle). With the CPU's microseconds on the character
/// clock edge (see [`RESET_CLOCK`]), Shaker BR A's #C4/#CC table is the real CPC's again.
pub(crate) const ACK_IORQ_TICKS: u32 = 4;

/// The INT line falls this many ticks after the HSYNC pin fell, when that end makes an interrupt
/// (ACCC 27.6.1, "an interrupt always starts 1 usec AFTER THE END OF THE HSYNC"). The CPU only
/// looks at INT once per T-state (every 4 ticks), so this decides on which one it sees it.
/// Measured on Rhino-Raster (EI+HALT, pen writes timed to the microsecond) with
/// [`GA_WRITE_LATCH_CLOCK`].
///
/// It is counted from the pin's own fall, not from the re-timed HSYNC the rest of the Gate Array
/// works from (see [`HSYNC_SAMPLE_CLOCK`]): the reverse-engineered schematic of the 40010
/// (doc/40010-simplified_V03.pdf, sheet 8 "Video composite SYNC and IRQ generation", which says
/// of itself "Not verified against real 40010") has the inverted HSYNC pin as the clock of the
/// interrupt counter's first flip-flop.
///
/// The Gate Array does not know which CRTC it is wired to, and the chips do
/// not give the same interrupt T-state all the same (ACCC 27.7.2: the HSYNC ends "more or less
/// late on a 1/16th MHz scale"). That comes from the pin alone, which each CRTC moves after its
/// own delay (`CrtcChip::hs_output_delay_ticks`): with a CRTC 2 the pin falls on step 0 of
/// `clock` and INT on step 4, with a CRTC 0 on steps 1 and 5, with a CRTC 1 on steps 2 and 6.
/// The Z80 looks at INT on steps 2, 6, 10 and 14: it sees the first two on step 6 and the
/// CRTC 1's on step 10, a T-state later.
///
/// ACCC 27.7.2 draws it this way: INT moves with the end of the HSYNC, a tick later on the pin
/// is a tick later on INT, and the Z80 takes it on one T-state or on the next ("a simple delay
/// of some 1/16th of MHz is then enough to scuttle an interruption").
///
/// A card that slows the INT wire by a tick (an M4, see `LOADED_INTERRUPT_DELAY_TICKS`) makes
/// the CRTC 0's interrupt (step 5) miss step 6, and not the CRTC 2's (step 4): both measured.
/// With a CRTC 1 (step 6, seen on step 10) the card changes nothing here. Nothing measured says
/// what it does there; when the Gate Array was handed an offset per CRTC, it pulled INT on
/// step 9 with a CRTC 1 and the card cost it a T-state too.
pub(crate) const INTERRUPT_AFTER_HSYNC_TICKS: u32 = 4;

/// The tick of the Gate Array's 16-tick cycle (`clock`) on which it latches a register write:
/// the 40010 takes it on its own sequencer phase (its write strobe comes from S0 and S7, once per
/// microsecond) while IORQ is active, whatever T-state the I/O cycle started on. An `OUT (n),A` or
/// an `OUTI` (I/O from the start of their microsecond) and an `OUT (C),r` (from its 2nd T-state)
/// are then taken at the same point. Rhino-Raster's pen splits (written with both) are
/// pixel-identical to AMSpiriT Lite's on this tick, and drift away on both sides.
pub(crate) const GA_WRITE_LATCH_CLOCK: u8 = 10;

/// The CPC+'s Gate Array, in its ASIC, gives its pixels a tick sooner than the 40010 (a shorter
/// output pipeline, [`PALETTE_LOOKUP_LAG_TICKS`] minus this) and takes a register write
/// [`PLUS_GA_WRITE_LATCH_CLOCK`] 2 ticks earlier. Shaker's A9 on a 6128+ (split rasters on ink 0
/// written with OUTI, OUT (C),r and OUT (n),A) is then AMSpiriT Lite's to the pixel: its picture a
/// pixel left of a CPC's, its bars two. I-Loop (CPC+, colour changes along the line with OUT
/// (C),r) then has AMSpiriT's edges, and Roudoudou's tests match ACE-DL with its picture where
/// AMSpiriT's is (ACE + (0, 4)).
pub(crate) const PLUS_PIXELS_SOONER_TICKS: usize = 1;

/// See [`PLUS_PIXELS_SOONER_TICKS`].
pub(crate) const PLUS_GA_WRITE_LATCH_CLOCK: u8 = GA_WRITE_LATCH_CLOCK - 2;

/// The phase of CCLK (the CRTC's character clock) in the Gate Array's 16-tick cycle, against the
/// CPU clock: the CRTC counts on the CPU's microsecond boundary, as in the 40010's sequencer (CCLK
/// switches within a tick of it). An `OUT (C),r` then reaches the CRTC on the 2nd T-state of the
/// character of its I/O microsecond (ACCC 4.4.4): Shaker BI's R3 writes during an HSYNC end it
/// where AMSpiriT and the real CPC do. It was 1 (the CRTC counting 4 ticks after the boundary, its
/// writes landing 12 ticks late in the character).
pub(crate) const CCLK_PHASE: u8 = 9;

/// The step of the Gate Array's 16-tick sequencer (`clock`) on which its HSYNC pin moves when a
/// CRTC without output delay changes it with the character clock (see `pre_tick`; a motherboard
/// test checks it, and each CRTC's delay, against the real wiring).
pub const HSYNC_RISE_CLOCK: u8 = 0;

/// FITTED: periods (sixteenths of a microsecond) from the fall of the HSYNC pin to the fall of
/// /INT on the 40010 of the schematic (`ga40010.rs`).
///
/// The schematic (sheet 8) clocks the interrupt counter with the HSYNC pin itself: it is a
/// ripple counter of six flip-flops, each clocked by the one before, and /INT falls when the
/// last one does. The logic of `ga40010.rs` has no propagation time, and gives /INT with the
/// pin. On the real chip it comes later, and this is the part of
/// [`INTERRUPT_AFTER_HSYNC_TICKS`] that the older automaton held: nothing measures the ripple
/// itself, the value is the one that puts /INT on the same tick as that automaton, whose own
/// delay was fitted to ACCC 27.7.2 and to the real CPC's photos (Shaker DI B3 on a CRTC 0 reads
/// #0759, #0779, #077A... with it, #0758, #077A, #0779... without). It is applied here, on the
/// pin, so that the chip's logic stays what the conformance vectors check.
///
/// The board's Z80 reads the pin on the tick after the chip's period, which makes five
/// sixteenths in all (about 310 ns for six flip-flops and the gates around them); with one
/// more, a CRTC 0 gives the interrupts of a CRTC 1 (Shaker DI A, B4 to B6).
pub(crate) const INTERRUPT_RIPPLE_PERIODS: u8 = 4;

/// FITTED, NOT FROM THE SCHEMATIC: the ticks (16 MHz) the monitor's HSYNC of the 40010 of the
/// schematic takes to reach the monitor; [`SCHEMATIC_COLOUR_TICKS`] and
/// [`SCHEMATIC_HSYNC_BLACK_TICKS`] are those of its colours and of its HSYNC black.
///
/// With them the chip's outputs are the older automaton's, to the tick (as close as possible
/// to the former behaviour, the user's choice, 2026-12-18). Measured on a line, against the
/// HS pin of a CRTC 0, older automaton then the schematic's chip as it is:
///
/// | | black | monitor HSYNC | first pixel |
/// |---|---|---|---|
/// | older automaton | +10 to the HSYNC's end +10 | +35 to +99 | +310 |
/// | the schematic's chip | +1 to the end +1 | +31 to +95 | +303 |
///
/// Every Shaker picture was 3 pixels to the left (the pixels nearer the monitor's HSYNC), the
/// HSYNC's black edges 2 more (module A: AT, AY, AR), and the pictures the monitor locks on
/// with two HSYNCs a line (module D: D3) 1 to 3 pixels off.
///
/// The HSYNC (black and monitor's) is also taken from the pin taken in once per 4 MHz cycle,
/// as the older automaton took it (`HSYNC_SAMPLE_CLOCK`): the CRTC 0, 1 and 2 move their HS
/// pins a tick apart, the older automaton drew the same picture with the three. A monitor's
/// HSYNC cut short by the HSYNC (R3 below 6) ends a tick after the HSYNC so taken in: 3
/// characters long with an R3 of 5, where the schematic's ends with the pin, 1 to 3 ticks
/// later. The monitor's VSYNC starts and ends a tick after an HSYNC so taken in has ended (the
/// schematic's: with the pin, up to 3 ticks sooner). The mode is taken from the pin itself: taken in, it moved Shaker AR on a CRTC 0.
///
/// The colour written to an ink still meets the same pixels: the colour numbers are delayed
/// once made, after the inks were looked up. The interrupt is not delayed.
///
/// What the real 40010 does is not settled here: the photo of Shaker AT on a real CPC (CRTC 0)
/// rather shows the schematic's black edges, 2 pixels sooner. To go back to the schematic's
/// own timing: 0 here and for the two others (the board's tick then shows the chip's flip-flops
/// one tick late, as `GateArray::rgb` read them first), and the pin itself for the HSYNC.
pub(crate) const SCHEMATIC_SYNC_TICKS: u8 = 4;

/// FITTED, NOT FROM THE SCHEMATIC: the next monitor's HSYNC of the 40010 of the schematic goes
/// out one tick sooner than [`SCHEMATIC_SYNC_TICKS`] says, both edges. Two events ask for it,
/// both read on the pins, and both copied from the older automaton (former behaviour):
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
pub(crate) const SCHEMATIC_EARLY_HSYNC: u8 = 1;
/// FITTED: the periods of the chip of the schematic (one in four, numbered after the clock
/// edge) on which its HSYNC pin is taken in for the black and the monitor's HSYNC: the step
/// `HSYNC_SAMPLE_CLOCK` of the older automaton, in the chip's own count.
pub(crate) const SCHEMATIC_HSYNC_SAMPLE_PERIOD: u8 = 2;
/// FITTED, NOT FROM THE SCHEMATIC: the tick of the monitor's HSYNC history (the next to go
/// out) that an HSYNC restarted (see [`SCHEMATIC_EARLY_HSYNC`]) clears. The monitor's HSYNC still running then
/// ends a tick sooner, 63 ticks long with an R3 of 6: the older automaton cut it where the pin
/// came back high. With that tick and the one of the second HSYNC the monitor is pulled as in
/// Shaker DH B1 and B2 on the real CPC (CRTC 1); with only one of the two, the text stays
/// straight.
pub(crate) const SCHEMATIC_RESTART_CUT: u8 = 1 << (SCHEMATIC_SYNC_TICKS - 1);
/// The monitor's HSYNC that [`SCHEMATIC_EARLY_HSYNC`] moves has started.
pub(crate) const SCHEMATIC_EARLY_HSYNC_RUNS: u8 = 2;

/// FITTED: the colours, see [`SCHEMATIC_SYNC_TICKS`].
pub(crate) const SCHEMATIC_COLOUR_TICKS: usize = 7;

/// FITTED: the ticks from the HSYNC taken in once per 4 MHz cycle to the black on the RGB pins
/// (the schematic's flip-flops are reset by the pin at once, sheet 18), see
/// [`SCHEMATIC_SYNC_TICKS`].
pub(crate) const SCHEMATIC_HSYNC_BLACK_TICKS: u8 = 8;

/// TRANSITION: the period of the schematic's sequencer (`ga40010.rs`) when this automaton's
/// clock is 0. The two only meet in `GateArray::align_schematic` (the chip fitted, a reset): it
/// decides on which period the Z80 leaves its reset. With it, the Z80 of the emulator runs its
/// T-states where a real one does: its opcode fetch has its T2 on the periods READY is high.
pub const SCHEMATIC_PERIOD_AHEAD: u8 = 10;

/// The step on which the Gate Array takes in an HSYNC raised with the character clock, whatever
/// the CRTC's output delay (0 to 2 ticks): the first step of its sampling
/// ([`HSYNC_SAMPLE_CLOCK`]) that the three pins have all reached.
pub(crate) const HSYNC_TAKEN_CLOCK: u8 = HSYNC_SAMPLE_CLOCK;

/// Where the Gate Array's 16-tick sequencer (`clock`) stands when the Z80 leaves reset: the CPU's
/// microseconds (its /WAIT cycle) then start on the CRTC character clock edge. ACCC 13.6: an
/// `OUTI` reaches the CRTC at the start of the character of its I/O microsecond, an `OUT (C),r` on
/// its 2nd T-state (4 ticks in), and Shaker's VSYNC-synchronised writes land there (BI on CRTC 0).
pub(crate) const RESET_CLOCK: u8 = 12;

impl RMR {
    fn interrupt_counter(&self) -> bool {
        self.0 & 0b000_10000 != 0
    }

    fn upper_rom_pagging(&self) -> Flag {
        if self.0 & 0b000_01000 == 0 {
            Flag::Enable
        } else {
            Flag::Disable
        }
    }

    fn force_upper_rom_pagging(&mut self, flag: Flag) {
        let val = self.0 & 0b111_10111;
        self.0 = if flag.is_enabled() {
            val
        } else {
            val | 0b000_01000
        };
    }

    fn lower_rom_pagging(&self) -> Flag {
        if self.0 & 0b000_00100 == 0 {
            Flag::Enable
        } else {
            Flag::Disable
        }
    }

    fn force_lower_rom_pagging(&mut self, flag: Flag) {
        let val = self.0 & 0b111_11011;
        self.0 = if flag.is_enabled() {
            val
        } else {
            val | 0b000_00100
        };
    }

    fn video_mode(&self) -> VideoMode {
        (self.0 & 0b000_00011).into()
    }

    fn set_video_mode(&mut self, mode: VideoMode) {
        let b = mode as u8;
        self.0 = (self.0 & 0b111_11100) | b;
    }
}

#[derive(Copy, Clone, PartialEq, Debug, serde::Serialize, serde::Deserialize)]
pub(crate) enum PixelOrder {
    Pixel1,
    Pixel2,
    Pixel3,
    Pixel4,
    Pixel5,
    Pixel6,
    Pixel7,
    Pixel8,
}

impl PixelOrder {
    fn next(self) -> Self {
        match self {
            PixelOrder::Pixel1 => PixelOrder::Pixel2,
            PixelOrder::Pixel2 => PixelOrder::Pixel3,
            PixelOrder::Pixel3 => PixelOrder::Pixel4,
            PixelOrder::Pixel4 => PixelOrder::Pixel5,
            PixelOrder::Pixel5 => PixelOrder::Pixel6,
            PixelOrder::Pixel6 => PixelOrder::Pixel7,
            PixelOrder::Pixel7 => PixelOrder::Pixel8,
            PixelOrder::Pixel8 => PixelOrder::Pixel1,
        }
    }

    fn is_last(&self) -> bool {
        matches!(self, PixelOrder::Pixel8)
    }

    /// How many pixels of this byte have already been generated before
    /// this step (0 for `Pixel1`, ..., 7 for `Pixel8`). Used to find the
    /// GATE ARRAY's own raw bit-serial position when a mode switch lands
    /// mid-byte (see [`PixelAutomata::reconstruct_for_mode_switch`]).
    fn already_generated(&self) -> u8 {
        match self {
            PixelOrder::Pixel1 => 0,
            PixelOrder::Pixel2 => 1,
            PixelOrder::Pixel3 => 2,
            PixelOrder::Pixel4 => 3,
            PixelOrder::Pixel5 => 4,
            PixelOrder::Pixel6 => 5,
            PixelOrder::Pixel7 => 6,
            PixelOrder::Pixel8 => 7,
        }
    }
}

/// This is this strcuture that has the responsibility to produce the colors
#[derive(Debug, Default, serde::Serialize, serde::Deserialize)]
pub(crate) enum PixelAutomata {
    /// The pixel to produce next, of the byte, in its mode (the pens: the palette is applied later).
    AvailablePixel(PixelOrder, u8, VideoMode),
    #[default]
    NeedToReadMemory,
}

impl PixelAutomata {
    /// The new automaton depends on the byte to display and its video mode
    pub fn new(b: u8, m: VideoMode) -> Self {
        PixelAutomata::AvailablePixel(PixelOrder::Pixel1, b, m)
    }

    /// The same byte and mode, at this pixel
    /// The rest of the byte decoded in `mode`, without a trace of the mode it was read in.
    fn in_mode(&self, mode: VideoMode) -> Self {
        match *self {
            PixelAutomata::AvailablePixel(step, byte, _) => {
                PixelAutomata::AvailablePixel(step, byte, mode)
            }
            PixelAutomata::NeedToReadMemory => PixelAutomata::NeedToReadMemory,
        }
    }

    fn with_step(self, step: PixelOrder) -> Self {
        match self {
            PixelAutomata::AvailablePixel(_, byte, mode) => {
                PixelAutomata::AvailablePixel(step, byte, mode)
            }
            PixelAutomata::NeedToReadMemory => self,
        }
    }

    /// Automaton is over when pixel 8 is produced
    pub fn is_done(&self) -> bool {
        matches!(self, PixelAutomata::NeedToReadMemory)
    }

    /// Select the next step (no computation is involved there)
    fn next_state(&mut self) {
        if let PixelAutomata::AvailablePixel(step, _, _) = self {
            if step.is_last() {
                *self = PixelAutomata::NeedToReadMemory;
            } else {
                *step = step.next();
            }
        }
    }

    /// The pen of the next pixel (the automaton advances); the ink it stands for is the palette's business
    pub(crate) fn generate_pen(&mut self, border: bool) -> Pen {
        let pen = if border {
            Pen::Border
        } else {
            match self.mode() {
                Some(VideoMode::Mode0) => self.get_mode0_pen(),
                Some(VideoMode::Mode1) => self.get_mode1_pen(),
                Some(VideoMode::Mode2) => self.get_mode2_pen(),
                Some(VideoMode::Mode3) => self.get_mode3_pen(),
                None => unreachable!(),
            }
        };

        self.next_state();
        pen
    }

    pub(crate) fn get_mode0_pen(&mut self) -> Pen {
        match (self.step(), self.byte()) {
            (Some(step), Some(byte)) => {
                let pens = BYTE_TO_MODE0_PENS[byte as usize];
                match step {
                    PixelOrder::Pixel1
                    | PixelOrder::Pixel2
                    | PixelOrder::Pixel3
                    | PixelOrder::Pixel4 => pens.0,
                    PixelOrder::Pixel5
                    | PixelOrder::Pixel6
                    | PixelOrder::Pixel7
                    | PixelOrder::Pixel8 => pens.1,
                }
            }
            _ => unreachable!(),
        }
    }
    pub(crate) fn get_mode1_pen(&mut self) -> Pen {
        match (self.step(), self.byte()) {
            (Some(step), Some(byte)) => {
                let pens = BYTE_TO_MODE1_PENS[byte as usize];
                match step {
                    PixelOrder::Pixel1 | PixelOrder::Pixel2 => pens.0,
                    PixelOrder::Pixel3 | PixelOrder::Pixel4 => pens.1,
                    PixelOrder::Pixel5 | PixelOrder::Pixel6 => pens.2,
                    PixelOrder::Pixel7 | PixelOrder::Pixel8 => pens.3,
                }
            }
            _ => unreachable!(),
        }
    }

    pub(crate) fn get_mode2_pen(&mut self) -> Pen {
        match (self.step(), self.byte()) {
            (Some(step), Some(byte)) => {
                let pens = BYTE_TO_MODE2_PENS[byte as usize];
                match step {
                    PixelOrder::Pixel1 => pens.0,
                    PixelOrder::Pixel2 => pens.1,
                    PixelOrder::Pixel3 => pens.2,
                    PixelOrder::Pixel4 => pens.3,
                    PixelOrder::Pixel5 => pens.4,
                    PixelOrder::Pixel6 => pens.5,
                    PixelOrder::Pixel7 => pens.6,
                    PixelOrder::Pixel8 => pens.7,
                }
            }
            _ => unreachable!(),
        }
    }
    pub(crate) fn get_mode3_pen(&mut self) -> Pen {
        let mode0_pen = self.get_mode0_pen();
        (mode0_pen.value() & 0b11).into()
    }

    pub fn step(&self) -> Option<&PixelOrder> {
        match self {
            PixelAutomata::AvailablePixel(s, _, _) => Some(s),
            PixelAutomata::NeedToReadMemory => None,
        }
    }

    pub fn mode(&self) -> Option<VideoMode> {
        match self {
            PixelAutomata::AvailablePixel(_, _, m) => Some(*m),
            PixelAutomata::NeedToReadMemory => None,
        }
    }

    pub fn byte(&self) -> Option<u8> {
        match self {
            PixelAutomata::AvailablePixel(_, b, _) => Some(*b),
            PixelAutomata::NeedToReadMemory => None,
        }
    }

    /// Reconstruct this automaton in place for a video-mode switch that
    /// lands while it's still mid-byte (ACCC §9.3.4.3): the GATE ARRAY
    /// can't "un-display" whatever pixels it already generated of this
    /// byte under the old mode, but the pixels it *hasn't* generated yet
    /// must now come from the new mode instead - and any bit already
    /// consumed by the old mode is gone, so the new mode reconstructs its
    /// remaining pixel(s) from whatever's left, with "missed" bit
    /// positions padded by a value that depends on which GATE ARRAY chip
    /// is fitted (`GateArrayType::missed_bit_pad`).
    ///
    /// **Only implemented when the OLD mode is MODE 2.** Verified
    /// against the ACCC's own worked tables for both chip families (its
    /// MODE 2 -> MODE 0 tables match exactly once GA40007/8's one
    /// Pixel-M2 "lead" - `GateArrayType::reconstruction_lead` - is
    /// applied). MODE 0 and MODE 3 as the *old* mode never need this at
    /// all: their own ACCC tables show zero missing bits in every
    /// transition (every destination mode gets fully real data), so
    /// falling through to "just switch mode, keep the same real byte" is
    /// already correct for them, not a shortcut. MODE 1 as the old mode
    /// genuinely does need an analogous reconstruction per the ACCC, but
    /// repeated attempts to re-derive its exact bit-selection rule from
    /// the compendium's diagrams alone produced results contradicting the
    /// ACCC's own stated valid colour-number ranges - a real,
    /// unresolved gap, not a simplification, tracked in the
    /// `project_gate_array_versions` memory (cross-check against Shaker
    /// Module B's own "R3 JIT" test and/or AMSpiriT before attempting it
    /// again, rather than the PDF diagrams alone).
    pub(crate) fn reconstruct_for_mode_switch(&self, new_mode: VideoMode, ga_type: GateArrayType) -> Self {
        if self.mode() == Some(new_mode) {
            // No real transition (the diagonal entries in every one of the
            // ACCC's own tables): nothing was ever missed, so this must
            // stay a pure no-op regardless of what the caller does.
            return match self {
                PixelAutomata::AvailablePixel(step, byte, mode) => {
                    PixelAutomata::AvailablePixel(*step, *byte, *mode)
                }
                PixelAutomata::NeedToReadMemory => PixelAutomata::NeedToReadMemory,
            };
        }
        match self {
            PixelAutomata::AvailablePixel(step, byte, VideoMode::Mode1)
                if *step == PixelOrder::Pixel5 =>
            {
                // ACCC 9.3.4.3.3 (CRTC 0/1/2): the display resumes on the 4th
                // pixel-M2 of the byte, still in MODE 1 colour (the last half
                // of pixel B, already produced here), and the new mode
                // starts on the 5th with bits recovered from the byte
                // (A0..A3, B0.., etc. are the MODE 1 pixel bits: pixel A =
                // (b3,b7), B = (b2,b6), C = (b1,b5), D = (b0,b4)):
                //   -> MODE 0: one pixel, colour (pad, b3, b1, b5)
                //   -> MODE 1: pixels C and D, unchanged
                //   -> MODE 2: three pixels b5, b4, b3
                //   -> MODE 3: one pixel, colour (b1, b5)
                // `pad` is 0 on a GA 40010 and 1 on a 40007/8.
                let bit = |n: u8| (byte >> n) & 1;
                let pad = ga_type.missed_bit_pad();
                let virtual_byte = match new_mode {
                    // MODE 0's second pixel (slots 5-8) reads b0,b4,b2,b6 as
                    // colour bits 3,2,1,0
                    VideoMode::Mode0 | VideoMode::Mode3 => {
                        (bit(5) << 6) | (bit(3) << 4) | (bit(1) << 2) | pad
                    }
                    // MODE 2 slots 5..8 read bits 3..0
                    VideoMode::Mode2 => (bit(5) << 3) | (bit(4) << 2) | (bit(3) << 1) | bit(2),
                    VideoMode::Mode1 => *byte,
                };
                PixelAutomata::AvailablePixel(PixelOrder::Pixel5, virtual_byte, new_mode)
            }
            PixelAutomata::AvailablePixel(step, byte, VideoMode::Mode2) => {
                // MODE 2 pixels run one pixel-M2 ahead of the other modes'
                // (ACCC 9.3.4.3.1: it resumes on the 5th pixel, bit counter 5)
                let consumed = step.already_generated() + 1;
                let missed = consumed.saturating_sub(ga_type.reconstruction_lead());
                if missed == 0 {
                    return PixelAutomata::AvailablePixel(PixelOrder::Pixel1, *byte, new_mode);
                }
                let remaining = 8 - missed;
                let pad_byte = if ga_type.missed_bit_pad() == 1 {
                    0xFFu8
                } else {
                    0x00u8
                };
                // (every bit of the byte may be missed: nothing real is left then)
                let virtual_byte = if missed >= 8 {
                    pad_byte
                } else {
                    let real_bits = byte & ((1u8 << remaining) - 1);
                    (real_bits << missed) | (pad_byte & ((1u8 << missed) - 1))
                };
                // Resume from Pixel1, not from wherever the old byte's own
                // count had reached: the ACCC is explicit that the new
                // mode treats the recovered bits "as if they were the 1st
                // bits of a byte" (§9.3.4.3.1), not a continuation of the
                // old mode's own pixel count.
                PixelAutomata::AvailablePixel(PixelOrder::Pixel1, virtual_byte, new_mode)
            }
            PixelAutomata::AvailablePixel(step, byte, _old_mode) => {
                PixelAutomata::AvailablePixel(*step, *byte, new_mode)
            }
            PixelAutomata::NeedToReadMemory => PixelAutomata::NeedToReadMemory,
        }
    }
}

/// Synchronization information comes from a specific pin SYNC. I guess it contains (how?) both vsync and hsync information. Anyway, CTM has no access at all to VSYNC and HSYNC of CRTC
#[derive(Copy, Clone, PartialEq, Debug, serde::Serialize, serde::Deserialize)]
pub struct Sync {
    pub hsync: bool,
    pub vsync: bool,
}

/// Handle the vsync information to generate interrupt
/// two lines after vsync
#[derive(Debug, Default, serde::Serialize, serde::Deserialize)]
pub(crate) enum VSyncCounter {
    #[default]
    NoVsync,
    VSync(usize),
}

/// Handle the hsync information to generate hsync signal
/// two nops  after hsync
#[derive(Debug, Default, serde::Serialize, serde::Deserialize)]
pub(crate) enum HSyncCounter {
    #[default]
    NoHsync,
    HSync(usize),
}

impl HSyncCounter {
    pub fn inc(&mut self) {
        match self {
            Self::NoHsync => {
                *self = Self::HSync(0);
            }
            Self::HSync(ref mut count) => {
                *count = count.wrapping_add(1);
            }
        }
    }
}
/// Handle the interruption generation
#[derive(Debug, serde::Serialize, serde::Deserialize)]
pub(crate) enum InterruptionSignal {
    NoSignal,
    Signal,
}

/// The two "classic" (pre-Plus) Gate Array chip families found in real
/// CPCs (ACCC §9.3.4.3, confirmed against the compendium's own tables, not
/// inferred): the 40007 and 40008 (grouped together throughout the ACCC -
/// every table and note treats them identically) versus the 40010. They
/// share the same pin-level behaviour this emulator currently models
/// (register decode, INKR/border timing, HSYNC/VSYNC generation, the R52
/// interrupt counter, ...) - the one *documented* difference between them
/// is how the Gate Array reconstructs a colour number when the CRTC's
/// video mode (R comes from the firmware, not a CRTC register: `OUT
/// &7Fxx`) changes *in the middle of a byte already being displayed*.
///
/// When that happens, the pixel pipeline is partway through decoding one
/// VRAM byte under the *old* mode's bit grouping, and must resume under
/// the *new* mode's - some of that byte's bits were already consumed by
/// the old mode and can't be "un-read". The 40010 pads those already-used
/// bits with 0 when building the new colour number; the 40007/40008 pad
/// them with 1 instead (ACCC §9.3.4.3, "Bits missed by the GATE ARRAY
/// 40010 are considered 0 ... GATE ARRAY 40007 and 40008 ... Missed bits
/// are considered to be 1" - each with its own worked example and a full
/// VRAM-byte-to-displayed-pixels table per CRTC type and per mode-to-mode
/// transition, ACCC §9.3.4.3-.5).
///
/// **Not yet implemented**: mid-byte mode switching itself doesn't exist
/// in `PixelAutomata` yet (it locks in one mode for a whole byte the
/// moment it's constructed - see [`PixelAutomata::new`]), so there is
/// nowhere in the pixel pipeline yet for this distinction to apply. This
/// type exists so the configuration surface ("which chip is fitted") is
/// selectable and tested now, ready for that behaviour once a mid-byte
/// mode-switch mechanism is built - see `project_gate_array_versions`
/// memory for the detailed, page-referenced spec of what to implement,
/// verified against the ACCC's own tables/diagrams directly (not
/// transcribed from OCR/text-extracted PDF text, which mangles these
/// multi-column tables) before writing it down.
#[derive(Debug, PartialEq, Eq, Clone, Copy, Default, serde::Serialize, serde::Deserialize)]
pub enum GateArrayType {
    /// Ferranti 40007 / 40008 ULA.
    Ga40007_8,
    /// The later 40010 - what real-world CPC 6128s mostly shipped with
    /// (ACCC: "The 6128's are mostly equipped with 40010 version 36AA"),
    /// and what this emulator already modelled exclusively before this
    /// type existed, so it stays the default (no behaviour change).
    #[default]
    Ga40010,
}

impl GateArrayType {
    /// The value a "missed" (already-consumed-by-the-old-mode) bit is
    /// padded with when reconstructing a colour number after a mid-byte
    /// mode switch (ACCC §9.3.4.3: "Bits missed by the GATE ARRAY 40010
    /// are considered 0 ... [GATE ARRAY 40007 and 40008] Missed bits are
    /// considered to be 1"). See [`PixelAutomata::reconstruct_for_mode_switch`].
    fn missed_bit_pad(&self) -> u8 {
        match self {
            GateArrayType::Ga40010 => 0,
            GateArrayType::Ga40007_8 => 1,
        }
    }

    /// GA40007/40008 recognise the reconstruction boundary 0.0625us (= 1
    /// Pixel-M2) earlier than GA40010 (ACCC §9.3.4.3.1: "The GATE ARRAY
    /// 40007 and 40008 are ahead of 0.0625usec ... when they recover the
    /// bits allowing for the constitution of the colour number"), so by
    /// the time a mode switch is recognised, they have one *more*
    /// genuinely real bit available and one *fewer* position to pad.
    /// Ticks the palette is late for the pixels of the output pipeline of
    /// [`PALETTE_LOOKUP_LAG_TICKS`]: a palette write reaches the pixels whose pen was known
    /// `PALETTE_LOOKUP_LAG_TICKS - delay` ticks ago. The 40007/8 are one tick ahead of the 40010
    /// (ACCC 9.1, "in advance of 1/16 MHz when it processes the bits of the byte fetched from
    /// VRAM"), so their writes reach one more pixel back.
    pub(crate) fn palette_write_delay_ticks(&self) -> usize {
        match self {
            GateArrayType::Ga40010 => 2,
            GateArrayType::Ga40007_8 => 1,
        }
    }

    fn reconstruction_lead(&self) -> u8 {
        match self {
            GateArrayType::Ga40010 => 0,
            GateArrayType::Ga40007_8 => 1,
        }
    }
}

/// GateArray emulation of the CPC.
/// Version 40010 is targeted; it suffers of a shift in pixel rendering for mode 2
/// TODO ensure the following sentence is applied
/// The effect of an INKR command appears almost immediatly always with the same timings, but the change is not in sync with the character display of the CRTC so the new color appears somehow in the middle of a character (the CRTC display unit).
#[derive(Debug, serde::Serialize, serde::Deserialize)]
pub struct GateArray {
    pub clock: u8,
    pins: PinsBuffer,
    /// Which of the two classic Gate Array chip families is fitted - see
    /// [`GateArrayType`]'s own doc comment for what this does (and
    /// doesn't, yet) change.
    ga_type: GateArrayType,

    vsync_counter: VSyncCounter,
    /// ACCC 16.2.3's V26: HSYNC ends counted since the CRTC's VSYNC rose (`None` once 26 is reached). The
    /// Gate Array, not the CRTC, times the vertical sync: black from the VSYNC start until the 26th HSYNC
    /// ends, the C-VSYNC for the monitor from the end of the 2nd HSYNC to the end of the 6th, whatever
    /// the length of the CRTC's VSYNC (a new one starts the count again).
    v26: Option<u8>,
    /// The CRTC's HSYNC ended when its VSYNC rose (an HSYNC up to C0=R0): the Gate Array hears of that
    /// end a few ticks later, but it does not count in V26 (AMSpiriT: R2+R3l=64 does not move the
    /// picture; only an HSYNC running past C0=0 does, ACCC 16.2.2). Not on the CPC+: its ASIC counts
    /// that end, and the C-VSYNC rises a line earlier (Sappy, R2=50 and R3=&8E with R0=63: its
    /// pictures a line lower, ACE-DL's and AMSpiriT Lite's to the pixel).
    v26_ignores_next_end: bool,
    /// C-VSYNC (ACCC's SIG_GA_VSYNC).
    c_vsync: bool,
    /// The black of the VSYNC (ACCC's CBLACK_VSYNC).
    vsync_black: bool,
    /// CRTCs 3 and 4 (the ASICs): the C-VSYNC is only sent while the CRTC's VSYNC is still active (ACCC 16.2.5).
    c_vsync_needs_crtc_vsync: bool,
    /// HSYNC ends to wait after a VSYNC start before the R52 sync: 2, or 1
    /// when the VSYNC rises inside an HSYNC with R52 above 50.
    vsync_sync_hsyncs: usize,
    /// The CRTC's HSYNC ended in the very tick the VSYNC rose: the Gate Array
    /// hears of that end a little later, but it comes before the VSYNC and
    /// does not count for the R52 sync (CPCSyntaxError's order of events,
    /// seen on Checkmate).
    vsync_ignores_next_end: bool,
    hsync_counter: HSyncCounter,
    /// Number of HSYNC falling edges seen so far (diagnostics).
    hsync_ends: u64,
    /// Ticks by which the monitor's HSYNC is placed before the running HSYNC: 1 for an HSYNC
    /// that rose with the character clock, more for one that rose after it (R2.JIT, ACCC
    /// 14.7.1). Read when the HSYNC is taken in, from the Gate Array's own clock (see
    /// `pre_tick`).
    monitor_hsync_advance: usize,
    /// The pixels are generated (see [`GateArray::set_video`]).
    video: bool,
    shown_previous: Shown,
    /// `shown_previous` began a pixel (see `pixel_start_ring`)
    start_previous: bool,
    /// Whether each of the last outputs began a pixel, newest first (with `shown_ring`): the ink of
    /// a pixel is looked up once, on its first tick, so a palette write that lands in the middle of
    /// a mode 0 or mode 1 pixel shows from the next one (AMSpiriT Lite 1.16,
    /// validation/fuzz/gen_inkwrite_probe.py: the new colour starts 8 ticks into the character in
    /// modes 0 and 1, 7 in mode 2, on the 40007; Onescreen Colonies #0's text box). The border
    /// changes colour on any tick.
    pixel_start_ring: History<bool, { PALETTE_LOOKUP_LAG_TICKS + 1 }>,
    /// The colour and pen of the last output, which a pixel keeps after its first tick
    held: Option<(Pen, RgbLevels)>,
    /// The sync black (HSYNC-GA, VSYNC) of the last ticks, newest first (see [`SYNC_BLACK_LAG_TICKS`])
    sync_black_ring: History<bool, { CRTC4_SYNC_BLACK_LAG_TICKS + 1 }>,
    sync_black_lag: usize,
    /// See [`MODE_LATCH_CAP_TICKS`], [`ASIC_MODE_LATCH_CAP_TICKS`].
    mode_latch_cap: u64,
    rgb_delayed: bool,
    /// Ticks since the video byte being displayed was loaded (see [`DISPEN_LATCH_TICKS`])
    byte_tick: usize,
    /// For the first ticks of the byte: the pen computed (without border), whether DISPEN made it
    /// border, whether the CPC+'s extended border covers it, and the tick of the byte whose pen
    /// the output showed (MODE 2 its own, the other modes the previous one)
    byte_pens: [(Pen, bool, bool); DISPEN_LATCH_TICKS],
    byte_shown: [Option<usize>; DISPEN_LATCH_TICKS + 1],
    /// GA clock ticks since power-on (timestamps of the RMR mode writes).
    abs_tick: u64,
    /// The HSYNC pin on the last two ticks, newest first.
    hsync_in: History<bool, 2>,
    /// The HSYNC re-timed by the Gate Array (see [`HSYNC_SAMPLE_CLOCK`]), and on the tick before.
    hsync_ga: bool,
    hsync_ga_prev: bool,
    /// Ticks since the HSYNC pin fell (see [`INTERRUPT_AFTER_HSYNC_TICKS`]).
    hsync_fell_ticks: u8,
    /// The VSYNC pin rose and the HSYNC has not been taken in since (see `pre_tick`).
    vsync_rose: bool,
    /// Video mode decided at the last HSYNC end, applied one pixel later.
    pending_mode: Option<VideoMode>,
    /// Ticks left before the pending mode applies (see [`MODE_SWITCH_DELAY_TICKS`])
    pending_mode_wait: u8,
    /// The pending mode was taken at the end of the HSYNC-GA period (not during it)
    pending_at_hsync_end: bool,
    /// The RMR video mode over the last ticks, newest first: a mode write
    /// only reaches the latch `MODE_WRITE_DELAY_TICKS` after it was made.
    mode_history: History<VideoMode, { MODE_WRITE_DELAY_TICKS + 1 }>,
    /// The mode of this HSYNC pulse was already taken (6 usec cap reached).
    mode_latched: bool,
    /// Ticks left before the INT line rises (see `schedule_interrupt`).
    interrupt_delay: Option<u32>,
    /// CPC+ only: the HSYNC ends with its line (see `set_hsync_ends_with_line`).
    hsync_ends_with_line: bool,
    /// The interrupt requested last is the CPC+'s programmable raster interrupt, not R52's.
    raster_interrupt: bool,
    ack_armed: bool,
    /// The acknowledge cycle on the pins has been taken in (see `ACK_TAKEN_CLOCK`).
    #[serde(default)]
    ack_taken: bool,
    ack_countdown: Option<u32>,
    interrupt_signal_counter: InterruptionSignal,

    rmr: RMR,
    penr: PENR,
    inkr: INKR,

    palette: [Ink; 17],
    /// The last outputs, newest first: the ink of `[PALETTE_LOOKUP_LAG_TICKS]` is looked up now
    shown_ring: History<Shown, { PALETTE_LOOKUP_LAG_TICKS + 1 }>,
    /// The CPC+: the sprite position (x, y) of each of the last outputs, newest first, `None`
    /// where no sprite can be (the border, the black); see [`SPRITE_DECISION_LAG_TICKS`]
    sprite_at_ring: History<Option<(u16, u16)>, { SPRITE_DECISION_LAG_TICKS + 1 }>,
    /// The sprite position of the previous tick's pixel, delayed with it (`shown_previous`)
    sprite_at_previous: Option<(u16, u16)>,
    /// The automaton's state (pixel, byte, mode) each pixel was decoded from, newest first, so a
    /// mode switch can decode again the pixels that have not come out yet (see `apply_video_mode`)
    decoded_from: History<Option<(PixelOrder, u8, VideoMode)>, { PALETTE_LOOKUP_LAG_TICKS + 2 }>,
    /// [`PALETTE_LOOKUP_LAG_TICKS`], but for tests that look at the pixel stream itself
    lookup_lag: usize,
    /// The palette as it was at the previous tick, for the chips whose writes are a tick late
    /// The palettes of the last ticks, newest first (see [`GateArrayType::palette_write_delay_ticks`])
    palette_ring: History<[Ink; 17], 3>,
    /// Ticks the palette has been pushed unchanged, up to [`PALETTE_SETTLED_TICKS`]: from then
    /// the ring holds the palette in every slot, so it is neither pushed nor read
    palette_still: u8,
    /// The write of the current bus cycle was latched
    write_seen: bool,

    /// The video mode used to generate the pixels
    current_mode: VideoMode,
    /// The automata that generate the 8 pixel per byte
    pixel_automata: PixelAutomata,

    /// Lastly generated pixel (to be retreived for monitor)
    rgb: RgbLevels,
    /// Synchronization information for the monitor
    sync: Sync,

    /// hsync counter
    r52: Bit8Max6,

    /// The CPC+: the ASIC's palette, sprites, soft scroll and RMR2.
    plus: Option<Box<crate::asic::AsicVideo>>,

    /// TRANSITION (the rework of the Gate Array after its schematic): when set, the 40010 of
    /// `ga40010.rs` runs beside this automaton, on the same pins, and CCLK, INT, the colours
    /// and the sync come from it. This automaton still runs, for what reads its registers
    /// (debugger, snapshots). See [`GateArray::clock_schematic`].
    schematic: Option<Box<crate::ga40010::AnyGa>>,
    /// The circuit this Gate Array is (see [`GateArray::fit_kind`]).
    #[serde(default)]
    kind: GateArrayKind,
    /// The /INT of that chip on the last periods, newest in bit 0 (see
    /// [`INTERRUPT_RIPPLE_PERIODS`]).
    schematic_int: u8,
    /// The colours of that chip on the last ticks, newest first (see
    /// [`SCHEMATIC_COLOUR_TICKS`]).
    #[serde(default)]
    schematic_colours: [Option<u8>; SCHEMATIC_COLOUR_TICKS + 1],
    /// The vertical blanking of that chip on the last ticks, newest in bit 0.
    #[serde(default)]
    schematic_vblank: u32,
    /// The HSYNC pin on the last ticks, newest in bit 0 (see [`SCHEMATIC_HSYNC_BLACK_TICKS`]).
    #[serde(default)]
    schematic_hsync: u32,
    /// The monitor's HSYNC of that chip on the last ticks, newest in bit 0 (see
    /// [`SCHEMATIC_SYNC_TICKS`]).
    #[serde(default)]
    schematic_monitor: u8,
    /// The HS pin on the last two ticks (bits 0 and 1, newest in bit 0) and the VS pin on the
    /// last one (bit 2).
    #[serde(default)]
    schematic_pins: u8,
    /// Whether the next monitor's HSYNC goes out a tick sooner: [`SCHEMATIC_EARLY_HSYNC`],
    /// then [`SCHEMATIC_EARLY_HSYNC_RUNS`] while that HSYNC lasts.
    #[serde(default)]
    schematic_early: u8,
    /// The /CAS pin of the chip of the schematic on the last tick, and what its fall asked of
    /// the video RAM (see [`Self::schematic_fetch`]).
    #[serde(default = "high")]
    schematic_cas_n: bool,
    #[serde(default)]
    schematic_fetch: Option<bool>,
    /// The VSYNC sent to the monitor (see [`SCHEMATIC_SYNC_TICKS`]).
    #[serde(default)]
    schematic_vsync: bool,
    /// The colour put on the RGB pins, `None` for black.
    #[serde(default)]
    schematic_shown: Option<u8>,
}

impl Default for GateArray {
    fn default() -> Self {
        let mut ga = GateArray {
            clock: RESET_CLOCK,
            pins: (0, 0).into(),
            ga_type: GateArrayType::default(),

            vsync_counter: VSyncCounter::NoVsync,
            v26: None,
            v26_ignores_next_end: false,
            c_vsync: false,
            vsync_black: false,
            c_vsync_needs_crtc_vsync: false,
            vsync_sync_hsyncs: 2,
            vsync_ignores_next_end: false,
            hsync_counter: HSyncCounter::NoHsync,
            hsync_ends: 0,
            monitor_hsync_advance: 0,
            video: true,
            shown_previous: Shown::Black,
            start_previous: true,
            pixel_start_ring: History::new(true),
            held: None,
            sync_black_ring: History::new(false),
            sync_black_lag: SYNC_BLACK_LAG_TICKS,
            mode_latch_cap: MODE_LATCH_CAP_TICKS,
            byte_tick: 0,
            byte_pens: [(Pen::Border, true, false); DISPEN_LATCH_TICKS],
            byte_shown: [None; DISPEN_LATCH_TICKS + 1],
            rgb_delayed: false,
            abs_tick: 0,
            hsync_in: History::new(false),
            hsync_ga: false,
            vsync_rose: false,
            hsync_ga_prev: false,
            hsync_fell_ticks: u8::MAX,
            pending_mode: None,
            pending_mode_wait: 0,
            pending_at_hsync_end: false,
            mode_history: History::new(VideoMode::Mode1),
            mode_latched: false,
            interrupt_delay: None,
            hsync_ends_with_line: false,
            raster_interrupt: false,
            ack_armed: false,
            ack_taken: false,
            ack_countdown: None,

            interrupt_signal_counter: InterruptionSignal::NoSignal,

            penr: PENR(0b000_00000),
            inkr: INKR(0b010_00000),
            rmr: RMR(0b111_00000),

            palette: [
                Ink(0),
                Ink(0),
                Ink(0),
                Ink(0),
                Ink(0),
                Ink(0),
                Ink(0),
                Ink(0),
                Ink(0),
                Ink(0),
                Ink(0),
                Ink(0),
                Ink(0),
                Ink(0),
                Ink(0),
                Ink(0),
                Ink(0),
            ],

            shown_ring: History::new(Shown::Black),
            sprite_at_ring: History::new(None),
            sprite_at_previous: None,
            decoded_from: History::new(None),
            lookup_lag: PALETTE_LOOKUP_LAG_TICKS,
            palette_ring: History::new([Ink(0); 17]),
            palette_still: 0,
            write_seen: false,
            current_mode: VideoMode::Mode0,
            pixel_automata: PixelAutomata::default(),
            rgb: RGB_PERCENTAGE_LEVELS_PER_INK[0],
            sync: Sync {
                vsync: false,
                hsync: false,
            },

            r52: Default::default(),
            plus: None,
            schematic: None,
            kind: GateArrayKind::Discrete,
            schematic_int: 0xff,
            schematic_colours: Default::default(),
            schematic_vblank: 0,
            schematic_hsync: 0,
            schematic_monitor: 0,
            schematic_vsync: false,
            schematic_cas_n: true,
            schematic_fetch: None,
            schematic_pins: 0,
            schematic_early: 0,
            schematic_shown: None,
        };
        ga.reset();
        ga.divide_clock();
        ga
    }
}

impl DataChip for GateArray {
    fn pins_data() -> &'static [Self::PinType; 8] {
        &GA_PIN_DATA_BUS
    }
}

impl ReadDataChip for GateArray {}
impl WriteDataChip for GateArray {}

impl GateArray {
    pub fn palette(&self) -> &[Ink; 17] {
        &self.palette
    }

    /// Generate the pixels (the default), or not, for frames nobody sees (a fast-forward): the
    /// RGB output is then black. Everything else (sync, interrupts, modes, palette) goes on.
    pub fn video(&self) -> bool {
        self.video
    }

    pub fn set_video(&mut self, on: bool) {
        self.video = on;
        if !on {
            self.rgb = (0., 0., 0.).into();
        }
    }
    /// Gate array works at 16Mhz and divide it to generate signals for other chips.
    /// CPU is at 4 Mhz
    pub fn manage_clocks(&mut self) {
        self.clock = (self.clock + 1) % 16;
        self.divide_clock();
    }

    pub(crate) fn divide_clock(&mut self) {
        if self.schematic.is_some() {
            // (the clocks are the chip's own pins: see `clock_schematic`)
            return;
        }
        self.set_pin(GateArrayPin::NCPU, (self.clock % 4) >= 2); // this delay is needed to let time to CRTC to get cpu infos from pins
        self.set_pin(GateArrayPin::CCLK, !(((self.clock + CCLK_PHASE) % 16) >= 8));
        // READY, on the periods the chip of the schematic gives it (`Ga40010::ready`): a quarter
        // of each microsecond, the T-state on which the Z80 may end a T2
        self.set_pin(
            GateArrayPin::READY,
            (self.clock + SCHEMATIC_PERIOD_AHEAD) % 16 >= 12,
        );
    }

    /// Switches to `new_mode` while the pixel pipeline may be mid-byte: the
    /// byte being displayed was fetched under the old mode, so what is left of
    /// it is reconstructed (ACCC 9.3.4.3, see
    /// `PixelAutomata::reconstruct_for_mode_switch`).
    ///
    /// Not when MODE 2 is left or taken at the end of the HSYNC-GA: the switch is then on the
    /// output where the black ends (ACCC 9.3.4.1), [`Self::decode_again`] has put it there, and
    /// the byte being decoded [`PALETTE_LOOKUP_LAG_TICKS`] after it goes on in the new mode
    /// (Shaker AR: 20 pixels of the old mode stayed after the black of its R3=2 HSYNCs).
    fn apply_video_mode(&mut self, new_mode: VideoMode) {
        if new_mode != self.current_mode {
            self.pixel_automata = if self.pending_at_hsync_end
                && (self.current_mode == VideoMode::Mode2 || new_mode == VideoMode::Mode2)
            {
                self.pixel_automata.in_mode(new_mode)
            } else {
                self.pixel_automata
                    .reconstruct_for_mode_switch(new_mode, self.ga_type)
            };
            self.decode_again(new_mode);
        }
        self.current_mode = new_mode;
    }

    /// The pixels decoded before the switch but not yet out (the palette lookup lag, see
    /// [`PALETTE_LOOKUP_LAG_TICKS`]) are decoded again in the new mode: the mode changes on the
    /// output, not [`PALETTE_LOOKUP_LAG_TICKS`] ticks before it. They are the black of the HSYNC
    /// that ended, but for the last `PALETTE_LOOKUP_LAG_TICKS - SYNC_BLACK_LAG_TICKS` ticks of
    /// it: Camenbert 4's plasma (R3=4, mode 0 written in the HSYNC) showed its first character in
    /// the old mode, AMSpiriT in the new one.
    fn decode_again(&mut self, new_mode: VideoMode) {
        if new_mode == VideoMode::Mode2 && !self.pending_at_hsync_end {
            return;
        }
        // (the discrete Gate Array shows the pixels of mode 2 as it decodes them)
        let delay = usize::from(new_mode != VideoMode::Mode2 || self.plus.is_some());
        // (the pixels of the modes 0, 1 and 3 come out a tick after they are decoded: the last
        // one is still waiting in `shown_previous`)
        if let (Some((step, byte, old)), Shown::Pen(Pen::Pen(_))) =
            (self.decoded_from.get(0), self.shown_previous)
        {
            if old != new_mode {
                let pen = PixelAutomata::new(byte, new_mode)
                    .with_step(step)
                    .generate_pen(false);
                self.shown_previous = Shown::Pen(pen);
            }
        }
        // ACCC 9.3.4.1 and 9.3.4.3.1 (discrete Gate Array, CRTC 0-2): when MODE 2 is left at the
        // end of the HSYNC-GA, the display resumes on the 4th pixel-M2 of a byte still in MODE 2,
        // and the new mode starts on the 5th, from the bits MODE 2 has not consumed (see
        // `PixelAutomata::reconstruct_for_mode_switch`). Shaker AR on the real CPC 0 (and
        // AMSpiriT): a 4 pixel blue strip between the R3=2 HSYNC's black and the pink bars.
        let resumes_in_old_mode = self.pending_at_hsync_end
            && self.plus.is_none()
            && self.sync_black_lag == SYNC_BLACK_LAG_TICKS;
        // the byte the display resumes in: its next step, its byte and what is left of it
        let mut resumed: Option<(usize, u8, PixelAutomata)> = None;
        // oldest first, the way they go out
        for age in (0..PALETTE_LOOKUP_LAG_TICKS).rev() {
            let Some((step, byte, old)) = self.decoded_from.get(age + delay) else {
                continue;
            };
            let Shown::Pen(Pen::Pen(_)) = self.shown_ring.get(age) else {
                continue;
            };
            if let Some((next, of, rest)) = &mut resumed {
                if byte == *of && step as usize == *next && rest.mode().is_some() {
                    *next += 1;
                    let pen = rest.generate_pen(false);
                    self.shown_ring.set(age, Shown::Pen(pen));
                    continue;
                }
                // (the bytes after it are only decoded again)
                *of = !byte;
                *next = usize::MAX;
            } else if resumes_in_old_mode
                && old == VideoMode::Mode2
                && step == PixelOrder::Pixel4
            {
                // this pixel stays in MODE 2
                let mut rest = PixelAutomata::new(byte, old).with_step(step);
                rest.generate_pen(false);
                let rest = rest.reconstruct_for_mode_switch(new_mode, self.ga_type);
                resumed = Some((step as usize + 1, byte, rest));
                continue;
            }
            if resumes_in_old_mode
                && resumed.is_none()
                && old == VideoMode::Mode1
                && step == PixelOrder::Pixel5
            {
                // ACCC 9.3.4.3.3: when MODE 1 is left, the new mode starts on the 5th pixel-M2
                // of the byte too, with the bits MODE 1 has left of it: this half byte is not
                // the one the new mode would have read. HBL's panel (MODE 1 on the left of an
                // R3=2 HSYNC, MODE 0 on its right): without it, the 4 pixels after the black
                // were MODE 0's second pixel of the byte, dashes of the wrong ink along the
                // black (doc/R3-2-CRTC0.md).
                let mut rest = PixelAutomata::new(byte, old)
                    .with_step(step)
                    .reconstruct_for_mode_switch(new_mode, self.ga_type);
                let pen = rest.generate_pen(false);
                self.shown_ring.set(age, Shown::Pen(pen));
                resumed = Some((step as usize + 1, byte, rest));
                continue;
            }
            if old == new_mode {
                continue;
            }
            let pen = PixelAutomata::new(byte, new_mode)
                .with_step(step)
                .generate_pen(false);
            self.shown_ring.set(age, Shown::Pen(pen));
        }
    }

    /// Takes the video mode the Gate Array will switch to: the RMR mode as it
    /// stands now, the writes of this very tick not being seen yet. It is the
    /// end of the HSYNC-GA period (see [`MODE_LATCH_CAP_TICKS`]); the switch
    /// itself happens one pixel later, in the middle of a byte (ACCC 9.3.4).
    ///
    /// Calibrated against AMSpiriT (validated on real hardware) with Shaker's
    /// AE test (mode 2->0, R3=14: `OUT`s landing up to 6 usec after the HSYNC
    /// start count), and consistent with HBL's multi-mode rupture, whose
    /// `OUT mode2` lands right at the end of an R3=2 HSYNC and must not replace
    /// the mode0 written long before.
    fn latch_mode(&mut self, lag: usize) {
        let new_mode = self.mode_history.get(lag);
        self.mode_latched = true;
        self.pending_at_hsync_end = false;
        if new_mode != self.current_mode {
            self.pending_mode = Some(new_mode);
            self.pending_mode_wait = MODE_SWITCH_DELAY_TICKS;
        }
    }

    /// ACCC 27.6.1: "an interrupt always starts 1 usec AFTER THE END OF THE
    /// HSYNC regardless of the CRTC" - R52 itself counts on the HSYNC end,
    /// only the INT line it raises comes up a microsecond later.
    ///
    /// The delay runs from the tick the pin fell, some ticks ago: the line is counted here,
    /// when the re-timed HSYNC ends (see [`INTERRUPT_AFTER_HSYNC_TICKS`]).
    fn schedule_interrupt(&mut self) {
        let with_line = if self.hsync_ends_with_line { 16 } else { 0 };
        let left = (INTERRUPT_AFTER_HSYNC_TICKS + with_line)
            .saturating_sub(u32::from(self.hsync_fell_ticks));
        self.interrupt_delay = Some(left.max(1));
    }

    /// The CRTC HSYNC as the GA takes it in (a few pixels late, see
    /// [`HSYNC_SAMPLE_CLOCK`]): what blanks the display.
    pub fn hsync_ga(&self) -> bool {
        self.hsync_ga
    }

    /// HSYNC falling edges seen so far (diagnostics).
    pub fn hsync_ends(&self) -> u64 {
        self.hsync_ends
    }

    /// get the active video mode
    pub fn active_video_mode(&self) -> VideoMode {
        self.current_mode
    }

    /// Force the active video mode (test purposes)
    pub fn force_active_video_mode(&mut self, mode: VideoMode) {
        self.current_mode = mode;
    }

    /// Get the video mode for the next line
    pub fn next_video_mode(&self) -> VideoMode {
        self.rmr.video_mode()
    }

    /// Return the RGB level
    pub fn rgb(&self) -> RgbLevels {
        match &self.schematic {
            Some(_) => match self.schematic_shown {
                Some(colour) => INKR(colour).ink().to_rgb_levels(),
                None => (0., 0., 0.).into(),
            },
            None => self.rgb,
        }
    }

    /// Return the sync info generated by GA
    pub fn sync(&self) -> Sync {
        match &self.schematic {
            Some(_) => {
                let h = self.schematic_monitor;
                Sync {
                    // (cut short by the HSYNC, see `SCHEMATIC_SYNC_TICKS`)
                    hsync: h >> SCHEMATIC_SYNC_TICKS & 1 != 0 && self.schematic_hsync & 2 != 0,
                    // (the ASICs gate it with their CRTC's VSYNC, see `fit_kind`)
                    vsync: self.schematic_vsync
                        && (!self.c_vsync_needs_crtc_vsync || self.get_pin(GateArrayPin::VSYNC)),
                }
            }
            None => self.sync,
        }
    }

    /// Fits (or removes) the 40010 of the schematic: see the `schematic` field.
    pub fn set_schematic(&mut self, on: bool) {
        self.schematic = on.then(|| Box::new(crate::ga40010::AnyGa::of_kind(self.kind)));
        self.schematic_cas_n = true;
        self.schematic_fetch = None;
        self.align_schematic();
    }

    /// The chip of another kind just fitted takes the registers of the one it replaces (the
    /// CRTC changed while the machine runs), as a snapshot loads them: the inks, the border,
    /// the selected pen, the mode, the ROM bits and the interrupt counter.
    fn carry_registers(&mut self, old: &crate::ga40010::AnyGa) {
        let Some(chip) = &mut self.schematic else {
            return;
        };
        for (pen, colour) in old.palette().into_iter().enumerate() {
            chip.load_register(pen as u8);
            chip.load_register(0x40 | colour);
        }
        chip.load_register(self.penr.0 & 0x1f);
        chip.load_register(0x80 | self.rmr.0 & 0x0f);
        let (lower, upper) = old.roms_paged();
        chip.load_roms_paged(Some(lower), Some(upper));
        chip.load_interrupt_count(*self.r52.deref());
    }

    /// TRANSITION: clocks the chip of the schematic until its sequencer is
    /// [`SCHEMATIC_PERIOD_AHEAD`] periods ahead of the older automaton's clock, when the chip
    /// is fitted and when the board is reset. The two then count the same 16 MHz and stay so;
    /// nothing reads the older automaton's clock while the chip is fitted (the Z80's clock, the
    /// CRTC's and the RAM's strobes are the chip's pins).
    ///
    /// On a reset this stands for [`RESET_CLOCK`], which is FITTED: the step of the sequencer
    /// on which the Z80 leaves its reset. A real 40010's sequencer has no reset.
    fn align_schematic(&mut self) {
        if let Some(chip) = &mut self.schematic {
            // (between two ticks: the chip has been clocked for the tick, the older automaton's
            // clock is moved at the start of the next)
            while chip.period() != (self.clock + SCHEMATIC_PERIOD_AHEAD + 1) % 16 {
                chip.clock();
            }
        }
    }

    /// One period of the 16 MHz clock with nothing else moving on the board (it waits for an
    /// edge of the Z80's clock after a reset): the older automaton's clock and, when fitted,
    /// the chip of the schematic with the pins it already has.
    pub fn clock_alone(&mut self) {
        self.manage_clocks();
        if let Some(chip) = &mut self.schematic {
            chip.clock();
            let (cclk, phi, ready) = (chip.cclk(), chip.phi(), chip.ready());
            self.set_pin(GateArrayPin::CCLK, cclk);
            self.set_pin(GateArrayPin::NCPU, phi);
            self.set_pin(GateArrayPin::READY, ready);
        }
    }

    /// The video RAM's strobe of the chip of the schematic on the last tick: `Some` when its
    /// /CAS fell for a video byte, with the bit 0 of the byte's address (CCLK).
    pub fn schematic_fetch(&self) -> Option<bool> {
        self.schematic_fetch
    }

    /// Where the sequencer stands at the start of a board tick (before `manage_clocks`): the
    /// period of the chip of the schematic, or the same count for the older automaton. The
    /// board times its answers to the Z80's bus cycles by it, as the real one does by the
    /// strobes the Gate Array makes on these periods (/CAS, /MWE, READY).
    pub fn period(&self) -> u8 {
        match &self.schematic {
            Some(chip) => chip.period(),
            None => (self.clock + SCHEMATIC_PERIOD_AHEAD + 1) % 16,
        }
    }

    pub fn schematic(&self) -> Option<&crate::ga40010::AnyGa> {
        self.schematic.as_deref()
    }

    /// One period of the schematic's chip, at the end of the board's tick: `cpu` holds the
    /// lines of the Z80 and of the CRTC as they are now (`d`: the Z80's data),
    /// `video` is the byte the video RAM presents. Its CCLK and INT then go on the pins.
    ///
    /// The chip's sequencer is kept [`SCHEMATIC_PERIOD_AHEAD`] periods ahead of this
    /// automaton's clock.
    pub fn clock_schematic(&mut self, mut cpu: crate::ga40010::Pins, video: u8) {
        let Some(mut chip) = self.schematic.take() else {
            return;
        };
        // (both count the same 16 MHz: see `align_schematic`)
        debug_assert_eq!(chip.period(), (self.clock + SCHEMATIC_PERIOD_AHEAD) % 16);
        if chip.e244_n() {
            cpu.d = video;
        }
        chip.pins(cpu);
        chip.clock();
        // the two clocks it makes: the CRTC's and the Z80's
        self.set_pin(GateArrayPin::CCLK, chip.cclk());
        self.set_pin(GateArrayPin::NCPU, chip.phi());
        // READY: the Z80's /WAIT
        self.set_pin(GateArrayPin::READY, chip.ready());
        // its /CAS falls for the video (the Z80 does not own the RAM address): the RAM puts a
        // byte out, at the address whose bit 0 is CCLK
        let cas_n = chip.cas_n();
        self.schematic_fetch =
            (self.schematic_cas_n && !cas_n && chip.cpu_n()).then(|| chip.cclk());
        self.schematic_cas_n = cas_n;
        // /INT falls once the interrupt counter has rippled, and rises at once
        self.schematic_int = self.schematic_int << 1 | u8::from(chip.int_n());
        let rippled = self.schematic_int >> INTERRUPT_RIPPLE_PERIODS & 1 != 0;
        self.set_pin(GateArrayPin::INTERRUPT, chip.int_n() || rippled);
        // the colours on the RGB pins (FITTED, see `SCHEMATIC_COLOUR_TICKS`)
        self.schematic_colours.rotate_right(1);
        self.schematic_colours[0] = Some(chip.loaded_colour());
        self.schematic_vblank = self.schematic_vblank << 1 | u32::from(chip.vertical_blanking());
        // (the HSYNC taken in once per cycle of the Z80's clock, on the step the older automaton
        // took it on: `manage_clocks` has already moved `clock` to the next step)
        let taken = if chip.period() % HSYNC_SAMPLE_PERIOD == SCHEMATIC_HSYNC_SAMPLE_PERIOD {
            cpu.hsync
        } else {
            self.schematic_hsync & 1 != 0
        };
        self.schematic_hsync = self.schematic_hsync << 1 | u32::from(taken);
        // (FITTED: the monitor's HSYNC a tick sooner, see `SCHEMATIC_EARLY_HSYNC`)
        let pins = self.schematic_pins;
        let restarted = cpu.hsync && pins & 0b011 == 0b010;
        let vsync_rose = cpu.vsync && pins & 0b100 == 0;
        self.schematic_pins =
            (pins << 1 & 0b010) | u8::from(cpu.hsync) | u8::from(cpu.vsync) << 2;
        if restarted || vsync_rose {
            self.schematic_early = SCHEMATIC_EARLY_HSYNC;
        }
        let monitor = chip.monitor_hsync();
        let was = self.schematic_monitor & 1 != 0;
        let mut history = self.schematic_monitor << 1 | u8::from(monitor);
        if self.schematic_early == SCHEMATIC_EARLY_HSYNC && monitor && !was {
            self.schematic_early = SCHEMATIC_EARLY_HSYNC_RUNS;
        }
        if self.schematic_early == SCHEMATIC_EARLY_HSYNC_RUNS {
            // (the level is written a tick deeper in the history)
            history = history & !2 | u8::from(monitor) << 1;
            if !monitor {
                self.schematic_early = 0;
            }
        }
        if restarted {
            // (FITTED: the monitor's HSYNC that was running ends a tick sooner)
            history &= !SCHEMATIC_RESTART_CUT;
        }
        self.schematic_monitor = history;
        // (FITTED: the monitor's VSYNC, a tick after the HSYNC so taken in has ended)
        if self.schematic_hsync >> 1 & 3 == 0b10 {
            self.schematic_vsync = chip.monitor_vsync();
        }
        // (FITTED: the ASICs show the HSYNC black later, by as many ticks as the older
        // automaton's lag does there, see `CRTC4_SYNC_BLACK_LAG_TICKS`; the vertical blanking,
        // as late as the colours on the 40010, too: the older automaton blacks both through
        // that lag)
        // (on the ASICs the vertical blanking's black is exactly as late as the HSYNC's: Shaker DT
        // on CRTC 4, its first line, a tick sooner otherwise)
        let asic_lag = self.sync_black_lag.saturating_sub(SYNC_BLACK_LAG_TICKS);
        let hsync_black = SCHEMATIC_HSYNC_BLACK_TICKS as usize + asic_lag;
        let vblank_black = if asic_lag == 0 {
            SCHEMATIC_COLOUR_TICKS
        } else {
            hsync_black
        };
        let black = self.schematic_hsync >> hsync_black & 1 != 0
            || self.schematic_vblank >> vblank_black & 1 != 0;
        self.schematic_shown = if black {
            None
        } else {
            self.schematic_colours[SCHEMATIC_COLOUR_TICKS]
        };
        self.schematic = Some(chip);
    }

    /// Whether the pixel pipeline needs a fresh byte fetched for it now.
    ///
    /// A character is always exactly 2 bytes of video memory, whatever the
    /// mode (Pierre Guerrier's CRTC compendium; ACCC §9.1's "2 pixels..8
    /// pixels" tables are all per *byte*, and a character is 2 bytes
    /// regardless), so this must fetch exactly twice every 16-tick
    /// character clock (see `manage_clocks`/`divide_clock`, which derive
    /// CCLK from this same `self.clock`) - once at its start and once
    /// halfway through. This used to ask the pixel automaton itself
    /// whether it had run out of steps (`pixel_automata.is_done()`): the
    /// automaton free-runs its own 8-steps-per-byte count with nothing
    /// tying it to the character clock, so *if* it ever got out of phase
    /// with it (there was no structural reason it couldn't), it would
    /// happily keep fetching/displaying on its own, wrong, schedule
    /// forever after - concretely, during the border the fetch address
    /// (VMA) keeps advancing a full character at a time exactly like
    /// during active display (ACCC §17.3), so by the time a border ends
    /// and a row's real first character begins, an out-of-phase automaton
    /// could still be mid-byte on an already-prefetched-ahead byte,
    /// showing that stale pen (which can be a wildly different value from
    /// some effect elsewhere on the same line) for the first pixels of the
    /// row instead of the correct one.
    ///
    /// Deriving the answer from `self.clock` directly instead - the same
    /// counter CCLK itself is derived from - makes that drift structurally
    /// impossible rather than something to detect and correct after the
    /// fact: whatever the automaton's own state, a fresh byte gets loaded
    /// right on the character clock's own two fetch points, every time.
    pub fn need_memory_byte(&self) -> bool {
        self.clock == 7 || self.clock == 15
    }

    /// Fast-forward `self.clock` to the fetch phase (see [`GateArray::
    /// need_memory_byte`]'s own doc), so the very next call fetches
    /// immediately.
    ///
    /// Only for tests that manually pose a `Crtc` mid-frame (e.g. `hcc`
    /// poked directly to some row's last character) without actually
    /// driving every tick since reset: a fresh `GateArray::default()`
    /// starts at `clock == 0`, 7 ticks short of its first fetch point,
    /// which real, continuously-running hardware (and this same emulator
    /// under normal use) is never actually in - the CRTC and GA reset
    /// together and stay in phase from tick 0. Without this, such a test
    /// sees `is_done()` genuinely true with nothing fetched yet on its very
    /// first tick, i.e. a `generate_pixel()` that hasn't got a byte to show
    /// regardless of border/display state - a gap in the test's own setup,
    /// not a real hardware condition.
    pub fn seed_clock_for_test(&mut self) {
        self.clock = 7;
    }

    /// Convert the CRTC exposed address into the byte address currently consumed by GA.
    ///
    /// The CRTC address and CCLK phase can both carry pair-position information depending
    /// on where in the cycle we sample. Normalize to the 2-byte pair first, then pick the
    /// byte from CCLK to avoid duplicating the same byte twice.
    pub fn video_fetch_address(&self, crtc_address: u16) -> u16 {
        let pair_base = crtc_address & !1;
        if !self.get_pin(GateArrayPin::CCLK) {
            pair_base
        } else {
            pair_base | 1
        }
    }

    /// Set the video memory byte that serves the the next 8 RGB signal generation
    pub fn set_memory_byte(&mut self, b: u8) {
        // assert!(self.pixel_automata.is_done()); may be false in tests
        self.pixel_automata = PixelAutomata::new(b, self.active_video_mode());
        self.byte_tick = 0;
    }

    pub fn set_ink(&mut self, pen: Pen, ink: Ink) {
        if self.palette_still >= PALETTE_SETTLED_TICKS {
            // the ring was not kept: it held the palette as it was
            self.palette_ring = History::new(self.palette);
        }
        self.palette_still = 0;
        self.palette[pen.value() as usize] = ink;
    }

    pub fn set_palette(&mut self, palette: [Ink; 17]) {
        self.palette = palette;
        self.palette_ring = History::new(palette);
        self.palette_still = PALETTE_SETTLED_TICKS;
    }

    pub fn set_video_mode(&mut self, mode: VideoMode) {
        self.rmr.set_video_mode(mode);
    }

    /// Properly setup the pins for the video signal
    /// However, the R G B pins are not ON/OFF but make the intensity.
    /// For this reason, we do not use the pin mechanism as for the other components.
    /// Instead RGB values are stored in 3 floats.
    /// There are 1024 mode 2 pixels per line and 312 lines per frame.
    /// Here, we do not care of where we are; it is up to the monitor to properly place these pixels at the right place thanks to other synchronization messages
    /// We assume that the automata is in a valid state
    #[cfg_attr(target_arch = "wasm32", inline(never))]
    fn generate_pixel(&mut self) {
        self.decoded_from.push(match self.pixel_automata {
            PixelAutomata::AvailablePixel(step, byte, mode) => Some((step, byte, mode)),
            PixelAutomata::NeedToReadMemory => None,
        });
        let mut starts = true;
        let mut sprite_at = None;
        let shown = if self.pixel_automata.is_done() {
            // the last pixel of a delayed (non MODE 2) byte still comes out
            let shown = if self.rgb_delayed {
                starts = self.start_previous;
                sprite_at = self.sprite_at_previous;
                self.shown_previous
            } else {
                Shown::Black
            };
            self.shown_previous = Shown::Black;
            self.sprite_at_previous = None;
            self.start_previous = true;
            self.rgb_delayed = false;
            shown
        } else {
            // Always advance the automaton, even while blanked by HSYNC/
            // VSYNC - real hardware's pixel serialiser keeps running
            // through the blanking period too (it's what lets a mode
            // switch land "mid-byte" at all: see ACCC §9.3.4.3 and
            // `PixelAutomata::reconstruct_for_mode_switch`, which reads
            // how many pixels of the current byte are `already_generated`
            // to know exactly where the switch landed). Only the
            // *displayed* output is blanked below - not consumption.
            let mode = self.pixel_automata.mode();
            let tick = self.byte_tick;
            let dispen_border = !self.get_pin(GateArrayPin::DISPEN);
            let mut raw = self.pixel_automata.generate_pen(false);
            let mut extended = false;
            if let Some(plus) = &mut self.plus {
                // the CPC+'s soft scroll: the screen pens come late, the border can widen
                raw = Pen::Pen(plus.scroll(raw.value()));
                extended = plus.extended_border(!dispen_border);
            }
            let border = dispen_border || extended;
            let computed = Shown::Pen(if border { Pen::Border } else { raw });
            if tick < DISPEN_LATCH_TICKS {
                self.byte_pens[tick] = (raw, dispen_border, extended);
            }
            if tick <= DISPEN_LATCH_TICKS {
                self.byte_shown[tick] = if mode == Some(VideoMode::Mode2) && self.plus.is_none() {
                    Some(tick)
                } else {
                    tick.checked_sub(1)
                };
            }
            self.byte_tick += 1;
            // the sprites, in front of the screen and behind the border, on the screen's
            // pixels: placed before the delay of the modes 0 and 1 below, so that a sprite
            // covers the pixel it is placed on (Eerie Forest's black sprites hide its scene
            // to the display's last pixel, which came out a tick late, uncovered, in the
            // border's first tick); chosen later, see SPRITE_DECISION_LAG_TICKS
            let computed_sprite_at = match &self.plus {
                Some(plus) if !border => Some(plus.sprite_position(tick)),
                _ => None,
            };
            // ACCC §9.3 (GA 40007/8/10): the pixels of MODE 2 are displayed one
            // pixel earlier than those of the other modes (the BORDER stops and
            // starts one pixel earlier too); the other modes are what we delay
            // a new pixel: another pixel of the byte (or another byte) than the tick before; the
            // border has no pixels
            let new_pixel = border
                || match self.decoded_from.get(0) {
                    // 8 dots a byte: 4 a pixel in mode 0 (and 3), 2 in mode 1, 1 in mode 2
                    Some((step, _, mode)) => {
                        let width = match mode {
                            VideoMode::Mode0 | VideoMode::Mode3 => 4,
                            VideoMode::Mode1 => 2,
                            VideoMode::Mode2 => 1,
                        };
                        (step as usize).is_multiple_of(width)
                    }
                    None => true,
                };
            // (the discrete Gate Array shows the pixels of mode 2 one pixel earlier than the other
            // modes: the ASIC does not: (re)Wired's lines in mode 2 have its bar where the others do)
            let early = mode == Some(VideoMode::Mode2) && self.plus.is_none();
            let pixel = if early {
                starts = new_pixel;
                sprite_at = computed_sprite_at;
                computed
            } else {
                starts = self.start_previous;
                sprite_at = self.sprite_at_previous;
                self.shown_previous
            };
            self.shown_previous = computed;
            self.sprite_at_previous = computed_sprite_at;
            self.start_previous = new_pixel;
            self.rgb_delayed = !early;
            pixel
        };
        // The HSYNC-GA's and the VSYNC's own black, on the output.
        self.sync_black_ring.push(self.hsync_ga || self.vsync_black);
        let sync_black = self.sync_black_ring.get(self.sync_black_lag);
        // The ink is looked up in the palette as it is now, a few ticks after the pen was known.
        self.shown_ring.push(shown);
        self.pixel_start_ring.push(starts);
        if let Some(plus) = &mut self.plus {
            self.sprite_at_ring.push(sprite_at);
            plus.pixel_tick();
            // a CPU access to the sprite RAM takes the ASIC's read of the sprite pixel it is
            // choosing (Roudoudou's stress test against ACE-DL: one tick either way is as good,
            // 5 earlier or later is not)
            if let Some(written) = plus.take_sprite_ram_accessed() {
                if let Some((x, y)) = self.sprite_at_ring.get(SPRITE_DECISION_LAG_TICKS) {
                    plus.sprite_read_lost(written, x, y);
                }
            }
            // the ASIC chooses the sprite now, with its registers as they are now, for a pixel
            // that is still a screen pixel
            if let (Some((x, y)), Shown::Pen(Pen::Pen(_))) = (
                self.sprite_at_ring.get(SPRITE_DECISION_LAG_TICKS),
                self.shown_ring.get(SPRITE_DECISION_LAG_TICKS),
            ) {
                let sprite = plus.sprite_pen_at(x, y);
                if sprite != 0 {
                    self.shown_ring
                        .set(SPRITE_DECISION_LAG_TICKS, Shown::Sprite(sprite));
                }
            }
        }
        if self.byte_tick == DISPEN_LATCH_TICKS + 1 {
            self.latch_byte_dispen();
        }
        // (a palette unchanged for as many ticks as the ring is long is the ring's every slot)
        let delayed = if self.palette_still >= PALETTE_SETTLED_TICKS {
            None
        } else {
            self.palette_ring.push(self.palette);
            self.palette_still += 1;
            Some(
                self.palette_ring
                    .get(self.ga_type.palette_write_delay_ticks()),
            )
        };
        self.rgb = match (self.shown_ring.get(self.lookup_lag), &self.plus) {
            _ if sync_black => (0., 0., 0.).into(),
            (Shown::Black, _) => (0., 0., 0.).into(),
            (Shown::Pen(pen), None) => match self.held {
                // a pixel keeps the colour of its first tick
                Some((held_pen, rgb))
                    if held_pen.value() == pen.value()
                        && !self.pixel_start_ring.get(self.lookup_lag) =>
                {
                    rgb
                }
                _ => match &delayed {
                    None => self.palette[pen.value() as usize],
                    Some(palette) => palette[pen.value() as usize],
                }
                .into(),
            },
            (Shown::Pen(pen), Some(plus)) => plus.rgb(pen.value() as usize),
            (Shown::Sprite(pen), Some(plus)) => plus.rgb(16 + pen as usize),
            (Shown::Sprite(_), None) => (0., 0., 0.).into(),
        };
        self.held = match (self.shown_ring.get(self.lookup_lag), &self.plus) {
            (Shown::Pen(pen), None) if !sync_black => Some((pen, self.rgb)),
            _ => None,
        };
    }

    /// The byte's first [`DISPEN_LATCH_TICKS`] pens follow DISPEN as it is now (they are still in
    /// the output pipeline): see the constant.
    fn latch_byte_dispen(&mut self) {
        let border = !self.get_pin(GateArrayPin::DISPEN);
        for tick in 0..=DISPEN_LATCH_TICKS {
            // (the pen of this very tick already follows DISPEN as it is now)
            let Some(source) = self.byte_shown[tick].filter(|&source| source < DISPEN_LATCH_TICKS)
            else {
                continue;
            };
            let (raw, was_border, extended) = self.byte_pens[source];
            let age = DISPEN_LATCH_TICKS - tick;
            if was_border != border && matches!(self.shown_ring.get(age), Shown::Pen(_)) {
                self.shown_ring.set(
                    age,
                    Shown::Pen(if border || extended { Pen::Border } else { raw }),
                );
            }
        }
    }

    /// Generate the synchronization data for the CTM
    /// TODO understand/find how it is really done
    fn generate_sync(&mut self) {
        let hsync = match self.hsync_counter {
            HSyncCounter::NoHsync => false,
            // from 2 nops during 4 nops, counted from where an HSYNC of the fastest CRTC rises
            // (a tick before the CRTC 0's, see `monitor_hsync_advance`)
            HSyncCounter::HSync(n) => (33..97).contains(&(n + self.monitor_hsync_advance)),
        };

        self.sync = Sync {
            vsync: self.c_vsync
                && (!self.c_vsync_needs_crtc_vsync || self.get_pin(GateArrayPin::VSYNC)),
            hsync,
        }
    }

    /// When the hsync ends, the GA update video mode and manage the interruption counter.
    /// it also manage a counter for the interuptions and generate one when it reaches 52
    /// TODO check who disable the interrupt (GA or z80?)
    fn manage_hsync_end(&mut self) {
        self.hsync_ends += 1;
        let width = match self.hsync_counter {
            HSyncCounter::HSync(n) => n as u64 + 1,
            HSyncCounter::NoHsync => 0,
        };
        self.hsync_counter = HSyncCounter::NoHsync;

        if std::mem::take(&mut self.v26_ignores_next_end) {
            // an HSYNC the CRTC ended before its VSYNC rose (see the flag)
        } else if let Some(count) = self.v26 {
            let count = count + 1;
            match count {
                2 => self.c_vsync = true,
                6 => self.c_vsync = false,
                _ => {}
            }
            if count >= 26 {
                self.vsync_black = false;
                self.v26 = None;
            } else {
                self.v26 = Some(count);
            }
        }

        // the mode is normally taken when the HSYNC-GA period ends: here only
        // if the 6 usec cap was not reached first (see `latch_mode`)
        if !self.mode_latched && width >= MODE_UPDATE_MIN_HSYNC_TICKS {
            self.latch_mode(MODE_WRITE_DELAY_TICKS);
            self.pending_at_hsync_end = true;
        }
        self.mode_latched = false;
        self.r52.inc();
        // ACCC §27.3.2: while a VSYNC sync is pending (2 HSYNC ends after its
        // start) the 52 count is not looked at; the sync then resets R52 and
        // requests an interrupt if bit 5 was set (Shaker BR/B, CPCSyntaxError's
        // order of events seen on Checkmate).
        let pending = match self.vsync_counter {
            VSyncCounter::VSync(ref mut count) if *count < self.vsync_sync_hsyncs => {
                if self.vsync_ignores_next_end {
                    self.vsync_ignores_next_end = false;
                } else {
                    *count += 1;
                }
                Some(*count >= self.vsync_sync_hsyncs)
            }
            _ => None,
        };
        match pending {
            Some(true) => {
                let interrupt = self.r52.bit(5);
                self.r52.reset();
                if interrupt && self.r52_interrupts() {
                    self.schedule_interrupt();
                }
            }
            Some(false) => {}
            None => {
                if *self.r52.deref() >= 52 {
                    self.r52.reset();
                    if self.r52_interrupts() {
                        self.schedule_interrupt();
                    }
                }
            }
        }
    }

    /// The R52 counter raises interrupts: not on a CPC+ whose programmable raster interrupt
    /// replaces them ("Extra CPC Plus Hardware Information").
    fn r52_interrupts(&self) -> bool {
        self.plus.as_ref().is_none_or(|plus| !plus.pri_active)
    }

    /// The CPC+'s programmable raster interrupt: the INT line as R52's, whose bit 5 it resets
    /// ("Extra CPC Plus Hardware Information": the next R52 interrupt is at least 32 lines away).
    pub(crate) fn raise_raster_interrupt(&mut self) {
        self.r52.bitand_assign(0b011111);
        self.request_interrupt();
        self.raster_interrupt = true;
    }

    /// PRI is set to a line on a CPC+: the R52 interrupts are cancelled, the one already
    /// requested and not acknowledged included ("Lorsqu'une interruption raster est mise, les
    /// interruptions GA sont annulées", Asic: interruptions raster et DMA). Eerie Forest (Logon
    /// System, 2017) keeps the interrupts disabled for 0.76 s with PRI at 0, then sets PRI to 1
    /// and enables them: it must get its first interrupt at line 1, not R52's at once.
    pub fn cancel_r52_interrupt(&mut self) {
        self.interrupt_delay = None;
        if !self.raster_interrupt {
            self.cancel_interrupt();
        }
    }

    fn request_interrupt(&mut self) {
        self.raster_interrupt = false;
        //      dbg!("GA request interrupt");
        self.interrupt_signal_counter = InterruptionSignal::Signal;
        self.set_pin(GateArrayPin::INTERRUPT, false); //activate when low
    }

    /// Cancel an already-*requested* interrupt that the CPU hasn't
    /// acknowledged yet - the manual-clear path (`RMR` bit 4, below in
    /// `write_register`) needs this in addition to resetting R52 itself.
    /// Cross-checked against the "chips" project's pin-level am40010.h
    /// (floooh/chips, `~/Perso/CPC/tiny8bit/chips/chips/am40010.h`,
    /// `_am40010_tick`'s `AM40010_CONFIG_IRQRESET` handling): real
    /// hardware's manual clear sets its `intr` flip-flop (our
    /// `interrupt_signal_counter`) false outright, not just the counter -
    /// otherwise an interrupt already in flight at the moment of a manual
    /// clear still reaches the CPU instead of being cancelled by it.
    fn cancel_interrupt(&mut self) {
        self.interrupt_signal_counter = InterruptionSignal::NoSignal;
        self.set_pin(GateArrayPin::INTERRUPT, true); //inactive when high
    }
    delegate! {
        // Delegate all methods EXCEPT video mode as it is bufferized
        to self.rmr {
            pub(crate) fn interrupt_counter(&self) -> bool;
        }

        to self.inkr {
            pub fn ink(&self) -> Ink;
        }

        to self.penr {
            pub fn pen(&self) -> Pen ;
            pub fn is_border(&self) -> bool ;
        }
    }
}

fn flag(on: bool) -> Flag {
    if on {
        Flag::Enable
    } else {
        Flag::Disable
    }
}

/// The Gate Array circuits a board can carry (see [`GateArray::fit_kind`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, serde::Serialize, serde::Deserialize)]
pub enum GateArrayKind {
    /// The 40007, 40008 or 40010 of a CPC.
    #[default]
    Discrete,
    /// The one inside the ASIC of a CPC+ (with the CRTC called 3).
    PlusAsic,
    /// The one inside the ASIC of a cost-down CPC (with the CRTC called 4).
    CostDownAsic,
}

/// Accessors
impl GateArray {
    /// Whether the upper ROM is paged in: the latch of the chip of the schematic when it is
    /// fitted (it takes a write on its own period), the older automaton's otherwise.
    pub fn upper_rom_pagging(&self) -> Flag {
        match &self.schematic {
            Some(chip) => flag(chip.roms_paged().1),
            None => self.rmr.upper_rom_pagging(),
        }
    }

    /// The same for the lower ROM.
    pub fn lower_rom_pagging(&self) -> Flag {
        match &self.schematic {
            Some(chip) => flag(chip.roms_paged().0),
            None => self.rmr.lower_rom_pagging(),
        }
    }

    pub fn force_upper_rom_pagging(&mut self, flag: Flag) {
        self.rmr.force_upper_rom_pagging(flag);
        if let Some(chip) = &mut self.schematic {
            chip.load_roms_paged(None, Some(flag.is_enabled()));
        }
    }

    pub fn force_lower_rom_pagging(&mut self, flag: Flag) {
        self.rmr.force_lower_rom_pagging(flag);
        if let Some(chip) = &mut self.schematic {
            chip.load_roms_paged(Some(flag.is_enabled()), None);
        }
    }

    /// The /ROMEN and /RAMRD pins of the chip of the schematic, when it is fitted.
    pub fn schematic_memory_pins(&self) -> Option<(bool, bool)> {
        self.schematic.as_ref().map(|chip| (chip.romen_n(), chip.ramrd_n()))
    }

    /// The RMR as last written (`0x80` | interrupt reset | ROM disables |
    /// mode).
    pub fn rmr(&self) -> u8 {
        self.rmr.0
    }

    /// The pen the next INKR write sets (16 = border).
    pub fn selected_pen(&self) -> u8 {
        self.pen().value()
    }

    pub fn current_mode(&self) -> VideoMode {
        self.current_mode
    }

    /// Which of the two classic Gate Array chip families is fitted - see
    /// [`GateArrayType`]'s own doc comment.
    pub fn gate_array_type(&self) -> GateArrayType {
        self.ga_type
    }

    /// Changes which of the two classic Gate Array chip families is
    /// fitted. See [`GateArrayType`]'s own doc comment for what this
    /// currently does (selects the configuration) and doesn't yet
    /// (change any actual pixel decode - the one documented behavioural
    /// difference needs a mid-byte mode-switch mechanism that doesn't
    /// exist yet).
    pub fn set_gate_array_type(&mut self, ga_type: GateArrayType) {
        self.ga_type = ga_type;
    }

    /// Become the CPC+'s ASIC (its palette, sprites, soft scroll, RMR2), or a Gate Array again.
    /// The tick of the cycle on which the Gate Array takes a register write: the CPC+'s, in its
    /// ASIC, takes it earlier (see [`PLUS_GA_WRITE_LATCH_CLOCK`]).
    fn latch_clock(&self) -> u8 {
        if self.plus.is_some() {
            PLUS_GA_WRITE_LATCH_CLOCK
        } else {
            GA_WRITE_LATCH_CLOCK
        }
    }

    pub fn set_plus(&mut self, plus: bool) {
        self.plus = plus.then(Default::default);
        self.lookup_lag = if plus {
            PALETTE_LOOKUP_LAG_TICKS - PLUS_PIXELS_SOONER_TICKS
        } else {
            PALETTE_LOOKUP_LAG_TICKS
        };
    }

    pub fn plus(&self) -> Option<&crate::asic::AsicVideo> {
        self.plus.as_deref()
    }

    pub fn plus_mut(&mut self) -> Option<&mut crate::asic::AsicVideo> {
        self.plus.as_deref_mut()
    }

    /// Which Gate Array this is: the board fits one with the machine it builds, as it fits a
    /// CRTC. Nothing here is told about the chips around: the 40010 and the two ASICs are three
    /// different circuits, with their own delays between the sync and its black, their own
    /// latest tick for the video mode in an HSYNC, and their own gating of the C-VSYNC (the
    /// ASICs hold the CRTC too, and gate it with the CRTC's VSYNC inside the chip).
    pub fn fit_kind(&mut self, kind: GateArrayKind) {
        let (lag, cap, gated) = match kind {
            GateArrayKind::Discrete => (SYNC_BLACK_LAG_TICKS, MODE_LATCH_CAP_TICKS, false),
            GateArrayKind::PlusAsic => (CRTC3_SYNC_BLACK_LAG_TICKS, ASIC_MODE_LATCH_CAP_TICKS, true),
            GateArrayKind::CostDownAsic => {
                (CRTC4_SYNC_BLACK_LAG_TICKS, ASIC_MODE_LATCH_CAP_TICKS, true)
            }
        };
        self.sync_black_lag = lag.min(CRTC4_SYNC_BLACK_LAG_TICKS);
        if self.kind != kind {
            self.kind = kind;
            if let Some(old) = self.schematic.take() {
                self.set_schematic(true);
                self.carry_registers(&old);
            }
        }
        self.mode_latch_cap = cap;
        self.c_vsync_needs_crtc_vsync = gated;
    }

    pub fn r52(&self) -> u8 {
        *self.r52.deref()
    }

    /// Restore the interrupt counter (a snapshot's).
    pub fn set_r52(&mut self, value: u8) {
        self.r52 = Bit8Max6::from(value & 0x3f);
        if let Some(chip) = &mut self.schematic {
            chip.load_interrupt_count(value);
        }
    }

    /// The ASICs only (CRTC 3 and 4), where the CRTC and the Gate Array are one chip, so this
    /// is not a wire between two chips: an HSYNC that ends now ends, for the interrupt, with
    /// its line, a microsecond later (see `CrtcChip::hsync_ends_with_line`).
    pub fn set_hsync_ends_with_line(&mut self, with_line: bool) {
        self.hsync_ends_with_line = with_line;
    }

    /// The VSYNC pin rises: what the HSYNC pin's level (`pin_active`) changes for the lines
    /// and the monitor HSYNCs counted from here.
    fn vsync_meets_hsync(&mut self, pin_active: bool, hsync_ga: bool) {
        self.v26_ignores_next_end = self.plus.is_none() && !pin_active && hsync_ga;
        self.vsync_sync_hsyncs = if pin_active && self.r52.deref() > &50 {
            1
        } else {
            2
        };
        self.vsync_ignores_next_end = !pin_active && hsync_ga;
    }

    fn handle_cpu_acknowledge_of_interruption(&mut self) {
        //       dbg!("CPU acknowledge interruption");
        self.r52.bitand_assign(0b011111);
    }
}
impl Chip for GateArray {
    type PinType = GateArrayPin;

    fn must_execute_tick(&self) -> bool {
        // M1 low together with IORQ is an interrupt acknowledge, not an I/O
        // cycle: the address bus then spells the PC, which decodes to the
        // GA's port whenever PC is in 0x4000-0x7FFF, and the data bus
        // floating must never be taken for a register write (it used to
        // randomly switch ROMs/modes/RAM config at every interrupt).
        !self.get_pin(GateArrayPin::A15)
            && self.get_pin(GateArrayPin::A14)
            && !self.get_pin(GateArrayPin::Neg_IORQ)
            && self.get_pin(GateArrayPin::Neg_M1)
    }

    /// Change the screen mode when hsync is set
    #[cfg_attr(target_arch = "wasm32", inline(never))]
    fn pre_tick(&mut self) {
        self.abs_tick += 1;
        if self.get_pin(GateArrayPin::Neg_IORQ) {
            self.write_seen = false;
        }
        self.mode_history.push(self.rmr.video_mode());
        let hsync_pin = self.get_pin(GateArrayPin::HSYNC);
        // The pin fell: the interrupt this end may make is timed from here (see
        // `INTERRUPT_AFTER_HSYNC_TICKS`).
        self.hsync_fell_ticks = if !hsync_pin && self.hsync_in.get(0) {
            0
        } else {
            self.hsync_fell_ticks.saturating_add(1)
        };

        // A low of a single tick on the HSYNC pin, between two highs: CRTC 1 ended an HSYNC and
        // started another on the same character (ACCC 15.3.4: "an invisible end of HSYNC, then
        // immediately reactivate the signal for the GATE ARRAY. The latter then reset to 0 its
        // internal character counter and sends a second HSYNC monitor").
        //
        // The Gate Array is not told about it: it reads it on its pin, from the levels of the
        // last two ticks (`hsync_in`). Such a short low does not go further in: nothing
        // downstream sees an end of HSYNC (no line counted, no mode latched, the display stays
        // black). Only the HSYNC counter starts again, from the tick the pin is high again,
        // which gives the second monitor HSYNC and cuts the first one there.
        //
        // Any other low of one tick would be read the same way: the Gate Array cannot tell why
        // the pin moved.
        let restarted = hsync_pin && !self.hsync_in.get(0) && self.hsync_in.get(1);
        self.hsync_in.push(hsync_pin);

        // The HSYNC is taken in from the pin on one step in four of the Gate Array's clock (see
        // `HSYNC_SAMPLE_CLOCK`), and everything below but the interrupt's timing works from
        // that. (The short low above falls between two of these steps: it is not seen here.)
        let taken = self.clock % HSYNC_SAMPLE_PERIOD == HSYNC_SAMPLE_CLOCK % HSYNC_SAMPLE_PERIOD;
        self.hsync_ga_prev = self.hsync_ga;
        if taken {
            self.hsync_ga = hsync_pin;
        } else if restarted {
            self.hsync_ga = true;
        }

        // The VSYNC pin rose: what the HSYNC was doing then. A CRTC moves its VS pin with its
        // character clock and its HS pin up to two ticks later, so the two are compared once
        // the HSYNC of that character has been taken in: the HSYNC before, and the HSYNC now.
        // (A chained HSYNC's short low, if it fell with the VSYNC, is not seen: the HSYNC
        // counts as running.)
        if self.vsync_rose && taken {
            self.vsync_rose = false;
            self.vsync_meets_hsync(self.hsync_ga, self.hsync_ga_prev);
        }
        if self.is_upfront(GateArrayPin::VSYNC) {
            //vsync occured
            self.vsync_rose = true;
            self.vsync_counter = VSyncCounter::VSync(0);
            self.v26 = Some(0);
            self.vsync_black = true;
        }

        // The HSYNC rises. The CRTC raises it with its character clock, which the Gate Array
        // makes itself (CCLK): the Gate Array then always takes it in on the same step of its
        // 16-tick clock, `HSYNC_TAKEN_CLOCK` (a motherboard test checks it against the real
        // wiring). An R2.JIT HSYNC (R2 written while C0=R2, ACCC 14.7.1) rises part-way through
        // the character instead, so it is taken in on a later step.
        //
        // ACCC 14.7.1: "The delayed display of the HSYNC black zone does not change the
        // synchronization of the monitor". The black follows the HSYNC, so it starts late. The
        // monitor's HSYNC is counted in characters: it is placed as if the HSYNC had come with
        // the character clock, that is `monitor_hsync_advance` ticks sooner (one more than the
        // HSYNC is late: the monitor's HSYNC is placed from the step before
        // `HSYNC_TAKEN_CLOCK`). The Gate Array gets this number from its own clock: nobody
        // tells it that the HSYNC is late, nor which CRTC it is wired to.
        if self.hsync_ga && !self.hsync_ga_prev {
            self.monitor_hsync_advance =
                usize::from((self.clock + 16 + 1 - HSYNC_TAKEN_CLOCK) % 16);
        }
        if restarted {
            // (counted from this tick, where the pin is high again)
            self.monitor_hsync_advance =
                usize::from((self.clock + 16 - HSYNC_RISE_CLOCK) % 16);
        }

        if let Some(left) = self.interrupt_delay {
            if left <= 1 {
                self.interrupt_delay = None;
                self.request_interrupt();
            } else {
                self.interrupt_delay = Some(left - 1);
            }
        }

        // a mode decided at the previous HSYNC end changes one pixel after
        // the display came back (the first pixel is still in the old mode)
        if self.pending_mode.is_some() && self.pending_mode_wait > 0 {
            self.pending_mode_wait -= 1;
        } else if let Some(new_mode) = self.pending_mode.take() {
            self.apply_video_mode(new_mode);
        }

        if self.is_upfront(GateArrayPin::VSYNC) {
            self.hsync_counter = HSyncCounter::HSync(0);
        } else if self.hsync_ga_prev && !self.hsync_ga {
            self.manage_hsync_end();
        } else if restarted && self.hsync_ga {
            self.hsync_counter = HSyncCounter::HSync(0);
        } else if self.hsync_ga {
            self.hsync_counter.inc();
        }
        if self.hsync_ga && !self.mode_latched {
            if let HSyncCounter::HSync(n) = self.hsync_counter {
                if n as u64 + 1 >= self.mode_latch_cap {
                    self.latch_mode(0);
                }
            }
        }

        // XXX play with the modulo to handle the appropriate timing
        let acknowledge =
            !self.get_pin(GateArrayPin::Neg_M1) && !self.get_pin(GateArrayPin::Neg_IORQ);
        // the Z80 holds /M1 and /IORQ through its wait states: the Gate Array takes the cycle
        // in on one step of its sequencer
        self.ack_taken = acknowledge && (self.ack_taken || self.clock == ACK_TAKEN_CLOCK);
        if self.ack_taken {
            // the request is held until the CPU answers it
            self.interrupt_signal_counter = InterruptionSignal::NoSignal;
            self.set_pin(GateArrayPin::INTERRUPT, true);
            if !self.ack_armed && self.clock.is_multiple_of(4) {
                self.ack_armed = true;
                self.ack_countdown = Some(ACK_IORQ_TICKS);
            }
        } else {
            self.ack_armed = false;
        }
        if let Some(left) = self.ack_countdown {
            if left <= 1 {
                self.ack_countdown = None;
                self.handle_cpu_acknowledge_of_interruption();
            } else {
                self.ack_countdown = Some(left - 1);
            }
        }

        if self.video {
            self.generate_pixel();
        }
        self.generate_sync();
    }

    /// React to the port addressing of the CPU
    fn execute_tick(&mut self) {
        if !self.get_pin(GateArrayPin::Neg_RD) {
            // the CPC+: an IN writes, the value the ASIC reads (see `AsicVideo::bus_value`)
            if let Some(value) = self.plus.as_ref().map(|plus| plus.bus_value) {
                if !self.write_seen && self.clock == self.latch_clock() {
                    self.write_seen = true;
                    self.write_register(value);
                }
            }
            // The real gate array has no data-output driver at all on a
            // read - it's write-only from the CPU's perspective, so a read
            // that decodes to it (partial address decoding makes this a
            // routine occurrence, not a software bug: real firmware/games
            // do it constantly, e.g. reading the FDC or PPI status while
            // the GA's own incomplete decoding also matches) leaves the
            // bus floating. Nothing to do here - there used to be an
            // eprintln!() on this branch, printed on every such tick (often
            // hundreds of thousands of times a second for real software),
            // which was pure debug noise and, worse, slowed emulation down
            // by roughly an order of magnitude (stderr I/O in a hot path).
        } else {
            // out expected: latched on the GA's own tick, once per bus cycle
            if !self.write_seen && self.clock == self.latch_clock() {
                self.write_seen = true;
                self.write_register(self.get_data_from_pins());
            }
        }
    }

    fn pins_buffer_mut(&mut self) -> &mut PinsBuffer {
        &mut self.pins
    }
    fn pins_buffer(&self) -> &PinsBuffer {
        &self.pins
    }

    fn reset(&mut self) {
        self.clock = RESET_CLOCK;
        self.align_schematic();
        self.on(GateArrayPin::INTERRUPT);
        if let Some(plus) = &mut self.plus {
            plus.reset();
        }
    }
}

impl GateArray {
    /// A register as a snapshot or a debugger sets it, by no pin: the byte an `OUT` to the
    /// chip's port would have written. A `.SNA`'s recorded bytes are replayed so, rather than
    /// the pen, palette and mode rebuilt by hand. The Gate Array of the schematic, if fitted,
    /// takes it too.
    pub fn load_register(&mut self, command: u8) {
        self.write_register(command);
        if let Some(chip) = &mut self.schematic {
            chip.load_register(command);
        }
    }

    /// An ink changed by the debugger: see [`Self::load_register`].
    pub fn load_ink(&mut self, pen: Pen, ink: Ink) {
        let selected = self.penr.0;
        self.load_register(pen.value());
        self.load_register(0x40 | ink.hardware_number());
        self.load_register(selected & 0x1f);
    }

    /// The mode changed by the debugger: see [`Self::load_register`].
    pub fn load_video_mode(&mut self, mode: VideoMode) {
        self.set_video_mode(mode);
        if let Some(chip) = &mut self.schematic {
            chip.load_register(0x80 | self.rmr.0 & 0x0f);
        }
    }

    /// What an `OUT` to the chip's port does to its registers, for [`Self::load_register`]
    /// and the automaton's own port (see [`Chip::execute_tick`]): dispatches on the top bits
    /// to PENR/INKR/RMR.
    fn write_register(&mut self, command: u8) {
        if PENR::is_addressed(command) {
            self.penr = PENR(command);
        } else if INKR::is_addressed(command) {
            self.inkr = INKR(command);
            self.set_ink(self.pen(), self.ink());
            if let Some(plus) = &mut self.plus {
                plus.set_ink(self.penr.pen().value(), command & 0x1f);
            }
        } else if let Some(plus) = self
            .plus
            .as_mut()
            .filter(|plus| plus.unlocked && command & 0xe0 == 0xa0)
        {
            // the CPC+'s RMR2, there once the lock is open (Arnold V 2.8)
            plus.rmr2 = command & 0x1f;
        } else if RMR::is_addressed(command) {
            self.rmr = RMR(command);
            if self.interrupt_counter() {
                self.r52.reset();
                self.cancel_interrupt();
            }
        }
    }
}

#[cfg(test)]
mod test {
    use super::*;

    #[test]
    fn a_pixel_decoded_again_in_the_new_mode_keeps_its_byte_and_place() {
        let old = PixelAutomata::new(0b1011_0100, VideoMode::Mode1).with_step(PixelOrder::Pixel3);
        let new = PixelAutomata::new(0b1011_0100, VideoMode::Mode0).with_step(PixelOrder::Pixel3);
        assert_eq!(old.mode(), Some(VideoMode::Mode1));
        assert_eq!(new.mode(), Some(VideoMode::Mode0));
        assert!(matches!(
            new,
            PixelAutomata::AvailablePixel(PixelOrder::Pixel3, 0b1011_0100, VideoMode::Mode0)
        ));
    }

    #[test]
    fn the_chip_of_another_kind_keeps_the_registers() {
        let mut ga = GateArray::default();
        ga.set_schematic(true);
        ga.load_register(0x03);
        ga.load_register(0x40 | 0x0a);
        ga.load_register(0x10);
        ga.load_register(0x40 | 0x14);
        ga.load_register(0x80 | 0x04 | 0x02);
        ga.set_r52(17);
        let before = ga.schematic().unwrap().clone();
        ga.fit_kind(GateArrayKind::CostDownAsic);
        let chip = ga.schematic().unwrap();
        assert!(matches!(chip, crate::ga40010::AnyGa::CostDownAsic(_)));
        assert_eq!(chip.palette(), before.palette());
        assert_eq!(chip.palette()[3], 0x0a);
        assert_eq!(chip.palette()[16], 0x14);
        assert_eq!(chip.shown_mode(), 2);
        assert_eq!(chip.roms_paged(), before.roms_paged());
        assert_eq!(chip.period(), before.period());
    }

    /*
    #[test]
    fn test_clock() {

        let mut ga = GateArray::default();

        for i in 0..16 {
            println!(
                "{} {} {}",
                ga.clock,
                ga.get_pin(GateArrayPin::CCLK),
                ga.get_pin(GateArrayPin::NCPU)
            );

            if i == 0 {
                assert_eq!(ga.get_pin(GateArrayPin::CCLK), false);
                assert_eq!(ga.need_memory_byte(), true);
            }

            if i < 8 {
                assert_eq!(ga.get_pin(GateArrayPin::CCLK), false);
            }
            if i == 8 {
                assert_eq!(ga.get_pin(GateArrayPin::CCLK), true);
            }

            ga.manage_clocks();
        }
    }*/

    /// Cross-checks [`PixelAutomata::reconstruct_for_mode_switch`]'s
    /// virtual-byte construction against the ACCC §9.3.4.3.1 MODE 2 -> MODE
    /// 0 worked tables, independently for both GA types (the two tables
    /// give genuinely different bit references, not just a 0-vs-1 swap, so
    /// this isn't just testing the padding constant).
    fn mode2_automaton_at(consumed: u8, byte: u8) -> PixelAutomata {
        let step = match consumed {
            0 => PixelOrder::Pixel1,
            1 => PixelOrder::Pixel2,
            2 => PixelOrder::Pixel3,
            3 => PixelOrder::Pixel4,
            4 => PixelOrder::Pixel5,
            5 => PixelOrder::Pixel6,
            6 => PixelOrder::Pixel7,
            7 => PixelOrder::Pixel8,
            _ => unreachable!(),
        };
        PixelAutomata::AvailablePixel(step, byte, VideoMode::Mode2)
    }

    #[test]
    fn mode2_to_mode0_reconstruction_matches_accc_ga40010_table() {
        // ACCC: GA40010's bit counter reaches 5 by the time a MODE 2 byte's
        // display resumes; missed bits (the top 5) are padded with 0, and
        // the new colour number is (A3,A2,A1,A0) = (0, b0, 0, b2).
        let byte = 0b0000_0101u8; // b2=1, b1=0, b0=1
        let automaton = mode2_automaton_at(4, byte);
        let reconstructed =
            automaton.reconstruct_for_mode_switch(VideoMode::Mode0, GateArrayType::Ga40010);
        // virtual byte: bits[7,6,5] = [b2,b1,b0] = [1,0,1], bits[4..0] = 0
        assert_eq!(reconstructed.byte(), Some(0b1010_0000));
        assert_eq!(reconstructed.step(), Some(&PixelOrder::Pixel1));
        assert_eq!(reconstructed.mode(), Some(VideoMode::Mode0));
    }

    #[test]
    fn mode2_to_mode0_reconstruction_matches_accc_ga4000708_table() {
        // GA40007/8 recognise the boundary 1 Pixel-M2 earlier (bit counter
        // at 4, not 5): one more real bit (b3) is available, missed bits
        // (the top 4) are padded with 1 instead of 0.
        let byte = 0b0000_1101u8; // b3=1, b2=1, b1=0, b0=1
        let automaton = mode2_automaton_at(4, byte);
        let reconstructed =
            automaton.reconstruct_for_mode_switch(VideoMode::Mode0, GateArrayType::Ga40007_8);
        // virtual byte: bits[7,6,5,4] = [b3,b2,b1,b0] = [1,1,0,1], bits[3..0] = 1111
        assert_eq!(reconstructed.byte(), Some(0b1101_1111));
        assert_eq!(reconstructed.step(), Some(&PixelOrder::Pixel1));
    }

    /// ACCC 9.3.4.3.3: MODE 1 -> 0/2/3 with the display back on the 4th
    /// pixel-M2 (4 already produced). Byte b7..b0 = 1011_0110.
    #[test]
    fn mode1_to_other_modes_matches_accc_table() {
        let byte = 0b1011_0110u8; // b5=1 b4=1 b3=0 b2=1 b1=1 b0=0
        let at = || PixelAutomata::AvailablePixel(PixelOrder::Pixel5, byte, VideoMode::Mode1);
        // MODE 0: colour (pad, b3, b1, b5) = (0,0,1,1) on a 40010, (1,0,1,1) on a 40007/8
        for (ga, pad) in [
            (GateArrayType::Ga40010, 0u8),
            (GateArrayType::Ga40007_8, 1u8),
        ] {
            let r = at().reconstruct_for_mode_switch(VideoMode::Mode0, ga);
            let v = r.byte().unwrap();
            let pen = BYTE_TO_MODE0_PENS[v as usize].1.value();
            assert_eq!(pen, (pad << 3) | (1 << 1) | 1, "mode 0, pad {pad}");
            assert_eq!(r.step(), Some(&PixelOrder::Pixel5));
        }
        // MODE 3: colour (b1, b5) = (1, 1)
        let r = at().reconstruct_for_mode_switch(VideoMode::Mode3, GateArrayType::Ga40010);
        assert_eq!(
            BYTE_TO_MODE0_PENS[r.byte().unwrap() as usize].1.value() & 3,
            0b11
        );
        // MODE 2: pixels b5, b4, b3 then the continuation (b2) on slots 5..8
        let r = at().reconstruct_for_mode_switch(VideoMode::Mode2, GateArrayType::Ga40010);
        let pens = BYTE_TO_MODE2_PENS[r.byte().unwrap() as usize];
        assert_eq!(
            [
                pens.4.value(),
                pens.5.value(),
                pens.6.value(),
                pens.7.value()
            ],
            [1, 1, 0, 1]
        );
        // MODE 1 -> MODE 1 never gets here with a change; the byte stays real
        let r = at().reconstruct_for_mode_switch(VideoMode::Mode1, GateArrayType::Ga40010);
        assert_eq!(r.byte(), Some(byte));
    }

    #[test]
    fn mode2_to_mode2_never_reconstructs_since_new_mode_equals_old_mode() {
        // Staying in MODE 2 is the trivial diagonal case: the ACCC's own
        // tables show no missing bits and no GA-type split there (the
        // caller in `manage_hsync_end` never invokes reconstruction at all
        // when the mode doesn't actually change - this test documents that
        // the function itself is also a safe no-op if it somehow were).
        let byte = 0b1011_0110u8;
        let automaton = mode2_automaton_at(4, byte);
        let reconstructed =
            automaton.reconstruct_for_mode_switch(VideoMode::Mode2, GateArrayType::Ga40010);
        assert_eq!(reconstructed.byte(), Some(byte));
    }

    #[test]
    fn mode0_and_mode3_sources_never_get_ga_dependent_padding() {
        // Confirmed from the ACCC's own tables: MODE 0 and MODE 3 as the
        // *old* mode show zero missing bits in every destination mode, for
        // both chip families - so reconstruction must be a pure pass-
        // through of the real byte regardless of GA type.
        let byte = 0b1010_1100u8;
        for old_mode in [VideoMode::Mode0, VideoMode::Mode3] {
            // Pixel5 matches the ACCC's own stated resumption point for
            // MODE 0/3 sources ("4th Pixel-M2 of the 5th byte", i.e. 4
            // pixels already generated) - unlike MODE 2, these old modes'
            // own bit-to-pixel grouping is preserved (not reset to Pixel1)
            // because there's nothing to reconstruct: the position itself
            // is what picks the correct still-real "second half" of the
            // byte (e.g. `get_mode0_pen`'s Pixel5-8 branch).
            let automaton = PixelAutomata::AvailablePixel(PixelOrder::Pixel5, byte, old_mode);
            for ga_type in [GateArrayType::Ga40010, GateArrayType::Ga40007_8] {
                let reconstructed =
                    automaton.reconstruct_for_mode_switch(VideoMode::Mode1, ga_type);
                assert_eq!(reconstructed.byte(), Some(byte));
                assert_eq!(reconstructed.step(), Some(&PixelOrder::Pixel5));
            }
        }
    }

    #[test]
    fn run_ga() {
        let mut ga = GateArray::default();
        ga.set_memory_byte(0x0);
        ga.reset();

        ga.tick();
        ga.tick();
    }

    /// ACCC 9.3.4.3.3, HBL's panel: MODE 1 left for MODE 0 at the end of an HSYNC. The pixels
    /// on their way out are decoded again in MODE 0, but for the second half of the first byte
    /// on the way: its colour is made of what MODE 1 left of the byte (0, b3, b1, b5 on a
    /// 40010), not MODE 0's second pixel (b0, b4, b2, b6).
    #[test]
    fn the_half_byte_after_an_hsync_that_leaves_mode_1_is_made_of_its_leftover_bits() {
        let steps = [
            PixelOrder::Pixel1,
            PixelOrder::Pixel2,
            PixelOrder::Pixel3,
            PixelOrder::Pixel4,
            PixelOrder::Pixel5,
            PixelOrder::Pixel6,
            PixelOrder::Pixel7,
            PixelOrder::Pixel8,
        ];
        let pen_of = |shown: Shown| match shown {
            Shown::Pen(Pen::Pen(n)) => n,
            other => panic!("{other:?}"),
        };
        // 0x44: MODE 0 reads pens 0 and 3; its leftover bits are all 0. 0x8c: pens 3 and 2.
        let mut ga = GateArray::default();
        ga.current_mode = VideoMode::Mode1;
        for byte in [0x44u8, 0x8c] {
            for step in steps {
                // (a pixel goes to the output ring a tick after it is decoded)
                ga.decoded_from.push(Some((step, byte, VideoMode::Mode1)));
                ga.shown_ring.push(Shown::Pen(Pen::Pen(9)));
            }
        }
        ga.decoded_from.push(None);
        ga.shown_previous = Shown::Black;
        ga.pending_at_hsync_end = true;
        ga.apply_video_mode(VideoMode::Mode0);
        // oldest first: the two halves of each byte
        let out: Vec<u8> = (0..16).rev().map(|age| pen_of(ga.shown_ring.get(age))).collect();
        assert_eq!(out[..4], [0; 4], "MODE 0's first pixel of 0x44");
        assert_eq!(out[4..8], [0; 4], "the leftover bits, not pen 3");
        assert_eq!(out[8..12], [3; 4]);
        assert_eq!(out[12..], [2; 4]);

        // a mode taken elsewhere than at the end of an HSYNC: plain MODE 0
        let mut ga = GateArray::default();
        ga.current_mode = VideoMode::Mode1;
        for step in steps {
            ga.decoded_from.push(Some((step, 0x44, VideoMode::Mode1)));
            ga.shown_ring.push(Shown::Pen(Pen::Pen(9)));
        }
        ga.decoded_from.push(None);
        ga.shown_previous = Shown::Black;
        ga.apply_video_mode(VideoMode::Mode0);
        let out: Vec<u8> = (0..8).rev().map(|age| pen_of(ga.shown_ring.get(age))).collect();
        assert_eq!(out, [0, 0, 0, 0, 3, 3, 3, 3]);
    }

    /// One tick of the Gate Array with `hsync` on its HSYNC pin.
    fn tick_with_hsync(ga: &mut GateArray, hsync: bool) {
        ga.save_pins_state();
        ga.set_pin(GateArrayPin::HSYNC, hsync);
        ga.tick();
        ga.manage_clocks();
    }

    /// Ticks with `hsync` on the pin up to the tick before the one the Gate Array does on
    /// step `clock`.
    fn tick_to_clock(ga: &mut GateArray, clock: u8, hsync: bool) {
        while ga.clock != clock {
            tick_with_hsync(ga, hsync);
        }
    }

    /// ACCC 15.3.4: the HSYNC pin low for a single tick (CRTC 1's chained HSYNC) is not an end
    /// of HSYNC for the Gate Array (no line counted), and its HSYNC counter starts again.
    #[test]
    fn a_one_tick_low_on_hsync_restarts_the_count_without_ending_the_hsync() {
        let mut ga = GateArray::default();
        for _ in 0..40 {
            tick_with_hsync(&mut ga, true);
        }
        // (the low comes with the character clock, on step 0: between two steps on which the
        // HSYNC is taken in)
        tick_to_clock(&mut ga, HSYNC_RISE_CLOCK, true);
        let ends = ga.hsync_ends;
        assert!(matches!(ga.hsync_counter, HSyncCounter::HSync(n) if n > 30));
        tick_with_hsync(&mut ga, false);
        tick_with_hsync(&mut ga, true);
        assert!(
            matches!(ga.hsync_counter, HSyncCounter::HSync(0)),
            "counted again from the tick after the low"
        );
        for n in 1..=8 {
            tick_with_hsync(&mut ga, true);
            assert!(ga.hsync_ga(), "the low did not go through");
            assert!(matches!(ga.hsync_counter, HSyncCounter::HSync(m) if m == n));
        }
        assert_eq!(ga.hsync_ends, ends, "no end of HSYNC");

        // a low that is still there when the HSYNC is taken in is an end
        tick_to_clock(&mut ga, HSYNC_SAMPLE_CLOCK - 1, true);
        tick_with_hsync(&mut ga, false);
        tick_with_hsync(&mut ga, false);
        for _ in 0..4 {
            tick_with_hsync(&mut ga, true);
        }
        assert_eq!(ga.hsync_ends, ends + 1);
    }

    /// What the Gate Array does of an HSYNC pin that follows `wave` (`#` high, `.` low), a
    /// tick a character, from step 0 of its clock on (the tick `n` of the wave is step `n`
    /// modulo 16): the ticks on which it draws the HSYNC's black (before its way to the
    /// output), and the tick on which it takes the mode.
    fn hsync_wave(ga: &mut GateArray, wave: &str) -> (Vec<usize>, Option<usize>) {
        tick_to_clock(ga, 0, false);
        hsync_wave_from(ga, 0, wave)
    }

    /// The same for what follows of the wave, from its tick `first` on.
    fn hsync_wave_from(
        ga: &mut GateArray,
        first: usize,
        wave: &str,
    ) -> (Vec<usize>, Option<usize>) {
        let mut black = Vec::new();
        let mut mode_taken = None;
        let ends = ga.hsync_ends;
        for (tick, level) in wave.chars().enumerate() {
            tick_with_hsync(ga, level == '#');
            if ga.sync_black_ring.get(0) {
                black.push(first + tick);
            }
            // (the mode taken as the HSYNC ends: `mode_latched` is cleared at once)
            if (ga.mode_latched || ga.hsync_ends != ends) && mode_taken.is_none() {
                mode_taken = Some(first + tick);
            }
        }
        (black, mode_taken)
    }

    /// An HSYNC of two characters (R3l=2), whatever the output delay of the CRTC (0, 1 or 2
    /// ticks): black from the step it is taken in on to the step its end is, 32 ticks, and its
    /// mode is taken when it ends. Nothing sets it apart from a longer one (doc/R3-2-CRTC0.md).
    #[test]
    fn an_hsync_of_two_characters_is_black_and_takes_its_mode_at_its_end() {
        for delay in 0..=2 {
            let mut ga = GateArray::default();
            let wave = format!("{}{}", ".".repeat(delay), "#".repeat(32));
            let (black, mode_taken) = hsync_wave(&mut ga, &wave);
            assert_eq!(black, (2..32 + delay).collect::<Vec<_>>(), "delay {delay}");
            assert_eq!(mode_taken, None, "not before its end (delay {delay})");
            let (black, mode_taken) = hsync_wave_from(&mut ga, 32 + delay, &".".repeat(16));
            assert_eq!(black, (32 + delay..34).collect::<Vec<_>>(), "delay {delay}");
            assert_eq!(mode_taken, Some(34), "as its end is taken in (delay {delay})");
            assert_eq!(ga.hsync_ends, 1);
        }
    }

    /// The mode the Gate Array shows after a CRTC 0's HSYNC of two characters, the mode
    /// register being written `written` ticks into the HSYNC on the pin.
    fn mode_after_two_wide_hsync(written: usize) -> VideoMode {
        let mut ga = GateArray::default();
        ga.set_video_mode(VideoMode::Mode0);
        ga.force_active_video_mode(VideoMode::Mode0);
        tick_to_clock(&mut ga, 0, false);
        tick_with_hsync(&mut ga, false);
        for tick in 0..32 {
            if tick == written {
                ga.set_video_mode(VideoMode::Mode2);
            }
            tick_with_hsync(&mut ga, true);
        }
        assert_eq!(ga.active_video_mode(), VideoMode::Mode0, "not during the HSYNC");
        for _ in 0..16 {
            tick_with_hsync(&mut ga, false);
        }
        ga.active_video_mode()
    }

    /// ACCC 9.3.4.1: with R3=2 the mode changes once the display is back, and a mode written
    /// during the HSYNC is the one taken. Overflow's "Hi-Tech" preview 3 does it: `OUT` mode 2
    /// in the second microsecond of an HSYNC of two characters, for a strip of mode 2. Only a
    /// write in the last ticks comes too late (`MODE_WRITE_DELAY_TICKS`).
    #[test]
    fn a_mode_written_in_the_second_character_of_an_hsync_of_two_is_taken() {
        assert_eq!(mode_after_two_wide_hsync(4), VideoMode::Mode2);
        assert_eq!(mode_after_two_wide_hsync(20), VideoMode::Mode2);
        // (Overflow's write)
        assert_eq!(mode_after_two_wide_hsync(27), VideoMode::Mode2);
        assert_eq!(mode_after_two_wide_hsync(31), VideoMode::Mode0);
    }

    /// A low of one tick in an HSYNC is the CRTC 1's chained HSYNC (which comes with the
    /// character clock, step 0) wherever it falls between two steps on which the pin is taken
    /// in, and whatever the output delay of the chip:
    /// black all along, no mode taken there, one end of HSYNC. (The Gate Array has no other
    /// reading of such a low: see doc/R3-2-CRTC0.md.)
    #[test]
    fn a_one_tick_low_in_an_hsync_does_not_unblank_it() {
        for (delay, low) in [(0, 16), (1, 16), (2, 16), (1, 4), (1, 5), (1, 12)] {
            let mut ga = GateArray::default();
            let mut wave = format!("{}{}....", ".".repeat(delay), "#".repeat(32));
            wave.replace_range(low..=low, ".");
            let (black, mode_taken) = hsync_wave(&mut ga, &wave);
            assert_eq!(black, (2..=33).collect::<Vec<_>>(), "delay {delay}, low on {low}");
            assert_eq!(mode_taken, Some(34), "at its end only: delay {delay}, low on {low}");
            assert_eq!(ga.hsync_ends, 1);
        }
    }

    /// The HSYNC pins of the three CRTCs move 0, 1 or 2 ticks after the character clock: the
    /// Gate Array takes them in on the same step, and its black, its mode and its monitor
    /// HSYNC do not tell them apart. The same a T-state (4 ticks) later, where a register
    /// write moves the pin.
    #[test]
    fn the_hsync_is_taken_in_on_the_same_step_whatever_the_crtc_delay() {
        for late in [0, 4, 8, 12] {
            for delay in 0..=2 {
                let mut ga = GateArray::default();
                let moves = (HSYNC_RISE_CLOCK + late + delay) % 16;
                let taken = (HSYNC_TAKEN_CLOCK + late) % 16;
                tick_to_clock(&mut ga, 15, false);
                tick_with_hsync(&mut ga, false);
                // the pin rises on step `moves`
                tick_to_clock(&mut ga, moves, false);
                while ga.clock != taken {
                    tick_with_hsync(&mut ga, true);
                    assert!(!ga.hsync_ga(), "not before step {taken} (pin on {moves})");
                }
                tick_with_hsync(&mut ga, true);
                assert!(ga.hsync_ga(), "on step {taken} (pin on {moves})");
                assert_eq!(ga.monitor_hsync_advance, usize::from(late) + 1);
                // and falls on the same step, some characters later
                for _ in 0..64 {
                    tick_with_hsync(&mut ga, true);
                }
                tick_to_clock(&mut ga, moves, true);
                while ga.clock != taken {
                    tick_with_hsync(&mut ga, false);
                    assert!(ga.hsync_ga(), "not before step {taken} (pin on {moves})");
                }
                tick_with_hsync(&mut ga, false);
                assert!(!ga.hsync_ga(), "on step {taken} (pin on {moves})");
            }
        }
    }

    /// The step of the Gate Array's clock on which INT falls, for an HSYNC that makes an
    /// interrupt and whose pin falls on step `falls`.
    fn interrupt_step(falls: u8) -> u8 {
        let mut ga = GateArray::default();
        ga.set_pin(GateArrayPin::INTERRUPT, true);
        ga.set_pin(GateArrayPin::Neg_M1, true);
        ga.set_pin(GateArrayPin::Neg_IORQ, true);
        ga.set_r52(51);
        tick_to_clock(&mut ga, 15, false);
        for _ in 0..64 {
            tick_with_hsync(&mut ga, true);
        }
        tick_to_clock(&mut ga, falls, true);
        for _ in 0..32 {
            let step = ga.clock;
            tick_with_hsync(&mut ga, false);
            if !ga.get_pin(GateArrayPin::INTERRUPT) {
                return step;
            }
        }
        panic!("no interrupt");
    }

    /// The interrupt is timed from the pin's own fall, which the Gate Array does not re-time:
    /// a tick sooner or later on the pin is a tick sooner or later on INT. The Z80 looks at
    /// INT on steps 2, 6, 10 and 14 (what is there since the step before): the CRTC 2 (pin on
    /// step 0) and the CRTC 0 (step 1) give it the same T-state, the CRTC 1 (step 2) the next.
    #[test]
    fn the_interrupt_follows_the_fall_of_the_hsync_pin() {
        assert_eq!(interrupt_step(0), 4);
        assert_eq!(interrupt_step(1), 5);
        assert_eq!(interrupt_step(2), 6);
        // an HSYNC ended by a register write, a T-state into the character
        assert_eq!(interrupt_step(4), 8);
        assert_eq!(interrupt_step(5), 9);
        assert_eq!(interrupt_step(6), 10);
    }

    #[test]
    fn test_video_mode_consistency() {
        let mut ga = GateArray::default();
        ga.set_memory_byte(0x0);
        assert_eq!(ga.active_video_mode(), VideoMode::Mode0);

        // Drive an OUT cycle toward GA (A15=0, A14=1, IORQ active, RD inactive).
        ga.set_data_on_pins(0x8d); // Mode 1
        ga.set_pin(GateArrayPin::A15, false);
        ga.set_pin(GateArrayPin::A14, true);
        ga.set_pin(GateArrayPin::Neg_IORQ, false);
        ga.set_pin(GateArrayPin::Neg_M1, true);
        ga.set_pin(GateArrayPin::Neg_RD, true);
        assert!(ga.must_execute_tick());
        assert_eq!(ga.next_video_mode(), VideoMode::Mode0);
        // the register takes the write on the GA's latch tick (GA_WRITE_LATCH_CLOCK)
        for _ in 0..16 {
            ga.save_pins_state();
            ga.tick();
            ga.manage_clocks();
        }
        ga.set_pin(GateArrayPin::Neg_IORQ, true);

        assert_eq!(ga.active_video_mode(), VideoMode::Mode0);
        assert_eq!(ga.next_video_mode(), VideoMode::Mode1);
        assert_eq!(ga.lower_rom_pagging(), Flag::Disable);
        assert_eq!(ga.upper_rom_pagging(), Flag::Disable);
        // a long HSYNC pulse, so the Mode 1 write is well before its middle
        ga.set_pin(GateArrayPin::Neg_IORQ, true);
        ga.save_pins_state();
        ga.set_pin(GateArrayPin::HSYNC, true);
        ga.tick();
        ga.manage_clocks();
        for _ in 0..64 {
            ga.save_pins_state();
            ga.tick();
            ga.manage_clocks();
        }
        // the HSYNC ends; the GA sees it a few ticks late, takes the mode (Mode 1)
        // and switches one pixel later
        ga.set_pin(GateArrayPin::HSYNC, false);
        for _ in 0..8 {
            ga.save_pins_state();
            ga.tick();
            ga.manage_clocks();
        }
        // a Mode 2 write after that waits for the next HSYNC
        ga.set_data_on_pins(0x8e);
        ga.set_pin(GateArrayPin::A15, false);
        ga.set_pin(GateArrayPin::A14, true);
        ga.set_pin(GateArrayPin::Neg_IORQ, false);
        ga.set_pin(GateArrayPin::Neg_M1, true);
        ga.set_pin(GateArrayPin::Neg_RD, true);
        for _ in 0..16 {
            ga.save_pins_state();
            ga.tick();
            ga.manage_clocks();
        }
        ga.set_pin(GateArrayPin::Neg_IORQ, true);

        assert_eq!(ga.active_video_mode(), VideoMode::Mode1);
        assert_eq!(ga.next_video_mode(), VideoMode::Mode2);
        assert_eq!(ga.lower_rom_pagging(), Flag::Disable);
        assert_eq!(ga.upper_rom_pagging(), Flag::Disable);
    }

    /// An interrupt acknowledge (IORQ and M1 both low) with PC in
    /// 0x4000-0x7FFF decodes to the GA's port: it must not be a write.
    #[test]
    fn interrupt_acknowledge_is_not_a_register_write() {
        let mut ga = GateArray::default();
        ga.set_data_on_pins(0x8d); // would be RMR: mode 1, both ROMs enabled
        ga.set_pin(GateArrayPin::A15, false);
        ga.set_pin(GateArrayPin::A14, true);
        ga.set_pin(GateArrayPin::Neg_IORQ, false);
        ga.set_pin(GateArrayPin::Neg_M1, false);
        ga.set_pin(GateArrayPin::Neg_RD, true);
        assert!(!ga.must_execute_tick());
        ga.tick();
        assert_eq!(ga.next_video_mode(), VideoMode::Mode0);
        // a real write of 0x8d would have disabled both ROMs
        assert_eq!(ga.lower_rom_pagging(), Flag::Enable);
        assert_eq!(ga.upper_rom_pagging(), Flag::Enable);
    }

    /// A palette write acts on the pixels already resolved but not yet output (Rhino-Raster's pen
    /// switches are timed to the pixel), not from the next video byte on - and one pixel later on
    /// the 40010 than on the 40007/8.
    #[test]
    fn a_palette_write_acts_in_the_middle_of_a_byte() {
        for (ga_type, ticks_to_show) in [(GateArrayType::Ga40007_8, 2), (GateArrayType::Ga40010, 3)]
        {
            let mut ga = GateArray::default();
            ga.set_gate_array_type(ga_type);
            ga.set_pin(GateArrayPin::DISPEN, true);
            ga.current_mode = VideoMode::Mode2;
            ga.force_active_video_mode(VideoMode::Mode2);
            ga.palette[1] = Ink(1);
            // a short pipeline: one byte is enough to see a write act on its own pixels
            ga.lookup_lag = 4;
            ga.set_memory_byte(0xFF); // eight pixels of pen 1
            let tick = |ga: &mut GateArray| ga.tick();
            for _ in 0..7 {
                tick(&mut ga);
            }
            assert_eq!(ga.rgb(), Ink(1).to_rgb_levels());
            ga.set_ink(Pen::from(1), Ink(2));
            for _ in 1..ticks_to_show {
                tick(&mut ga);
                assert_eq!(ga.rgb(), Ink(1).to_rgb_levels(), "{ga_type:?}: too early");
            }
            tick(&mut ga);
            assert_eq!(
                ga.rgb(),
                Ink(2).to_rgb_levels(),
                "{ga_type:?}: the pixel of the same byte, still in the lag"
            );
        }
    }

    #[test]
    fn test_mode2_pixels_generation() {
        let mut ga = GateArray {
            lookup_lag: 0,
            sync_black_lag: 0,
            ga_type: GateArrayType::Ga40007_8,
            ..Default::default()
        };
        ga.set_pin(GateArrayPin::DISPEN, true);
        ga.current_mode = VideoMode::Mode2;
        ga.force_active_video_mode(VideoMode::Mode2);
        ga.palette[1] = Ink(1);
        let byte = 0b01010101;

        ga.set_memory_byte(byte);
        let _pens = dbg!(BYTE_TO_MODE2_PENS[byte as usize]);

        assert_eq!(ga.pixel_automata.step().cloned(), Some(PixelOrder::Pixel1));
        assert_eq!(ga.pixel_automata.mode(), Some(VideoMode::Mode2));
        ga.tick();
        let rgb = ga.rgb();
        assert!((rgb.r() - 0.0).abs() < 0.0001);
        assert!((rgb.g() - 0.9615).abs() < 0.0001);
        assert!((rgb.b() - 0.4808).abs() < 0.0001);

        dbg!(&ga.pixel_automata);
        assert_eq!(ga.pixel_automata.step().cloned(), Some(PixelOrder::Pixel2));
        ga.tick();
        let rgb = dbg!(ga.rgb());
        assert!((rgb.r() - 0.0).abs() < 0.0001);
        assert!((rgb.g() - 0.9615).abs() < 0.0001);
        assert!((rgb.b() - 41.8269).abs() < 0.0001);

        ga.tick();
        ga.tick();
        ga.tick();
        ga.tick();
        ga.tick();
        ga.tick();

        assert!(ga.pixel_automata.is_done());
    }

    #[test]
    /// We want to check that pixels are generated in black
    fn test_pixels_1() {
        let mode = VideoMode::Mode1;
        let palette: [Ink; 17] = [
            0.into(),
            8.into(),
            13.into(),
            18.into(),
            0.into(),
            0.into(),
            0.into(),
            0.into(),
            0.into(),
            0.into(),
            0.into(),
            0.into(),
            0.into(),
            0.into(),
            0.into(),
            0.into(),
            0.into(),
        ];
        let byte = 0b10001000;

        let mut ga = GateArray::default();
        ga.set_palette(palette);
        ga.set_video_mode(mode);
        ga.force_active_video_mode(mode);
        ga.set_pin(GateArrayPin::HSYNC, false); // no vsync
        ga.set_pin(GateArrayPin::VSYNC, false); // no hsync
        ga.set_pin(GateArrayPin::DISPEN, true); // no border

        /*
                assert_eq!(ga.active_video_mode(), VideoMode::Mode1);
                ga.set_memory_byte(0);
                check_expected_inks(&mut ga, &[
                    Ink::from(0),
                    Ink::from(0),
                    Ink::from(0),
                    Ink::from(0),
                    Ink::from(0),
                    Ink::from(0),
                    Ink::from(0),
                    Ink::from(0),
                ]);
        */

        ga.set_memory_byte(byte);
        assert_eq!(VideoMode::Mode1, ga.pixel_automata.mode().unwrap());
        let pens = BYTE_TO_MODE1_PENS[byte as usize];
        println!("List of pens to use {:?}", pens);

        // the pens are looked up in the Gate Array's palette
        let automata_palette = *ga.palette();
        assert_eq!(automata_palette, palette);
        let inks = [
            automata_palette[pens.0.value() as usize],
            automata_palette[pens.1.value() as usize],
            automata_palette[pens.2.value() as usize],
            automata_palette[pens.3.value() as usize],
        ];
        println!("List of inks to use. {:?}", inks);

        let values = [
            inks[0].to_rgb_levels(),
            inks[1].to_rgb_levels(),
            inks[2].to_rgb_levels(),
            inks[3].to_rgb_levels(),
        ];
        println!("List of levels to generate. {:?}", values);

        check_expected_inks(
            &mut ga,
            &[
                Ink::from(18).to_rgb_levels(),
                Ink::from(18).to_rgb_levels(),
                Ink::from(0).to_rgb_levels(),
                Ink::from(0).to_rgb_levels(),
                Ink::from(0).to_rgb_levels(),
                Ink::from(0).to_rgb_levels(),
                Ink::from(0).to_rgb_levels(),
                Ink::from(0).to_rgb_levels(),
            ],
        );
    }

    fn check_expected_inks(ga: &mut GateArray, expected: &[RgbLevels; 8]) {
        ga.lookup_lag = 0;
        ga.sync_black_lag = 0;
        ga.ga_type = GateArrayType::Ga40007_8;
        assert!(!ga.pixel_automata.is_done());
        // the pixels of the other modes than MODE 2 come out one tick late
        let delayed = ga.pixel_automata.mode() != Some(VideoMode::Mode2);
        if delayed {
            ga.tick();
        }
        let obtained = (0..8)
            .into_iter()
            .map(|i| {
                ga.tick();
                let rgb = ga.rgb/*()*/; // not yet on the pins
                println!("{}, {:?}, {:?}", i, ga.pixel_automata, rgb);
                rgb
            })
            .collect::<Vec<RgbLevels>>();

        for i in 0..8 {
            println!("{}", i);
            println!("Expected: {:?}", expected[i]);
            println!("Obtained: {:?}", obtained[i]);
        }

        for i in 0..8 {
            println!("pixel {}", i);
            assert_eq!(expected[i], obtained[i]);
        }
    }

    #[test]
    fn a_raster_line_cancels_the_pending_r52_interrupt_of_a_plus() {
        let mut ga = GateArray::default();
        ga.set_plus(true);
        ga.reset();
        ga.request_interrupt();
        assert!(
            !ga.get_pin(GateArrayPin::INTERRUPT),
            "R52's interrupt, pending"
        );
        ga.cancel_r52_interrupt();
        assert!(
            ga.get_pin(GateArrayPin::INTERRUPT),
            "PRI set: R52's interrupt is cancelled"
        );

        ga.raise_raster_interrupt();
        ga.cancel_r52_interrupt();
        assert!(
            !ga.get_pin(GateArrayPin::INTERRUPT),
            "the raster's own interrupt stays"
        );
    }
}


fn high() -> bool {
    true
}
