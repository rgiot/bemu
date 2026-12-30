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

use crate::ga::RgbLevels;
use bemu_base::chip::{Chip, PinsBuffer};
use bemu_base::shortcut::{OnTheTicks, Shortcuts, Stepping};
use std::marker::PhantomData;

/// What makes a Gate Array of the 40010 of the schematic: its delays and flags, as constants.
/// The defaults are the 40010's, FITTED where the schematic does not give them.
pub trait GaKind:
    Clone + Copy + Default + std::fmt::Debug + PartialEq + Eq + Send + Sync + 'static
{
    /// FITTED: periods (sixteenths of a microsecond) from the fall of the HSYNC pin to the fall
    /// of /INT.
    ///
    /// The schematic (sheet 8) clocks the interrupt counter with the HSYNC pin itself: it is a
    /// ripple counter of six flip-flops, each clocked by the one before, and /INT falls when the
    /// last one does. The logic here has no propagation time, and gives /INT with the pin. On
    /// the real chip it comes later: nothing measures the ripple itself, the value is the one
    /// that put /INT on the same tick as the Gate Array bemu had before this one, whose own
    /// delay was fitted to ACCC 27.7.2 and to the real CPC's photos (Shaker DI B3 on a CRTC 0 reads #0759, #0779,
    /// #077A... with it, #0758, #077A, #0779... without). It is applied on the pin, so that the
    /// chip's logic stays what the conformance vectors check.
    ///
    /// The board's Z80 reads the pin on the tick after the chip's period, which makes five
    /// sixteenths in all (about 310 ns for six flip-flops and the gates around them); with one
    /// more, a CRTC 0 gives the interrupts of a CRTC 1 (Shaker DI A, B4 to B6).
    const INTERRUPT_RIPPLE_PERIODS: u8 = 4;

    /// FITTED, NOT FROM THE SCHEMATIC: the ticks (16 MHz) the monitor's HSYNC takes to reach
    /// the monitor; [`GaKind::COLOUR_TICKS`] and [`GaKind::HSYNC_BLACK_TICKS`] are those of
    /// the colours and of the HSYNC black.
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
    /// The monitor's HSYNC is also taken from the pin taken in once per 4 MHz cycle (see
    /// [`GaKind::HSYNC_SAMPLE_PERIOD`]): the CRTC 0, 1 and 2 move their HS pins a tick
    /// apart, the older automaton gave the same syncs with the three. A monitor's HSYNC cut
    /// short by the HSYNC (R3 below 6) ends a tick after the HSYNC so taken in: 3 characters
    /// long with an R3 of 5, where the schematic's ends with the pin, 1 to 3 ticks later. The
    /// monitor's VSYNC starts and ends a tick after an HSYNC so taken in has ended (the
    /// schematic's: with the pin, up to 3 ticks sooner). The mode is taken on a count of CCLKs,
    /// see [`GaKind::MODE_TICKS`].
    ///
    /// The colour written to an ink still meets the same pixels: the colour numbers are delayed
    /// once made, after the inks were looked up. The interrupt is not delayed.
    ///
    /// What the real 40010 does is not settled here: the photo of Shaker AT on a real CPC
    /// (CRTC 0) rather shows the schematic's black edges, 2 pixels sooner. To go back to the
    /// schematic's own timing: 0 here and for the two others (the board's tick then shows the
    /// chip's flip-flops one tick late, as the older automaton read them first), and the pin itself
    /// for the HSYNC.
    const SYNC_TICKS: u8 = 4;

    /// FITTED: the colours, see [`GaKind::SYNC_TICKS`]. Below [`COLOUR_RING`].
    const COLOUR_TICKS: usize = 7 - Self::PIXELS_LATE as usize;

    /// FITTED: the ticks from the HSYNC pin to the black on the RGB pins (the schematic's
    /// flip-flops are reset by the pin at once, sheet 18), see [`GaKind::SYNC_TICKS`]. It follows
    /// the pin to the tick: it starts on the 4th, 5th or 6th pixel of the character with a CRTC 2,
    /// 0 or 1 (ACCC 14.7.1), and ends as in the drawings of 9.3.4.2 and 14.5.4.
    ///
    /// The ASICs' black corresponds to the character the Gate Array displays: later, by as many
    /// ticks as the older automaton's lag is longer there (ACCC 14.6.2, see
    /// `CRTC3_SYNC_BLACK_LAG_TICKS` and `CRTC4_SYNC_BLACK_LAG_TICKS` in `ga.rs`).
    const HSYNC_BLACK_TICKS: usize = 8;

    /// FITTED: the ticks from the vertical blanking to the black on the RGB pins: as late as the
    /// colours on the 40010; on the ASICs as late as their HSYNC's black, whose pin is a
    /// tick sooner (Shaker DT on CRTC 4, its first line, a tick sooner otherwise).
    const VBLANK_BLACK_TICKS: usize = 7;

    /// FITTED, NOT FROM THE SCHEMATIC: an HSYNC that falls on the period after the one the
    /// VSYNC rose on is not counted among the lines after the VSYNC.
    ///
    /// The count's first bit is held low while the count is stopped (U805), and the VSYNC's
    /// rise starts the count again through three gates (U810 resets the other bits, U802
    /// decodes them, U805 lets go). The logic here has no propagation time: the bit is free
    /// on the very period of the rise, and an HSYNC falling on the next one is counted. On a
    /// real 6128 with a CRTC 1 it is not: with an HSYNC that ends on the character the VSYNC
    /// starts on (R2=50, R3=&8E, R0=63), CLAUDESTRAD's VSINT, photographed, sees the VSYNC
    /// 3165 us after the interrupt before it, a microsecond less than with an HSYNC ending a
    /// character sooner, and not a line more. The CRTC 1's HS pin moves a tick after its VS
    /// pin here (`CrtcChip::hs_output_delay_ticks`, `vs_output_delay_ticks`); with the CRTC 0
    /// the two move together and with the CRTC 2 the HSYNC falls first, which the logic
    /// already leaves out.
    ///
    /// One period (62.5 ns) for the three gates is the fitted part: nothing measures them.
    ///
    /// Not in the ASICs: the CPC+'s counts that HSYNC (ACE-DL and AMSpiriT Lite, Sappy's
    /// pictures, see `tests/vsync.rs`), its CRTC and Gate Array being one chip; the cost-down
    /// one is left as it was.
    const VSYNC_COUNT_SETTLES: bool = true;

    /// FITTED: the periods of the chip (one in [`crate::ga::HSYNC_SAMPLE_PERIOD`], numbered
    /// after the clock edge) on which its HSYNC pin is taken in for the monitor's HSYNC and VSYNC,
    /// once per cycle of the Z80's clock. No measurement gives the period, nor shows that the chip
    /// re-times its HSYNC this way: it is what gives the monitor the same syncs with the three
    /// CRTCs, whose HS pins move 0, 1 or 2 ticks after the character clock.
    const HSYNC_SAMPLE_PERIOD: u8 = 2;

    /// FITTED, NOT FROM THE SCHEMATIC: the tick of the monitor's HSYNC history (the next to go
    /// out) that an HSYNC restarted (see [`EARLY_HSYNC`]) clears. The monitor's HSYNC still
    /// running then ends a tick sooner, 63 ticks long with an R3 of 6: the older automaton cut it
    /// where the pin came back high. With that tick and the one of the second HSYNC the monitor
    /// is pulled as in Shaker DH B1 and B2 on the real CPC (CRTC 1); with only one of the two,
    /// the text stays straight.
    const RESTART_CUT: u8 = 1 << (Self::SYNC_TICKS - 1);

    /// FITTED: the ticks from the start of the monitor's HSYNC, the third microsecond of the
    /// CRTC's, to the mode taken. From there the mode shown is the register's as long as the
    /// monitor's HSYNC lasts: its two flip-flops (U1003 and U1004, sheet 10) are latches, open
    /// while MODE_SYNC is low, as those of the registers (sheet 4) are.
    ///
    /// The schematic draws them clocked by the rise of MODE_SYNC, the end of the monitor's HSYNC
    /// ("not verified against real 40010"). After an HSYNC of 2 microseconds nothing tells the
    /// two apart: it ends where the monitor's starts. After one of 3 the last byte under the black
    /// is a whole byte of the new mode already (Shaker BI H, the photo of a real CRTC 0, and
    /// AMSpiriT), which a mode taken at the end would cut in two. And no pin of the CRTC is in it,
    /// but a count of the chip's own character clock: "On CRTC's 0, 1 and 2, the Gate Array
    /// switches the mode update to the 6th pixel mode 2" (ACCC 9.3.4.1), though their HS pins
    /// do not move together, and an R3 written during the third microsecond (R3.JIT) does not
    /// move it (Shaker BI C).
    ///
    /// Two on the discrete chips: that 6th pixel. A microsecond or a little less more on the ASICs
    /// of the cost-down CPC and of the CPC+ (CRTC 4 and 3), whose latches also close as late,
    /// seen two ways:
    ///
    /// - after an HSYNC that ends inside the display, the byte whose pixels are cut in two by
    ///   the change (ACCC 9.3.4.5 for the CRTC 4, see [`CostDownAsicGa`], and Shaker AR on a
    ///   photographed CPC+, see [`PlusAsicGa`]);
    /// - in a long HSYNC, a mode written after the monitor's HSYNC ended and still taken
    ///   (Shaker AE, "marker 08"): it is the mode there is on the tick it is taken on.
    const MODE_TICKS: u8 = 2;

    /// FITTED, NOT FROM THE SCHEMATIC (only the 40010 was drawn): the periods the pixels run
    /// late, sheets 10, 11 and 13: the shift register takes its byte that many periods after
    /// the 40010's (`S5 ^ S6` of the sequencer, `S6 ^ S7` a period later, `S7 ^ /S0` two; the
    /// latch of sheet 9, written on /CAS on periods 6 and 11, still holds the byte then), its
    /// clock of mode 0 (PHI) is as late, and the colours come out as many ticks sooner (the
    /// default [`GaKind::COLOUR_TICKS`]): a steady picture is where the 40010 puts it.
    ///
    /// What moves is what the pixels meet at a set time, the mode taken (but for
    /// [`GaKind::MODE_2_LATE`]) and an ink written: a mode taken at the same time meets a byte
    /// with fewer of its bits shifted out, an ink written reaches pixels that many ticks sooner
    /// ([`GaKind::INKS_LATE`] takes one back). See [`Ga40007_8`] for what the ACCC shows of it.
    const PIXELS_LATE: u8 = 0;

    /// FITTED: a mode 2 entered reaches the video control a period late, as the pixels run
    /// ([`GaKind::PIXELS_LATE`], meant for a single period); a mode 2 left does not.
    const MODE_2_LATE: bool = false;

    /// FITTED: the mode the pens are decoded in, and it alone, is taken a period late: "on CRTC's 0
    /// and 2, the first pixel displayed is in MODE 2", b3 of the byte whose next bits make the four
    /// pixels of the new mode (ACCC 9.3.4.3.1, page 59; the same from the other modes). The pixel
    /// that takes its colour as the mode changes is the old mode's.
    const PENS_LATE: bool = false;

    /// FITTED: the other way round, the shift register and the clock of the pixels (sheet 10)
    /// keep the rate of the old mode for two periods after the pens are decoded in the new one:
    /// the CPC+ (see [`PlusAsicGa`]).
    const RATE_LATE: bool = false;

    /// FITTED: the inks the colours are made of are those of a period before: an ink written
    /// reaches the pixels a tick later (see [`CostDownAsicGa`]). Not the border: nothing shows
    /// it later.
    const INKS_LATE: bool = false;

    /// FITTED, NOT FROM THE SCHEMATIC: what the shift register (sheet 11) takes in on the right
    /// as it shifts, the bits a mode changed during a byte reads where the byte's own are gone:
    /// "Bits missed by the GATE ARRAY 40010 are considered 0", "with the 40007 and 40008 missed
    /// bits are considered to be 1" (ACCC 9.3.4.3, see [`Ga40007_8`]). Nothing
    /// else reads them: a byte gives all
    /// its pixels before the next is loaded.
    const SHIFTED_IN: u8 = 0;

    /// What the colour on the RGB pins (the 5 bits of a colour number) gives on the monitor,
    /// red, green and blue in percent.
    const INKS: [RgbLevels; 32] = INKS_40010;

    /// The family the chip is of, as the machine's settings name it.
    const TYPE: crate::ga::GateArrayType = crate::ga::GateArrayType::Ga40010;

    /// FITTED, NOT FROM THE SCHEMATIC: the period the register latches are open on (see
    /// [`REGISTER_PERIOD`]).
    const REGISTER_PERIOD: u8 = REGISTER_PERIOD;

    /// What the chip has beside the Gate Array: the CPC+'s video ([`PlusVideo`]), or nothing.
    type Plus: PlusPart;
}

/// What a Gate Array has beside the schematic's logic: the CPC+'s video in its ASIC, or nothing
/// (`()`).
pub trait PlusPart:
    Clone
    + Default
    + std::fmt::Debug
    + PartialEq
    + Eq
    + serde::Serialize
    + serde::de::DeserializeOwned
    + Send
    + Sync
    + 'static
{
    /// The chip is the CPC+'s ASIC: its pixels are pens, which [`PlusVideo`] colours.
    const PLUS: bool;
    fn get(&self) -> Option<&PlusVideo>;
    fn get_mut(&mut self) -> Option<&mut PlusVideo>;
    /// What only the pixels read, put to rest (see [`Ga::without_pixels`]).
    fn without_pixels(&mut self) {}
}

