//! The characters a board gives the Gate Array when its pixels are not clocked: their pens, on
//! their way to the pins.
//!
//! CRTC and Gate Array emulation based on the specifications of the Amstrad CPC CRTC Compendium,
//! by Longshot (CC BY-NC-ND 4.0).

use super::*;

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
pub(super) const INK_TICKS: usize = Ga40010::COLOUR_TICKS + COLOUR_FLIP_FLOP_TICKS;

/// See [`INK_TICKS`].
pub(super) const COLOUR_FLIP_FLOP_TICKS: usize = 2;

/// In [`Characters::pens`]: no pen (the chip was not given a character), the border, and the
/// flag of a tick inside a pixel (the colour's flip-flops keep theirs: sheet 13).
pub(super) const NO_PEN: u8 = 0xff;

pub(super) const BORDER_PEN: u8 = 16;

pub(super) const SAME_PIXEL: u8 = 0x80;

/// FITTED, to the picture of the ticks: the ticks the CPC+'s characters are given sooner than
/// [`CHARACTER_TICKS`] says, in every mode (its pixels are a tick sooner than the 40010's, and
/// its mode 2 where its other modes are: see [`PLUS_PEN_TICKS`] and `Ga::clock_pixels`).
pub(super) const PLUS_CHARACTER_SOONER: usize = 1;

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
pub(super) struct Characters {
    pub(super) pens: [u8; 64],
    pub(super) given: [Given; 4],
    pub(super) next: u8,
    pub(super) at: u8,
    pub(super) colour: u8,
    pub(super) colours: u128,
    pub(super) detail: bool,
}

/// A character given to [`Ga::shortcut_character`]: where its 16 pens start in
/// [`Characters::pens`] as modes 0, 1 and 3 place them (mode 2 has them a tick sooner), its
/// two bytes (`None`: the border) and the mode it was decoded in.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Given {
    pub(super) start: u8,
    pub(super) bytes: (Option<u8>, Option<u8>),
    /// The bytes under the border, where a CPC+ was told them ([`Ga::shortcut_under_border`]).
    pub(super) under: (u8, u8),
    pub(super) mode: u8,
    /// Its pens are in [`PlusVideo::raw`] ([`Characters::shortcut_raw_pens`]).
    pub(super) raw: bool,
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
pub(super) fn given_pens(bytes: (Option<u8>, Option<u8>), mode: usize) -> [u8; 16] {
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
    pub(super) fn ahead(&self) -> u128 {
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
    pub(super) fn gone(&mut self, ahead: u128, periods: usize) {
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
    pub(super) fn shortcut_raw_pens(&mut self, _permit: Shortcuts, raw: &mut RawPens) {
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
    pub(super) fn decoded_again(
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
    pub(super) fn buffered_for(&self, index: usize) -> Option<(u8, bool)> {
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
