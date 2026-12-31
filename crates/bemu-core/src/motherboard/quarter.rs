//! The board at the precision of a NOP: the short cuts.
//!
//! [`Board::tick`] steps the whole machine at 16 MHz, a period of the Gate Array's sequencer at
//! a time: it is the reference, and the only stepper of [`Precision::Ga`]. The stepper of this
//! file runs the same chips a quarter of a microsecond at a time (the four ticks that start
//! with a T-state of the Z80) and leaves out what a program cannot tell: the pins nobody reads
//! inside an instruction, the Gate Array's pixels. After every instruction the board and its
//! chips are in the state the ticks leave them in, but for what only the pixels read (see
//! `tests/precision.rs`, which runs the two side by side).
//!
//! Everything here and in the chips that only this stepper may use is named `shortcut_`: it
//! must never be called at the precision of the ticks.
//!
//! An instruction starts on any of the four T-states of a microsecond, so the quarter is the
//! unit, not the microsecond.
//!
//! Most quarters are quiet: the Z80 is in a memory cycle or an internal one, and the CRTC moves
//! neither of its sync pins. Such a quarter is one step
//! ([`Board::shortcut_quiet_quarter`]), not four ticks: the Z80 has its T-state and the fall of
//! its clock, its memory cycle is served, the Gate Array does its two periods after each
//! (in one step where no sync is on its way through it), the CRTC counts and does its character once a microsecond, the PSG and the FDC
//! are clocked where their clock moves. No pin is carried from chip to chip that nobody reads
//! then: what the ticks would have left on them is put there when a whole tick comes, or when
//! the instruction ends ([`Lazy`]). A quarter of an I/O cycle is such a
//! step too, with the wires from the Z80's bus and the chips on it where its pins move (the CRTC
//! has its four ticks in one that writes to it). The
//! most of the quiet ones follow each other through a stretch of a line where the video chips
//! only count: the Z80 then runs alone, its T-states and its memory cycles, and the other chips
//! have their microseconds in a row when something looks at them ([`Flow`]). The
//! other quarters (a read of the CRTC or a write that moves its syncs, an interrupt acknowledge,
//! a sync pin of the CRTC that moves) are four ticks, as before.

use super::*;
use bemu_chips::z80::MemoryCycle;

/// [`Board::tick_at`]'s place for a tick the stepper does not run: the reference, which leaves
/// nothing out.
pub(super) const ANY_TICK: u8 = 4;

/// How finely the board is stepped.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Precision {
    /// Every tick of the Gate Array (16 MHz): the reference.
    #[default]
    Ga,
    /// On the Z80's clock, a quarter of a microsecond at a time, and the picture made a
    /// character of the CRTC (a NOP's worth) at a time: the same program, a picture that is
    /// late by a character where the CRTC moves inside one. Every machine: the CPCs, the
    /// cost-down ones and the CPC+, whose ASIC then gets the pens of a character at once
    /// (soft scroll, sprites, palette and split included).
    Nop,
    /// What [`Self::Ga`] shows, with the short cuts of [`Self::Nop`] wherever they give it:
    /// the ticks' 16 MHz are then only run where the picture needs them, by the chip that
    /// needs them (a mode taken inside the display: the Gate Array's pixels for the bytes in
    /// flight, see `bemu_chips::ga40010::Ga::keep_detail`).
    ///
    /// And [`Self::Nop`] while the host says it cannot afford more (see [`Fallback`]).
    Auto,
}

/// Why a board set to [`Precision::Auto`] runs as [`Precision::Nop`] for now: its host says so
/// (the board does not know how fast its host is, nor what speed is asked of it).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Fallback {
    /// It does not: auto gives what the ticks give.
    #[default]
    None,
    /// The host runs the machine faster than a CPC.
    Accelerated,
    /// The host does not keep up with a CPC.
    TooSlow,
}

impl Precision {
    /// The three, in the order a host lists them.
    pub const ALL: [Self; 3] = [Self::Auto, Self::Ga, Self::Nop];

    /// The name a host shows and reads (`--precision`, the status bar).
    pub fn name(self) -> &'static str {
        match self {
            Self::Ga => "ga",
            Self::Nop => "nop",
            Self::Auto => "auto",
        }
    }

    /// `BEMU_PRECISION`, for a machine the host gave no precision to (the test suites run so
    /// under each): read once.
    pub fn from_env() -> Self {
        static FROM_ENV: std::sync::OnceLock<Precision> = std::sync::OnceLock::new();
        *FROM_ENV.get_or_init(|| {
            std::env::var("BEMU_PRECISION").ok().map_or(Precision::default(), |name| {
                name.parse().unwrap_or_else(|e| {
                    eprintln!("BEMU_PRECISION: {e}");
                    Precision::default()
                })
            })
        })
    }
}

impl std::str::FromStr for Precision {
    type Err = String;

    fn from_str(name: &str) -> Result<Self, String> {
        Self::ALL
            .into_iter()
            .find(|precision| precision.name() == name)
            .ok_or_else(|| format!("no precision {name:?} (ga, nop or auto)"))
    }
}

impl std::fmt::Display for Precision {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.name())
    }
}

/// How a board is stepped, and what its stepper keeps from a step to the next: the host's
/// choice and the stepper's own, never saved with the machine's state.
pub(super) struct Stepper {
    /// How finely the board is stepped (see [`Precision`]): the host's choice, not a part of
    /// the machine's state.
    pub(super) precision: Precision,
    /// Why a board set to [`Precision::Auto`] gives up the detail of its picture for now, as
    /// its host says (not machine state).
    pub(super) fallback: Fallback,
    /// The last instruction took the short cuts: the picture is in the characters given to
    /// the Gate Array, not in its own pixels (see `Board::shortcut_take_over`). Not machine
    /// state: a machine just built or loaded has its picture in the chip's pixels.
    pub(super) short_cuts_ran: bool,
    /// Quarters of a microsecond stepped on the Z80's clock since the machine was built (see
    /// `quarter.rs`): the T-states that were not stepped on the ticks.
    pub(super) quarters_run: u64,
    /// Those of them that were quiet: one step, off the ticks (`Board::shortcut_quiet_quarter`).
    pub(super) quiet_quarters_run: u64,
    /// What the PSG's bus was last settled on, for the stepper on the Z80's clock (see
    /// `quarter::PsgBus`).
    pub(super) psg_bus: PsgBus,
    /// What the stepper left to do (see `quarter::Lazy`): not a part of the machine's state.
    pub(super) shortcut_lazy: Lazy,
}

impl Default for Stepper {
    fn default() -> Self {
        Self {
            precision: Precision::from_env(),
            fallback: Fallback::None,
            short_cuts_ran: false,
            quarters_run: 0,
            quiet_quarters_run: 0,
            psg_bus: Default::default(),
            shortcut_lazy: Default::default(),
        }
    }
}

impl Stepper {
    /// The stepper of a board moved to other chips: the host's choice and the counts are kept,
    /// what was left to do on the old chips is not.
    pub(super) fn moved(self) -> Self {
        Self {
            short_cuts_ran: false,
            psg_bus: Default::default(),
            shortcut_lazy: Default::default(),
            ..self
        }
    }
}

impl<V: VideoChips> Board<V> {
    /// How finely the board is stepped.
    pub fn precision(&self) -> Precision {
        self.stepper.precision
    }

    /// Step the board so from the next instruction on. The machine's state is the same under
    /// each: nothing of it changes here.
    pub fn set_precision(&mut self, precision: Precision) {
        self.stepper.precision = precision;
        self.video.keep_picture_detail(self.detail_kept());
    }

    /// Whether the short cuts keep the detail of the ticks: an auto that does not fall back
    /// (see [`Precision::Auto`]).
    fn detail_kept(&self) -> bool {
        self.stepper.precision == Precision::Auto && self.stepper.fallback == Fallback::None
    }

    /// The first instruction on the short cuts after others on the ticks (or after the
    /// machine was built or loaded): the picture goes on from what the Gate Array's own
    /// pixels hold (see `bemu_chips::ga40010::Ga::shortcut_take_over`), with the character
    /// the short cuts would have given it last where it has not fetched it whole.
    ///
    /// SHORTCUT: only at the precision of a NOP (see `shortcut_permit`), never on the ticks.
    #[cold]
    pub(super) fn shortcut_take_over(&mut self, permit: Shortcuts) {
        /// The period of the Gate Array on which the CRTC counts a character (see
        /// `CHARACTER_PERIOD`): it stands on the character given last until then.
        const CRTC_COUNTS_PERIOD: u8 = 11;
        self.stepper.short_cuts_ran = true;
        self.video.keep_picture_detail(self.detail_kept());
        let period = self.video.ga_period();
        let last = (CHARACTER_PERIOD < period && period <= CRTC_COUNTS_PERIOD)
            .then(|| self.shortcut_character_bytes(permit));
        let until_given = usize::from(CHARACTER_PERIOD.wrapping_sub(period) & 15);
        self.video.shortcut_ga_takes_over(permit, last, until_given);
    }

    /// Why a board set to [`Precision::Auto`] runs as [`Precision::Nop`] for now.
    pub fn fallback(&self) -> Fallback {
        self.stepper.fallback
    }

    /// The host says why auto has to give up the detail of its picture, or that it has not
    /// (from the next instruction on; nothing of the machine's state changes).
    pub fn set_fallback(&mut self, fallback: Fallback) {
        self.stepper.fallback = fallback;
        self.video.keep_picture_detail(self.detail_kept());
    }

    /// How the next instruction is stepped, on the ticks ([`Precision::Ga`]) or by the short
    /// cuts ([`Precision::Nop`]): as asked for, but the ticks where something forces them
    /// ([`Self::ticks_forced_by`]). An auto is on the short cuts, which keep the detail of
    /// the picture unless it falls back (see [`Precision::Auto`]).
    pub fn precision_in_force(&self) -> Precision {
        // (the ticks asked for: nothing else is looked at)
        if self.stepper.precision != Precision::Ga && self.ticks_forced_by().is_none() {
            Precision::Nop
        } else {
            Precision::Ga
        }
    }

