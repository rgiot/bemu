//! The chip without its picture: what a board runs when the picture is made a character at a
//! time (the board stepped at the precision of a NOP, see `bemu_core`'s `Precision::Nop`).
//!
//! Everything the Z80 can see and everything the monitor's sync is made of is the chip's own
//! logic, period by period, in the functions the full chip uses: the sequencer and its
//! clocks, the registers, the interrupt counter and its acknowledge, the counts of the HSYNC
//! and of the lines after the VSYNC, the mode taken at the HSYNC's end, the black of the
//! syncs. What is left out is what only the pixels read: the shift register and the video
//! control (sheets 10 and 11), the colour's flip-flops (sheets 13 and 18), /CAS and the
//! buffer it clocks (sheets 7 and 9). None of it is read by what is kept.
//!
//! The picture is then made of the characters the board gives ([`Ga::shortcut_character`]): the two
//! bytes of a character, 16 ticks of pens at a time, each given its colour by the inks of its
//! own tick, each byte with the DISPEN of its half of the character (the one a write to the
//! CRTC leaves it with before the chip takes the byte: [`Ga::shortcut_bytes_again`]). A mode
//! taken while a byte is displayed is another matter ([`Ga::shortcut_mode_taken`]); what is
//! not followed is a write to the CRTC that moves its address inside a character.
//!
//! CRTC and Gate Array emulation based on the specifications of the Amstrad CPC CRTC Compendium,
//! by Longshot (CC BY-NC-ND 4.0).

use super::*;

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
    pub(super) fn shortcut_colour_of_period(&mut self, permit: Shortcuts, plus_tick: bool) -> u8 {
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
