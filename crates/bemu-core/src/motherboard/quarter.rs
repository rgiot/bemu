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
//! the instruction ends ([`Lazy`]). The other quarters (an I/O cycle, an interrupt
//! acknowledge, a sync pin of the CRTC that moves) are four ticks, as before.

use super::*;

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
    /// late by a character where the CRTC moves inside one.
    Nop,
    /// [`Self::Ga`], and [`Self::Nop`] while the host says it cannot afford the ticks (see
    /// [`Fallback`]). (To come: [`Self::Nop`] wherever it gives what the ticks give.)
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

impl<V: VideoChips> Board<V> {
    /// How finely the board is stepped.
    pub fn precision(&self) -> Precision {
        self.precision
    }

    /// Step the board so from the next instruction on. The machine's state is the same under
    /// each: nothing of it changes here.
    pub fn set_precision(&mut self, precision: Precision) {
        self.precision = precision;
    }

    /// Why a board set to [`Precision::Auto`] runs as [`Precision::Nop`] for now.
    pub fn fallback(&self) -> Fallback {
        self.fallback
    }

    /// The host says why auto has to give up the detail of its picture, or that it has not
    /// (from the next instruction on; nothing of the machine's state changes).
    pub fn set_fallback(&mut self, fallback: Fallback) {
        self.fallback = fallback;
    }

    /// The precision the next instruction is stepped at, [`Precision::Ga`] or
    /// [`Precision::Nop`]: the one asked for, but the ticks where something forces them
    /// ([`Self::ticks_forced_by`]) and for an auto that does not fall back.
    pub fn precision_in_force(&self) -> Precision {
        match self.precision {
            _ if self.ticks_forced_by().is_some() => Precision::Ga,
            Precision::Nop => Precision::Nop,
            Precision::Auto if self.fallback != Fallback::None => Precision::Nop,
            Precision::Ga | Precision::Auto => Precision::Ga,
        }
    }

    /// Whether the precision of a NOP makes this board's picture a character of the CRTC at a
    /// time (the CPCs with a Gate Array of their own). The others (the ASICs: the cost-down
    /// CPCs and the CPC+) keep their whole picture at that precision.
    pub fn picture_by_characters(&self) -> bool {
        V::CHARACTERS
    }