    /// The precision as a host shows it: the one asked for; `ga (device)` and the like
    /// where something forces the ticks on another ([`Self::ticks_forced_by`]);
    /// `auto, too slow` for an auto whose host does not keep up.
    pub fn precision_shown(&self) -> &'static str {
        match (self.stepper.precision, self.ticks_forced_by(), self.stepper.fallback) {
            (Precision::Ga, ..) => "ga",
            (_, Some("device"), _) => "ga (device)",
            (_, Some(_), _) => "ga (watch)",
            (Precision::Nop, ..) => "nop",
            (Precision::Auto, _, Fallback::TooSlow) => "auto, too slow",
            (Precision::Auto, ..) => "auto",
        }
    }

    /// Why the board is stepped on the ticks whatever its precision says, if it is:
    ///
    /// - a device on the joystick port: it is looked at on every tick (a large RAM card and the
    ///   printer port's latch only act on an output of the Z80, which is stepped on whole
    ///   ticks, and the printer port's device once a microsecond: they are not among them. A
    ///   card on the expansion port says itself when it needs whole ticks, see
    ///   `ExpansionDevice::shortcut_rests`);
    /// - the syncs or the events watched by a debugger ([`Motherboard::watch_syncs`],
    ///   [`Motherboard::watch_events`]): each tick is noted.
    pub fn ticks_forced_by(&self) -> Option<&'static str> {
        if self.joystick_port.is_some() {
            Some("device")
        } else if self.probes.sync_watch.is_some() || self.probes.events.is_on() {
            Some("watch")
        } else {
            None
        }
    }

    /// T-states stepped on the Z80's clock since the machine was built: the others were stepped
    /// on the ticks.
    pub fn quarters_run(&self) -> u64 {
        self.stepper.quarters_run
    }

    /// Those of [`Self::quarters_run`] that were quiet, each one step: the T-states that were
    /// really off the ticks.
    pub fn quiet_quarters_run(&self) -> u64 {
        self.stepper.quiet_quarters_run
    }

    /// The permit to take the short cuts of the precision of a NOP (every function named
    /// `shortcut_` asks for it), when the instruction that starts may take them: that precision
    /// is in force, and the next tick is a T-state of the Z80 (it is at every instruction
    /// boundary but the first one after a reset). This is the only place of the board that
    /// makes one: the ticks ([`Precision::Ga`]) are the reference, get none, and so can call
    /// nothing named `shortcut_`.
    #[inline]
    pub(super) fn shortcut_permit(&self) -> Option<Shortcuts> {
        (self.precision_in_force() == Precision::Nop && self.cpu.is_activated())
            .then(Shortcuts::at_the_precision_of_a_nop)
    }

    /// Instructions, a quarter of a microsecond at a time: what the loop of ticks of
    /// `instruction_on_the_ticks` does, which looks for the instruction's end after each
    /// tick. Only a T-state and the fall of the Z80's clock move the Z80, the first and the
    /// third tick of a quarter, and an instruction ends where the next tick is a T-state: the
    /// end is looked for once per quarter.
    ///
    /// They run one after the other until `ended`, asked after each, says that it was the
    /// last. The machine is only as the ticks leave it once it has: meanwhile the Z80 alone is
    /// (and the memory, and the counts of its T-states), which is all `ended` may look at. The
    /// picture comes to `out` as late as that.
    ///
    /// SHORTCUT: only at the precision of a NOP (see `shortcut_permit`), never on the ticks.
    #[inline(always)]
    pub(super) fn shortcut_instructions_in_quarters<O: VideoOut>(
        &mut self,
        permit: Shortcuts,
        out: &mut O,
        mut ended: impl FnMut(&mut Self, &mut O) -> bool,
    ) {
        self.shortcut_psg_bus_as_the_host_left_it(permit);
        debug_assert_eq!(self.precision_in_force(), Precision::Nop);
        // (the board and the two video chips: looked at again after whatever can move them)
        let calm = self.shortcut_board_is_calm(permit);
        // (the Gate Array: looked at again where it was not steady, and after each fall of its
        // CCLK)
        let steady = calm && self.video.shortcut_ga_is_steady(permit);
        let mut flow = Flow { calm, steady, ..Flow::default() };
        loop {
            let mut started = false;
            loop {
                started |= self.shortcut_quarter(permit, &mut flow, out);
                if started && self.cpu.at_instruction_start() {
                    break;
                }
            }
            // (a run stops on the instruction its frame ends in: none is left among the ticks
            // whose picture waits)
            let waiting = usize::from(self.stepper.shortcut_lazy.pixels) + 4 * usize::from(flow.quarters);
            if out.shortcut_frame_may_end(permit, waiting, self.video.sync()) {
                self.shortcut_chips_catch_up(permit, &mut flow, out);
                self.shortcut_row_out(permit, out);
            }
            if ended(self, out) {
                break;
            }
        }
        // the machine as the ticks leave it where the instruction ends
        self.shortcut_chips_catch_up(permit, &mut flow, out);
        self.shortcut_settle(permit, out);
        debug_assert!(self.cpu.is_activated(), "an instruction ends before a T-state");
    }

    /// After a quiet quarter, or one of an I/O cycle: whether the Z80 can go on alone, and for
    /// how many characters of the CRTC (see [`Flow`]). Not on a board where something else has a
    /// part in each microsecond or looks at the Z80 in it: the CPC+'s ASIC, a card on the
    /// expansion port.
    ///
    /// SHORTCUT: only at the precision of a NOP (see `shortcut_permit`), never on the ticks.
    #[inline(always)]
    fn shortcut_look_ahead(&mut self, permit: Shortcuts, flow: &mut Flow) {
        flow.z80_alone = !V::IS_PLUS
            && flow.calm
            && flow.steady
            && self.expansion_port.is_none()
            && self.probes.trace_pc_from.is_none();
        if flow.z80_alone {
            flow.period = self.video.ga_period();
            flow.int_n = self.video.ga_int_n(permit);
            flow.characters = if flow.counted {
                self.video.crtc().shortcut_plain_characters(permit)
            } else {
                0
            };
        }
    }

    /// A quiet quarter of the Z80 alone (see [`Flow`]): its T-state and its memory cycle, as
    /// [`Self::shortcut_quiet_quarter`] does them. True when the T-state left it inside an
    /// instruction.
    ///
    /// A write to a byte the picture has yet to read, for a character the CRTC is past, waits
    /// until it has.
    ///
    /// SHORTCUT: only at the precision of a NOP (see `shortcut_permit`), never on the ticks.
    #[inline(always)]
    fn shortcut_quarter_alone<O: VideoOut>(&mut self, permit: Shortcuts, flow: &mut Flow, out: &mut O) -> bool {
        let period = flow.period;
        if period == CRTC_QUARTER {
            flow.characters -= 1;
        }
        let ready = self.video.shortcut_ga_ready_at(permit, period);
        self.cpu.shortcut_t_state(permit, ready, flow.int_n);
        self.t_state_counted();
        debug_assert!(self.cpu.get_pin(Z80Pin::Neg_IORQ), "no I/O cycle in a quiet quarter");
        let inside = !self.cpu.at_instruction_start();
        if !self.cpu.get_pin(Z80Pin::Neg_WR) || self.memory_written.is_some() {
            let strobe = period == STROBE_QUARTER;
            if strobe && self.shortcut_picture_waits_for(permit, flow, self.cpu.get_address_from_pins()) {
                self.shortcut_chips_catch_up(permit, flow, out);
            }
            self.serve_write_with(permit, strobe);
        }
        if !self.cpu_request_byte_read() {
            self.memory_read_served = false;
        } else if period == CRTC_QUARTER && !self.memory_read_served {
            let rom = self.video.shortcut_ga_rom_at(permit, self.cpu.get_address_from_pins());
            self.answer_memory_read_with(permit, rom);
        }
        flow.quarters += 1;
        flow.period = (period + 4) & 15;
        inside
    }

    /// The whole memory cycle that starts with the quarter to come, or the internal T-states,
    /// where the Z80 runs alone (see [`Flow`]): the quarters of
    /// [`Self::shortcut_quarter_alone`] they last, in one step. False where it is neither, or the CRTC's next event comes before it ends.
    ///
    /// The Gate Array only lets a cycle past its T2 on one T-state in four, the one on the
    /// quarter of its write strobe: a cycle that starts on any quarter waits for it, reads its
    /// byte or writes it once, and sees one character of the CRTC counted, no more.
    ///
    /// SHORTCUT: only at the precision of a NOP (see `shortcut_permit`), never on the ticks.
    #[inline(always)]
    fn shortcut_cycle_alone<O: VideoOut>(&mut self, permit: Shortcuts, flow: &mut Flow, out: &mut O) -> bool {
        let int_n = flow.int_n;
        let internal = self.cpu.shortcut_internal_t_states(permit);
        if internal > 0 {
            // (the CRTC's quarters among theirs)
            let first = (CRTC_QUARTER.wrapping_sub(flow.period) & 15) / 4;
            let characters = (internal + 3 - first) / 4;
            if flow.characters < characters {
                return false;
            }
            self.cpu.shortcut_idle(permit, int_n);
            self.shortcut_quarters_alone(permit, flow, internal, characters);
            return true;
        }
        if flow.characters == 0 || self.probes.bus_log.is_some() {
            return false;
        }
        let Some(cycle) = self.cpu.shortcut_cycle_to_come(permit, int_n) else {
            return false;
        };
        const { assert!(CRTC_QUARTER + 4 == STROBE_QUARTER) };
        debug_assert!((0..4).all(|quarter| {
            let period = 1 + 4 * quarter;
            self.video.shortcut_ga_ready_at(permit, period) == (period == STROBE_QUARTER)
        }));
        // (T1 and the T-states that wait, to the one T2 is let go on)
        let before_t2 = (CRTC_QUARTER.wrapping_sub(flow.period) & 15) / 4 + 1;
        let quarters = before_t2 + 1 + cycle.t_states_after_t2();
        match cycle {
            MemoryCycle::Fetch { .. } => {
                let address = self.cpu.pc();
                let rom = self.video.shortcut_ga_rom_at(permit, address);
                let byte = self.byte_for_the_z80(permit, address, rom);
                self.cpu.shortcut_fetch(permit, int_n, byte);
            },
            MemoryCycle::Read => {
                self.cpu.shortcut_cycle_t1(permit, int_n);
                let address = self.cpu.get_address_from_pins();
                let rom = self.video.shortcut_ga_rom_at(permit, address);
                let byte = self.byte_for_the_z80(permit, address, rom);
                self.cpu.set_data_on_pins(byte);
                self.cpu.shortcut_cycle_goes_on(permit);
                self.cpu.shortcut_cycle_goes_on(permit);
            },
            MemoryCycle::Write => {
                self.cpu.shortcut_cycle_t1(permit, int_n);
                self.cpu.shortcut_cycle_goes_on(permit);
                flow.quarters += u16::from(before_t2);
                if self.shortcut_picture_waits_for(permit, flow, self.cpu.get_address_from_pins()) {
                    self.shortcut_chips_catch_up(permit, flow, out);
                }
                flow.quarters = flow.quarters.wrapping_sub(u16::from(before_t2));
                self.serve_write_with(permit, true);
                self.cpu.shortcut_cycle_goes_on(permit);
                self.memory_written = None;
            },
        }
        self.memory_read_served = false;
        self.shortcut_quarters_alone(permit, flow, quarters, 1);
        true
    }

    /// The Z80 has had the T-states of `quarters` quarters alone, the CRTC's of `characters`
    /// among them.
    ///
    /// SHORTCUT: only at the precision of a NOP (see `shortcut_permit`), never on the ticks.
    #[inline(always)]
    fn shortcut_quarters_alone(&mut self, _permit: Shortcuts, flow: &mut Flow, quarters: u8, characters: u8) {
        self.t_states_counted(quarters);
        self.stepper.quarters_run += u64::from(quarters) - 1;
        flow.characters -= characters;
        flow.quarters = flow.quarters.wrapping_add(u16::from(quarters));
        flow.period = (flow.period + 4 * quarters) & 15;
    }

    /// Whether the byte at `address` may be one of those the picture has yet to read for the
    /// characters gone while the Z80 ran alone (whatever the bank the Z80 writes in).
    ///
    /// SHORTCUT: only at the precision of a NOP (see `shortcut_permit`), never on the ticks.
    #[inline(always)]
    fn shortcut_picture_waits_for(&self, _permit: Shortcuts, flow: &Flow, address: u16) -> bool {
        // (the characters of a line: one after the other in the 2K of its row, and round)
        const ROW: u16 = 0x3800;
        const IN_ROW: u16 = 0x07ff;
        let first = self.video.crtc().get_address_from_pins() & !1;
        let bytes = 2 * (flow.quarters / 4 + 2);
        (address ^ first) & ROW == 0 && address.wrapping_sub(first) & IN_ROW < bytes
    }

    /// The chips' part of the quarters the Z80 ran alone (see [`Flow`]), each in its order: what
    /// [`Self::shortcut_quiet_quarter`] does of them where the Gate Array is steady and the
    /// CRTC's characters are plain.
    ///
    /// SHORTCUT: only at the precision of a NOP (see `shortcut_permit`), never on the ticks.
    fn shortcut_chips_catch_up<O: VideoOut>(&mut self, permit: Shortcuts, flow: &mut Flow, out: &mut O) {
        let quarters = std::mem::take(&mut flow.quarters);
        if quarters == 0 {
            return;
        }
        self.stepper.quiet_quarters_run += u64::from(quarters);
        let mut period = self.video.ga_period();
        for _ in 0..quarters {
            match period {
                1 => {
                    // (the character is given on the last period but one)
                    self.stepper.shortcut_lazy.pixels += 3;
                    self.shortcut_row_out(permit, out);
                    self.shortcut_give_character(permit);
                    self.stepper.shortcut_lazy.pixels = 1;
                    self.stepper.shortcut_lazy.crtc_ticks += 4;
                }
                CRTC_QUARTER => {
                    self.microsecond_around_the_crtc();
                    self.video.crtc_mut().shortcut_count_plain(permit, 1);
                    self.stepper.shortcut_lazy.pixels += 4;
                    self.stepper.shortcut_lazy.crtc_ticks = 1;
                }
                _ => {
                    if period == CLOCK_RISES_QUARTER {
                        self.fdc.shortcut_microsecond(permit);
                        self.psg.shortcut_microsecond(permit);
                    }
                    self.stepper.shortcut_lazy.pixels += 4;
                    self.stepper.shortcut_lazy.crtc_ticks += 4;
                }
            }
            period = (period + 4) & 15;
        }
        self.video.shortcut_ga_steady_quarters(permit, quarters);
        let lazy = &mut self.stepper.shortcut_lazy;
        lazy.int_n_before = flow.int_n;
        (lazy.wires, lazy.ga, lazy.clocks, lazy.ga_inputs) = (true, true, true, true);
    }

    /// The wires between the chips after a whole tick of the stepper: those from the Z80 the
    /// quiet quarters before it left as they were ([`Lazy`]) are copied whether its pins moved
    /// on this tick or not. (The Gate Array's pins are written by the tick if it is the last
    /// of its instruction.)
    ///
    /// SHORTCUT: only at the precision of a NOP (see `shortcut_permit`), never on the ticks.
    #[inline(always)]
    pub(super) fn shortcut_wires_after_tick(&mut self, permit: Shortcuts) {
        let lazy = self.stepper.shortcut_lazy.shortcut_take(permit);
        self.sync_chips_pins_with(permit, lazy.wires);
        if lazy.wires && self.ram_banking {
            // (the PAL acts on the address a tick after the wires gave it: it has been there
            // for longer)
            self.pal.tick();
        }
    }

    /// What the quiet ticks left to do ([`Lazy`]), done: the board and its chips are as the
    /// ticks leave them.
    ///
    /// SHORTCUT: only at the precision of a NOP (see `shortcut_permit`), never on the ticks.
    #[inline(always)]
    fn shortcut_settle<O: VideoOut>(&mut self, permit: Shortcuts, out: &mut O) {
        self.shortcut_catch_up(permit, out);
        let lazy = self.stepper.shortcut_lazy.shortcut_take(permit);
        if lazy.wires {
            self.wires_from_cpu();
            self.fdc_acts();
            if self.ram_banking {
                self.pal.tick();
            }
            // (its inputs only: there was no output for it to take. The large RAM card has its
            // own from the wires, and acts on an output too.)
            self.printer_latch();
            // (the Z80's bus last moved a tick or more ago: the CRTC had these pins on the
            // tick before too)
            self.video.crtc_mut().save_pins_state();
        }
        if lazy.ga {
            self.video.shortcut_ga_drive(permit);
        }
    }

    /// Whether the board's two video chips let a quarter be quiet: no sync is on its way in the
    /// Gate Array or the CRTC ([`VideoChips::shortcut_chips_are_quiet`]), and every card on the
    /// expansion port rests. Only a whole tick or the CRTC's character changes the answer (a
    /// card's, a whole tick): it is asked again after each.
    ///
    /// SHORTCUT: only at the precision of a NOP (see `shortcut_permit`), never on the ticks.
    #[inline(always)]
    fn shortcut_board_is_calm(&self, permit: Shortcuts) -> bool {
        // (what a tick clocks or watches keeps the board on the ticks: `ticks_forced_by`)
        debug_assert!(self.ticks_forced_by().is_none());
        self.video.shortcut_chips_are_quiet(permit)
            && self.expansion_port.as_ref().is_none_or(|port| {
                port.shortcut_rests(permit, self.video.ga_roms_paged().1)
            })
    }

    /// Whether the quarter that starts is quiet ([`Self::shortcut_quiet_quarter`]), on a board
    /// that is `calm` ([`Self::shortcut_board_is_calm`]): the Z80 is in a memory cycle or an
    /// internal one, nothing of an I/O cycle is left to clear, the PSG's bus is settled.
    ///
    /// SHORTCUT: only at the precision of a NOP (see `shortcut_permit`), never on the ticks.
    #[inline(always)]
    fn shortcut_quarter_is_quiet(&self, permit: Shortcuts, calm: bool) -> bool {
        calm && self.cpu.get_pin(Z80Pin::Neg_IORQ)
            && self.cpu.shortcut_no_io_in_next_t_state(permit)
            && !self.io_write_serviced
            && self.stepper.psg_bus.settled
            && self.video.shortcut_asic_is_idle(permit)
    }

    /// Whether the quarter that starts, on a `calm` board, is one of an I/O cycle that can be one
    /// step ([`Self::shortcut_quiet_quarter`] with `IO`): an input or an output of the Z80, under
    /// way or about to start or just over, at an address that is not the CRTC's (which then stays
    /// quiet).
    ///
    /// Not one where something looks at the cycle tick by tick: a card on the expansion port (but one
    /// that only takes outputs, [`Self::shortcut_cards_take_output`]), the CPC+'s ASIC, the debugger's
    /// bus log.
    ///
    /// SHORTCUT: only at the precision of a NOP (see `shortcut_permit`), never on the ticks.
    #[inline(always)]
    fn shortcut_quarter_is_io(&self, permit: Shortcuts, calm: bool) -> bool {
        const CRTC: u16 = 1 << 14;
        if !calm || !self.shortcut_io_is_the_chips_alone(permit) {
            return false;
        }
        let address = self.cpu.get_address_from_pins();
        // (its cycle over, only what it left is to clear, whatever the address is by now)
        let over = self.cpu.get_pin(Z80Pin::Neg_IORQ) && self.cpu.shortcut_no_io_in_next_t_state(permit);
        over || address & CRTC != 0
    }

    /// Whether nothing looks at an I/O cycle tick by tick but the chips it is for (see
    /// [`Self::shortcut_quarter_is_io`]), and it is one: no interrupt acknowledge.
    ///
    /// SHORTCUT: only at the precision of a NOP (see `shortcut_permit`), never on the ticks.
    #[inline(always)]
    fn shortcut_io_is_the_chips_alone(&self, permit: Shortcuts) -> bool {
        // (the first quarter after a reset: the PSG has yet to see its clock as it is)
        let clocked = self.stepper.shortcut_lazy.clocks || self.video.ga_cclk(permit) == self.psg.get_pin(PsgPin::CLOCK);
        !V::IS_PLUS
            && self.expansion_port.as_ref().is_none_or(|port| port.shortcut_only_takes_outputs(permit))
            && self.probes.bus_log.is_none()
            && clocked
            && self.cpu.shortcut_no_acknowledge(permit)
    }

    /// Whether the quarter that starts is one of a write of the Z80 to the CRTC alone that can
    /// be one step (as [`Self::shortcut_quarter_is_io`]): one that moves no sync
    /// (`Crtc::shortcut_write_moves_no_sync`), under way, about to start or just over.
    ///
    /// SHORTCUT: only at the precision of a NOP (see `shortcut_permit`), never on the ticks.
    #[inline(always)]
    fn shortcut_quarter_is_crtc_write(&self, permit: Shortcuts) -> bool {
        const SELECTS: u16 = 0xfc00;
        const CRTC_ALONE: u16 = 0xbc00;
        let cpu = &self.cpu;
        let address = cpu.get_address_from_pins();
        // (its cycle over, only what it left is to clear)
        let over = cpu.get_pin(Z80Pin::Neg_IORQ) && cpu.shortcut_no_io_in_next_t_state(permit);
        let written = address & SELECTS == CRTC_ALONE && !cpu.get_pin(Z80Pin::A9);
        let period = self.video.ga_period();
        // (the cards are told of the CRTC's ticks, which it counts itself here: none plugged)
        (over || written)
            && self.expansion_port.is_none()
            && self.shortcut_io_is_the_chips_alone(permit)
            && self.video.shortcut_syncs_are_quiet(permit)
            && self.video.crtc().shortcut_write_moves_no_sync(
                permit,
                !over && cpu.get_pin(Z80Pin::A8),
                cpu.get_data_from_pins(),
                period == CRTC_QUARTER,
            )
    }

    /// The CRTC's part of a tick on which it counts no character, in a quarter of a write to
    /// it ([`Self::shortcut_quarter_is_crtc_write`]): the write where the chip takes it, and
    /// the DISPEN it moves. `period`: the Gate Array's on that tick.
    ///
    /// SHORTCUT: only at the precision of a NOP (see `shortcut_permit`), never on the ticks.
    #[inline(always)]
    fn shortcut_crtc_tick(&mut self, permit: Shortcuts, period: u8) {
        let crtc = self.video.crtc_mut();
        let shown = crtc.shortcut_display_a_write_may_move(permit);
        crtc.clock_ticked();
        if crtc.must_execute_tick() {
            crtc.execute_tick();
        }
        if let Some(shown) = shown {
            self.shortcut_display_moved(permit, shown, period);
        }
        debug_assert!(self.video.shortcut_syncs_are_quiet(permit), "a write moved a sync");
    }

    /// What the chips on the Z80's I/O bus do on a tick (see [`Board::tick_at`]): all of them
    /// act on the levels of their pins, but the PSG where its clock rises (`clock_rises`).
    ///
    /// An output holds its levels for many ticks: once the chips have had them for
    /// [`IO_BUS_TICKS`] and the PSG's bus is settled, another tick finds nothing to do but the
    /// PSG's clock. (Not an input: what a port reads may move while it lasts.)
    ///
    /// SHORTCUT: only at the precision of a NOP (see `shortcut_permit`), never on the ticks.
    #[inline(always)]
    fn shortcut_io_bus_tick(&mut self, permit: Shortcuts, clock_rises: bool) {
        let io_cycle = !self.cpu.get_pin(Z80Pin::Neg_IORQ);
        if self.stepper.psg_bus.io_ticks >= IO_BUS_TICKS
            && self.stepper.psg_bus.settled
            && !(io_cycle && self.cpu_request_byte_input())
        {
            if clock_rises {
                self.psg.shortcut_microsecond(permit);
            }
            return;
        }
        self.stepper.psg_bus.io_ticks = self.stepper.psg_bus.io_ticks.saturating_add(1);
        if io_cycle {
            self.ppi.tick();
        }
        if clock_rises {
            // (the pin as the quiet quarters left it: its fall, which the chip does nothing on)
            self.psg.set_pin(PsgPin::CLOCK, false);
            self.psg.save_pins_state();
        }
        let clock = clock_rises || self.psg.get_pin(PsgPin::CLOCK);
        self.shortcut_sync_psg_when_due(permit, io_cycle, clock);
        self.latches_on_the_io_bus(io_cycle);
    }

    /// The Z80's bus lines on the pins of the chips wired to them, where they moved since they
    /// had the levels of `bus` (its pin word) or were left behind by a quiet quarter; and the
    /// FDC, which acts on those that move and on the rise of its clock (`clock_rises`), both in
    /// one tick where they come together.
    ///
    /// SHORTCUT: only at the precision of a NOP (see `shortcut_permit`), never on the ticks.
    #[inline(always)]
    fn shortcut_io_wires(&mut self, _permit: Shortcuts, bus: u64, clock_rises: bool) {
        let moved = (self.cpu.pins_buffer().1 ^ bus) & CPU_BUS_PINS != 0;
        let copied = std::mem::take(&mut self.stepper.shortcut_lazy.wires) || moved;
        if clock_rises {
            // (the pin as the quiet quarters left it: its fall, which the chip does nothing on)
            self.fdc.set_pin(FdcPin::CLK, false);
            self.fdc.save_pins_state();
            self.fdc.set_pin(FdcPin::CLK, true);
        }
        if copied {
            self.wires_from_cpu();
            self.stepper.psg_bus.io_ticks = 0;
        }
        if copied || clock_rises {
            self.fdc_acts();
        }
    }

    /// A quiet quarter ([`Self::shortcut_quarter_is_quiet`]) as one step: what its four ticks
    /// of [`Board::tick_at`] do, each thing once and where it happens. True when the T-state
    /// left the Z80 inside an instruction.
    ///
    /// - The Z80 has its T-state, with the /WAIT and the /INT the Gate Array gives it there. A
    ///   write it holds is done on the Gate Array's strobe, a read answered on its period.
    /// - The Gate Array has its four periods. `steady` (`Ga::shortcut_is_steady`, no sync on
    ///   its way through it; or one that comes to no output of it in these periods,
    ///   `Ga::shortcut_coasts`): the sequencer alone, in two steps; the picture waits. Otherwise
    ///   two steps that each follow the Z80's pins and show two ticks (`Ga::shortcut_half`).
    /// - Once per microsecond, in the quarter its clock falls in, the CRTC does its character
    ///   (with the tape and the rest of [`Board::microsecond`]). If that starts a sync, the
    ///   quarter is finished on the ticks.
    /// - Once per microsecond, in the quarter the Gate Array takes it, the character the CRTC
    ///   counted is given to the Gate Array; when it is steady, after the 16 ticks of picture
    ///   before it went to `out` in a row.
    /// - Once per microsecond, in the quarter the 1 MHz clock rises in, the FDC and the PSG
    ///   have their microsecond.
    ///
    /// Everything else waits ([`Lazy`]) for [`Self::shortcut_catch_up`], where the instruction
    /// ends or before a whole tick: the pins that carry a clock, the CRTC's count of ticks, the
    /// wires from the Z80's bus, the Gate Array's output pins; and, of a steady Gate Array, the
    /// Z80's pins on its own and the picture since the last row.
    ///
    /// `IO`: the quarter is one of an I/O cycle ([`Self::shortcut_quarter_is_io`]). The wires
    /// from the Z80's bus are then copied where its pins moved, after the T-state and after the
    /// fall of the Z80's clock (which ends an input), and the chips on them act on the three
    /// ticks that follow the T-state. In the quarter the 1 MHz clock rises in, the FDC and the
    /// PSG have it with their pins as the cycle moves them: on the tick of the T-state for the
    /// one, on the next for the other. A Gate Array the cycle is for takes the byte in between
    /// two halves of the quarter: a steady one stays so (`Ga::shortcut_takes`).
    ///
    /// `CRTC` (with `IO`): the cycle is a write to the CRTC
    /// ([`Self::shortcut_quarter_is_crtc_write`]), which has its four ticks one by one, each
    /// with the pins the Z80 has left on it by then ([`Self::shortcut_crtc_tick`]).
    ///
    /// SHORTCUT: only at the precision of a NOP (see `shortcut_permit`), never on the ticks.
    #[inline(always)]
    fn shortcut_quiet_quarter<O: VideoOut, const IO: bool, const CRTC: bool>(
        &mut self,
        permit: Shortcuts,
        calm: &mut bool,
        steady: &mut bool,
        out: &mut O,
    ) -> bool {
        // (the T-states are on the periods 1, 5, 9 and 13 of the Gate Array; the memory answers
        // a read on period 10, and the CRTC's clock falls with it)
        let period = self.video.ga_period();
        debug_assert_eq!(period % 4, 1, "a quarter starts on a T-state");
        let character = period == CRTC_QUARTER;
        const { assert!(MEMORY_READ_PERIOD == CRTC_QUARTER + 1) };
        // (a register of the Gate Array may be written in this quarter)
        let ga_written = IO
            && period == REGISTER_QUARTER
            && self.cpu.get_pin(Z80Pin::A14)
            && !self.cpu.get_pin(Z80Pin::A15);
        // (the 1 MHz clock rises with the tick of the T-state)
        let clock_rises = period == CLOCK_RISES_QUARTER;
        let bus = self.cpu.pins_buffer().1;
        if !*steady {
            *steady = self.video.shortcut_ga_is_steady(permit);
        }
        // (the Gate Array is stepped one way through the quarter; what its CCLK's fall makes
        // of it is for the next)
        let coasts = !*steady && self.video.shortcut_ga_coasts(permit);
        // (but where the byte it takes makes it move, see below)
        let mut was_steady = *steady || coasts;
        if !was_steady {
            // (it follows the Z80's pins and shows its ticks itself)
            self.shortcut_ga_catch_up(permit, out);
        }
        if CRTC {
            let ticks = std::mem::take(&mut self.stepper.shortcut_lazy.crtc_ticks);
            let crtc = self.video.crtc_mut();
            if ticks > 0 {
                crtc.shortcut_clock_ticked_quiet(permit, ticks);
            }
            // (its character clock is behind it)
            crtc.save_pins_state();
            self.shortcut_crtc_tick(permit, period);
        }

        // the T-state. (The Z80's clock pin is high, as the last T-state left it.)
        let int_n = self.video.ga_int_n(permit);
        let (_, ready, int_n_wired) = self.clocks_as_wired((true, self.video.ga_ready(permit), int_n));
        self.cpu.shortcut_t_state(permit, ready, int_n_wired);
        self.video.shortcut_watch_z80_clock(permit, &self.cpu);
        self.t_state_counted();
        debug_assert!(IO || self.cpu.get_pin(Z80Pin::Neg_IORQ), "no I/O cycle in a quiet quarter");
        if IO {
            self.shortcut_io_wires(permit, bus, clock_rises);
            if !CRTC && self.expansion_port.is_some() {
                self.shortcut_cards_take_output(permit, bus);
            }
        }
        if CRTC {
            self.shortcut_crtc_tick(permit, period + 1);
        }
        let inside = !self.cpu.at_instruction_start();
        // (the CPC+: a write to its register page the ASIC just took from the Z80's pins waits
        // for its clocks; the one of the tick after the T-state, those of the last two below)
        if V::IS_PLUS {
            self.video.asic_clock();
            // (and it counts a read of data on the period that comes, after the ticks of its
            // video left to make and that period's)
            const { assert!(bemu_chips::asic::DATA_READ_PERIOD == CRTC_QUARTER + 1) };
            if character {
                let sooner = 1 + self.stepper.shortcut_lazy.pixels;
                self.video.shortcut_asic_data_read(permit, sooner);
            }
        }

        // the two periods of the Gate Array that follow it
        let mut int_n_before = int_n;
        if was_steady {
            self.video.shortcut_ga_steady_half(permit, true, coasts);
            self.stepper.shortcut_lazy.ga_inputs = true;
        } else {
            self.shortcut_z80_pins_to_ga(permit);
            let (shown, int_n) = self.video.shortcut_ga_half(permit, true, None);
            int_n_before = int_n;
            out.tick(shown[0]);
            out.tick(shown[1]);
        }
        let mut int_n_wired = self.shortcut_interrupt_wire(permit, int_n_before);
        // the cycle the T-state left on the pins: the RAM written on the Gate Array's strobe,
        // a read answered on its period
        if IO {
            if !self.cpu.get_pin(Z80Pin::Neg_WR) || self.io_write_serviced {
                self.serve_write(permit);
            }
            self.shortcut_io_bus_tick(permit, clock_rises);
        }
        self.shortcut_memory_cycle(permit, character);

        // (an ASIC sends the monitor its Gate Array's VSYNC gated by its CRTC's, a wire inside
        // the chip: while the Gate Array's is on, the ticks of picture a steady one left to
        // show go out before the character that may move the CRTC's)
        let shown_early =
            V::VSYNC_GATED_BY_CRTC && character && was_steady && self.video.ga_monitor_sync().1;
        if shown_early {
            self.stepper.shortcut_lazy.pixels += 2;
            self.shortcut_row_out(permit, out);
        }
        if character {
            // the CRTC's character clock fell with the second period: the ticks it had to
            // count, then its character
            let ticks = std::mem::take(&mut self.stepper.shortcut_lazy.crtc_ticks) + 2;
            if self.expansion_port.is_some() {
                // (the cards have their part of this tick before the CRTC)
                self.shortcut_cards_rested(permit, ticks + 1);
            }
            let crtc = self.video.crtc_mut();
            if !CRTC {
                crtc.shortcut_clock_ticked_quiet(permit, ticks);
            }
            crtc.set_pin(CrtcPin::CCLK, true);
            crtc.save_pins_state();
            crtc.set_pin(CrtcPin::CCLK, false);
            crtc.clock_ticked();
            // (the CPC+'s ASIC may raise its interrupt on its Gate Array, which then looks at
            // the Z80's pins)
            if V::IS_PLUS && self.stepper.shortcut_lazy.ga_inputs {
                self.shortcut_z80_pins_to_ga(permit);
            }
            let raised = self.microsecond();
            // (and the register it answers a read with may have changed: see
            // `handle_read_access`)
            if V::IS_PLUS && self.memory_read_served {
                self.shortcut_asic_byte_to_z80(permit);
            }
            *calm = !raised
                && if CRTC {
                    self.video.crtc_mut().save_pins_state();
                    self.video.shortcut_syncs_are_quiet(permit)
                } else {
                    self.video.shortcut_chips_are_quiet(permit)
                };
            if !*calm {
                // a sync on its way: what was left to do, then the two ticks left as the ticks
                // do them, the CRTC's part of the first being done
                if was_steady && !shown_early {
                    self.stepper.shortcut_lazy.pixels += 2;
                }
                self.shortcut_quarter_ends_whole(permit, int_n_wired, out);
                *calm = self.shortcut_board_is_calm(permit);
                *steady = false;
                return inside;
            }
            // (the fall of CCLK is what moves the Gate Array's steadiness)
            *steady = self.video.shortcut_ga_is_steady(permit);
        } else if CRTC {
            self.shortcut_crtc_tick(permit, period + 2);
        }

        // (the ASIC's clocks of the two ticks left: a quarter that ends on the ticks has them
        // there, see `shortcut_quarter_ends_whole`)
        if V::IS_PLUS {
            self.video.asic_clock();
            self.video.asic_clock();
        }

        // (the picture of the first half of the quarter has gone out)
        let mut row_cut = shown_early;
        // the fall of the Z80's clock (which ends nothing in a quiet quarter: no input is
        // under way, and its pins stay), and the two periods left; the character the CRTC
        // counted is given to the Gate Array between them, on its period
        if IO {
            // (which ends an input: the Z80 takes what is on the bus then)
            self.shortcut_io_bus_tick(permit, false);
            if self.cpu_request_byte_input() {
                self.handle_read_access(permit);
            }
            let byte = self.cpu.get_data_from_pins();
            if period == REGISTER_QUARTER && !self.cpu.get_pin(Z80Pin::Neg_IORQ) {
                // (the byte on the bus, on the Gate Array's side of it: /244E)
                self.video.ga_mut().set_byte_on_pins(GaPin::D0, byte);
            }
            let bus = self.cpu.pins_buffer().1;
            if !CRTC {
                // (the cards see the pins of the tick before: these, on the tick of the fall)
                self.z80_wires_to_expansion_port();
            }
            self.cpu.falling_edge();
            self.shortcut_io_wires(permit, bus, false);
            if CRTC {
                self.shortcut_crtc_tick(permit, (period + 3) & 15);
            }
            self.shortcut_io_bus_tick(permit, false);
            // (an I/O request that is no acknowledge, still there on the period that comes)
            let taken = ga_written
                && !self.cpu.get_pin(Z80Pin::Neg_IORQ)
                && self.cpu.get_pin(Z80Pin::Neg_M1);
            if was_steady && taken {
                // the picture up to the period that takes it: the pens of that one already have
                // their colour from it
                self.stepper.shortcut_lazy.pixels += 2;
                row_cut = true;
                if self.video.shortcut_ga_takes_quietly(permit, byte) {
                    self.shortcut_row_out(permit, out);
                    self.video.shortcut_ga_takes(permit, byte);
                } else {
                    // (it moves its /INT: the rest of the quarter is followed)
                    self.shortcut_ga_catch_up(permit, out);
                    (*steady, was_steady) = (false, false);
                }
            }
            if !was_steady {
                self.shortcut_z80_pins_to_ga(permit);
            }
        } else {
            self.cpu.falling_edge();
        }
        const { assert!(CHARACTER_PERIOD == 4) };
        if was_steady {
            self.video.shortcut_ga_steady_half(permit, false, coasts);
            if period == 1 {
                // (the picture up to the character goes out first: 16 ticks of it in a steady
                // microsecond)
                self.stepper.shortcut_lazy.pixels += 3;
                self.shortcut_row_out(permit, out);
                self.shortcut_give_character(permit);
                self.stepper.shortcut_lazy.pixels = 1;
            } else {
                self.stepper.shortcut_lazy.pixels += if row_cut { 2 } else { 4 };
            }
        } else {
            let given = (period == 1).then(|| self.shortcut_character_bytes(permit));
            let (shown, int_n) = self.video.shortcut_ga_half(permit, false, given);
            if let Some(given) = given {
                self.shortcut_give_under_border(permit, given);
            }
            int_n_before = int_n;
            out.tick(shown[0]);
            out.tick(shown[1]);
        }
        int_n_wired = self.shortcut_interrupt_wire(permit, int_n_before);
        if clock_rises && !IO {
            // the 1 MHz clock rose: the FDC's microsecond, and the PSG's (which takes it from
            // its pin, as a tick gives it: the fall, then the rise)
            self.fdc.shortcut_microsecond(permit);
            self.psg.set_pin(PsgPin::CLOCK, false);
            self.psg.save_pins_state();
            self.psg.set_pin(PsgPin::CLOCK, true);
            self.psg.tick();
        }
        // (the CPC+'s ASIC looks at its Gate Array's request on every tick: the last of the
        // quarter sees the one of the period before)
        self.video.shortcut_watch_ga_interrupt(permit, int_n_before);
        let lazy = &mut self.stepper.shortcut_lazy;
        if !CRTC {
            lazy.crtc_ticks += if character { 1 } else { 4 };
        }
        lazy.int_n_before = int_n_wired;
        lazy.cards_before_fall = IO && !CRTC;
        (lazy.wires, lazy.ga, lazy.clocks) = (!IO, true, true);
        if CRTC {
            *calm = self.shortcut_board_is_calm(permit);
        }
        inside
    }

    /// The end of a quiet quarter whose character started a sync: what was left to do, then the
    /// two ticks left as the ticks do them, the CRTC's part of the first being done.
    ///
    /// A function of its own, as [`Self::shortcut_whole_quarter`].
    ///
    /// SHORTCUT: only at the precision of a NOP (see `shortcut_permit`), never on the ticks.
    #[inline(never)]
    fn shortcut_quarter_ends_whole<O: VideoOut>(&mut self, permit: Shortcuts, int_n_before: bool, out: &mut O) {
        self.shortcut_ga_catch_up(permit, out);
        self.fdc.set_pin(FdcPin::CLK, false);
        self.fdc_acts();
        self.shortcut_wire_clocks_to_z80(permit, int_n_before);
        if self.expansion_port.is_some() {
            // (the last tick of the cards' rest: this one's, before the CRTC's character)
            let cursor = self.stepper.shortcut_lazy.cursor_before;
            self.shortcut_cards_pins(permit, cursor, cursor);
        }
        self.stepper.shortcut_lazy = Lazy { wires: true, ga: true, crtc_done: true, ..Lazy::default() };
        self.stepper.psg_bus.io_ticks = 0;
        out.tick(self.tick_at::<Shortcuts, 2>(permit));
        out.tick(self.tick_at::<Shortcuts, 3>(permit));
    }

    /// The memory cycle the Z80's T-state left on its pins, served as the ticks of the quarter
    /// serve it: the RAM written on the Gate Array's strobe (or what a write that ended left to
    /// forget), a read answered when `answers` (the quarter of the Gate Array's period for
    /// it). The Gate Array is given the Z80's pins for these, if it has not got them.
    ///
    /// SHORTCUT: only at the precision of a NOP (see `shortcut_permit`), never on the ticks.
    #[inline(always)]
    fn shortcut_memory_cycle(&mut self, permit: Shortcuts, answers: bool) {
        let write = !self.cpu.get_pin(Z80Pin::Neg_WR)
            || self.memory_written.is_some()
            || (V::IS_PLUS && self.write_pending.is_some());
        let asked = self.cpu_request_byte_read();
        if !asked {
            self.memory_read_served = false;
        }
        let read = asked && answers && !self.memory_read_served;
        if write || read {
            if self.stepper.shortcut_lazy.ga_inputs {
                self.shortcut_z80_pins_to_ga(permit);
            }
            if write {
                self.serve_write(permit);
            }
            if read {
                self.answer_memory_read(permit);
            }
        }
    }

    /// The INT wire of the expansion port, for two periods of the Gate Array (its /INT after the
    /// first: `int_n`; after the second: the one it has). What the wire gives the Z80 after the
    /// first (see [`ExpansionPort::interrupt_wire`]): the Gate Array's own where no card loads
    /// it.
    ///
    /// SHORTCUT: only at the precision of a NOP (see `shortcut_permit`), never on the ticks.
    #[inline(always)]
    fn shortcut_interrupt_wire(&mut self, permit: Shortcuts, int_n: bool) -> bool {
        match &mut self.expansion_port {
            Some(port) if port.interrupt_delay_ticks() > 0 => {
                port.interrupt_wire(!int_n);
                let wired = int_n || port.interrupt_is_late();
                port.interrupt_wire(!self.video.ga_int_n(permit));
                wired
            },
            _ => int_n,
        }
    }

    /// The cards of the expansion port, which rest (see [`Self::shortcut_board_is_calm`]), are
    /// told of the `ticks` that went since they were last told.
    ///
    /// SHORTCUT: only at the precision of a NOP (see `shortcut_permit`), never on the ticks.
    #[inline(never)]
    fn shortcut_cards_rested(&mut self, permit: Shortcuts, ticks: u8) {
        let cursor = self.video.crtc().get_pin(CrtcPin::CURSOR);
        self.stepper.shortcut_lazy.cursor_before = cursor;
        if let Some(port) = self.expansion_port.as_deref_mut() {
            // (CLK4 rises before the T-state, the first tick of a quarter; these end with the
            // third tick of a quarter or with the last)
            let ticks = u32::from(ticks);
            port.shortcut_rested(permit, Rested { ticks, clocks: (ticks + 1) / 4, cursor });
        }
    }

    /// The byte of an output that began with the T-state done, given to the cards of the expansion port,
    /// which only take those ([`ExpansionPort::shortcut_only_takes_outputs`]). `bus`: the Z80's pins
    /// before it.
    ///
    /// SHORTCUT: only at the precision of a NOP (see `shortcut_permit`), never on the ticks.
    #[inline(never)]
    fn shortcut_cards_take_output(&mut self, permit: Shortcuts, bus: u64) {
        // (as `ExpansionPort::io_write_started`)
        let output = |pins: u64| {
            pins & (Z80Pin::Neg_IORQ as u64 | Z80Pin::Neg_WR as u64) == 0 && pins & Z80Pin::Neg_M1 as u64 != 0
        };
        if output(self.cpu.pins_buffer().1) && !output(bus) {
            let (address, byte) = (self.cpu.get_address_from_pins(), self.cpu.get_data_from_pins());
            if let Some(port) = self.expansion_port.as_deref_mut() {
                port.shortcut_output(permit, address, byte);
            }
        }
    }

    /// The pins of the expansion port as its last tick in a quarter that is done left them
    /// (CLK4 is low then), and on the tick before it, for each the CRTC's CURSOR.
    ///
    /// SHORTCUT: only at the precision of a NOP (see `shortcut_permit`), never on the ticks.
    fn shortcut_cards_pins(&mut self, permit: Shortcuts, cursor_before: bool, cursor: bool) {
        let moved = std::mem::take(&mut self.stepper.shortcut_lazy.cards_before_fall);
        let before = self.expansion_port.as_deref().filter(|_| moved).map(|port| port.shortcut_pins(permit));
        self.wires_to_expansion_port(permit, cursor);
        if let Some(port) = self.expansion_port.as_deref_mut() {
            port.set_pin(ExpansionPin::CLK4, false);
            match before {
                Some(before) => port.shortcut_pins_moved(permit, cursor_before, before),
                None => port.shortcut_pins_rested(permit, cursor_before),
            }
        }
    }

    /// The Z80's pins the Gate Array reads, put on its pins.
    ///
    /// SHORTCUT: only at the precision of a NOP, never on the ticks.
    #[inline(always)]
    fn shortcut_z80_pins_to_ga(&mut self, _permit: Shortcuts) {
        let cpu = &self.cpu;
        bemu_base::set_pins!(self.video.ga_mut(), GaPin;
            Neg_M1 => cpu.get_pin(Z80Pin::Neg_M1),
            Neg_IORQ => cpu.get_pin(Z80Pin::Neg_IORQ),
            Neg_RD => cpu.get_pin(Z80Pin::Neg_RD),
            Neg_MREQ => cpu.get_pin(Z80Pin::Neg_MREQ),
            A15 => cpu.get_pin(Z80Pin::A15),
            A14 => cpu.get_pin(Z80Pin::A14),
        );
    }

    /// The Gate Array's clock for the Z80, its READY and its /INT, as its state has them.
    ///
    /// SHORTCUT: only at the precision of a NOP, never on the ticks.
    #[inline(always)]
    fn shortcut_ga_clock_pins(&self, permit: Shortcuts) -> (bool, bool, bool) {
        (self.video.ga_phi(permit), self.video.ga_ready(permit), self.video.ga_int_n(permit))
    }

    /// The Z80's clock, /WAIT and /INT pins (see `sync_chips_pins`), from the Gate Array's.
    ///
    /// SHORTCUT: only at the precision of a NOP, never on the ticks.
    #[inline(always)]
    fn shortcut_wire_clock_pins(&mut self, _permit: Shortcuts, clocks: (bool, bool, bool)) {
        let (phi, ready, int_n) = self.clocks_as_wired(clocks);
        bemu_base::set_pins!(&mut self.cpu, Z80Pin;
            Neg_CLK => phi,
            Neg_INT => int_n,
            Neg_WAIT => ready,
        );
    }

    /// The Gate Array's clock, READY and /INT as the Z80's pins get them: /WAIT and /INT are
    /// wired, the CPC+'s ASIC pulls them too, and a card may load the wire of /INT (see
    /// `sync_chips_pins`; a card that rests pulls neither).
    #[inline(always)]
    fn clocks_as_wired(&self, (phi, ready, int_n): (bool, bool, bool)) -> (bool, bool, bool) {
        let int_n = int_n || self.expansion_port.as_ref().is_some_and(|port| port.interrupt_is_late());
        match self.video.plus_asic() {
            Some(asic) => (
                phi,
                ready && asic.get_pin(AsicPin::Neg_WAIT),
                int_n && asic.get_pin(AsicPin::Neg_INT),
            ),
            None => (phi, ready, int_n),
        }
    }

    /// The register the CPC+'s ASIC answers the Z80's read with, on the Z80's data pins: it
    /// drives it for as long as the read lasts (see `handle_read_access`).
    ///
    /// SHORTCUT: only at the precision of a NOP, never on the ticks.
    #[inline(always)]
    fn shortcut_asic_byte_to_z80(&mut self, _permit: Shortcuts) {
        if let Some(byte) = self.video.plus_asic().and_then(|asic| asic.driven_byte(AsicPin::D0)) {
            self.cpu.set_data_on_pins(byte);
        }
    }

    /// A quarter of a microsecond: the T-state of the Z80 and the three ticks after it. True
    /// when the T-state left the Z80 inside an instruction.
    ///
    /// SHORTCUT: only at the precision of a NOP (see `shortcut_permit`), never on the ticks.
    #[inline(always)]
    fn shortcut_quarter<O: VideoOut>(
        &mut self,
        permit: Shortcuts,
        flow: &mut Flow,
        out: &mut O,
    ) -> bool {
        self.stepper.quarters_run += 1;
        let quiet = self.shortcut_quarter_is_quiet(permit, flow.calm);
        if quiet && flow.z80_alone {
            if self.shortcut_cycle_alone(permit, flow, out) {
                return true;
            }
            if flow.period != CRTC_QUARTER || flow.characters > 0 {
                return self.shortcut_quarter_alone(permit, flow, out);
            }
        }
        self.shortcut_chips_catch_up(permit, flow, out);
        if quiet {
            self.stepper.quiet_quarters_run += 1;
            flow.counted |= self.video.ga_period() == CRTC_QUARTER;
            let inside =
                self.shortcut_quiet_quarter::<O, false, false>(permit, &mut flow.calm, &mut flow.steady, out);
            self.shortcut_look_ahead(permit, flow);
            return inside;
        }
        flow.z80_alone = false;
        if self.shortcut_quarter_is_io(permit, flow.calm) {
            self.stepper.quiet_quarters_run += 1;
            flow.counted |= self.video.ga_period() == CRTC_QUARTER;
            let inside = self.shortcut_io_quarter(permit, &mut flow.calm, &mut flow.steady, out);
            if self.cpu.get_pin(Z80Pin::Neg_IORQ) {
                // (the cycle is over: the Z80 may go on alone from here)
                self.shortcut_look_ahead(permit, flow);
            }
            return inside;
        }
        if self.shortcut_quarter_is_crtc_write(permit) {
            self.stepper.quiet_quarters_run += 1;
            flow.counted = false;
            return self.shortcut_crtc_write_quarter(permit, &mut flow.calm, &mut flow.steady, out);
        }
        (flow.steady, flow.counted) = (false, false);
        let inside = self.shortcut_whole_quarter(permit, out);
        flow.calm = self.shortcut_board_is_calm(permit);
        inside
    }

    /// A quarter of an I/O cycle as one step ([`Self::shortcut_quarter_is_io`]).
    ///
    /// A function of its own, as [`Self::shortcut_whole_quarter`].
    ///
    /// SHORTCUT: only at the precision of a NOP (see `shortcut_permit`), never on the ticks.
    #[inline(never)]
    fn shortcut_io_quarter<O: VideoOut>(
        &mut self,
        permit: Shortcuts,
        calm: &mut bool,
        steady: &mut bool,
        out: &mut O,
    ) -> bool {
        self.shortcut_quiet_quarter::<O, true, false>(permit, calm, steady, out)
    }

    /// A quarter of a write to the CRTC as one step
    /// ([`Self::shortcut_quarter_is_crtc_write`]).
    ///
    /// SHORTCUT: only at the precision of a NOP (see `shortcut_permit`), never on the ticks.
    #[inline(never)]
    fn shortcut_crtc_write_quarter<O: VideoOut>(
        &mut self,
        permit: Shortcuts,
        calm: &mut bool,
        steady: &mut bool,
        out: &mut O,
    ) -> bool {
        self.shortcut_quiet_quarter::<O, true, true>(permit, calm, steady, out)
    }

    /// A quarter that is not quiet, its four ticks one by one. True when the T-state left the
    /// Z80 inside an instruction.
    ///
    /// A function of its own: a quarter in ten or twenty, but five times the code of the quiet
    /// ones. Beside them in one function, it cost them their registers.
    ///
    /// SHORTCUT: only at the precision of a NOP (see `shortcut_permit`), never on the ticks.
    #[inline(never)]
    fn shortcut_whole_quarter<O: VideoOut>(&mut self, permit: Shortcuts, out: &mut O) -> bool {
        // (what the quiet quarters before this one left to do, first)
        self.shortcut_catch_up(permit, out);
        self.stepper.psg_bus.io_ticks = 0;
        out.tick(self.tick_at::<Shortcuts, 0>(permit));
        let inside = !self.cpu.at_instruction_start();
        out.tick(self.tick_at::<Shortcuts, 1>(permit));
        out.tick(self.tick_at::<Shortcuts, 2>(permit));
        out.tick(self.tick_at::<Shortcuts, 3>(permit));
        inside
    }

    /// The picture of the periods the steady quarters left to show, to `out` in a row.
    ///
    /// SHORTCUT: only at the precision of a NOP (see `shortcut_permit`), never on the ticks.
    #[inline(always)]
    fn shortcut_row_out<O: VideoOut>(&mut self, permit: Shortcuts, out: &mut O) {
        let periods = usize::from(std::mem::take(&mut self.stepper.shortcut_lazy.pixels));
        if periods > 0 {
            let mut row = [RgbLevels::BLACK; 16];
            let (one, sync) = self.video.shortcut_ga_row(permit, periods, &mut row);
            if one {
                out.shortcut_run(permit, row[0], periods, sync);
            } else {
                out.shortcut_row(permit, &row[..periods], sync);
            }
        }
    }

    /// What the steady quarters left to do of the Gate Array: the picture since the last row,
    /// and the Z80's pins on its own. It is then as the quarters that follow the Z80's pins
    /// leave it (`Ga::shortcut_half`).
    ///
    /// SHORTCUT: only at the precision of a NOP (see `shortcut_permit`), never on the ticks.
    #[inline(always)]
    fn shortcut_ga_catch_up<O: VideoOut>(&mut self, permit: Shortcuts, out: &mut O) {
        self.shortcut_row_out(permit, out);
        if std::mem::take(&mut self.stepper.shortcut_lazy.ga_inputs) {
            self.shortcut_z80_pins_to_ga(permit);
            self.video.shortcut_ga_inputs_settled(permit);
        }
    }

    /// What the quiet quarters left to do ([`Self::shortcut_quiet_quarter`]) that a whole tick
    /// needs done, where a quarter ends:
    ///
    /// - of the Gate Array, [`Self::shortcut_ga_catch_up`];
    /// - the ticks the CRTC had to count, and those the cards rested;
    /// - the 1 MHz clock on the pins of the CRTC, the FDC and the PSG;
    /// - the Z80's clock, /WAIT and /INT.
    ///
    /// SHORTCUT: only at the precision of a NOP (see `shortcut_permit`), never on the ticks.
    #[inline(always)]
    fn shortcut_catch_up<O: VideoOut>(&mut self, permit: Shortcuts, out: &mut O) {
        if !std::mem::take(&mut self.stepper.shortcut_lazy.clocks) {
            return;
        }
        self.shortcut_ga_catch_up(permit, out);
        let cclk = self.video.ga_cclk(permit);
        let ticks = std::mem::take(&mut self.stepper.shortcut_lazy.crtc_ticks);
        if self.expansion_port.is_some() {
            // (one tick since the CRTC's character: the tick before saw the CURSOR before it)
            let before = self.stepper.shortcut_lazy.cursor_before;
            self.shortcut_cards_rested(permit, ticks);
            let cursor = self.stepper.shortcut_lazy.cursor_before;
            self.shortcut_cards_pins(permit, if ticks == 1 { before } else { cursor }, cursor);
        }
        let crtc = self.video.crtc_mut();
        crtc.shortcut_clock_ticked_quiet(permit, ticks);
        crtc.set_pin(CrtcPin::CCLK, cclk);
        crtc.save_pins_state();
        self.fdc.set_pin(FdcPin::CLK, cclk);
        self.fdc.save_pins_state();
        self.psg.set_pin(PsgPin::CLOCK, cclk);
        self.psg.save_pins_state();
        let int_n_before = self.stepper.shortcut_lazy.int_n_before;
        self.shortcut_wire_clocks_to_z80(permit, int_n_before);
    }

    /// The Z80's clock, /WAIT and /INT pins as the last two ticks of a quarter leave them: the
    /// Gate Array's of the period before (its /INT then: `int_n_before`), then of this one.
    ///
    /// SHORTCUT: only at the precision of a NOP (see `shortcut_permit`), never on the ticks.
    #[inline(always)]
    fn shortcut_wire_clocks_to_z80(&mut self, permit: Shortcuts, int_n_before: bool) {
        let (phi, ready) = self.video.shortcut_ga_clocks_a_period_ago(permit);
        self.shortcut_wire_clock_pins(permit, (phi, ready, int_n_before));
        self.cpu.save_pins_state();
        let clock = self.shortcut_ga_clock_pins(permit);
        self.shortcut_wire_clock_pins(permit, clock);
    }

    /// What the PSG's bus is made of (see `sync_psg`): the PPI's port C, its port A when it
    /// drives it, the level on port A's pins, the keyboard's line.
    #[inline]
    fn psg_bus_inputs(&self) -> (u8, Option<u8>, u8, u8) {
        let port_c = self.ppi.get_data_c_from_pins();
        (
            port_c,
            self.ppi.port_a_driven(),
            self.ppi.get_data_a_from_pins(),
            self.keyboard.line(port_c & 0x0f),
        )
    }

    /// [`Board::sync_psg`] on the ticks it can do something on.
    ///
    /// The tick does it every time. It reads the PPI's ports A and C, the keyboard's line and
    /// the Gate Array's 1 MHz clock, puts them on the PSG's pins, lets the PSG act if a pin
    /// moved, and gives port A what is on the bus. With the same inputs as the time before,
    /// and that time having left them as it found them, it sets every pin to the level it has:
    /// nothing moves, and the PSG, which acts on a pin that moved, does not act.
    ///
    /// The inputs move with an I/O cycle of the PPI (written or read), with the `clock`, and
    /// from the host between two instructions (a key, a state restored: each instruction
    /// starts from the pins as they are, see `shortcut_psg_bus_as_the_host_left_it`). A
    /// device on the joystick port answers by the time: the tick's way then. The ASIC of a
    /// CPC+ drives the PSG too, on a LOAD of its DMA: see `shortcut_psg_bus_taken`.
    ///
    /// SHORTCUT: only at the precision of a NOP (see `shortcut_permit`), never on the ticks.
    #[inline(always)]
    pub(super) fn shortcut_sync_psg_when_due(&mut self, _permit: Shortcuts, io_cycle: bool, clock: bool) {
        let asked = io_cycle && !self.ppi.get_pin(PpiPin::Neg_CS);
        if self.stepper.psg_bus.settled
            && self.joystick_port.is_none()
            && clock == self.psg.get_pin(PsgPin::CLOCK)
            // (a cycle of the PPI holds for many ticks, and moves its ports on the first)
            && (!asked || self.stepper.psg_bus.inputs == self.psg_bus_inputs())
        {
            debug_assert_eq!(self.stepper.psg_bus.inputs, self.psg_bus_inputs(), "the PSG's bus moved");
            return;
        }
        self.sync_psg(clock);
        let inputs = self.psg_bus_inputs();
        self.stepper.psg_bus.settled = inputs == self.stepper.psg_bus.inputs;
        self.stepper.psg_bus.inputs = inputs;
    }

    /// Before the board's microsecond: a LOAD of the CPC+'s DMA about to drive the PSG's pins
    /// makes the next `sync_psg` put them back, two of them at least (these inputs are none
    /// the bus can have, so that the first does not find it settled).
    ///
    /// SHORTCUT: only at the precision of a NOP (see `shortcut_permit`), never on the ticks.
    #[inline(always)]
    pub(super) fn shortcut_psg_bus_taken(&mut self, permit: Shortcuts) {
        if self.video.shortcut_asic_dma_loads_next(permit) {
            self.stepper.psg_bus.settled = false;
            self.stepper.psg_bus.inputs.0 = !self.psg_bus_inputs().0;
        }
    }

    /// As an instruction starts: whether `sync_psg` would leave the machine as it is, worked
    /// out from the pins themselves and not from what the stepper remembers (the host may have
    /// pressed a key, restored a state, written a register since the last instruction).
    ///
    /// It would when every pin it sets has its level already (the keyboard's line on the PSG's
    /// port A, BDIR, BC1 and the clock, the bus on DA0-DA7), no pin of the PSG waits to be
    /// acted on, and the PPI's port A has what the bus gives it: the PPI's byte, the PSG's
    /// while a register is being read, or the level a bus nobody drives floats to.
    ///
    /// A PSG that is read stays so for as long as the program leaves port C there, and some do
    /// from a look at the joystick to the next, the PPI still driving the register's number
    /// (Sonic): each tick puts the PPI's byte on the PSG's bus, and the PSG its own again.
    /// Nothing is left of the first: what the PSG has on DA0-DA7 is then its own business.
    ///
    /// SHORTCUT: only at the precision of a NOP (see `shortcut_permit`), never on the ticks.
    #[inline]
    fn shortcut_psg_bus_as_the_host_left_it(&mut self, _permit: Shortcuts) {
        let inputs = self.psg_bus_inputs();
        let (port_c, driven, bus, line) = inputs;
        let psg = &self.psg;
        let read = psg.driven_byte(PsgPin::DA0);
        self.stepper.psg_bus.inputs = inputs;
        self.stepper.psg_bus.io_ticks = 0;
        self.stepper.psg_bus.settled = !psg.any_pin_changed()
            && psg.byte_on_pins(PsgPin::IOA0) == line
            && psg.get_pin(PsgPin::BDIR) == (port_c & 1 << 7 != 0)
            && psg.get_pin(PsgPin::BC1) == (port_c & 1 << 6 != 0)
            && (read.is_some() || psg.byte_on_pins(PsgPin::DA0) == driven.unwrap_or(bus))
            && bus == driven.unwrap_or(0xff) & read.unwrap_or(0xff);
    }
}