impl PlusPart for () {
    const PLUS: bool = false;
    #[inline]
    fn get(&self) -> Option<&PlusVideo> {
        None
    }
    #[inline]
    fn get_mut(&mut self) -> Option<&mut PlusVideo> {
        None
    }
}

impl PlusPart for PlusVideo {
    const PLUS: bool = true;
    #[inline]
    fn get(&self) -> Option<&PlusVideo> {
        Some(self)
    }
    #[inline]
    fn get_mut(&mut self) -> Option<&mut PlusVideo> {
        Some(self)
    }
    fn without_pixels(&mut self) {
        *self = PlusVideo {
            video: self.video.without_pixels(),
            hsync_ends_with_line: self.hsync_ends_with_line,
            interrupt_wait: self.interrupt_wait,
            ..PlusVideo::default()
        };
    }
}

/// FITTED, NOT FROM THE SCHEMATIC: ticks from the pen the Gate Array of the CPC+ takes from
/// its shift register to its colour on the RGB pins. The older automaton had the CPC+'s pixels
/// a tick sooner than the 40010's (`ga::PLUS_PIXELS_SOONER_TICKS`: Shaker's A9 on a 6128+, a
/// pixel left of a CPC's, as on AMSpiriT Lite; Roudoudou's tests against ACE-DL): the 40010
/// has its colour [`GaKind::COLOUR_TICKS`] after the tick that follows the pen's.
pub const PLUS_PEN_TICKS: usize = Ga40010::COLOUR_TICKS + 1 - crate::ga::PLUS_PIXELS_SOONER_TICKS;

/// FITTED, NOT FROM THE SCHEMATIC: the CPC+ chooses the sprite in front of a pixel this many
/// ticks before its colour goes out, with its sprite registers as they are then (the older
/// automaton's `ga::SPRITE_DECISION_LAG_TICKS`, 5 ticks before its palette lookup: Roudoudou's
/// stress test against ACE-DL).
pub const PLUS_SPRITE_LEAD_TICKS: usize =
    crate::ga::PALETTE_LOOKUP_LAG_TICKS - crate::ga::SPRITE_DECISION_LAG_TICKS;

/// FITTED, NOT FROM THE SCHEMATIC: ticks from the Gate Array's latch taking an ink to the
/// CPC+'s palette showing it. The older automaton took the write later in the microsecond
/// (2 ticks before its 40010's latch, fitted to Shaker's A9 on a 6128+ and I-Loop as AMSpiriT
/// Lite draws them, and to Roudoudou's tests against ACE-DL): this puts the colour written on
/// the pixel it put it on (an ink written over and over along a line, in modes 1 and 2).
pub const PLUS_INK_TICKS: u8 = 5;

/// The pens kept for [`PLUS_PEN_TICKS`]: a ring, whose size is a power of two.
const PLUS_RING: usize = (PLUS_PEN_TICKS + 1).next_power_of_two();

/// The CPC+'s video, inside its ASIC beside the Gate Array: the soft scroll, the extended
/// border, the sprites and the palette of 4096 colours (see [`AsicVideo`]) take the Gate Array's
/// pens on their way to the RGB pins. The ASIC is one chip: its CRTC tells it where the beam
/// is (see `video::PlusAsic`), the Gate Array's register writes reach its palette.
#[derive(Clone, Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct PlusVideo {
    pub video: crate::asic::AsicVideo,
    /// The pen of the shift register (shown or not) and whether DISPEN shows it, as the colour
    /// stage takes them.
    pen: u8,
    display: bool,
    /// Where the bytes are on the beam (sprite X of their first pixel, Y): the one fetched, the
    /// one in the buffer, the one in the shift register; and the pixels of the last shifted.
    fetched: (u16, u16),
    buffered: (u16, u16),
    shifted: (u16, u16),
    shifted_ticks: u16,
    /// The sprite position of the pen taken: the beam's of the tick before, in every mode (see
    /// `Ga::clock`).
    at: (u16, u16),
    /// The pen, DISPEN and the sprite position of this tick, before mode 2's tick late.
    now: (u8, bool, (u16, u16)),
    /// The pens (0-15 the screen's, 16 the border, 17-31 a sprite's colour) on their way out,
    /// with the sprite position of the screen's: a ring, the older pens after the newest.
    ring: [(u8, Option<(u16, u16)>); PLUS_RING],
    /// Where the newest pen is in the ring.
    newest: u8,
    /// The palette entry on the RGB pins, `None` for black.
    shown: Option<u8>,
    /// The ASIC's CRTC ends its HSYNC on the line's last character (see
    /// `crtc::CrtcChip::hsync_ends_with_line`): one chip, no pin (see `video::PlusAsic`).
    #[serde(default)]
    pub(crate) hsync_ends_with_line: bool,
    /// Periods before the interrupt the counter gave with such an HSYNC (see
    /// [`PLUS_LINE_END_INTERRUPT_PERIODS`]).
    #[serde(default)]
    interrupt_wait: u8,
    /// Where each pen of the characters given is for the sprites (see
    /// [`Ga::shortcut_character`]): beside `Characters::pens`, for a picture made a character
    /// at a time.
    #[serde(skip)]
    beams: Beams,
    /// The same pens before the soft scroll and the extended border: what
    /// [`Self::shortcut_pens_again`] makes them from. Not there until something asks for them
    /// ([`Characters::shortcut_raw_pens`]).
    #[serde(skip)]
    raw: RawPens,
    /// SSCR as the pens given were made with it, but for those it was written before.
    #[serde(skip)]
    scrolled_with: u8,
    /// The program has used the soft scroll: the pixels under the border are followed.
    #[serde(skip)]
    scrolls: bool,
}

/// The screen's pen of each place of `Characters::pens`, with [`BORDER_PEN`] added to it where
/// it is under the border.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct RawPens([u8; 64]);

impl Default for RawPens {
    fn default() -> Self {
        RawPens([BORDER_PEN; 64])
    }
}

/// The sprite position of each pen of `Characters::pens`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Beams([(u16, u16); 64]);

impl Default for Beams {
    fn default() -> Self {
        Beams([(0, 0); 64])
    }
}

/// FITTED, NOT FROM THE SCHEMATIC: on the CPC+ an HSYNC that ends on the line's last character
/// (C0=R0) gives the counter's interrupt a microsecond later, with the line's end: from C0=50
/// a width of 13 has its interrupts two microseconds after a width of 12's, one on a CPC.
/// I-Loop (R2=50, a width of 13) times its colour changes along the line from it: they then
/// fall where ACE-DL shows them (the older automaton's rule, `tests/interruptions.rs`).
pub const PLUS_LINE_END_INTERRUPT_PERIODS: u8 = 16;

impl PlusVideo {
    /// The byte the video RAM puts out was fetched for this beam position (see
    /// [`crate::asic::AsicVideo::beam_position`]).
    pub fn fetched(&mut self, at: (u16, u16)) {
        self.fetched = at;
    }

    /// The palette entry on the RGB pins, `None` for black.
    pub fn shown(&self) -> Option<u8> {
        self.shown
    }

    /// One tick of the ASIC's pixels: the pen taken from the Gate Array, through the soft
    /// scroll, the extended border and the sprites, to the palette. `black`: the Gate Array
    /// blacks the RGB pins (its HSYNC and vertical blanking).
    fn tick(&mut self, black: bool) {
        let video = &mut self.video;
        // the soft scroll delays the screen's pens, not the border
        let pen = video.scroll(self.pen);
        let extended = video.extended_border(self.display);
        let border = !self.display || extended;
        self.newest = self.newest.wrapping_sub(1) & (PLUS_RING - 1) as u8;
        // (where the pen taken that many ticks ago is in the ring)
        let newest = usize::from(self.newest);
        let ago = |ticks: usize| (newest + ticks) & (PLUS_RING - 1);
        self.ring[ago(0)] = if border { (16, None) } else { (pen, Some(self.at)) };
        video.pixel_tick();
        // a CPU access to the sprite RAM takes the ASIC's read of the sprite pixel it is
        // choosing (see `AsicVideo::sprite_read_lost`)
        let lead = ago(PLUS_PEN_TICKS - PLUS_SPRITE_LEAD_TICKS);
        // (the ASIC reads the sprites on the beam's own position, a tick ahead of the one the
        // pixels carry, see `PlusVideo::at`)
        if let Some(written) = video.take_sprite_ram_accessed() {
            if let (_, Some((x, y))) = self.ring[lead] {
                video.sprite_read_lost(written, x.wrapping_add(1) & 0x3ff, y);
            }
        }
        // the sprite in front of a screen pixel, chosen with its registers as they are now
        if let (pen, Some((x, y))) = self.ring[lead] {
            if pen < 16 {
                let sprite = video.sprite_pen_at(x, y);
                if sprite != 0 {
                    self.ring[lead].0 = 16 + sprite;
                }
            }
        }
        self.shown = (!black).then_some(self.ring[ago(PLUS_PEN_TICKS)].0);
    }

    /// The start of [`Self::tick`] for a picture made a character at a time, before the
    /// period's pen takes its colour ([`Self::shortcut_entry`]): the writes on their way to
    /// the palette and to the sprites' magnifications, and a CPU access on its way to the
    /// ASIC's sprite read, are a tick nearer. The pens were through the soft scroll and the
    /// extended border as their character was given ([`Self::shortcut_character`]).
    ///
    /// SHORTCUT: only at the precision of a NOP, never on the ticks.
    #[inline(always)]
    fn shortcut_tick(&mut self, _permit: Shortcuts) {
        self.video.pixel_tick();
    }

    /// What the period shows, for a video whose tick was made before the period's colour was
    /// taken ([`Self::shortcut_tick`], see `Ga::shortcut_colour_of_period`): the ticks make
    /// the two at once (`Self::tick`).
    ///
    /// SHORTCUT: only at the precision of a NOP, never on the ticks.
    #[inline(always)]
    fn shortcut_shown(&mut self, _permit: Shortcuts, shown: Option<u8>) {
        self.shown = shown;
    }

    /// The 16 pens of a character (`BORDER_PEN` where its byte is border) as the ASIC takes
    /// them: the screen's pen through the soft scroll, or the border (the extended one too),
    /// with the registers of now for the whole character (a scroll written while a line is
    /// displayed is seen from the next character given on). `at`: the sprite position of the
    /// first one, kept for each in `beams` from the place `start` of the pens' ring.
    ///
    /// SHORTCUT: only at the precision of a NOP, never on the ticks.
    #[inline]
    fn shortcut_character(
        &mut self,
        permit: Shortcuts,
        pens: &mut [u8; 16],
        start: usize,
        at: (u16, u16),
    ) {
        let video = &mut self.video;
        let (x, y) = at;
        let beams = std::array::from_fn(|tick| (x.wrapping_add(tick as u16) & 0x3ff, y));
        put_in_ring(&mut self.beams.0, start, beams);
        // (the two bytes both displayed, or neither: the whole character at once)
        let displayed = |pen: u8| pen & !SAME_PIXEL != BORDER_PEN;
        if displayed(pens[0]) == displayed(pens[8]) {
            if let Some(screen) = video.shortcut_scroll_character(permit, pens, displayed(pens[0])) {
                *pens = if displayed(pens[0]) { screen } else { [BORDER_PEN; 16] };
                return;
            }
        }
        for pen in pens.iter_mut() {
            let display = displayed(*pen);
            // (the screen's pen under the border too: the soft scroll delays it)
            let screen = video.scroll(if display { *pen & 15 } else { 0 });
            let extended = video.extended_border(display);
            *pen = if !display || extended { BORDER_PEN } else { screen };
        }
    }

    /// Whether a period may find something new in the video: what is on its way in it (see
    /// `AsicVideo::on_its_way`), or a soft scroll the pens given were not made with.
    ///
    /// SHORTCUT: only at the precision of a NOP, never on the ticks.
    #[inline(always)]
    fn shortcut_on_its_way(&self, _permit: Shortcuts) -> bool {
        self.video.on_its_way() || self.scrolled_with != self.video.sscr
    }

    /// Whether the soft scroll may bring out what is under the border: the program has used it.
    ///
    /// SHORTCUT: only at the precision of a NOP, never on the ticks.
    #[inline(always)]
    pub(crate) fn shortcut_scrolls(&self, _permit: Shortcuts) -> bool {
        self.scrolls || self.video.sscr & 0x0f != 0
    }

