//! What the Gate Arrays have in common, as the rest of bemu sees them: the inks and their
//! levels on the monitor ([`Ink`], [`RgbLevels`]), the video modes, the sync the monitor gets,
//! the family of chip fitted ([`GateArrayType`]). The chip itself is `ga40010` (the 40010 of
//! the schematic, and the other Gate Arrays as kinds of it).
//!
//! The delays below are those the older Gate Array automaton (removed) had measured against
//! the real machines and the emulators of reference: the chip's FITTED constants are derived
//! from them (see `ga40010::GaKind`), and say so where they are.

// https://www.cpc-power.com/cpcarchives/index.php?page=articles&num=47
// https://www.grimware.org/doku.php/documentations/devices/gatearray


/// A firmware ink (0-26).
#[derive(Debug, Copy, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct Ink(u8);

impl Ink {
    /// The ink of a hardware colour number (the 5 bits written to the Gate Array).
    pub fn of_hardware(number: u8) -> Ink {
        // The gate array only wires 27 distinct colours to its 5-bit ink selector; the 5
        // remaining codes are documented hardware duplicates of an existing colour rather than
        // new ones (the CPC's own ROM ink table agrees): raw codes 1, 8, 9, 16, 17 give firmware
        // inks 13, 7, 25, 1, 19, the same as raw codes 0, 5, 3, 4, 2 respectively.
        // `Ink::from_hardware_color_number` only knows the 27 primary codes, so the duplicates
        // are resolved to their primary code here first.
        const DUPLICATES: [(u8, u8); 5] = [(1, 0), (8, 5), (9, 3), (16, 4), (17, 2)];
        let hard = number & 0b000_11111;
        let hard = DUPLICATES
            .iter()
            .find(|(dup, _)| *dup == hard)
            .map_or(hard, |(_, primary)| *primary);
        cpclib::image::ga::Ink::from_hardware_color_number(hard).into()
    }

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
pub struct RgbLevels(pub(crate) (f32, f32, f32));
impl RgbLevels {
    /// No light.
    pub const BLACK: Self = Self((0., 0., 0.));

    /// From levels out of 15 (a CPC+ palette entry's nibbles).
    pub const fn of_nibbles(red: u8, green: u8, blue: u8) -> Self {
        const fn level(nibble: u8) -> f32 {
            (nibble & 0x0f) as f32 * 100.0 / 15.0
        }
        Self((level(red), level(green), level(blue)))
    }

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
/// (its interrupt, see `INTERRUPT_AFTER_HSYNC_TICKS`) does.
///
/// FITTED: no measurement gives the step, nor shows that the 40010 re-times its HSYNC this way: it is
/// what puts the black of the HSYNC on the same pixel with the three chips, as the emulators the
/// pictures are checked against draw it (ACCC 14.7.1 says the black starts on the 4th, 5th or
/// 6th pixel with a CRTC 2, 0 or 1: a Gate Array that follows the pin to the tick).
pub const HSYNC_SAMPLE_CLOCK: u8 = 2;

/// See [`HSYNC_SAMPLE_CLOCK`].
pub const HSYNC_SAMPLE_PERIOD: u8 = 4;

/// Ticks (16 per microsecond) between the Gate Array knowing the pen of a pixel and the colour
/// being output: the video byte is read from RAM about a microsecond before it is displayed, and the
/// ink is looked up in the palette only on the way out. A palette write therefore acts on pixels
/// already fetched, mid-byte and even the microsecond before, not at the next video byte; how far
/// back depends on the chip, see `palette_write_delay_ticks`: 19 ticks for the GA
/// 40010, 20 for the 40007/8, which process the bits of the VRAM byte 1/16 us ahead (ACCC 9.1).
/// Measured on Rhino-Raster (validation/demos/rhino: pen switches timed to the microsecond after an
/// EI+HALT, with the older Gate Array's write latch on tick 10 of its microsecond): 19 matches ACE-DL exactly (0 pixels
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

/// The CPC+'s Gate Array, in its ASIC, gives its pixels a tick sooner than the 40010 (a shorter
/// output pipeline, [`PALETTE_LOOKUP_LAG_TICKS`] minus this); the older Gate Array also took a
/// register write 2 ticks earlier on it (see `ga40010::PLUS_INK_TICKS`). Shaker's A9 on a 6128+ (split rasters on ink 0
/// written with OUTI, OUT (C),r and OUT (n),A) is then AMSpiriT Lite's to the pixel: its picture a
/// pixel left of a CPC's, its bars two. I-Loop (CPC+, colour changes along the line with OUT
/// (C),r) then has AMSpiriT's edges, and Roudoudou's tests match ACE-DL with its picture where
/// AMSpiriT's is (ACE + (0, 4)).
pub const PLUS_PIXELS_SOONER_TICKS: usize = 1;

/// The period of the Gate Array's sequencer (`ga40010.rs`) on which the board's 16 steps of a
/// microsecond start, as the older Gate Array (now gone) counted them: [`RESET_CLOCK`] is one of
/// those steps (see `video::RESET_PERIOD`). With it, the Z80 of the emulator runs its T-states
/// where a real one does: its opcode fetch has its T2 on the periods READY is high.
pub const SCHEMATIC_PERIOD_AHEAD: u8 = 10;

/// Where the board's 16 steps of a microsecond stand (counted from
/// [`SCHEMATIC_PERIOD_AHEAD`]) when the Z80 leaves reset: the CPU's
/// microseconds (its /WAIT cycle) then start on the CRTC character clock edge. ACCC 13.6: an
/// `OUTI` reaches the CRTC at the start of the character of its I/O microsecond, an `OUT (C),r` on
/// its 2nd T-state (4 ticks in), and Shaker's VSYNC-synchronised writes land there (BI on CRTC 0).
pub const RESET_CLOCK: u8 = 12;

/// The monitor's sync, as the Gate Array sends it.
#[derive(Copy, Clone, PartialEq, Debug, serde::Serialize, serde::Deserialize)]
pub struct Sync {
    pub hsync: bool,
    pub vsync: bool,
}

/// The two "classic" (pre-Plus) Gate Array chip families found in real CPCs (ACCC 9.3.4.3): the
/// 40007 and 40008 (grouped together throughout the ACCC: every table and note treats them
/// identically) and the 40010. See `ga40010::Ga40007_8` for what tells them apart.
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