/// Where the stepper stands between two quarters.
///
/// Through most of a line nothing of the machine but the Z80 does something the Z80 can see
/// before the next event of the video chips: the Gate Array is steady, the CRTC only counts
/// characters, the PSG and the FDC have their microseconds. The Z80 then runs alone
/// (`Board::shortcut_quarter_alone`), its /WAIT and its /INT known beforehand; an I/O cycle, a
/// write under the beam, the CRTC's next event or the end of the run makes the others catch up
/// (`Board::shortcut_chips_catch_up`).
#[derive(Debug, Clone, Copy, Default)]
struct Flow {
    /// The board is calm (`Board::shortcut_board_is_calm`).
    calm: bool,
    /// The Gate Array is steady (`Ga::shortcut_is_steady`).
    steady: bool,
    /// The CRTC has counted a character since the Z80 last wrote to it, or since the run began:
    /// what a register changes for the characters to come has been looked at.
    counted: bool,
    /// The Z80 can go on alone, for `characters` more characters of the CRTC.
    z80_alone: bool,
    characters: u8,
    /// The quarters it did, which the other chips have not had.
    quarters: u16,
    /// The period of the Gate Array the next quarter starts on, and its /INT.
    period: u8,
    int_n: bool,
}

/// What the stepper's quiet quarters left to do (see `Board::shortcut_quiet_quarter`), which a
/// whole tick or the end of the instruction does (`Board::shortcut_settle`).
///
/// Its fields are this module's own: the board's tick reads them through the `shortcut_`
/// methods below, with the permit of the short cuts, so the ticks cannot.
#[derive(Debug, Clone, Copy, Default)]
pub(super) struct Lazy {
    /// The Z80's bus moved and its wires to the chips that only read them in an I/O cycle
    /// were not copied.
    wires: bool,
    /// The Gate Array's output pins were not written, nor its CRTC lines put on its pins.
    ga: bool,
    /// The CRTC has done its part of the tick to come (its count of ticks, its character), and
    /// so have the cards of the expansion port, before it: that tick leaves them out.
    crtc_done: bool,
    /// The quiet quarters left the pins that carry a clock as they were: the 1 MHz clock on
    /// the CRTC, the FDC and the PSG, the Z80's clock, /WAIT and /INT.
    clocks: bool,
    /// The Z80's pins are not on the pins of the (steady) Gate Array.
    ga_inputs: bool,
    /// The Gate Array's /INT a period before the end of the last quiet quarter, as the
    /// expansion port's wire gives it: what the Z80's pin had on the tick before.
    int_n_before: bool,
    /// The pins of the expansion port are the Z80's before the fall of its clock that ended the last
    /// quarter, one of an I/O cycle, which moves them.
    cards_before_fall: bool,
    /// The CRTC's CURSOR when the cards that rest were last told of the time.
    cursor_before: bool,
    /// The periods of the (steady) Gate Array whose picture has not gone out.
    pixels: u8,
    /// The ticks the CRTC has not counted.
    crtc_ticks: u8,
}