    /// The pens given (`pens`, [`Characters::pens`]) from the place `from` on, made again from
    /// the screen's own ([`RawPens`]) through the soft scroll and the extended border as SSCR
    /// has them now. The two events that ask for it: SSCR written and a mode taken, after the
    /// character was given and before the ASIC took its pens.
    ///
    /// SHORTCUT: only at the precision of a NOP, never on the ticks.
    #[cold]
    fn shortcut_pens_again(&mut self, permit: Shortcuts, pens: &mut [u8; 64], from: usize) {
        let sscr = self.video.sscr;
        self.scrolls |= (self.scrolled_with | sscr) & 0x0f != 0;
        self.scrolled_with = sscr;
        let raw = &self.raw.0;
        let before = |place: usize, back: usize| raw[(place + 64 - back) & 63];
        let given = (from..from + 48).take_while(|place| pens[place & 63] != NO_PEN).count();
        for place in from..from + given {
            // (the border covers the first 16 pixels displayed)
            let displayed = before(place, 0) & BORDER_PEN == 0;
            let first = || (1..=16).any(|back| before(place, back) & BORDER_PEN != 0);
            pens[place & 63] = if !displayed || sscr & 0x80 != 0 && first() {
                BORDER_PEN
            } else {
                before(place, usize::from(sscr & 0x0f)) & 15
            };
        }
        if given > 0 {
            // (what the next character finds)
            let last = from + given - 1;
            let screen = std::array::from_fn(|tick| before(last, 15 - tick) & 15);
            let displayed = (0..16).take_while(|back| before(last, *back) & BORDER_PEN == 0).count();
            self.video.shortcut_scrolled_to(permit, screen, displayed as u16);
        }
    }

    /// The palette entry of a `pen` of the characters given (a screen's pen or `BORDER_PEN`)
    /// as it is taken, from the place `at` of the pens' ring: the sprite in front of a screen's
    /// pixel, with the sprites as they are now, on the tick the ASIC chooses it on
    /// ([`PLUS_SPRITE_LEAD_TICKS`] before the colour goes out). A sprite written just before
    /// loses the pixels the ASIC was reading, as in [`Self::tick`].
    ///
    /// SHORTCUT: only at the precision of a NOP, never on the ticks.
    #[inline(always)]
    fn shortcut_entry(&mut self, _permit: Shortcuts, pen: u8, at: usize) -> u8 {
        let video = &mut self.video;
        let (x, y) = self.beams.0[at & 63];
        let screen = pen != NO_PEN && pen & 31 != BORDER_PEN;
        if let Some(written) = video.take_sprite_ram_accessed() {
            if screen {
                video.sprite_read_lost(written, x.wrapping_add(1) & 0x3ff, y);
            }
        }
        if !screen {
            return BORDER_PEN;
        }
        match video.sprite_pen_at(x, y) {
            0 => pen & 15,
            sprite => 16 + sprite,
        }
    }

    /// The sprite pens in front of the `periods` pens from the place `at` of the pens' ring,
    /// the first ones of what is given back, in one look: nothing on its way in the video, no
    /// access of the CPU to a sprite's pixels waiting, and the pens one after the other on a
    /// line. `None` otherwise.
    ///
    /// SHORTCUT: only at the precision of a NOP, never on the ticks.
    #[inline(always)]
    fn shortcut_sprites_in_front(
        &mut self,
        permit: Shortcuts,
        at: usize,
        periods: usize,
    ) -> Option<[u8; 16]> {
        let (first, last) = (self.beams.0[at & 63], self.beams.0[(at + periods - 1) & 63]);
        let in_a_row = last == (first.0 + periods as u16 - 1, first.1);
        if self.video.sprite_ram_was_accessed() || !in_a_row {
            return None;
        }
        self.video.shortcut_sprite_pens(permit, first, periods)
    }

    /// [`Self::shortcut_entry`] for the `periods` pens in a row from the place `at` of the
    /// pens' ring (`pens`, the first ones), nothing being on its way in the video.
    ///
    /// SHORTCUT: only at the precision of a NOP, never on the ticks.
    #[inline(always)]
    fn shortcut_entries(
        &mut self,
        permit: Shortcuts,
        pens: &[u8; 16],
        at: usize,
        periods: usize,
    ) -> [u8; 16] {
        let sprites = if self.video.sprites_shown() {
            match self.shortcut_sprites_in_front(permit, at, periods) {
                Some(sprites) => sprites,
                None => {
                    let mut entries = [BORDER_PEN; 16];
                    for (tick, entry) in entries[..periods].iter_mut().enumerate() {
                        *entry = self.shortcut_entry(permit, pens[tick], at + tick);
                    }
                    return entries;
                }
            }
        } else {
            [0; 16]
        };
        std::array::from_fn(|tick| {
            let (pen, sprite) = (pens[tick], sprites[tick]);
            // (no pen at all, `NO_PEN`, shows the border)
            if pen & BORDER_PEN != 0 {
                BORDER_PEN
            } else if sprite == 0 {
                pen & 15
            } else {
                16 + sprite
            }
        })
    }
}

/// `values` in the 64 places of `ring` from `start` on.
#[inline(always)]
fn put_in_ring<T: Copy>(ring: &mut [T; 64], start: usize, values: [T; 16]) {
    let start = start & 63;
    if let Some(places) = ring.get_mut(start..start + 16) {
        places.copy_from_slice(&values);
    } else {
        for (tick, value) in values.into_iter().enumerate() {
            ring[(start + tick) & 63] = value;
        }
    }
}

/// The colours of the 40010, by colour number: its three levels per gun (sheet 18), as
/// measured (grimware, see `ga.rs`). The 5 numbers that duplicate another give its colour.
pub const INKS_40010: [RgbLevels; 32] = [
    RgbLevels((43.2692, 49.0385, 41.8269)),
    RgbLevels((43.2692, 49.0385, 41.8269)),
    RgbLevels((0.0, 95.1923, 41.8269)),
    RgbLevels((95.1923, 95.1923, 42.7885)),
    RgbLevels((0.0, 0.9615, 41.8269)),
    RgbLevels((94.2308, 0.9615, 40.8654)),
    RgbLevels((0.0, 47.1154, 40.8654)),
    RgbLevels((95.1923, 49.0385, 41.8269)),
    RgbLevels((94.2308, 0.9615, 40.8654)),
    RgbLevels((95.1923, 95.1923, 42.7885)),
    RgbLevels((95.1923, 95.1923, 5.2885)),
    RgbLevels((100.0, 95.1923, 97.5962)),
    RgbLevels((95.1923, 1.9231, 2.4038)),
    RgbLevels((95.1923, 0.9615, 95.6731)),
    RgbLevels((95.1923, 49.0385, 5.2885)),
    RgbLevels((98.0769, 50.0, 97.5962)),
    RgbLevels((0.0, 0.9615, 41.8269)),
    RgbLevels((0.0, 95.1923, 41.8269)),
    RgbLevels((0.9615, 94.2308, 0.4808)),
    RgbLevels((5.7692, 95.1923, 94.7115)),
    RgbLevels((0.0, 0.9615, 0.4808)),
    RgbLevels((4.8077, 0.9615, 95.6731)),
    RgbLevels((0.9615, 47.1154, 0.4808)),
    RgbLevels((4.8077, 48.0769, 95.6731)),
    RgbLevels((41.3462, 0.9615, 40.8654)),
    RgbLevels((44.2308, 95.1923, 41.8269)),
    RgbLevels((44.2308, 96.1538, 1.4423)),
    RgbLevels((44.2308, 95.1923, 95.6731)),
    RgbLevels((42.3077, 0.9615, 0.4808)),
    RgbLevels((42.3077, 0.9615, 94.7115)),
    RgbLevels((43.2692, 48.0769, 0.4808)),
    RgbLevels((43.2692, 48.0769, 96.6346)),
];

/// The colours of the CPC+'s ASIC, by colour number: an ink of the CPC written to it becomes a
/// 12-bit palette entry, 16 levels per gun ("Extra CPC Plus Hardware Information", measured),
/// near the 40010's but not the same (its black is black, its half levels are 6 of 15).
const INKS_PLUS: [RgbLevels; 32] = {
    let mut inks = [RgbLevels::BLACK; 32];
    let mut colour = 0;
    while colour < 32 {
        let (red, green, blue) = crate::asic::INK_LEVELS[colour];
        inks[colour] = RgbLevels::of_nibbles(red, green, blue);
        colour += 1;
    }
    inks
};

/// The 40010: the schematic as drawn, and what the FITTED constants of [`GaKind`] say.
#[derive(Clone, Copy, Default, Debug, PartialEq, Eq)]
pub struct Ga40010;
impl GaKind for Ga40010 {
    type Plus = ();
    const PENS_LATE: bool = true;
}

/// The 40007 and the 40008.
///
/// FITTED, NOT FROM THE SCHEMATIC (they were not drawn): a mode 2 left during a byte stops
/// shifting its bits a tick sooner than on the 40010, and the bits gone read 1. Everything else
/// of the pixels is the 40010's: a steady picture, the mode changed at the same pixel, and a
/// mode 2 entered (from mode 0, 1 or 3) as on the 40010.
///
/// The ACCC (9.3.4.3 and 9.3.4.4, the drawings of their tables, pages 58 to 68) says the 40007
/// and 40008 are "ahead of 0.0625 µs" when they take the bits of the byte that make a pen, and
/// draws it only where mode 2 is left: mode 2 to 0 gives the pens (1, b1, 1, b3) where the
/// 40010 gives (0, b0, 0, b2) (four bits gone for five, the 1s are [`GaKind::SHIFTED_IN`]),
/// and the last pixel of mode 2 is b4 for b3; mode 2 to 1 gives (1, b3) (1, b2) for (0, b2)
/// (0, b1). From mode 0, 1 or 3 its tables are the 40010's.
///
/// How: the pixels run a period late ([`GaKind::PIXELS_LATE`]), and the mode taken meets them
/// where it meets the 40010's: a mode 2 left stops a pixel sooner in the byte. One entered
/// starts as late as the rest ([`GaKind::MODE_2_LATE`]).
///
/// Not modelled:
/// - the HSYNC's black a tick longer (ACCC 14.5.4; its tables of 9.3.4.3 draw it as the
///   40010's);
/// - a palette write one pixel sooner (from the same sentence of ACCC 9.1: no drawing of the
///   ACCC shows it on the 40007 and 40008; here a write lands as on the 40010);
/// - the 3 to 2 cell of the ACCC's drawing (page 64) where they lose bit 7 (its table, page
///   63, has none).
#[derive(Clone, Copy, Default, Debug, PartialEq, Eq)]
pub struct Ga40007_8;
impl GaKind for Ga40007_8 {
    type Plus = ();
    const PIXELS_LATE: u8 = 1;
    const MODE_2_LATE: bool = true;
    const PENS_LATE: bool = true;
    const SHIFTED_IN: u8 = 1;
    const TYPE: crate::ga::GateArrayType = crate::ga::GateArrayType::Ga40007_8;
}

/// The Gate Array inside the ASIC of the cost-down CPC (the 40226, whose CRTC is called 4).
///
/// FITTED, NOT FROM THE SCHEMATIC (only the 40010 was drawn): an ink written reaches mode 2's
/// pixels a tick later than on the 40010, the same pixels in modes 0 and 1. The ACCC (9.2.2,
/// the drawings of page 50, OUTI, OUT (C) and OUT (n) on the Gate Array) has the colour of
/// mode 2 change on pixel 152 on the 40010, the first of its byte, a tick before mode 0's pixel
/// 38, and on pixel 153 on the 40226, with mode 0's. The inks are read a period late
/// ([`GaKind::INKS_LATE`]): only mode 2, a pixel a tick, shows it.
///
/// The mode is taken a microsecond after the 40010's ([`GaKind::MODE_TICKS`]): the ACCC's table of
/// the pens a byte then shows (9.3.4.5) comes out whole with 17 ticks, and with no other number.
///
/// Not modelled: the HSYNC's black ends a tick sooner here than the ACCC draws it, which has one
/// pixel of the old mode before the new one and not two (as AMSpiriT, Shaker AR).
#[derive(Clone, Copy, Default, Debug, PartialEq, Eq)]
pub struct CostDownAsicGa;
impl GaKind for CostDownAsicGa {
    type Plus = ();
    const VSYNC_COUNT_SETTLES: bool = false;
    const INKS_LATE: bool = true;
    const HSYNC_BLACK_TICKS: usize = Self::VBLANK_BLACK_TICKS + 1;
    const VBLANK_BLACK_TICKS: usize = Ga40010::VBLANK_BLACK_TICKS + 1
        + (crate::ga::CRTC4_SYNC_BLACK_LAG_TICKS - crate::ga::SYNC_BLACK_LAG_TICKS);
    const MODE_TICKS: u8 = 17;
}

/// The Gate Array inside the ASIC of the CPC+ (whose CRTC is called 3), with the CPC+'s video
/// beside it ([`PlusVideo`]).
///
/// FITTED, NOT FROM THE SCHEMATIC (only the 40010 was drawn):
/// - an `IN` from its port writes the byte left on the bus (see `asic::Asic::drive_data`);
/// - with the lock open, `&A0`-`&BF` is RMR2, not the RMR;
/// - its pixels are pens, coloured by the CPC+'s video ([`PLUS_PEN_TICKS`]);
/// - the R52 interrupts are off while PRI is set, and the raster interrupt (asked by the
///   ASIC's registers, see `asic::Asic::microsecond`) pulls /INT too;
/// - the mode is taken a little less than a microsecond after the 40010's
///   ([`GaKind::MODE_TICKS`]), for the pens first and for their rate two ticks later
///   ([`GaKind::RATE_LATE`]). From Shaker AR, whose HSYNC of two characters ends just before a
///   byte: on a photographed CPC+ and on AMSpiriT, one pixel of the old mode, then the byte in
///   the new one. From mode 0 to 2, its first bit is 4 pixels wide (a dotted column on the
///   photo): every pixel is AMSpiriT's with these two numbers, and with no single one.
///
/// Not modelled: from mode 2 to 0, the new pens are the ones of a register shifted once less than
/// AMSpiriT's: 1 pixel of the old mode, 1 of pen 15, 3 of 7 and 4 of 5 where it has 1, 2 of 7 and
/// 6 of 5. (ACE-DL is no reference for that test: its picture is not the photo's.)
#[derive(Clone, Copy, Default, Debug, PartialEq, Eq)]
pub struct PlusAsicGa;
impl GaKind for PlusAsicGa {
    type Plus = PlusVideo;
    const VSYNC_COUNT_SETTLES: bool = false;
    const HSYNC_BLACK_TICKS: usize = Self::VBLANK_BLACK_TICKS + 1;
    const VBLANK_BLACK_TICKS: usize = Ga40010::VBLANK_BLACK_TICKS + 1
        + (crate::ga::CRTC3_SYNC_BLACK_LAG_TICKS - crate::ga::SYNC_BLACK_LAG_TICKS);
    const MODE_TICKS: u8 = 14;
    const RATE_LATE: bool = true;
    const INKS: [RgbLevels; 32] = INKS_PLUS;
}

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

