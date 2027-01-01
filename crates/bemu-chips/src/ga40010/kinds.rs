//! The kinds of Gate Array: the 40010, and what the others change of it.
//!
//! CRTC and Gate Array emulation based on the specifications of the Amstrad CPC CRTC Compendium,
//! by Longshot (CC BY-NC-ND 4.0).

use super::*;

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