impl Lazy {
    /// Whether the CRTC has done its part of the tick that starts (forgotten: the tick after
    /// has its own).
    ///
    /// SHORTCUT: only at the precision of a NOP, never on the ticks.
    #[inline(always)]
    pub(super) fn shortcut_crtc_done(&mut self, _permit: Shortcuts) -> bool {
        std::mem::take(&mut self.crtc_done)
    }

    /// Whether the cards of the expansion port have done their part of the tick that starts.
    /// (Not forgotten: the CRTC's part of this tick asks after them.)
    ///
    /// SHORTCUT: only at the precision of a NOP, never on the ticks.
    #[inline(always)]
    pub(super) fn shortcut_cards_done(&self, _permit: Shortcuts) -> bool {
        self.crtc_done
    }

    /// What was left to do, taken: whoever asks does it.
    ///
    /// SHORTCUT: only at the precision of a NOP, never on the ticks.
    #[inline(always)]
    fn shortcut_take(&mut self, _permit: Shortcuts) -> Lazy {
        std::mem::take(self)
    }
}

/// The period of the Gate Array a quarter starts on when the CRTC's character clock falls in
/// it (on the tick after the next one).
const CRTC_QUARTER: u8 = 9;

/// The period of the Gate Array a quarter starts on when its 1 MHz clock rises in it.
const CLOCK_RISES_QUARTER: u8 = 5;