/// The ticks between the character a board gives [`Ga::shortcut_character`] and the tick its first
/// pen takes its colour, [`INK_TICKS`] before it is on the RGB pins. Measured
/// against the chip's own path (the RAM's strobe, the buffer, the shift register and the
/// colour's flip-flops) on steady screens in the three modes and on inks written at every
/// place of a line (`tests/precision.rs`), so that a picture made a character at a time
/// stands where the chip's does (mode 2 a tick sooner, see [`Ga::shortcut_character`]).
pub const CHARACTER_TICKS: usize = 4;

/// How many ticks after the board gives a character of the picture the chip's video buffer
/// takes its first byte, and its second one, each with the DISPEN of that tick (sheet 9, see
/// `Ga::settle_cas`): a DISPEN that moves until then is the one the byte is shown with (see
/// [`Ga::shortcut_bytes_again`]).
pub const BUFFER_TICKS: (usize, usize) = (1, 6);

/// The ticks between a pen taking its colour in [`Ga::shortcut_tick_without_pixels`] and the colour on
/// the RGB pins, on the 40010: those of the chip's own path, where the pen reads the inks
/// before the period's write, then goes through the colour's two flip-flops
/// ([`COLOUR_FLIP_FLOP_TICKS`]) and [`GaKind::COLOUR_TICKS`] (7 on the 40010). A chip whose
/// pixels run late has its colours out as many ticks sooner (`Ga::SHORTCUT_INK_TICKS`), its
/// characters given as many ticks later: a steady picture stands where the 40010's does, and
/// an ink written reaches pixels that many ticks sooner.
const INK_TICKS: usize = Ga40010::COLOUR_TICKS + COLOUR_FLIP_FLOP_TICKS;
/// See [`INK_TICKS`].
const COLOUR_FLIP_FLOP_TICKS: usize = 2;

/// In [`Characters::pens`]: no pen (the chip was not given a character), the border, and the
/// flag of a tick inside a pixel (the colour's flip-flops keep theirs: sheet 13).
const NO_PEN: u8 = 0xff;
/// The border's colour number when the chip is powered.
const RESET_BORDER: u8 = 0x10;
/// The ticks of a pixel in each mode, as a shift: the shift register moves once per pixel.
const MODE_SHIFTS: [usize; 4] = [2, 1, 0, 2];
const BORDER_PEN: u8 = 16;
const SAME_PIXEL: u8 = 0x80;
/// FITTED, to the picture of the ticks: the ticks the CPC+'s characters are given sooner than
/// [`CHARACTER_TICKS`] says, in every mode (its pixels are a tick sooner than the 40010's, and
/// its mode 2 where its other modes are: see [`PLUS_PEN_TICKS`] and `Ga::clock_pixels`).
const PLUS_CHARACTER_SOONER: usize = 1;

/// The pens of the characters a board gave [`Ga::shortcut_character`], on their way to the RGB pins:
/// one per tick, `at` the next to take its colour (from the inks as they are on that tick, as
/// the chip's own path has it: an ink written inside a character is seen where it is written),
/// `colour` the one of the pixel, `colours` those on their [`INK_TICKS`] to the pins (a byte
/// each, the last in the low one).
///
/// `given`: the last characters given, for a mode taken while their pens are on their way
/// ([`Ga::shortcut_mode_taken`]); `next` the one the next character is kept in.
///
/// `detail`: the board wants the picture of the ticks where a character at a time does not
/// give it ([`Ga::keep_detail`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Characters {
    pens: [u8; 64],
    given: [Given; 4],
    next: u8,
    at: u8,
    colour: u8,
    colours: u128,
    detail: bool,
}

/// A character given to [`Ga::shortcut_character`]: where its 16 pens start in
/// [`Characters::pens`] as modes 0, 1 and 3 place them (mode 2 has them a tick sooner), its
/// two bytes (`None`: the border) and the mode it was decoded in.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Given {
    start: u8,
    bytes: (Option<u8>, Option<u8>),
    /// The bytes under the border, where a CPC+ was told them ([`Ga::shortcut_under_border`]).
    under: (u8, u8),
    mode: u8,
    /// Its pens are in [`PlusVideo::raw`] ([`Characters::shortcut_raw_pens`]).
    raw: bool,
}

/// The pen of the tick `tick` of the 8 of a byte given in `mode` (`None`: the border), as the
/// short cuts first make it ([`Ga::shortcut_character`]).
#[inline(always)]
const fn given_pen(byte: Option<u8>, mode: usize, tick: usize) -> u8 {
    let pen = match byte {
        // (a pixel lasts 4 ticks in modes 0 and 3, 2 in mode 1, 1 in mode 2: the shift
        // register moves once per pixel)
        Some(byte) => PENS[mode][(byte << (tick >> MODE_SHIFTS[mode])) as usize],
        None => BORDER_PEN,
    };
    // (the colour's flip-flops take a pen every other tick in modes 0, 1 and 3: an ink
    // written inside a pixel of mode 0 is seen on its second half)
    let inside = (mode != 2) as usize;
    pen | if tick & inside != 0 { SAME_PIXEL } else { 0 }
}

/// [`given_pen`] on the 8 ticks of each byte, and last of the border, in each mode.
static GIVEN_PENS: [[[u8; 8]; 257]; 4] = {
    let mut table = [[[0; 8]; 257]; 4];
    let mut mode = 0;
    while mode < 4 {
        let mut byte = 0;
        while byte <= 256 {
            let mut tick = 0;
            while tick < 8 {
                let given = if byte < 256 { Some(byte as u8) } else { None };
                table[mode][byte][tick] = given_pen(given, mode, tick);
                tick += 1;
            }
            byte += 1;
        }
        mode += 1;
    }
    table
};

/// The pens of a character's two bytes in `mode`, a tick each ([`given_pen`]).
#[inline(always)]
fn given_pens(bytes: (Option<u8>, Option<u8>), mode: usize) -> [u8; 16] {
    let of = |byte: Option<u8>| &GIVEN_PENS[mode][byte.map_or(256, usize::from)];
    let mut pens = [0; 16];
    pens[..8].copy_from_slice(of(bytes.0));
    pens[8..].copy_from_slice(of(bytes.1));
    pens
}

impl Given {
    /// No character was given: no pen starts there.
    const NONE: Self = Given { start: u8::MAX, bytes: (None, None), under: (0, 0), mode: 0, raw: false };

    /// Where the pen at `index` of [`Characters::pens`] is among the 16 of this character,
    /// if it is one of them.
    fn place_of(&self, index: usize) -> Option<usize> {
        // (mode 2 has its pens a tick sooner)
        let start = usize::from(self.start).wrapping_sub(usize::from(self.mode == 2));
        let place = index.wrapping_sub(start) & 63;
        (self.start < 64 && place < 16).then_some(place)
    }
}

impl Characters {
    /// The 16 pens from the next one to take its colour, that one in the low byte.
    #[inline(always)]
    fn ahead(&self) -> u128 {
        let at = usize::from(self.at & 63);
        // (read at once where the ring does not wrap under them)
        let pens = match self.pens.get(at..at + 16) {
            Some(pens) => pens.try_into().expect("16 pens"),
            None => std::array::from_fn(|tick| self.pens[(at + tick) & 63]),
        };
        u128::from_le_bytes(pens)
    }

    /// The first `periods` pens of `ahead` ([`Self::ahead`]) took their colours.
    #[inline(always)]
    fn gone(&mut self, ahead: u128, periods: usize) {
        let taken = if periods == 16 { u128::MAX } else { (1 << (8 * periods)) - 1 };
        put_in_ring(&mut self.pens, usize::from(self.at), (ahead | taken).to_le_bytes());
        self.at = self.at.wrapping_add(periods as u8);
    }

    /// The screen's pens of the characters given that are not in `raw` yet, put there from
    /// their bytes (those under the border too, where they were told): a CPC+ needs them where
    /// SSCR is written or a mode is taken while they are on their way, which is not worth a
    /// copy of each character given.
    ///
    /// SHORTCUT: only at the precision of a NOP, never on the ticks.
    fn shortcut_raw_pens(&mut self, _permit: Shortcuts, raw: &mut RawPens) {
        // (the oldest first)
        for back in (1..=4).rev() {
            let given = &mut self.given[usize::from(self.next.wrapping_sub(back)) & 3];
            if given.raw || given.start >= 64 {
                continue;
            }
            given.raw = true;
            let (mode, start) = (usize::from(given.mode & 3), usize::from(given.start));
            let pens = std::array::from_fn(|tick| {
                let (byte, under) = if tick < 8 {
                    (given.bytes.0, given.under.0)
                } else {
                    (given.bytes.1, given.under.1)
                };
                let border = if byte.is_none() { BORDER_PEN } else { 0 };
                border | given_pen(Some(byte.unwrap_or(under)), mode, tick & 7) & 15
            });
            put_in_ring(&mut raw.0, start + 64 - PLUS_CHARACTER_SOONER, pens);
        }
    }

    /// The pen at `index`, decoded again from the byte of its character in the `mode` just
    /// taken: what a table gives, once per pen, where the chip's own path would be clocked
    /// (see [`Ga::shortcut_mode_taken`]). The byte was shifted at its old mode's rate until
    /// `changed_at` (a tick of the byte, set by the first pen decoded again: two ticks after
    /// it, the time the chip's shift register takes to follow the mode), and at the new
    /// one's since: a rate shifts on fixed ticks of the byte. `shifted_in`: what the chip
    /// shifts in ([`GaKind::SHIFTED_IN`]).
    fn decoded_again(
        &self,
        index: usize,
        mode: usize,
        shifted_in: u8,
        changed_at: &mut Option<usize>,
    ) -> u8 {
        let Some((given, place)) =
            self.given.iter().find_map(|given| Some((given, given.place_of(index)?)))
        else {
            return self.pens[index];
        };
        let tick = place & 7;
        let (before, shift) = (MODE_SHIFTS[usize::from(given.mode & 3)], MODE_SHIFTS[mode]);
        let changed = match *changed_at {
            Some(changed) if tick != 0 => changed,
            None => *changed_at.insert(tick + 2),
            Some(changed) => *changed_at.insert(changed.saturating_sub(8)),
        };
        let same_pixel = if mode != 2 && tick & 1 != 0 { SAME_PIXEL } else { 0 };
        let Some(byte) = (if place < 8 { given.bytes.0 } else { given.bytes.1 }) else {
            return BORDER_PEN | same_pixel;
        };
        let shifts = if tick < changed {
            tick >> before
        } else {
            (changed >> before) + (tick >> shift) - (changed >> shift)
        };
        let filled = if shifted_in != 0 { 0xffu16 } else { 0 };
        let shifted = (u16::from(byte) << 8 | filled) << shifts.min(8) >> 8;
        PENS[mode][usize::from(shifted as u8)] | same_pixel
    }

    /// The byte of the characters given whose first pen is at `index` (see [`Given`]), as
    /// the video buffer has it when the shift register takes it: the byte, and the DISPEN it
    /// was fetched with. `None` for a byte that was not given.
    fn buffered_for(&self, index: usize) -> Option<(u8, bool)> {
        for given in self.given.iter().filter(|given| given.start < 64) {
            let (byte, under) = match index.wrapping_sub(usize::from(given.start)) & 63 {
                0 => (given.bytes.0, given.under.0),
                8 => (given.bytes.1, given.under.1),
                _ => continue,
            };
            return Some(byte.map_or((under, false), |byte| (byte, true)));
        }
        None
    }
}

impl Default for Characters {
    fn default() -> Self {
        Characters {
            pens: [NO_PEN; 64],
            given: [Given::NONE; 4],
            next: 0,
            at: 0,
            colour: NO_COLOUR,
            // (a chip just powered shows its border after 8 ticks: the one of its reset, in
            // the colour's two flip-flops while its sequencer is brought to its period)
            colours: u128::from_ne_bytes([NO_COLOUR; 16]) << 16 | RESET_BORDER as u128 * 0x0101,
            detail: false,
        }
    }
}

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

