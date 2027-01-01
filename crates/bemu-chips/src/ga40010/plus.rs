//! The CPC+'s part of the picture: the pens on their way, the sprites in front of them, the
//! splits.
//!
//! CRTC and Gate Array emulation based on the specifications of the Amstrad CPC CRTC Compendium,
//! by Longshot (CC BY-NC-ND 4.0).

use super::*;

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
pub(super) const PLUS_RING: usize = (PLUS_PEN_TICKS + 1).next_power_of_two();

/// The CPC+'s video, inside its ASIC beside the Gate Array: the soft scroll, the extended
/// border, the sprites and the palette of 4096 colours (see [`AsicVideo`]) take the Gate Array's
/// pens on their way to the RGB pins. The ASIC is one chip: its CRTC tells it where the beam
/// is (see `video::PlusAsic`), the Gate Array's register writes reach its palette.
#[derive(Clone, Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct PlusVideo {
    pub video: crate::asic::AsicVideo,
    /// The pen of the shift register (shown or not) and whether DISPEN shows it, as the colour
    /// stage takes them.
    pub(super) pen: u8,
    pub(super) display: bool,
    /// Where the bytes are on the beam (sprite X of their first pixel, Y): the one fetched, the
    /// one in the buffer, the one in the shift register; and the pixels of the last shifted.
    pub(super) fetched: (u16, u16),
    pub(super) buffered: (u16, u16),
    pub(super) shifted: (u16, u16),
    pub(super) shifted_ticks: u16,
    /// The sprite position of the pen taken: the beam's of the tick before, in every mode (see
    /// `Ga::clock`).
    pub(super) at: (u16, u16),
    /// The pen, DISPEN and the sprite position of this tick, before mode 2's tick late.
    pub(super) now: (u8, bool, (u16, u16)),
    /// The pens (0-15 the screen's, 16 the border, 17-31 a sprite's colour) on their way out,
    /// with the sprite position of the screen's: a ring, the older pens after the newest.
    pub(super) ring: [(u8, Option<(u16, u16)>); PLUS_RING],
    /// Where the newest pen is in the ring.
    pub(super) newest: u8,
    /// The palette entry on the RGB pins, `None` for black.
    pub(super) shown: Option<u8>,
    /// The ASIC's CRTC ends its HSYNC on the line's last character (see
    /// `crtc::CrtcChip::hsync_ends_with_line`): one chip, no pin (see `video::PlusAsic`).
    #[serde(default)]
    pub(crate) hsync_ends_with_line: bool,
    /// Periods before the interrupt the counter gave with such an HSYNC (see
    /// [`PLUS_LINE_END_INTERRUPT_PERIODS`]).
    #[serde(default)]
    pub(super) interrupt_wait: u8,
    /// Where each pen of the characters given is for the sprites (see
    /// [`Ga::shortcut_character`]): beside `Characters::pens`, for a picture made a character
    /// at a time.
    #[serde(skip)]
    pub(super) beams: Beams,
    /// The same pens before the soft scroll and the extended border: what
    /// [`Self::shortcut_pens_again`] makes them from. Not there until something asks for them
    /// ([`Characters::shortcut_raw_pens`]).
    #[serde(skip)]
    pub(super) raw: RawPens,
    /// SSCR as the pens given were made with it, but for those it was written before.
    #[serde(skip)]
    pub(super) scrolled_with: u8,
    /// The program has used the soft scroll: the pixels under the border are followed.
    #[serde(skip)]
    scrolls: bool,
}

/// The screen's pen of each place of `Characters::pens`, with [`BORDER_PEN`] added to it where
/// it is under the border.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct RawPens(pub(super) [u8; 64]);

impl Default for RawPens {
    fn default() -> Self {
        RawPens([BORDER_PEN; 64])
    }
}

/// The sprite position of each pen of `Characters::pens`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Beams(pub(super) [(u16, u16); 64]);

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
    pub(super) fn tick(&mut self, black: bool) {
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
    pub(super) fn shortcut_tick(&mut self, _permit: Shortcuts) {
        self.video.pixel_tick();
    }

    /// What the period shows, for a video whose tick was made before the period's colour was
    /// taken ([`Self::shortcut_tick`], see `Ga::shortcut_colour_of_period`): the ticks make
    /// the two at once (`Self::tick`).
    ///
    /// SHORTCUT: only at the precision of a NOP, never on the ticks.
    #[inline(always)]
    pub(super) fn shortcut_shown(&mut self, _permit: Shortcuts, shown: Option<u8>) {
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
    pub(super) fn shortcut_character(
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
    pub(super) fn shortcut_on_its_way(&self, _permit: Shortcuts) -> bool {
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
    pub(super) fn shortcut_pens_again(&mut self, permit: Shortcuts, pens: &mut [u8; 64], from: usize) {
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
    pub(super) fn shortcut_entry(&mut self, _permit: Shortcuts, pen: u8, at: usize) -> u8 {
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
    pub(super) fn shortcut_sprites_in_front(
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
    pub(super) fn shortcut_entries(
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
pub(super) fn put_in_ring<T: Copy>(ring: &mut [T; 64], start: usize, values: [T; 16]) {
    let start = start & 63;
    if let Some(places) = ring.get_mut(start..start + 16) {
        places.copy_from_slice(&values);
    } else {
        for (tick, value) in values.into_iter().enumerate() {
            ring[(start + tick) & 63] = value;
        }
    }
}