/// The period of the Gate Array a quarter starts on when the Gate Array takes a write to its
/// registers in it (`ga40010::REGISTER_PERIOD`).
const REGISTER_QUARTER: u8 = 13;

/// The period of the Gate Array a quarter starts on when it strobes the RAM for a write of the
/// Z80 in it (/MWE low, two periods later).
const STROBE_QUARTER: u8 = 13;

/// The inputs of the PSG's bus the last time `sync_psg` ran under the stepper, and whether it
/// left them as it found them (it then does nothing until one moves).
#[derive(Debug, Clone, Copy, Default)]
pub(super) struct PsgBus {
    inputs: (u8, Option<u8>, u8, u8),
    settled: bool,
    /// The ticks the chips on the Z80's I/O bus have had since its wires last moved, up to
    /// [`IO_BUS_TICKS`].
    io_ticks: u8,
}

/// The ticks after which the chips on the Z80's I/O bus have done all the levels of an output
/// have them do: they act on the first (the PPI, whose ports the PSG takes on it too; the
/// latches), and one more is for what a chip puts back on its own pins.
const IO_BUS_TICKS: u8 = 2;

/// The rule of the short cuts, read in the sources: the precision of a NOP may cheat, the ticks
/// never, and a cheat says that it is one.
#[cfg(test)]
mod shortcut_rules {
    use std::collections::BTreeSet;
    use std::path::{Path, PathBuf};