/// The chip without its picture: what a board runs when the picture is made a character at a
/// time (the board stepped at the precision of a NOP, see `bemu_core`'s `Precision::Nop`).
///
/// Everything the Z80 can see and everything the monitor's sync is made of is the chip's own
/// logic, period by period, in the functions the full chip uses: the sequencer and its
/// clocks, the registers, the interrupt counter and its acknowledge, the counts of the HSYNC
/// and of the lines after the VSYNC, the mode taken at the HSYNC's end, the black of the
/// syncs. What is left out is what only the pixels read: the shift register and the video
/// control (sheets 10 and 11), the colour's flip-flops (sheets 13 and 18), /CAS and the
/// buffer it clocks (sheets 7 and 9). None of it is read by what is kept.
///
/// The picture is then made of the characters the board gives ([`Ga::shortcut_character`]): the two
/// bytes of a character, 16 ticks of pens at a time, each given its colour by the inks of its
/// own tick, each byte with the DISPEN of its half of the character (the one a write to the
/// CRTC leaves it with before the chip takes the byte: [`Ga::shortcut_bytes_again`]). A mode
/// taken while a byte is displayed is another matter ([`Ga::shortcut_mode_taken`]); what is
/// not followed is a write to the CRTC that moves its address inside a character.
impl<V: GaKind> Ga<V> {
    /// One period on the board without the pixels (see above): [`Chip::execute_tick`] for
    /// the rest of the chip.
    ///
    /// `drive`: the output pins are written. The board reads the chip's outputs from its state
    /// (`GaLike`'s `ga_cclk` and the others, which are what [`Self::drive_outputs`] writes): the
    /// pins themselves only have to be right where the machine's state is looked at, at the end
    /// of an instruction. A period that is not the last of one leaves them as they are.
    ///
    /// SHORTCUT: only at the precision of a NOP, never on the ticks.
    pub fn shortcut_tick_without_pixels(&mut self, permit: Shortcuts, drive: bool) {
        // (a mode taken inside the display: the only event of the chip's logic the characters
        // given have to hear of. To be read where the monitor's HSYNC starts, once the chip is
        // no longer clocked on every tick.)
        let mode = self.shown_mode;
        self.clock_with(permit);
        if self.shown_mode != mode {
            self.shortcut_mode_taken(permit, mode);
        }
        if drive {
            self.drive_outputs();
        }
        self.save_pins_state();
    }

    /// The colour of this period, of the characters given: the pen of the period takes its
    /// colour from the inks as they are now, kept for the pixel, then the time the chip's own
    /// colours take.
    ///
    /// SHORTCUT: only at the precision of a NOP, never on the ticks.
    #[inline(always)]
    fn shortcut_colour_of_period(&mut self, permit: Shortcuts, plus_tick: bool) -> u8 {
        // (the CPC+: its video's tick first, as on the ticks; `plus_tick` false where nothing
        // is on its way in it, see `AsicVideo::on_its_way`)
        let characters = &mut self.characters;
        if plus_tick {
            if let Some(plus) = self.plus.get_mut() {
                plus.shortcut_tick(permit);
                if plus.scrolled_with != plus.video.sscr {
                    // (the pen that takes its colour on a period went through the soft scroll
                    // on an earlier one)
                    const SCROLLED: usize = PLUS_PEN_TICKS - PLUS_SPRITE_LEAD_TICKS;
                    let from = usize::from(characters.at) + SCROLLED;
                    characters.shortcut_raw_pens(permit, &mut plus.raw);
                    plus.shortcut_pens_again(permit, &mut characters.pens, from);
                }
            }
        }
        let at = usize::from(characters.at & 63);
        characters.at = characters.at.wrapping_add(1);
        let pen = std::mem::replace(&mut characters.pens[at], NO_PEN);
        if let Some(plus) = self.plus.get_mut() {
            // (the CPC+: a palette entry, which its video colours as it goes out)
            characters.colour = plus.shortcut_entry(permit, pen, at);
        } else if pen == NO_PEN {
            // (no character given for this period: the chip was just powered, or its picture
            // was made on the ticks until now)
            characters.colour = self.border;
        } else if pen & SAME_PIXEL == 0 {
            characters.colour = if pen == BORDER_PEN {
                self.border
            } else if V::INKS_LATE {
                // (those of a period before, see `GaKind::INKS_LATE`)
                self.inks_late[usize::from(pen & 15)]
            } else {
                self.inks[usize::from(pen & 15)]
            };
        }
        if V::INKS_LATE {
            self.inks_late = self.inks;
        }
        characters.colours = characters.colours << 8 | u128::from(characters.colour);
        (characters.colours >> (8 * Self::SHORTCUT_INK_TICKS)) as u8
    }

    /// The ticks from a pen of the characters given taking its colour to that colour on the
    /// RGB pins: the chip's own (see [`INK_TICKS`]: 9 on the 40010, 8 on the 40007 and 40008,
    /// whose pixels run a period late); on the CPC+, whose pens take the sprite in front of
    /// them then, [`PLUS_SPRITE_LEAD_TICKS`]. The characters are given as many ticks later
    /// than [`INK_TICKS`] says, see [`Self::shortcut_character`].
    const SHORTCUT_INK_TICKS: usize = if <V::Plus as PlusPart>::PLUS {
        PLUS_SPRITE_LEAD_TICKS
    } else {
        V::COLOUR_TICKS + COLOUR_FLIP_FLOP_TICKS
    };

    /// Whether a period leaves the chip's sync and interrupt outputs as they are, with `hsync`
    /// and `vsync` on its pins: the two are the levels it had, each has gone through the
    /// histories of [`Outputs`] (as the level of /INT and the black of the lines after a
    /// VSYNC), there is no acknowledge, and the monitor's HSYNC stays as it is: out of an
    /// HSYNC, or in one whose next CCLK does not move it. An I/O request moves nothing either,
    /// but on the period a register of the chip is written on ([`GaKind::REGISTER_PERIOD`]):
    /// that one is for [`Self::shortcut_tick_without_pixels`]. Only the sequencer,
    /// what the Z80's memory cycles move, the count of CCLKs in the HSYNC and the colours then
    /// change, which is what [`Self::shortcut_half`] then does in one step.
    ///
    /// SHORTCUT: only at the precision of a NOP, never on the ticks.
    #[inline(always)]
    pub fn shortcut_is_steady(&self, permit: Shortcuts, hsync: bool, vsync: bool) -> bool {
        let out = &self.out;
        let levels = self.history_levels(hsync);
        self.shortcut_keeps_its_levels(permit, hsync, vsync, true)
            & (out.black == if levels.hsync { u32::MAX } else { 0 })
            & (out.hsync == if levels.hsync { 0xff } else { 0 })
            & (out.monitor == if levels.monitor { 0xff } else { 0 })
            & (out.int == if levels.int { 0xff } else { 0 })
            & (out.vblank == if levels.lines { u32::MAX } else { 0 })
    }

    /// Whether the four periods of the quarter to come leave the chip's outputs as they are
    /// though a level is on its way through the histories of [`Outputs`]: what
    /// [`Self::shortcut_is_steady`] says of the rest of the chip, and no step of a history
    /// comes to a place an output is read at. The quarter is then a steady one whose histories
    /// go on ([`Self::shortcut_steady_half`]).
    ///
    /// SHORTCUT: only at the precision of a NOP, never on the ticks.
    #[inline(always)]
    pub fn shortcut_coasts(&self, permit: Shortcuts) -> bool {
        /// `history` keeps its level at `place` as four more of `level` come in.
        #[inline(always)]
        fn kept(history: u32, level: bool, place: usize) -> bool {
            let coming = u64::from(history) << 4 | if level { 0xf } else { 0 };
            matches!(coming >> place & 0x1f, 0 | 0x1f)
        }
        let p = self.inputs();
        let out = &self.out;
        let levels = self.history_levels(p.hsync());
        self.shortcut_keeps_its_levels(permit, p.hsync(), p.vsync(), self.period == 9)
            // (the HSYNC taken in, and gone past the steps the monitor's syncs look at)
            && out.hsync & 3 == if levels.hsync { 3 } else { 0 }
            && kept(out.black, levels.hsync, V::HSYNC_BLACK_TICKS)
            && kept(out.monitor.into(), levels.monitor, usize::from(V::SYNC_TICKS))
            && kept(out.vblank, levels.lines, V::VBLANK_BLACK_TICKS)
            && kept(out.int.into(), levels.int, usize::from(V::INTERRUPT_RIPPLE_PERIODS))
    }

    /// Two periods more in the histories of [`Outputs`], of a chip whose levels stay.
    ///
    /// SHORTCUT: only at the precision of a NOP, never on the ticks.
    #[inline(always)]
    fn shortcut_histories_go_on(&mut self, _permit: Shortcuts) {
        let levels = self.history_levels(self.inputs().hsync());
        let two = |level: bool| if level { 3 } else { 0 };
        let out = &mut self.out;
        out.black = out.black << 2 | two(levels.hsync);
        out.hsync = out.hsync << 2 | two(levels.hsync) as u8;
        out.monitor = out.monitor << 2 | two(levels.monitor) as u8;
        out.vblank = out.vblank << 2 | two(levels.lines);
        out.int = out.int << 2 | two(levels.int) as u8;
    }

    /// The levels a period puts in the histories of [`Outputs`], the HSYNC on the pin being
    /// taken in.
    #[inline(always)]
    fn history_levels(&self, hsync: bool) -> HistoryLevels {
        HistoryLevels {
            hsync,
            monitor: self.hcount & 4 != 0,
            lines: self.vcount & 0b11100 != 0b11100,
            int: self.int_n,
        }
    }

    /// [`Self::shortcut_is_steady`], but for the histories; `counts`: the count of CCLKs in the
    /// HSYNC has to stay in its place at the next one.
    ///
    /// SHORTCUT: only at the precision of a NOP, never on the ticks.
    #[inline(always)]
    fn shortcut_keeps_its_levels(
        &self,
        _permit: Shortcuts,
        hsync: bool,
        vsync: bool,
        counts: bool,
    ) -> bool {
        let p = self.inputs();
        let out = &self.out;
        let monitor = self.hcount & 4 != 0;
        // (the monitor's HSYNC is the third bit of the count, and the fourth ends it)
        let count_keeps_it = if hsync {
            !counts || (hcount_after_cclk(self.hcount) ^ self.hcount) & 0b1100 == 0
        } else {
            self.hcount == 0
        };
        // (the CPC+: no interrupt waits for its line's end)
        let waits = self.plus.get().is_some_and(|plus| plus.interrupt_wait > 0);
        (hsync == p.hsync())
            & (hsync == p.hsync_at_clock())
            & (vsync == p.vsync())
            & (p.iorq_n() | p.m1_n())
            & !waits
            & !self.int_ack
            & !self.irq_reset
            & !self.vsync_rose
            & count_keeps_it
            & (self.mode_sync != monitor)
            & (self.mode_wait == 0)
            & (out.early == 0)
            & (out.pins == u8::from(hsync) * 0b011 | u8::from(vsync) << 2)
    }

    /// Two periods of the chip, the ones that follow a move of the Z80's pins (which the board
    /// has put on the chip's): the `first` two of a quarter of a microsecond, after the Z80's
    /// T-state, or its last two, after the fall of the Z80's clock. The CRTC's HSYNC and VSYNC
    /// are the ones on the chip's pins already. The
    /// `character` the board gives is taken between the two (see [`Self::shortcut_character`]).
    ///
    /// Where the chip [`Self::shortcut_is_steady`] they are one step:
    ///
    /// - what the Z80's pins move at once ([`Self::inputs_moved`]);
    /// - the sequencer, two periods on, and its flip-flops, which are a function of the period
    ///   ([`Self::CLOCKS`]); /M1 taken at the rise of /PHI, which is in the first two; what
    ///   the fall of CCLK clocks, where it falls;
    /// - the colour of each of the two periods.
    ///
    /// The histories of the outputs are left alone then: they are made of one level. Where a
    /// sync is on its way through them, or a register is written on one of the two, the two
    /// periods are two [`Self::shortcut_tick_without_pixels`].
    ///
    /// The output pins are not written (see [`Self::shortcut_drive`]). Given back: what the
    /// chip shows and the syncs it sends before each of the two periods (a tick's output), and
    /// its /INT pin between the two.
    ///
    /// SHORTCUT: only at the precision of a NOP, never on the ticks.
    #[inline(always)]
    pub fn shortcut_half(&mut self, permit: Shortcuts, first: bool,
        character: Option<((Option<u8>, Option<u8>), (u16, u16))>,
    ) -> ([(RgbLevels, (bool, bool)); 2], bool) {
        // (/PHI rises on the second period of a quarter; CCLK falls on period 10)
        const {
            let mut period = 0;
            while period < 16 {
                let rises = Self::CLOCKS[(period + 1) & 15] & clocks::PHI_N != 0
                    && Self::CLOCKS[period] & clocks::PHI_N == 0;
                assert!(rises == (period % 4 == 2));
                assert!((Self::EDGES[period] & EDGE_CCLK_FELL != 0) == (period == 10));
                period += 1;
            }
        };
        debug_assert!(!self.settles_whole());
        debug_assert_eq!(self.period % 4, if first { 1 } else { 3 });
        debug_assert_eq!(self.clocks, Self::CLOCKS[usize::from(self.period)]);
        let p = self.inputs();
        const { assert!(V::REGISTER_PERIOD == 0) };
        let written = self.period == 15 && self.is_addressed(p);
        if written || !self.shortcut_is_steady(permit, p.hsync(), p.vsync()) {
            let before = (self.rgb_levels(), self.monitor_sync());
            self.shortcut_tick_without_pixels(permit, false);
            let between = (self.rgb_levels(), self.monitor_sync());
            let int_n = self.int_pin_n();
            if let Some((bytes, beam)) = character {
                self.shortcut_character(permit, bytes, beam);
            }
            self.shortcut_tick_without_pixels(permit, false);
            return ([before, between], int_n);
        }
        let mode = self.shown_mode;
        self.inputs_moved();
        self.pins.0 = self.pins.1;
        if first {
            self.m1_seen = p.m1_n();
            if self.period == 9 {
                // the fall of CCLK (see `clock_edges`): a CCLK more in an HSYNC, which leaves
                // the monitor's HSYNC where it is (see `shortcut_is_steady`)
                self.cclk_fell(p);
                self.settle_hsync_count(p);
            }
        }
        self.irq_reset = false;
        self.period = (self.period + 2) & 15;
        self.clocks = Self::CLOCKS[usize::from(self.period)];
        debug_assert_eq!(self.shown_mode, mode, "no mode is taken while the chip is steady");

        let black = self.is_black();
        let sync = self.monitor_sync();
        let before = (self.rgb_levels(), sync);
        let colour = self.shortcut_colour_of_period(permit, true);
        self.shortcut_show(permit, Self::shown_of(colour, black));
        let between = (self.rgb_levels(), sync);
        if let Some((bytes, beam)) = character {
            self.shortcut_character(permit, bytes, beam);
        }
        let colour = self.shortcut_colour_of_period(permit, true);
        self.shortcut_show(permit, Self::shown_of(colour, black));
        ([before, between], self.int_pin_n())
    }