    /// The precision as a host shows it: the one asked for; `ga (card)` where a card forces
    /// the ticks on another; `auto, too slow` for an auto whose host does not keep up.
    pub fn precision_shown(&self) -> &'static str {
        match (self.precision, self.ticks_forced_by(), self.fallback) {
            (Precision::Ga, ..) => "ga",
            (_, Some(_), _) => "ga (card)",
            (Precision::Nop, ..) => "nop",
            (Precision::Auto, _, Fallback::TooSlow) => "auto, too slow",
            (Precision::Auto, ..) => "auto",
        }
    }

    /// Why the board is stepped on the ticks whatever its precision says, if it is: a card on
    /// the expansion port (the cards are clocked on every tick).
    pub fn ticks_forced_by(&self) -> Option<&'static str> {
        self.expansion_port.is_some().then_some("card")
    }

    /// T-states stepped on the Z80's clock since the machine was built: the others were stepped
    /// on the ticks.
    pub fn quarters_run(&self) -> u64 {
        self.quarters_run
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

    /// One instruction, a quarter of a microsecond at a time: what the loop of ticks of
    /// `execute_next_opcode_internal` does, which looks for the instruction's end after each
    /// tick. Only a T-state and the fall of the Z80's clock move the Z80, the first and the
    /// third tick of a quarter, and an instruction ends where the next tick is a T-state: the
    /// end is looked for once per quarter.
    ///
    /// SHORTCUT: only at the precision of a NOP (see `shortcut_permit`), never on the ticks.
    #[inline]
    pub(super) fn shortcut_instruction_in_quarters<O: VideoOut>(&mut self, permit: Shortcuts, out: &mut O) {
        self.shortcut_psg_bus_as_the_host_left_it(permit);
        debug_assert_eq!(self.precision_in_force(), Precision::Nop);
        if V::CHARACTERS {
            self.shortcut_quarters_of_instruction::<true, O>(permit, out);
        } else {
            self.shortcut_quarters_of_instruction::<false, O>(permit, out);
        }
    }

    /// The quarters of [`Self::shortcut_instruction_in_quarters`]. `CHARACTERS`: the picture is made a
    /// character at a time (see [`Board::tick_at`]).
    ///
    /// SHORTCUT: only at the precision of a NOP (see `shortcut_permit`), never on the ticks.
    #[inline(always)]
    fn shortcut_quarters_of_instruction<const CHARACTERS: bool, O: VideoOut>(
        &mut self,
        permit: Shortcuts,
        out: &mut O,
    ) {
        let mut started = false;
        // (the board and the two video chips: looked at again after whatever can move them)
        let mut calm = self.shortcut_board_is_calm::<CHARACTERS>(permit);
        // (the Gate Array: looked at again where it was not steady, and after each fall of its
        // CCLK)
        let mut steady = calm && self.video.shortcut_ga_is_steady(permit);
        loop {
            started |= self.shortcut_quarter::<CHARACTERS, O>(permit, &mut calm, &mut steady, out);
            if started && self.cpu.at_instruction_start() {
                break;
            }
        }
        // the machine as the ticks leave it where the instruction ends
        if CHARACTERS {
            self.shortcut_settle(permit, out);
        }
        debug_assert!(self.cpu.is_activated(), "an instruction ends before a T-state");
    }

    /// The wires between the chips after a whole tick of the stepper: those from the Z80 the
    /// quiet quarters before it left as they were ([`Lazy`]) are copied whether its pins moved
    /// on this tick or not. (The Gate Array's pins are written by the tick if it is the last
    /// of its instruction.)
    ///
    /// SHORTCUT: only at the precision of a NOP (see `shortcut_permit`), never on the ticks.
    #[inline(always)]
    pub(super) fn shortcut_wires_after_tick(&mut self, permit: Shortcuts) {
        let lazy = self.shortcut_lazy.shortcut_take(permit);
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
        let lazy = self.shortcut_lazy.shortcut_take(permit);
        if lazy.wires {
            self.wires_from_cpu();
            self.fdc_acts();
            if self.ram_banking {
                self.pal.tick();
            }
            // (the Z80's bus last moved a tick or more ago: the CRTC had these pins on the
            // tick before too)
            self.video.crtc_mut().save_pins_state();
        }
        if lazy.ga {
            self.video.shortcut_ga_drive(permit);
        }
    }

    /// Whether the board and its two video chips let a quarter be quiet: no sync is on its way
    /// in the Gate Array or the CRTC ([`VideoChips::shortcut_chips_are_quiet`]), and nothing is
    /// plugged that a tick clocks or watches. Only a whole tick, the CRTC's character or the
    /// host between two instructions changes the answer: it is asked again after each.
    ///
    /// SHORTCUT: only at the precision of a NOP (see `shortcut_permit`), never on the ticks.
    #[inline(always)]
    fn shortcut_board_is_calm<const CHARACTERS: bool>(&self, permit: Shortcuts) -> bool {
        CHARACTERS
            && self.printer_port.is_none()
            && self.joystick_port.is_none()
            && self.large_ram_expansion.is_none()
            && self.sync_watch.is_none()
            && self.video.shortcut_chips_are_quiet(permit)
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
            && self.psg_bus.settled
    }

    /// A quiet quarter ([`Self::shortcut_quarter_is_quiet`]) as one step: what its four ticks
    /// of [`Board::tick_at`] do, each thing once and where it happens. True when the T-state
    /// left the Z80 inside an instruction.
    ///
    /// - The Z80 has its T-state, then the fall of its clock; after each, the memory cycle on
    ///   its pins is served (the read answered or the RAM written on the Gate Array's period
    ///   for it).
    /// - The Gate Array is given the Z80's pins after each of the two, and its four periods
    ///   (the sequencer, and the colour of each tick).
    /// - The CRTC counts four ticks. In the quarter its character clock falls in, it does its
    ///   character (with the tape and the rest of [`Board::microsecond`]); if that starts a
    ///   sync, the quarter is finished on the ticks.
    /// - The PSG and the FDC are clocked where the 1 MHz clock moved.
    /// - The wires are done once: the Z80's clock, /WAIT and /INT, the CRTC's clock.
    ///
    /// What it leaves for later ([`Lazy`]): the wires from the Z80's bus to the chips that only
    /// read them in an I/O cycle, and the Gate Array's output pins. A whole tick, or the end
    /// of the instruction, does them.
    ///
    /// SHORTCUT: only at the precision of a NOP (see `shortcut_permit`), never on the ticks.
    #[inline(always)]
    fn shortcut_quiet_quarter<O: VideoOut>(
        &mut self,
        permit: Shortcuts,
        calm: &mut bool,
        out: &mut O,
    ) -> bool {
        // (the T-states are on the periods 1, 5, 9 and 13 of the Gate Array; the memory answers
        // a read on period 10, and the CRTC's clock falls with it)
        let period = self.video.ga_period();
        debug_assert_eq!(period % 4, 1, "a quarter starts on a T-state");
        let character = period == CRTC_QUARTER;
        const { assert!(MEMORY_READ_PERIOD == CRTC_QUARTER + 1) };
        // the T-state, and the two periods of the Gate Array that follow it
        self.cpu.tick();
        self.t_state_counter.inc();
        if self.t_state_counter.value() % 4 == 1 {
            self.nops_counter.inc();
        }
        debug_assert!(self.cpu.get_pin(Z80Pin::Neg_IORQ), "no I/O cycle in a quiet quarter");
        let inside = !self.cpu.at_instruction_start();
        self.shortcut_z80_pins_to_ga(permit);
        let ([first, second], int_n) = self.video.shortcut_ga_half(permit, true, None);
        // the cycle the T-state left on the pins: the RAM written on the Gate Array's strobe,
        // a read answered on its period
        self.shortcut_serve_write(permit);
        if !self.cpu_request_byte_read() {
            self.memory_read_served = false;
        } else if character && !self.memory_read_served {
            self.answer_memory_read(permit);
        }

        if character {
            // the CRTC's character clock fell with the second period: its character
            let crtc = self.video.crtc_mut();
            debug_assert!(crtc.get_pin(CrtcPin::CCLK), "the CRTC's clock falls in this quarter");
            crtc.shortcut_clock_ticked_quiet(permit, 2);
            crtc.set_pin(CrtcPin::CCLK, false);
            crtc.clock_ticked();
            self.microsecond();
            self.fdc.set_pin(FdcPin::CLK, false);
            self.fdc_acts();
            *calm = self.video.shortcut_chips_are_quiet(permit);
            if !*calm {
                // a sync on its way: the two ticks left as the ticks do them, the CRTC's part
                // of the first being done
                let (phi, ready) = self.video.shortcut_ga_clocks_a_period_ago(permit);
                self.shortcut_wire_clock_pins(permit, (phi, ready, int_n));
                self.cpu.save_pins_state();
                let clock = self.shortcut_ga_clock_pins(permit);
                self.shortcut_wire_clock_pins(permit, clock);
                self.shortcut_lazy = Lazy { wires: true, ga: true, crtc_done: true, ..Lazy::default() };
                out.tick(first);
                out.tick(second);
                out.tick(self.tick_at::<Shortcuts, 2, true>(permit));
                out.tick(self.tick_at::<Shortcuts, 3, true>(permit));
                *calm = self.shortcut_board_is_calm::<true>(permit);
                return inside;
            }
            self.shortcut_sync_psg_when_due(permit, false);
        }

        // the fall of the Z80's clock, and the two periods left; the character the CRTC
        // counted is given to the Gate Array between them, on its period
        self.cpu.falling_edge();
        debug_assert!(self.cpu.get_pin(Z80Pin::Neg_IORQ), "no I/O cycle in a quiet quarter");
        self.shortcut_serve_write(permit);
        if !self.cpu_request_byte_read() {
            self.memory_read_served = false;
        }
        self.shortcut_z80_pins_to_ga(permit);
        const { assert!(CHARACTER_PERIOD == 4) };
        let given = (period == 1).then(|| self.shortcut_character_bytes(permit));
        let ([third, fourth], int_n) = self.video.shortcut_ga_half(permit, false, given);

        // the wires that carry a clock (see `sync_chips_pins`): the CRTC's, which is the
        // FDC's and the PSG's; the Z80's, with /WAIT and /INT, as the last two ticks left them
        let cclk = self.video.ga_cclk(permit);
        let crtc = self.video.crtc_mut();
        crtc.shortcut_clock_ticked_quiet(permit, if character { 1 } else { 4 });
        crtc.set_pin(CrtcPin::CCLK, cclk);
        crtc.save_pins_state();
        if self.fdc.get_pin(FdcPin::CLK) != cclk {
            self.fdc.set_pin(FdcPin::CLK, cclk);
            self.fdc_acts();
        }
        self.shortcut_sync_psg_when_due(permit, false);
        let (phi, ready) = self.video.shortcut_ga_clocks_a_period_ago(permit);
        self.shortcut_wire_clock_pins(permit, (phi, ready, int_n));
        self.cpu.save_pins_state();
        let clock = self.shortcut_ga_clock_pins(permit);
        self.shortcut_wire_clock_pins(permit, clock);
        self.shortcut_lazy = Lazy { wires: true, ga: true, ..Lazy::default() };

        out.tick(first);
        out.tick(second);
        out.tick(third);
        out.tick(fourth);
        inside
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

    /// The Z80's clock, /WAIT and /INT pins (see `sync_chips_pins`).
    ///
    /// SHORTCUT: only at the precision of a NOP, never on the ticks.
    #[inline(always)]
    fn shortcut_wire_clock_pins(&mut self, _permit: Shortcuts, (phi, ready, int_n): (bool, bool, bool)) {
        bemu_base::set_pins!(&mut self.cpu, Z80Pin;
            Neg_CLK => phi,
            Neg_INT => int_n,
            Neg_WAIT => ready,
        );
    }

    /// A write of the Z80 as a tick serves it: on the Gate Array's strobe, or what a write
    /// that ended left to forget.
    ///
    /// SHORTCUT: only at the precision of a NOP (see `shortcut_permit`), never on the ticks.
    #[inline(always)]
    fn shortcut_serve_write(&mut self, permit: Shortcuts) {
        if !self.cpu.get_pin(Z80Pin::Neg_WR) || self.memory_written.is_some() {
            self.serve_write(permit);
        }
    }

    /// A quarter of a microsecond: the T-state of the Z80 and the three ticks after it. True
    /// when the T-state left the Z80 inside an instruction.
    ///
    /// SHORTCUT: only at the precision of a NOP (see `shortcut_permit`), never on the ticks.
    #[inline(always)]
    fn shortcut_quarter<const CHARACTERS: bool, O: VideoOut>(
        &mut self,
        permit: Shortcuts,
        calm: &mut bool,
        steady: &mut bool,
        out: &mut O,
    ) -> bool {
        self.quarters_run += 1;
        if self.shortcut_quarter_is_quiet(permit, *calm) {
            if !*steady {
                *steady = self.video.shortcut_ga_is_steady(permit);
            }
            if *steady {
                return self.shortcut_steady_quarter(permit, calm, steady, out);
            }
            return self.shortcut_quiet_quarter(permit, calm, out);
        }
        // (what the steady quarters before this one left to do, first)
        self.shortcut_catch_up(permit, out);
        *steady = false;
        out.tick(self.tick_at::<Shortcuts, 0, CHARACTERS>(permit));
        let inside = !self.cpu.at_instruction_start();
        out.tick(self.tick_at::<Shortcuts, 1, CHARACTERS>(permit));
        out.tick(self.tick_at::<Shortcuts, 2, CHARACTERS>(permit));
        out.tick(self.tick_at::<Shortcuts, 3, CHARACTERS>(permit));
        *calm = self.shortcut_board_is_calm::<CHARACTERS>(permit);
        inside
    }

    /// A quiet quarter ([`Self::shortcut_quarter_is_quiet`]) while the Gate Array is steady
    /// (`Ga::shortcut_is_steady`): the T-state of the Z80 and its memory cycle, and nothing
    /// else but what falls in this quarter of the microsecond. True when the T-state left the
    /// Z80 inside an instruction.
    ///
    /// - The Z80 has its T-state, with the /WAIT the Gate Array's sequencer gives it there. A
    ///   write it holds is done on the Gate Array's strobe, a read answered on its period.
    /// - Once per microsecond, in the quarter its clock falls in, the CRTC does its character
    ///   (with the tape and the rest of [`Board::microsecond`]). If that starts a sync, the
    ///   quarter is finished on the ticks.
    /// - Once per microsecond, in the quarter the Gate Array takes it, the character the CRTC
    ///   counted is given to the Gate Array, after the 16 ticks of picture before it went to
    ///   `out` in a row.
    /// - Once per microsecond, in the quarter the 1 MHz clock rises in, the FDC and the PSG
    ///   have their microsecond.
    ///
    /// Everything else waits ([`Lazy`]) for [`Self::shortcut_catch_up`]: the pins that carry
    /// a clock, the Z80's pins on the Gate Array's, the CRTC's count of ticks, the picture
    /// since the last row.
    ///
    /// SHORTCUT: only at the precision of a NOP (see `shortcut_permit`), never on the ticks.
    #[inline(always)]
    fn shortcut_steady_quarter<O: VideoOut>(
        &mut self,
        permit: Shortcuts,
        calm: &mut bool,
        steady: &mut bool,
        out: &mut O,
    ) -> bool {
        let period = self.video.ga_period();
        debug_assert_eq!(period % 4, 1, "a quarter starts on a T-state");
        let character = period == CRTC_QUARTER;
        // the T-state. (The Z80's clock pin is high, as the last T-state left it, and its /INT
        // as the steady Gate Array holds it.)
        let ready = self.video.ga_ready(permit);
        self.cpu.set_pin(Z80Pin::Neg_WAIT, ready);
        self.cpu.tick();
        self.t_state_counter.inc();
        if self.t_state_counter.value() % 4 == 1 {
            self.nops_counter.inc();
        }
        debug_assert!(self.cpu.get_pin(Z80Pin::Neg_IORQ), "no I/O cycle in a quiet quarter");
        let inside = !self.cpu.at_instruction_start();
        self.video.shortcut_ga_steady_half(permit, true);

        // the cycle the T-state left on the pins: the RAM written on the Gate Array's strobe,
        // a read answered on its period (the Gate Array is given the Z80's pins for these)
        let write = !self.cpu.get_pin(Z80Pin::Neg_WR) || self.memory_written.is_some();
        let asked = self.cpu_request_byte_read();
        if !asked {
            self.memory_read_served = false;
        }
        let read = asked && character && !self.memory_read_served;
        if write || read {
            self.shortcut_z80_pins_to_ga(permit);
            if write {
                self.serve_write(permit);
            }
            if read {
                self.answer_memory_read(permit);
            }
        }

        if character {
            // the CRTC's character clock fell: the ticks it had to count, then its character
            let ticks = std::mem::take(&mut self.shortcut_lazy.crtc_ticks) + 2;
            let crtc = self.video.crtc_mut();
            crtc.shortcut_clock_ticked_quiet(permit, ticks);
            crtc.set_pin(CrtcPin::CCLK, true);
            crtc.save_pins_state();
            crtc.set_pin(CrtcPin::CCLK, false);
            crtc.clock_ticked();
            self.microsecond();
            *calm = self.video.shortcut_chips_are_quiet(permit);
            if !*calm {
                // a sync on its way: what was left to do, then the two ticks left as the ticks
                // do them, the CRTC's part of the first being done
                self.shortcut_lazy.pixels += 2;
                self.shortcut_row_out(permit, out);
                self.fdc.set_pin(FdcPin::CLK, false);
                self.fdc_acts();
                self.shortcut_z80_pins_to_ga(permit);
                self.video.shortcut_ga_inputs_settled(permit);
                self.shortcut_wire_clocks_to_z80(permit);
                self.shortcut_lazy = Lazy { wires: true, ga: true, crtc_done: true, ..Lazy::default() };
                out.tick(self.tick_at::<Shortcuts, 2, true>(permit));
                out.tick(self.tick_at::<Shortcuts, 3, true>(permit));
                *calm = self.shortcut_board_is_calm::<true>(permit);
                *steady = false;
                return inside;
            }
            // (the fall of CCLK is what moves the Gate Array's steadiness)
            *steady = self.video.shortcut_ga_is_steady(permit);
        }

        // (the fall of the Z80's clock ends nothing in a quiet quarter: no input is under way)
        self.cpu.falling_edge();
        self.video.shortcut_ga_steady_half(permit, false);
        const { assert!(CHARACTER_PERIOD == 4) };
        if period == 1 {
            // the Gate Array takes the character the CRTC counted on the last period of this
            // quarter: the picture up to there goes out, 16 ticks of it in a steady
            // microsecond
            self.shortcut_lazy.pixels += 3;
            self.shortcut_row_out(permit, out);
            let bytes = self.shortcut_character_bytes(permit);
            self.video.shortcut_ga_character(permit, bytes);
            self.shortcut_lazy.pixels = 1;
        } else {
            self.shortcut_lazy.pixels += 4;
        }
        if period == 5 {
            // the 1 MHz clock rose: the FDC's microsecond, and the PSG's (which takes it from
            // its pin, as a tick gives it: the fall, then the rise)
            self.fdc.shortcut_microsecond(permit);
            self.psg.set_pin(PsgPin::CLOCK, false);
            self.psg.save_pins_state();
            self.psg.set_pin(PsgPin::CLOCK, true);
            self.psg.tick();
        }
        let lazy = &mut self.shortcut_lazy;
        lazy.crtc_ticks += if character { 1 } else { 4 };
        (lazy.wires, lazy.ga, lazy.clocks) = (true, true, true);
        if !*steady {
            // (the quarters to come are not this kind)
            self.shortcut_catch_up(permit, out);
        }
        inside
    }

    /// The picture of the periods the steady quarters left to show, to `out` in a row.
    ///
    /// SHORTCUT: only at the precision of a NOP (see `shortcut_permit`), never on the ticks.
    #[inline(always)]
    fn shortcut_row_out<O: VideoOut>(&mut self, permit: Shortcuts, out: &mut O) {
        let periods = usize::from(std::mem::take(&mut self.shortcut_lazy.pixels));
        if periods > 0 {
            let mut row = [RgbLevels::BLACK; 16];
            let sync = self.video.shortcut_ga_row(permit, periods, &mut row);
            out.shortcut_row(permit, &row[..periods], sync);
        }
    }

    /// What the steady quarters left to do ([`Self::shortcut_steady_quarter`]), done where a
    /// quarter ends: the board is then as the other quiet quarters leave it
    /// ([`Self::shortcut_quiet_quarter`]).
    ///
    /// - the picture since the last row;
    /// - the ticks the CRTC had to count;
    /// - the 1 MHz clock on the pins of the CRTC, the FDC and the PSG;
    /// - the Z80's pins on the Gate Array's;
    /// - the Z80's clock, /WAIT and /INT.
    ///
    /// SHORTCUT: only at the precision of a NOP (see `shortcut_permit`), never on the ticks.
    #[inline(always)]
    fn shortcut_catch_up<O: VideoOut>(&mut self, permit: Shortcuts, out: &mut O) {
        if !std::mem::take(&mut self.shortcut_lazy.clocks) {
            return;
        }
        self.shortcut_row_out(permit, out);
        let cclk = self.video.ga_cclk(permit);
        let ticks = std::mem::take(&mut self.shortcut_lazy.crtc_ticks);
        let crtc = self.video.crtc_mut();
        crtc.shortcut_clock_ticked_quiet(permit, ticks);
        crtc.set_pin(CrtcPin::CCLK, cclk);
        crtc.save_pins_state();
        self.fdc.set_pin(FdcPin::CLK, cclk);
        self.fdc.save_pins_state();
        self.psg.set_pin(PsgPin::CLOCK, cclk);
        self.psg.save_pins_state();
        self.shortcut_z80_pins_to_ga(permit);
        self.video.shortcut_ga_inputs_settled(permit);
        self.shortcut_wire_clocks_to_z80(permit);
    }

    /// The Z80's clock, /WAIT and /INT pins as the last two ticks of a quarter leave them: the
    /// Gate Array's of the period before, then of this one.
    ///
    /// SHORTCUT: only at the precision of a NOP (see `shortcut_permit`), never on the ticks.
    #[inline(always)]
    fn shortcut_wire_clocks_to_z80(&mut self, permit: Shortcuts) {
        let (phi, ready) = self.video.shortcut_ga_clocks_a_period_ago(permit);
        let int_n = self.video.ga_int_n(permit);
        self.shortcut_wire_clock_pins(permit, (phi, ready, int_n));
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
    /// The inputs move with an I/O cycle (the PPI is written or read), with the clock, and
    /// from the host between two instructions (a key, a state restored: each instruction
    /// starts from the pins as they are, see `shortcut_psg_bus_as_the_host_left_it`). On a CPC+ the ASIC drives the
    /// PSG too, and a device on the joystick port answers by the time: the tick's way then.
    ///
    /// SHORTCUT: only at the precision of a NOP (see `shortcut_permit`), never on the ticks.
    #[inline(always)]
    pub(super) fn shortcut_sync_psg_when_due(&mut self, permit: Shortcuts, io_cycle: bool) {
        if !V::IS_PLUS
            && !io_cycle
            && self.psg_bus.settled
            && self.joystick_port.is_none()
            && self.video.ga_cclk(permit) == self.psg.get_pin(PsgPin::CLOCK)
        {
            debug_assert_eq!(self.psg_bus.inputs, self.psg_bus_inputs(), "the PSG's bus moved");
            return;
        }
        self.sync_psg(permit);
        let inputs = self.psg_bus_inputs();
        self.psg_bus.settled = !io_cycle && inputs == self.psg_bus.inputs;
        self.psg_bus.inputs = inputs;
    }

    /// As an instruction starts: whether `sync_psg` would leave the machine as it is, worked
    /// out from the pins themselves and not from what the stepper remembers (the host may have
    /// pressed a key, restored a state, written a register since the last instruction).
    ///
    /// It would when every pin it sets has its level already (the keyboard's line on the PSG's
    /// port A, BDIR, BC1 and the clock, the bus on DA0-DA7), no pin of the PSG waits to be
    /// acted on, and the PPI's port A has what the bus gives it. While the PSG drives the bus
    /// (a register is being read) the answer is no: the tick's way, until it settles.
    ///
    /// SHORTCUT: only at the precision of a NOP (see `shortcut_permit`), never on the ticks.
    #[inline]
    fn shortcut_psg_bus_as_the_host_left_it(&mut self, _permit: Shortcuts) {
        let inputs = self.psg_bus_inputs();
        let (port_c, driven, bus, line) = inputs;
        let psg = &self.psg;
        self.psg_bus.inputs = inputs;
        self.psg_bus.settled = !psg.any_pin_changed()
            && psg.driven_byte(PsgPin::DA0).is_none()
            && psg.byte_on_pins(PsgPin::IOA0) == line
            && psg.get_pin(PsgPin::BDIR) == (port_c & 1 << 7 != 0)
            && psg.get_pin(PsgPin::BC1) == (port_c & 1 << 6 != 0)
            && psg.byte_on_pins(PsgPin::DA0) == driven.unwrap_or(bus)
            && bus == driven.unwrap_or(0xff);
    }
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
    /// The CRTC has done its part of the tick to come (its count of ticks, its character):
    /// that tick leaves it out.
    crtc_done: bool,
    /// The steady quarters left the pins that carry a clock as they were: the 1 MHz clock on
    /// the CRTC, the FDC and the PSG, the Z80's clock, /WAIT and /INT; and the Z80's pins are
    /// not on the Gate Array's.
    clocks: bool,
    /// The periods of the Gate Array whose picture has not gone out.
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

/// The inputs of the PSG's bus the last time `sync_psg` ran under the stepper, and whether it
/// left them as it found them (it then does nothing until one moves).
#[derive(Debug, Clone, Copy, Default)]
pub(super) struct PsgBus {
    inputs: (u8, Option<u8>, u8, u8),
    settled: bool,
}

/// The rule of the short cuts, read in the sources: the precision of a NOP may cheat, the ticks
/// never, and a cheat says that it is one.
#[cfg(test)]
mod shortcut_rules {
    use std::path::{Path, PathBuf};

    /// The sources of the crates the board is stepped in.
    fn sources() -> Vec<(PathBuf, String)> {
        fn walk(dir: &Path, found: &mut Vec<(PathBuf, String)>) {
            for entry in std::fs::read_dir(dir).unwrap() {
                let path = entry.unwrap().path();
                if path.is_dir() {
                    walk(&path, found);
                } else if path.extension().is_some_and(|e| e == "rs") {
                    let text = std::fs::read_to_string(&path).unwrap();
                    found.push((path, text));
                }
            }
        }
        let crates = Path::new(env!("CARGO_MANIFEST_DIR")).parent().unwrap();
        let mut found = Vec::new();
        for name in ["bemu-base", "bemu-chips", "bemu-chip-z80", "bemu-core"] {
            walk(&crates.join(name).join("src"), &mut found);
        }
        assert!(found.len() > 20, "the sources were not found");
        found
    }

    /// Each function of a source: its name, its signature (to its body), and the comment and
    /// the attributes right above it.
    fn functions(text: &str) -> Vec<(String, String, String)> {
        let lines: Vec<&str> = text.lines().collect();
        let mut found = Vec::new();
        for (at, line) in lines.iter().enumerate() {
            let code = line.trim_start();
            if code.starts_with("//") {
                continue;
            }
            let Some(rest) = code.split_once("fn ").filter(|(before, _)| {
                before.split_whitespace().all(|word| {
                    word.starts_with("pub") || ["const", "unsafe", "async"].contains(&word)
                })
            }) else {
                continue;
            };
            let name: String =
                rest.1.chars().take_while(|c| c.is_alphanumeric() || *c == '_').collect();
            let mut signature = String::new();
            for line in &lines[at..] {
                signature.push_str(line);
                if line.contains('{') || line.trim_end().ends_with(';') {
                    break;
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
            found.push((name, signature, above.join("\n")));
        }
        found
    }

    /// A function named `shortcut_` takes the permit of the short cuts and says in its comment
    /// that it is one; a function that takes the permit is named `shortcut_`. So the ticks, which
    /// have no permit, call none of them: it would not compile.
    #[test]
    fn a_short_cut_is_named_says_so_and_takes_the_permit() {
        let mut seen = 0;
        for (path, text) in sources() {
            for (name, signature, above) in functions(&text) {
                let takes_permit = signature.contains("permit: Shortcuts");
                if name == "shortcut_permit" {
                    // (the one that gives the permit)
                    continue;
                }
                if name.starts_with("shortcut_") {
                    seen += 1;
                    assert!(takes_permit, "{}: `{name}` takes no permit", path.display());
                    assert!(
                        above.contains("SHORTCUT"),
                        "{}: the comment of `{name}` does not say SHORTCUT",
                        path.display()
                    );
                } else {
                    assert!(
                        !takes_permit,
                        "{}: `{name}` takes the permit and is not named `shortcut_`",
                        path.display()
                    );
                }
            }
        }
        assert!(seen > 30, "only {seen} short cuts were found");
    }

    /// The permit is made in one place: where the board has checked that the precision of a
    /// NOP is in force (`Board::shortcut_permit`).
    #[test]
    fn the_permit_is_made_in_one_place() {
        let maker = ["Shortcuts::at_the_precision", "_of_a_nop"].concat();
        let mut makers = Vec::new();
        for (path, text) in sources() {
            if path.ends_with("bemu-base/src/shortcut.rs") {
                continue;
            }
            for (at, line) in text.lines().enumerate() {
                if line.contains(&maker) {
                    makers.push(format!("{}:{}", path.display(), at + 1));
                }
            }
        }
        assert_eq!(makers.len(), 1, "{makers:?}");
        assert!(makers[0].contains("motherboard/quarter.rs"), "{makers:?}");
    }
}