    /// The Rust sources under `dir`, but build folders and hidden ones.
    fn walk(dir: &Path, found: &mut Vec<(PathBuf, String)>) {
        let Ok(entries) = std::fs::read_dir(dir) else {
            return;
        };
        for entry in entries {
            let path = entry.unwrap().path();
            let name = path.file_name().unwrap().to_string_lossy().into_owned();
            if path.is_dir() {
                if !name.starts_with('.') && !["target", "build", "node_modules"].contains(&name.as_str()) {
                    walk(&path, found);
                }
            } else if name.ends_with(".rs") {
                found.push((path.clone(), std::fs::read_to_string(&path).unwrap()));
            }
        }
    }

    fn repository() -> PathBuf {
        Path::new(env!("CARGO_MANIFEST_DIR")).parent().unwrap().parent().unwrap().to_owned()
    }

    /// The sources of the crates the board is stepped in.
    fn sources() -> Vec<(PathBuf, String)> {
        let mut found = Vec::new();
        for name in ["bemu-base", "bemu-chips", "bemu-chip-z80", "bemu-core"] {
            walk(&repository().join("crates").join(name).join("src"), &mut found);
        }
        // (and those of the cards)
        for entry in std::fs::read_dir(repository().join("crates")).unwrap() {
            let path = entry.unwrap().path();
            if path.file_name().unwrap().to_string_lossy().starts_with("bemu-ext-") {
                walk(&path.join("src"), &mut found);
            }
        }
        assert!(found.len() > 20, "the sources were not found");
        found
    }