    /// What goes out from this period on (`None`: black), the period's colour once made. The
    /// CPC+: a palette entry.
    ///
    /// SHORTCUT: only at the precision of a NOP, never on the ticks.
    #[inline(always)]
    fn shortcut_show(&mut self, _permit: Shortcuts, shown: Option<u8>) {
        self.out.shown = shown;
        if let Some(plus) = self.plus.get_mut() {
            plus.shown = shown;
        }
    }

    /// The levels on the RGB pins for what goes out: [`Self::levels_of`], and on the CPC+ the
    /// colour its palette shows the entry with now.
    ///
    /// SHORTCUT: only at the precision of a NOP, never on the ticks.
    #[inline(always)]
    fn shortcut_levels(&self, _permit: Shortcuts, shown: Option<u8>) -> RgbLevels {
        match (shown, self.plus.get()) {
            (Some(entry), Some(plus)) => plus.video.rgb(usize::from(entry & 31)),
            _ => Self::levels_of(shown),
        }
    }

    /// Two periods of a chip that [`Self::shortcut_is_steady`], nothing of it looked at
    /// meanwhile: the sequencer and its flip-flops, and what the fall of CCLK clocks where it
    /// falls (the `first` two periods of the quarter that starts on period 9). The same two
    /// periods as [`Self::shortcut_half`], less what the board then does once for all the
    /// periods that passed: the Z80's pins ([`Self::shortcut_inputs_settled`]) and the colours
    /// ([`Self::shortcut_row`]).
    ///
    /// A chip that is steady before a fall of CCLK stays so until the next one: only that
    /// fall moves what the steadiness is made of. One that `coasts` ([`Self::shortcut_coasts`])
    /// is asked again before each quarter.
    ///
    /// SHORTCUT: only at the precision of a NOP, never on the ticks.
    #[inline(always)]
    pub fn shortcut_steady_half(&mut self, permit: Shortcuts, first: bool, coasts: bool) {
        debug_assert!(!self.settles_whole());
        debug_assert_eq!(self.period % 4, if first { 1 } else { 3 });
        if first && self.period == 9 {
            let p = self.inputs();
            debug_assert!(coasts || self.shortcut_is_steady(permit, p.hsync(), p.vsync()));
            let mode = self.shown_mode;
            self.cclk_fell(p);
            self.settle_hsync_count(p);
            debug_assert_eq!(self.shown_mode, mode, "no mode is taken while the chip is steady");
        }
        if coasts {
            self.shortcut_histories_go_on(permit);
        }
        self.period = (self.period + 2) & 15;
        self.clocks = Self::CLOCKS[usize::from(self.period)];
    }

    /// Whether a chip that [`Self::shortcut_is_steady`] stays so when it takes the byte `d` in
    /// a register: a pen, an ink, the mode to come and the ROMs move none of its syncs. The
    /// reset of the interrupt counter does, and a mode shown at once ([`Self::mode_is_open`]) is
    /// another matter.
    ///
    /// SHORTCUT: only at the precision of a NOP, never on the ticks.
    #[inline(always)]
    pub fn shortcut_takes_quietly(&self, _permit: Shortcuts, d: u8) -> bool {
        const INTERRUPT_RESET: u8 = 0x10;
        d >> 6 != 2
            || d & INTERRUPT_RESET == 0 && (!self.mode_is_open() || d & 3 == self.shown_mode)
    }

    /// The byte `d` of the Z80's I/O request, taken in the register it is for by a chip that is
    /// steady ([`Self::shortcut_is_steady`] or [`Self::shortcut_coasts`]) and stays so
    /// ([`Self::shortcut_takes_quietly`]). Between the two halves of the quarter: the latches
    /// open in the first of the two periods to come, whose pen already takes its colour from
    /// them, the picture of the periods before being made ([`Self::shortcut_row`]). Not on the
    /// CPC+, whose palette takes an ink some ticks later.
    ///
    /// SHORTCUT: only at the precision of a NOP, never on the ticks.
    #[inline(always)]
    pub fn shortcut_takes(&mut self, permit: Shortcuts, d: u8) {
        const { assert!(V::REGISTER_PERIOD == 0) };
        debug_assert!(!<V::Plus as PlusPart>::PLUS && self.period == 15);
        debug_assert!(self.shortcut_takes_quietly(permit, d));
        self.write(d);
    }

    /// The four periods of `quarters` quarters of a chip that [`Self::shortcut_is_steady`]:
    /// [`Self::shortcut_steady_half`] twice for each. Out of an HSYNC, if its CCLK falls in them.
    ///
    /// SHORTCUT: only at the precision of a NOP, never on the ticks.
    #[inline]
    pub fn shortcut_steady_quarters(&mut self, permit: Shortcuts, quarters: u16) {
        debug_assert!(self.shortcut_is_steady_now(permit));
        debug_assert_eq!(self.period % 4, 1);
        // (out of an HSYNC, the falls of CCLK after the first find what it left)
        if u16::from((9u8.wrapping_sub(self.period) & 15) / 4) < quarters {
            debug_assert!(!self.inputs().hsync());
            self.cclk_fell(self.inputs());
            self.settle_hsync_count(self.inputs());
        }
        self.period = ((u16::from(self.period) + 4 * quarters) & 15) as u8;
        self.clocks = Self::CLOCKS[usize::from(self.period)];
    }

    /// The READY pin on the period `period`, whatever the one the chip is on.
    ///
    /// SHORTCUT: only at the precision of a NOP, never on the ticks.
    #[inline(always)]
    pub fn shortcut_ready_at(&self, _permit: Shortcuts, period: u8) -> bool {
        Self::CLOCKS[usize::from(period & 15)] & clocks::READY != 0
    }

    /// Whether a read of the memory at `address` reaches a ROM, for an address that is not on
    /// the chip's pins.
    ///
    /// SHORTCUT: only at the precision of a NOP, never on the ticks.
    #[inline(always)]
    pub fn shortcut_rom_at(&self, _permit: Shortcuts, address: u16) -> bool {
        self.rom_in((address >> 14) as u8)
    }

    /// Whether the chip is steady with the CRTC's lines it has on its pins (see
    /// [`Self::shortcut_is_steady`]).
    ///
    /// SHORTCUT: only at the precision of a NOP, never on the ticks.
    #[inline(always)]
    pub fn shortcut_is_steady_now(&self, permit: Shortcuts) -> bool {
        let p = self.inputs();
        self.shortcut_is_steady(permit, p.hsync(), p.vsync())
    }

    /// What the chip shows on `periods` ticks in a row, the periods of
    /// [`Self::shortcut_steady_half`] whose colours were left to do: the output of each tick
    /// (what the chip showed before it), written in `row`, and the syncs it sends through them.
    /// No sequencer and no pixel chain here: the pens of the characters given, each with its
    /// ink, one after the other.
    ///
    /// True when the ticks all show the same thing (`row[0]`, the only one written then): the
    /// border, the black of a blanking, the paper of a text screen. It is found without going
    /// through the pens one by one, see [`Self::shortcut_one_colour`].
    ///
    /// SHORTCUT: only at the precision of a NOP, never on the ticks.
    #[inline(always)]
    pub fn shortcut_row(
        &mut self,
        permit: Shortcuts,
        periods: usize,
        row: &mut [RgbLevels; 16],
    ) -> (bool, (bool, bool)) {
        debug_assert!((1..=16).contains(&periods));
        // (one level while the chip is steady)
        let black = self.is_black();
        let mut shown = self.out.shown;
        // (the CPC+: a write on its way to the palette, or a CPU access to the ASIC's sprite
        // read, lands on one of these ticks)
        let lands = self.plus.get().is_some_and(|plus| plus.shortcut_on_its_way(permit));
        if lands {
            for slot in &mut row[..periods] {
                *slot = self.shortcut_levels(permit, shown);
                let colour = self.shortcut_colour_of_period(permit, true);
                shown = Self::shown_of(colour, black);
                self.shortcut_show(permit, shown);
            }
            return (false, self.monitor_sync());
        }
        if let Some(colour) = self.shortcut_one_colour(permit, periods) {
            let now = Self::shown_of(colour, black);
            self.shortcut_show(permit, now);
            if now == shown {
                row[0] = self.shortcut_levels(permit, now);
                return (true, self.monitor_sync());
            }
            row[0] = self.shortcut_levels(permit, shown);
            row[1..periods].fill(self.shortcut_levels(permit, now));
            return (false, self.monitor_sync());
        }
        for (slot, colour) in row[..periods].iter_mut().zip(self.shortcut_colours(permit, periods)) {
            *slot = self.shortcut_levels(permit, shown);
            shown = Self::shown_of(colour, black);
        }
        self.shortcut_show(permit, shown);
        (false, self.monitor_sync())
    }

    /// What `periods` calls of [`Self::shortcut_colour_of_period`] give (the first ones of what
    /// is given back) where nothing is on its way in a CPC+'s video: the pens take their
    /// colours in a row, then go out as many ticks later.
    ///
    /// SHORTCUT: only at the precision of a NOP, never on the ticks.
    #[inline(always)]
    fn shortcut_colours(&mut self, permit: Shortcuts, periods: usize) -> [u8; 16] {
        let characters = &mut self.characters;
        let at = usize::from(characters.at & 63);
        let ahead = characters.ahead();
        characters.gone(ahead, periods);
        let pens = ahead.to_le_bytes();
        let taken: [u8; 16] = if let Some(plus) = self.plus.get_mut() {
            plus.shortcut_entries(permit, &pens, at, periods)
        } else {
            let mut colour = characters.colour;
            std::array::from_fn(|tick| {
                let pen = pens[tick];
                if pen == NO_PEN || pen == BORDER_PEN {
                    colour = self.border;
                } else if pen & SAME_PIXEL == 0 {
                    // (those of a period before, see `GaKind::INKS_LATE`)
                    let late = V::INKS_LATE && tick == 0;
                    let inks = if late { &self.inks_late } else { &self.inks };
                    colour = inks[usize::from(pen & 15)];
                }
                colour
            })
        };
        if V::INKS_LATE {
            self.inks_late = self.inks;
        }
        characters.colour = taken[periods - 1];
        // (a byte a tick, the last in the low one: those on their way, then the ones taken)
        let taken = u128::from_be_bytes(taken);
        let late = 8 * Self::SHORTCUT_INK_TICKS;
        let shown = characters.colours << (128 - late) | taken >> late;
        characters.colours = if periods == 16 {
            taken
        } else {
            characters.colours << (8 * periods) | taken >> (128 - 8 * periods)
        };
        shown.to_be_bytes()
    }