    /// Every Rust source of the repository: the crates, the hosts, the tests, the examples.
    fn every_source() -> Vec<(PathBuf, String)> {
        let mut found = Vec::new();
        for name in ["crates", "src", "tests", "examples", "benches", "bemu-web", "bemu-droid", "tools"] {
            walk(&repository().join(name), &mut found);
        }
        assert!(found.len() > 200, "the sources were not found");
        found
    }

    /// A line without its comment (a `//` inside a string is rare enough in these sources to
    /// be read as one: the line is then only read short).
    fn code(line: &str) -> &str {
        line.split("//").next().unwrap()
    }

    /// Whether `text` has the word `word` (not as a part of a longer name).
    fn has_word(text: &str, word: &str) -> bool {
        let name = |c: char| c.is_alphanumeric() || c == '_';
        text.match_indices(word).any(|(at, _)| {
            !text[..at].chars().next_back().is_some_and(name)
                && !text[at + word.len()..].chars().next().is_some_and(name)
        })
    }

    /// A function of a source.
    struct Function {
        name: String,
        /// Its signature, to its body.
        signature: String,
        /// The comment and the attributes right above it.
        above: String,
        /// Its first line, and the last one of its signature.
        lines: (usize, usize),
    }

    /// The functions of a source, in its order.
    fn functions(text: &str) -> Vec<Function> {
        let lines: Vec<&str> = text.lines().collect();
        let mut found = Vec::new();
        for (at, line) in lines.iter().enumerate() {
            let Some((before, rest)) = code(line).split_once("fn ") else {
                continue;
            };
            // (what may stand before `fn`: a visibility, `const`, `unsafe`, `async`, `extern`
            // and its ABI, an attribute)
            let leads = before.split_whitespace().all(|word| {
                word.starts_with("pub")
                    || word.starts_with("#[")
                    || word.starts_with('"')
                    || ["const", "unsafe", "async", "extern"].contains(&word)
            });
            if !leads {
                continue;
            }
            let name: String =
                rest.chars().take_while(|c| c.is_alphanumeric() || *c == '_').collect();
            // (the signature: to the `{` or the `;` after its parameters have closed)
            let mut signature = String::new();
            let (mut depth, mut opened, mut end) = (0i32, false, at);
            'signature: for (offset, line) in lines[at..].iter().enumerate() {
                end = at + offset;
                let line = code(line);
                signature.push_str(line);
                signature.push('\n');
                for c in line.chars() {
                    match c {
                        '(' => {
                            depth += 1;
                            opened = true;
                        },
                        ')' => depth -= 1,
                        '{' | ';' if opened && depth == 0 => break 'signature,
                        _ => {},
                    }
                }
            }
            let above: Vec<&str> = lines[..at]
                .iter()
                .rev()
                .take_while(|line| {
                    let line = line.trim_start();
                    line.starts_with("//") || line.starts_with("#[")
                })
                .copied()
                .collect();
            found.push(Function { name, signature, above: above.join("\n"), lines: (at, end) });
        }
        found
    }

    /// A function named `shortcut_` takes the permit of the short cuts and says in its comment
    /// that it is one; a function whose signature has the permit's type, under any name and in
    /// any wrapping, is named `shortcut_`. So the ticks, which have no permit, call none of
    /// them: it would not compile.
    #[test]
    fn a_short_cut_is_named_says_so_and_takes_the_permit() {
        let mut seen = 0;
        for (path, text) in sources() {
            if path.ends_with("bemu-base/src/shortcut.rs") {
                // (the permit's own file: what makes one, and what a way of stepping has)
                continue;
            }
            for Function { name, signature, above, .. } in functions(&text) {
                if name == "shortcut_permit" {
                    // (the one that gives the permit)
                    continue;
                }
                if name.starts_with("shortcut_") {
                    seen += 1;
                    assert!(
                        signature.contains("permit: Shortcuts"),
                        "{}: `{name}` takes no permit",
                        path.display()
                    );
                    assert!(
                        above.contains("SHORTCUT:"),
                        "{}: the comment of `{name}` does not say SHORTCUT:",
                        path.display()
                    );
                } else {
                    assert!(
                        !has_word(&signature, "Shortcuts"),
                        "{}: `{name}` has the permit in its signature and is not named `shortcut_`",
                        path.display()
                    );
                }
            }
        }
        assert!(seen > 40, "only {seen} short cuts were found");
    }

    /// The permit is in the signatures of the functions and nowhere else: no field, no static
    /// and no closure keeps one for later, when the board may be back on the ticks.
    #[test]
    fn the_permit_is_kept_nowhere() {
        let maker = ["at_the_precision", "_of_a_nop"].concat();
        for (path, text) in sources() {
            if path.ends_with("bemu-base/src/shortcut.rs") {
                continue;
            }
            // (not these tests, which name what they look for)
            let text = text.split(&["mod shortcut", "_rules"].concat()).next().unwrap();
            let signatures: Vec<(usize, usize)> =
                functions(text).into_iter().map(|function| function.lines).collect();
            for (at, line) in text.lines().enumerate() {
                let line = code(line);
                // (an import names the type and keeps nothing; the one place that makes a
                // permit is `the_permit_is_made_in_one_place`'s)
                let typed = !line.trim_start().starts_with("use ")
                    && !line.contains(&maker)
                    && [": Shortcuts", ":Shortcuts", "<Shortcuts>", "&Shortcuts", "(Shortcuts"]
                        .iter()
                        .any(|form| line.contains(form));
                let in_signature = signatures.iter().any(|&(from, to)| (from..=to).contains(&at));
                assert!(
                    !typed || in_signature,
                    "{}:{}: a permit out of a function's signature",
                    path.display(),
                    at + 1
                );
            }
        }
    }

    /// The code the two precisions share asks its way of stepping whether the short cuts are
    /// taken (`S::SHORTCUTS`, `stepping.shortcuts()`) in the functions listed here, each read
    /// against the ticks' own code, and in no other: a new place has to be added to the list.
    #[test]
    fn the_shared_code_asks_its_way_of_stepping_in_known_places() {
        let known: BTreeSet<&str> = [
            // the board
            "tick_at",
            "clock_gate_array",
            "sync_chips_pins_with",
            "cpu_memory_config",
            // the Gate Array
            "clock_with",
            "clock_edges",
            "settle_after_rise",
            // its output pins, read on the pins or worked out of its state
            "ga_cclk",
            "ga_phi",
            "ga_ready",
            "ga_int_n",
            "ga_mwe_n",
            "ga_e244_n",
            "ga_memory_pins",
        ]
        .into();
        // (written in two parts each: this file is read too)
        let (constant, method) = (["S::SHORT", "CUTS"].concat(), [".short", "cuts()"].concat());
        let mut found = BTreeSet::new();
        for (path, text) in sources() {
            if path.ends_with("bemu-base/src/shortcut.rs") {
                continue;
            }
            let functions = functions(&text);
            for (at, line) in text.lines().enumerate() {
                let line = code(line);
                if !(line.contains(&constant) || line.contains(&method)) {
                    continue;
                }
                let inside = functions.iter().rev().find(|function| function.lines.0 <= at);
                let name = inside.map_or("no function", |function| function.name.as_str());
                assert!(known.contains(name), "{}:{}: in `{name}`", path.display(), at + 1);
                found.insert(name.to_owned());
            }
        }
        let found: BTreeSet<&str> = found.iter().map(String::as_str).collect();
        assert_eq!(found, known, "a place of the list asks nothing any more");
    }

    /// The permit is made in one place of the whole repository: where the board has checked
    /// that the precision of a NOP is in force (`Board::shortcut_permit`). And a way of
    /// stepping is one of the two of `bemu_base::shortcut`, in no other file.
    #[test]
    fn the_permit_is_made_in_one_place() {
        let maker = ["at_the_precision", "_of_a_nop"].concat();
        let stepping = ["Stepping", " for "].concat();
        let (mut makers, mut steppings) = (Vec::new(), Vec::new());
        for (path, text) in every_source() {
            let own = path.ends_with("bemu-base/src/shortcut.rs");
            for (at, line) in text.lines().enumerate() {
                let line = code(line);
                let place = format!("{}:{}", path.display(), at + 1);
                if !own && has_word(line, &maker) {
                    makers.push(place.clone());
                }
                if line.contains(&stepping) {
                    steppings.push(place);
                }
            }
        }
        assert_eq!(makers.len(), 1, "{makers:?}");
        assert!(makers[0].contains("motherboard/quarter.rs"), "{makers:?}");
        assert_eq!(steppings.len(), 2, "{steppings:?}");
        assert!(steppings.iter().all(|place| place.contains("bemu-base/src/shortcut.rs")), "{steppings:?}");
    }

    /// The permit's own file makes it in one function, and gives it no other way in: no
    /// `Default`, nothing read from a saved state.
    #[test]
    fn the_permit_has_one_way_in() {
        let text = std::fs::read_to_string(repository().join("crates/bemu-base/src/shortcut.rs")).unwrap();
        let field = ["_made_by_the_stepper", "_at_the_precision_of_a_nop: ()"].concat();
        let made = text.lines().map(code).filter(|line| line.contains(&field)).count();
        // (the field's declaration, and the one place that fills it)
        assert_eq!(made, 2, "the permit is made in {} places of its file", made - 1);
        for line in text.lines().map(code) {
            assert!(!line.contains("Default") && !line.contains("Deserialize"), "{line}");
        }
    }
}