    /// The colour of the next `periods` ticks of the characters given, when it is one colour
    /// through them and through the ticks its predecessors still take to the pins: their pens
    /// are one pen (or the border), with a colour that is already the one on its way out. The
    /// characters are then as [`Self::shortcut_colour_of_period`] leaves them after as many
    /// calls, each of which gives this colour. `None`: nothing was done.
    ///
    /// SHORTCUT: only at the precision of a NOP, never on the ticks.
    #[inline(always)]
    fn shortcut_one_colour(&mut self, permit: Shortcuts, periods: usize) -> Option<u8> {
        const ONES: u128 = u128::from_ne_bytes([1; 16]);
        // (an ink written a period ago has not reached the colours: a period at a time)
        if V::INKS_LATE && self.inks_late != self.inks {
            return None;
        }
        let characters = &mut self.characters;
        let ahead = characters.ahead();
        let wanted = if periods == 16 { u128::MAX } else { (1 << (8 * periods)) - 1 };
        let first = ahead as u8;
        // (one pen through them, in the same pixel or not; or no pen at all: `NO_PEN` is no pen
        // with the flag)
        if (ahead ^ ONES * u128::from(first)) & (ONES * u128::from(!SAME_PIXEL)) & wanted != 0 {
            return None;
        }
        let colour = if <V::Plus as PlusPart>::PLUS {
            if first == NO_PEN { BORDER_PEN } else { first & 31 }
        } else if first == NO_PEN || first & !SAME_PIXEL == BORDER_PEN {
            self.border
        } else {
            self.inks[usize::from(first & 15)]
        };
        // (a row that starts inside a pixel: the pixel keeps the colour it took, which has to
        // be this one)
        if first & SAME_PIXEL != 0 && first != NO_PEN && characters.colour != colour {
            return None;
        }
        // (the colours on their way to the pins: the same one)
        let on_their_way = (1u128 << (8 * Self::SHORTCUT_INK_TICKS)) - 1;
        let one = ONES * u128::from(colour);
        if (characters.colours ^ one) & on_their_way != 0 {
            return None;
        }
        // (the CPC+: a sprite in front of any of them; the border has none, but an access of the
        // CPU to a sprite's pixels ends there too)
        if let Some(plus) = self.plus.get_mut().filter(|plus| plus.video.sprites_shown()) {
            if plus.video.sprite_ram_was_accessed() {
                return None;
            }
            if colour != BORDER_PEN {
                let at = usize::from(characters.at);
                let sprites = plus.shortcut_sprites_in_front(permit, at, periods)?;
                if u128::from_le_bytes(sprites) & wanted != 0 {
                    return None;
                }
            }
        }
        characters.gone(ahead, periods);
        characters.colour = colour;
        characters.colours = if periods == 16 {
            one
        } else {
            characters.colours << (8 * periods) | one & wanted
        };
        Some(colour)
    }

    /// The Z80's pins the board has just put on the chip's, after periods of
    /// [`Self::shortcut_steady_half`] that did not look at them: /M1 as the last rise of /PHI
    /// took it (the Z80's pins move with its T-state, before that rise), and no pin left to
    /// react to. (What these pins move for the pixels alone, /CAS and the refresh it leaves
    /// out, is not followed: see [`Self::without_pixels`].)
    ///
    /// SHORTCUT: only at the precision of a NOP, never on the ticks.
    #[inline(always)]
    pub fn shortcut_inputs_settled(&mut self, _permit: Shortcuts) {
        self.m1_seen = self.inputs().m1_n();
        self.pins.0 = self.pins.1;
    }

    /// The Z80's clock and READY as the period before this one had them (the board's wires:
    /// what the Z80's pins were given a tick ago).
    ///
    /// SHORTCUT: only at the precision of a NOP, never on the ticks.
    #[inline(always)]
    pub fn shortcut_clocks_a_period_ago(&self, _permit: Shortcuts) -> (bool, bool) {
        let clocks = Self::CLOCKS[usize::from(self.period + 15) & 15];
        (clocks & clocks::PHI_N == 0, clocks & clocks::READY != 0)
    }

    // An output pin worked out of the chip's state, which is what the pin is driven from once
    // the chip was clocked (`Self::drive_outputs` checks it): for the board that does not have
    // the pins written on every period. The ticks read the pins, and cannot ask these.

    /// The CCLK pin (see above).
    ///
    /// SHORTCUT: only at the precision of a NOP, never on the ticks.
    #[inline(always)]
    pub(crate) fn shortcut_cclk(&self, _permit: Shortcuts) -> bool {
        self.cclk()
    }

    /// The PHI pin (see above).
    ///
    /// SHORTCUT: only at the precision of a NOP, never on the ticks.
    #[inline(always)]
    pub(crate) fn shortcut_phi(&self, _permit: Shortcuts) -> bool {
        self.phi()
    }

    /// The READY pin (see above).
    ///
    /// SHORTCUT: only at the precision of a NOP, never on the ticks.
    #[inline(always)]
    pub(crate) fn shortcut_ready(&self, _permit: Shortcuts) -> bool {
        self.ready()
    }

    /// The /INT pin (see above).
    ///
    /// SHORTCUT: only at the precision of a NOP, never on the ticks.
    #[inline(always)]
    pub(crate) fn shortcut_int_pin_n(&self, _permit: Shortcuts) -> bool {
        self.int_pin_n()
    }

    /// The /MWE pin (see above).
    ///
    /// SHORTCUT: only at the precision of a NOP, never on the ticks.
    #[inline(always)]
    pub(crate) fn shortcut_mwe_n(&self, _permit: Shortcuts) -> bool {
        self.mwe_n()
    }

    /// The /244E pin (see above).
    ///
    /// SHORTCUT: only at the precision of a NOP, never on the ticks.
    #[inline(always)]
    pub(crate) fn shortcut_e244_n(&self, _permit: Shortcuts) -> bool {
        self.e244_n()
    }

    /// The /ROMEN and /RAMRD pins (see above).
    ///
    /// SHORTCUT: only at the precision of a NOP, never on the ticks.
    #[inline(always)]
    pub(crate) fn shortcut_memory_pins(&self, _permit: Shortcuts) -> (bool, bool) {
        self.memory_pins()
    }

    /// The output pins written after periods that left them alone
    /// ([`Self::shortcut_half`]), the CRTC's lines being on the chip's pins: the chip
    /// is then as a period of [`Self::shortcut_tick_without_pixels`] leaves it.
    ///
    /// SHORTCUT: only at the precision of a NOP, never on the ticks.
    pub fn shortcut_drive(&mut self, _permit: Shortcuts) {
        self.drive_outputs();
        self.save_pins_state();
    }

    /// The chip with what only its pixels read put to rest: two chips that ran the same
    /// program, one with [`Self::shortcut_tick_without_pixels`], are then equal (what the tests of
    /// that function compare).
    pub fn without_pixels(&self) -> Self {
        let mut chip = self.clone();
        // sheets 7 and 9: /CAS and the buffer; 10, 11, 13 and 18: the pixels
        chip.cpu_cas_wait = false;
        chip.not_refresh = false;
        chip.cas_n = true;
        chip.buffer_clock = false;
        chip.video = 0;
        chip.dispen = false;
        chip.modes_before = ModesBefore::steady(0);
        chip.inks_late = [0; 16];
        chip.control = 0;
        chip.shifter = 0;
        chip.colour = 0;
        chip.shown_colour = None;
        chip.loaded_colour = 0;
        chip.out.colours = 0;
        chip.out.cas_n = true;
        chip.out.fetch = None;
        chip.out.shown = None;
        chip.characters = Characters::default();
        chip.plus.without_pixels();
        // (the bus on the RAM's side, and the /CAS pin)
        let pixels = 0xff * GaPin::D0 as u64 | GaPin::Neg_CAS as u64;
        chip.pins.0 &= !pixels;
        chip.pins.1 &= !pixels;
        chip
    }

    /// Whether the picture made a character at a time keeps the detail of the ticks where a
    /// character at a time does not give it: the 16 MHz of the chip's own pixels then run
    /// for the ticks that need them, and only there (a mode taken inside the display, see
    /// [`Self::shortcut_mode_taken`]). What a board set to follow the ticks wherever its
    /// short cuts do not asks for; one stepped at the precision of a NOP does not.
    pub fn keep_detail(&mut self, detail: bool) {
        self.characters.detail = detail;
    }

    /// The chip was clocked with its pixels until now (a machine just built, the first
    /// instruction after a reset, a board that was on the ticks), and is given its picture a
    /// character at a time from the next tick on: what is on its way in it goes out as it
    /// would have.
    ///
    /// - The colours in its flip-flops, on the ticks they would be on the RGB pins: the
    ///   colour decoded on a period goes out [`GaKind::COLOUR_TICKS`] and one after it; a pen
    ///   taken here, a period sooner (see [`INK_TICKS`]).
    /// - The bytes it holds, as pens: its video control and its shift register (sheets 10, 11
    ///   and 13: [`Self::pixels_clocked`]) are run from where they stand until the next
    ///   character given starts (`until_given` ticks from now, then as
    ///   [`Self::shortcut_character`] places it). A load takes the video buffer, or a byte of
    ///   `last`: the character the board would have given last, where the CRTC still stands
    ///   on it and the chip has not fetched it whole (`None` once the CRTC has counted: the
    ///   chip then holds all of it).
    ///
    /// `beam`: the sprite position of `last`, for the CPC+ (see [`Self::shortcut_character`]),
    /// whose pens are on their way through its video's own ring too
    /// ([`Self::shortcut_plus_takes_over`]).
    ///
    /// SHORTCUT: only at the precision of a NOP, never on the ticks.
    pub fn shortcut_take_over(
        &mut self,
        permit: Shortcuts,
        last: Option<(Option<u8>, Option<u8>)>,
        beam: (u16, u16),
        until_given: usize,
    ) {
        let at = usize::from(self.characters.at & 63);
        self.characters =
            Characters { at: at as u8, detail: self.characters.detail, ..Characters::default() };
        let next = at + until_given + CHARACTER_TICKS + (INK_TICKS - Self::SHORTCUT_INK_TICKS);
        if let Some(bytes) = last {
            // (given a character before the next one)
            let start = ((next + 48) & 63) as u8;
            // (the CPC+: its pens are put in `PlusVideo::raw` with the others on their way)
            let mode = self.shown_mode & 3;
            self.characters.given[0] = Given { start, bytes, under: (0, 0), mode, raw: true };
            self.characters.next = 1;
        }
        if <V::Plus as PlusPart>::PLUS {
            self.shortcut_plus_takes_over(permit, at, next - PLUS_CHARACTER_SOONER, beam);
            return;
        }
        let mut colours = u128::from_ne_bytes([NO_COLOUR; 16]) << (8 * (V::COLOUR_TICKS + 2));
        colours |= (u128::from(self.out.colours) & ((1 << (8 * V::COLOUR_TICKS)) - 1)) << 16;
        colours |= u128::from(self.colour) << 8;
        let shown = self.shown_mode & 3;
        let mut before = self.modes_before;
        let mut pixels = (self.control, self.shifter, BORDER_PEN);
        // (the clock of a period decodes the pen that takes its colour here a tick sooner)
        for clock in 0..=next - at {
            let period = (usize::from(self.period) + clock) & 15;
            let modes = before.clocked::<V>(shown);
            let (characters, buffer) = (&self.characters, (self.video, self.dispen));
            let taken = Self::pixels_clocked(&mut pixels, period, modes, || {
                characters.buffered_for((at + clock + 1) & 63).unwrap_or(buffer)
            });
            match clock.checked_sub(1) {
                // (this period's: the colour it makes, sheet 13)
                None => {
                    let inks = if V::INKS_LATE { &self.inks_late } else { &self.inks };
                    let decoded = if taken & SAME_PIXEL != 0 {
                        self.colour
                    } else if taken == BORDER_PEN {
                        self.border
                    } else {
                        inks[usize::from(taken & 15)]
                    };
                    self.characters.colours = colours | u128::from(decoded);
                    self.characters.colour = decoded;
                }
                Some(tick) => self.characters.pens[(at + tick) & 63] = taken,
            }
        }
    }

    /// [`Self::shortcut_take_over`] on the CPC+: the pens its video holds
    /// ([`PlusVideo::tick`]) and those of the bytes the chip holds, until the next character
    /// given starts, at the place `next` of the pens' ring (`at`: the next pen to take its
    /// colour). The last pen its soft scroll gave is that one; the sprite is chosen in front
    /// of the ones before it.
    ///
    /// SHORTCUT: only at the precision of a NOP, never on the ticks.
    fn shortcut_plus_takes_over(
        &mut self,
        permit: Shortcuts,
        at: usize,
        next: usize,
        beam: (u16, u16),
    ) {
        let (period, shown) = (usize::from(self.period), self.shown_mode & 3);
        let buffer = (self.video, self.dispen);
        let (control, shifter) = (self.control, self.shifter);
        let mut before = self.modes_before;
        let Some(plus) = self.plus.get_mut() else { return };
        let characters = &mut self.characters;
        // the palette entries chosen, the last in the low byte
        let ago = |ticks: usize| plus.ring[(usize::from(plus.newest) + ticks) & (PLUS_RING - 1)];
        for ticks in (1..=PLUS_PEN_TICKS).rev() {
            characters.colours = characters.colours << 8 | u128::from(ago(ticks).0);
        }
        characters.colour = characters.colours as u8;
        // the pen that takes its colour next, and the screen's pens before it
        let (pen, place) = ago(0);
        characters.pens[at] = pen;
        plus.beams.0[at] = place.unwrap_or_default();
        let (screen, displayed) = plus.video.shortcut_scrolled(permit);
        for back in 0..16 {
            let border = if back < usize::from(displayed) { 0 } else { BORDER_PEN };
            plus.raw.0[(at + 64 - back) & 63] = screen[15 - back] | border;
        }
        // the chip's own, clocked as the ticks would (see `Ga::clock_pixels`)
        let raw = |(pen, displayed): (u8, bool)| if displayed { pen } else { BORDER_PEN | pen };
        let mut now = raw((plus.now.0, plus.now.1));
        let mut pixels = (control, shifter, now);
        let (mut seen, mut shifted, mut ticks) = (plus.now.2, plus.shifted, plus.shifted_ticks);
        for (clock, place) in (at + 1..next).enumerate() {
            let mut loaded = None;
            let index = (place + (INK_TICKS - Self::SHORTCUT_INK_TICKS)) & 63;
            let modes = before.clocked::<V>(shown);
            let taken = Self::pixels_clocked(&mut pixels, (period + clock) & 15, modes, || {
                let given = characters.buffered_for(index);
                // (the second byte of a character is 8 pixels after its first)
                let second = index.wrapping_sub(usize::from(characters.given[0].start)) & 63 == 8;
                let on_beam = (beam.0.wrapping_add(if second { 8 } else { 0 }) & 0x3ff, beam.1);
                loaded = Some(if given.is_some() { on_beam } else { plus.buffered });
                given.unwrap_or(buffer)
            }) & !SAME_PIXEL;
            let pen = if modes.control == 2 { now } else { taken };
            now = taken;
            plus.raw.0[place & 63] = pen;
            plus.beams.0[place & 63] = seen;
            characters.pens[place & 63] = 0;
            seen = (shifted.0.wrapping_add(ticks) & 0x3ff, shifted.1);
            ticks = ticks.wrapping_add(1);
            if let Some(beam) = loaded {
                (shifted, ticks) = (beam, 0);
            }
        }
        plus.shortcut_pens_again(permit, &mut characters.pens, at + 1);
        // (on the RGB pins now: its video knows)
        self.out.shown = plus.shown;
    }

    /// A character of the picture for [`Self::shortcut_tick_without_pixels`]: the two bytes the CRTC
    /// addresses, each `None` where the CRTC's DISPEN is low as it is fetched (the border: a
    /// CRTC 0 or 2 lowers it for one byte of a character on some lines), in the mode the chip
    /// shows. Its 16 ticks of pens take their colours from [`CHARACTER_TICKS`] later on.
    ///
    /// SHORTCUT: only at the precision of a NOP, never on the ticks.
    ///
    /// `beam`: where the character's first pixel is for the CPC+'s sprites (see
    /// `AsicVideo::beam_position`); its pens are then the palette entries its video shows (see
    /// [`PlusVideo::shortcut_character`]).
    pub fn shortcut_character(
        &mut self,
        permit: Shortcuts,
        bytes: (Option<u8>, Option<u8>),
        beam: (u16, u16),
    ) {
        let mode = usize::from(self.shown_mode & 3);
        // (the chip's own path shows mode 2 a tick sooner than the others, its border too: the
        // video control reads the mode, see `CONTROL`)
        let sooner = if <V::Plus as PlusPart>::PLUS { PLUS_CHARACTER_SOONER } else { usize::from(mode == 2) };
        let start = usize::from(self.characters.at) + CHARACTER_TICKS - sooner
            // (the pens take their colour as many ticks later as it takes less to go out)
            + (INK_TICKS - Self::SHORTCUT_INK_TICKS);
        // (the tick mode 2 was sooner by, when the mode is another one now: the pixel before it
        // lasts until this character)
        let pens = &mut self.characters.pens;
        let (before, last) = ((start + 63) & 63, (start + 62) & 63);
        if pens[before] == NO_PEN && pens[last] != NO_PEN {
            pens[before] = pens[last] | SAME_PIXEL;
        }
        let mut given = given_pens(bytes, mode);
        if let Some(plus) = self.plus.get_mut() {
            plus.shortcut_character(permit, &mut given, start, beam);
        }
        put_in_ring(&mut self.characters.pens, start, given);
        // (kept for a mode taken while these pens are on their way)
        let next = usize::from(self.characters.next);
        let start = ((start + sooner) & 63) as u8;
        self.characters.given[next & 3] =
            Given { start, bytes, under: (0, 0), mode: mode as u8, raw: false };
        self.characters.next = self.characters.next.wrapping_add(1);
    }

    /// The two bytes the RAM put out for the character given last, all of it border: the soft
    /// scroll of the CPC+ brings their last pixels into the next one.
    ///
    /// SHORTCUT: only at the precision of a NOP, never on the ticks.
    pub fn shortcut_under_border(&mut self, permit: Shortcuts, bytes: (u8, u8)) {
        let mode = usize::from(self.shown_mode & 3);
        if let Some(plus) = self.plus.get_mut() {
            let last = &mut self.characters.given[usize::from(self.characters.next.wrapping_sub(1)) & 3];
            last.under = bytes;
            let pens = given_pens((Some(bytes.0), Some(bytes.1)), mode).map(|pen| pen & 15);
            plus.video.shortcut_scrolled_to(permit, pens, 0);
        }
    }

    /// The CRTC's DISPEN moved after the last character was given, before the chip's video
    /// buffer took the byte of one of its halves or of both (`halves`; see [`BUFFER_TICKS`]):
    /// a write of the Z80 to the CRTC does it, as an R0 that no longer names the character
    /// the chip stands on. These halves are given again, `bytes` as they are now. Their pens
    /// have not taken their colour.
    ///
    /// (Never on the CPC+, see `Board::tick_at`.)
    ///
    /// SHORTCUT: only at the precision of a NOP, never on the ticks.
    #[cold]
    pub fn shortcut_bytes_again(
        &mut self,
        _permit: Shortcuts,
        bytes: (Option<u8>, Option<u8>),
        halves: (bool, bool),
    ) {
        let last = usize::from(self.characters.next.wrapping_sub(1)) & 3;
        let given = &mut self.characters.given[last];
        if given.start >= 64 {
            return;
        }
        if halves.0 {
            given.bytes.0 = bytes.0;
        }
        if halves.1 {
            given.bytes.1 = bytes.1;
        }
        let (bytes, mode) = (given.bytes, usize::from(given.mode & 3));
        // (mode 2 has its pens a tick sooner)
        let start = usize::from(given.start) + 64 - usize::from(mode == 2);
        for (tick, pen) in given_pens(bytes, mode).into_iter().enumerate() {
            if if tick < 8 { halves.0 } else { halves.1 } {
                self.characters.pens[(start + tick) & 63] = pen;
            }
        }
    }

    /// The mode was taken on this tick (an HSYNC reached its third character, see
    /// [`GaKind::MODE_TICKS`]) while pens are on their way: an HSYNC inside the display. The chip
    /// decodes its shift register in the mode it shows on
    /// each tick, and shifts it at that mode's rate: the pens that have not gone out are made
    /// again, from the mode shown until now (`old`).
    ///
    /// - A character at a time ([`Self::pens_decoded_again`]): each pen looked up again in
    ///   the new mode, its byte shifted at the old rate, then at the new one. Nothing is
    ///   clocked. What Camembert Meeting 4, DSC 4 or Madness need; not the pixel or two
    ///   where the chip's video control is between two rates (Horny Bytes Lovers, Scroll
    ///   Factory), nor a mode 2 taken or left inside a pixel.
    /// - With the detail kept ([`Self::keep_detail`]): by the chip's own video control and
    ///   shift register, clocked over the bytes on their way
    ///   ([`Self::pens_through_a_mode_taken`]). The picture of the ticks.
    ///
    /// (The CPC+: the second way only, its pens then going through its video again,
    /// [`PlusVideo::shortcut_pens_again`]. Without the detail the mode is the next character's.)
    ///
    /// SHORTCUT: only at the precision of a NOP, never on the ticks.
    #[cold]
    fn shortcut_mode_taken(&mut self, permit: Shortcuts, old: u8) {
        if <V::Plus as PlusPart>::PLUS {
            if self.characters.detail {
                if let Some(plus) = self.plus.get_mut() {
                    self.characters.shortcut_raw_pens(permit, &mut plus.raw);
                }
                self.pens_through_a_mode_taken(old);
                if let Some(plus) = self.plus.get_mut() {
                    let characters = &mut self.characters;
                    plus.shortcut_pens_again(permit, &mut characters.pens, usize::from(characters.at));
                }
            }
            return;
        }
        if !self.characters.detail {
            self.pens_decoded_again();
            return;
        }
        let last = self.pens_through_a_mode_taken(old);
        // the pens that took their colour on the tick before and on this one are decoded by
        // the chip's own path a tick later than they are taken here (see `INK_TICKS`): in the
        // mode just taken, where it was by then. Their colours are on their way: made again.
        let decoded_from = usize::from(V::PENS_LATE);
        for (tick, pen) in last.into_iter().enumerate().skip(decoded_from) {
            let place = 8 * (1 - tick);
            let colours = self.characters.colours;
            let before = (colours >> (place + 8)) as u8;
            if (colours >> place) as u8 == NO_COLOUR {
                continue;
            }
            let colour = if pen & SAME_PIXEL != 0 && before != NO_COLOUR {
                before
            } else if pen & 0x7f == BORDER_PEN {
                self.border
            } else {
                self.inks[usize::from(pen & 15)]
            };
            self.characters.colours = colours & !(0xff << place) | u128::from(colour) << place;
        }
        self.characters.colour = self.characters.colours as u8;
    }

    /// The pens of the characters given that have not gone out, each decoded again in the mode
    /// the chip shows now ([`Characters::decoded_again`]): no clock of the chip is run.
    ///
    /// The pens that took their colour on the tick before and on this one are decoded by the
    /// chip's own path a tick later than they are taken here (see [`INK_TICKS`]), in the mode
    /// just taken (one pen less where the mode the pens are decoded in is a period late,
    /// see [`GaKind::PENS_LATE`]). Their colours are on their way: made again.
    fn pens_decoded_again(&mut self) {
        let mode = usize::from(self.shown_mode & 3);
        let at = usize::from(self.characters.at);
        let mut changed_at = None;
        let back = 2 - usize::from(V::PENS_LATE);
        let mut colour = (self.characters.colours >> (8 * back)) as u8;
        for back in (1..=back).rev() {
            if (self.characters.colours >> (8 * (back - 1))) as u8 == NO_COLOUR {
                changed_at = None;
                continue;
            }
            let index = (at + 64 - back) & 63;
            let pen = self.characters.decoded_again(index, mode, V::SHIFTED_IN, &mut changed_at);
            if pen & SAME_PIXEL == 0 || colour == NO_COLOUR {
                colour = if pen & 0x7f == BORDER_PEN {
                    self.border
                } else {
                    self.inks[usize::from(pen & 15)]
                };
            }
            let place = 8 * (back - 1);
            self.characters.colours =
                self.characters.colours & !(0xff << place) | u128::from(colour) << place;
            self.characters.colour = colour;
        }
        for index in at..at + 32 {
            let index = index & 63;
            if self.characters.pens[index] == NO_PEN {
                break;
            }
            self.characters.pens[index] =
                self.characters.decoded_again(index, mode, V::SHIFTED_IN, &mut changed_at);
        }
    }

    /// The pens of the characters given that have not gone out, made again as the chip makes
    /// them when the mode it shows goes from `old` to the one it shows now: its video control
    /// and its shift register (sheets 10, 11 and 13, the functions [`Self::clock_pixels`]
    /// uses), clocked over the bytes given from two characters back, a load bringing them to
    /// what the chip's own would be. The byte in the register is then decoded in the new
    /// mode from where it stands, and shifted at the new rate from where the control says.
    ///
    /// This period's clock is the first that finds the new mode: it is taken before it (see
    /// [`Self::clock_edges`]). The chip decodes a pen a tick after it takes its colour here (see
    /// [`INK_TICKS`]), two ticks after the clock that loads its byte in modes 0, 1 and 3.
    ///
    /// The pens still to take their colour are written; those of the tick before and of this
    /// one, which have taken theirs, are returned.
    fn pens_through_a_mode_taken(&mut self, old: u8) -> [u8; 2] {
        // (the clocks before this period's: two characters)
        const BACK: usize = 32;
        const { assert!(BACK % 16 == 0) };
        let new = self.shown_mode & 3;
        let at = usize::from(self.characters.at);
        let pens = &self.characters.pens;
        let ahead = (0..32).take_while(|ahead| pens[(at + ahead) & 63] != NO_PEN).count();
        // (the CPC+: its pens take their colour, the sprite in front of them, later than the
        // others' by this, and are a tick sooner; its mode 2 a tick later than the chip's)
        let later = INK_TICKS - Self::SHORTCUT_INK_TICKS;
        let mut before = ModesBefore::steady(old & 3);
        let mut mode_2_pen = BORDER_PEN;
        let mut pixels = (0, 0, BORDER_PEN);
        let mut last = [NO_PEN; 2];
        for clock in 0..BACK + 2 + ahead {
            // (the sequencer is on the period after this one's; BACK is whole characters)
            let period = (usize::from(self.period) + 15 + clock) & 15;
            let modes = before.clocked::<V>(if clock < BACK { old & 3 } else { new });
            let characters = &self.characters;
            let taken = Self::pixels_clocked(&mut pixels, period, modes, || {
                let later = if <V::Plus as PlusPart>::PLUS { later } else { 0 };
                characters.buffered_for((at + 64 + clock + later - BACK) & 63).unwrap_or((0, false))
            });
            if let Some(plus) = self.plus.get_mut() {
                const { assert!(!<V::Plus as PlusPart>::PLUS || PLUS_SPRITE_LEAD_TICKS + 3 == INK_TICKS) };
                let now = taken & !SAME_PIXEL;
                let pen = if modes.control == 2 { mode_2_pen } else { now };
                mode_2_pen = now;
                if let Some(tick) = clock.checked_sub(BACK).filter(|tick| *tick < ahead) {
                    plus.raw.0[(at + tick) & 63] = pen;
                }
                continue;
            }
            match clock.checked_sub(BACK) {
                None => {}
                Some(tick @ 0..2) => last[tick] = taken,
                Some(tick) => self.characters.pens[(at + tick - 2) & 63] = taken,
            }
        }
        last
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
