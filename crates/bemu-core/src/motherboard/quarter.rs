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

    /// Whether the instruction that starts takes the short cuts of the precision of a NOP
    /// (every function named `shortcut_`): that precision is in force, and the next tick is a
    /// T-state of the Z80 (it is at every instruction boundary but the first one after a
    /// reset). Nothing named `shortcut_` runs otherwise: the ticks ([`Precision::Ga`]) are the
    /// reference and take none.
    #[inline]
    pub(super) fn shortcut_fits(&self) -> bool {
        self.precision_in_force() == Precision::Nop && self.cpu.is_activated()
    }

    /// One instruction, a quarter of a microsecond at a time: what the loop of ticks of
    /// `execute_next_opcode_internal` does, which looks for the instruction's end after each
    /// tick. Only a T-state and the fall of the Z80's clock move the Z80, the first and the
    /// third tick of a quarter, and an instruction ends where the next tick is a T-state: the
    /// end is looked for once per quarter.
    ///
    /// SHORTCUT: only at the precision of a NOP (see `shortcut_fits`), never on the ticks.
    #[inline]
    pub(super) fn shortcut_instruction_in_quarters<F>(&mut self, on_tick: &mut F)
    where
        F: FnMut((RgbLevels, Sync)),
    {
        self.shortcut_psg_bus_as_the_host_left_it();
        debug_assert_eq!(self.precision_in_force(), Precision::Nop);
        if V::CHARACTERS {
            self.shortcut_quarters_of_instruction::<true, F>(on_tick);
        } else {
            self.shortcut_quarters_of_instruction::<false, F>(on_tick);
        }
    }

    /// The quarters of [`Self::shortcut_instruction_in_quarters`]. `CHARACTERS`: the picture is made a
    /// character at a time (see [`Board::tick_at`]).
    ///
    /// SHORTCUT: only at the precision of a NOP (see `shortcut_fits`), never on the ticks.
    #[inline(always)]
    fn shortcut_quarters_of_instruction<const CHARACTERS: bool, F>(&mut self, on_tick: &mut F)
    where
        F: FnMut((RgbLevels, Sync)),
    {
        let mut started = false;
        loop {
            started |= self.shortcut_quarter::<CHARACTERS, F>(on_tick);
            debug_assert!(self.cpu.is_activated(), "a quarter ends before a T-state");
            if started && self.cpu.at_instruction_start() {
                break;
            }
        }
    }

    /// A quarter of a microsecond: the T-state of the Z80 and the three ticks after it. True
    /// when the T-state left the Z80 inside an instruction.
    ///
    /// SHORTCUT: only at the precision of a NOP (see `shortcut_fits`), never on the ticks.
    #[inline(always)]
    fn shortcut_quarter<const CHARACTERS: bool, F>(&mut self, on_tick: &mut F) -> bool
    where
        F: FnMut((RgbLevels, Sync)),
    {
        self.quarters_run += 1;
        on_tick(self.tick_at::<0, CHARACTERS>());
        let inside = !self.cpu.at_instruction_start();
        on_tick(self.tick_at::<1, CHARACTERS>());
        on_tick(self.tick_at::<2, CHARACTERS>());
        on_tick(self.tick_at::<3, CHARACTERS>());
        inside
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
    /// SHORTCUT: only at the precision of a NOP (see `shortcut_fits`), never on the ticks.
    #[inline(always)]
    pub(super) fn shortcut_sync_psg_when_due(&mut self, io_cycle: bool) {
        if !V::IS_PLUS
            && !io_cycle
            && self.psg_bus.settled
            && self.joystick_port.is_none()
            && self.video.ga_cclk() == self.psg.get_pin(PsgPin::CLOCK)
        {
            debug_assert_eq!(self.psg_bus.inputs, self.psg_bus_inputs(), "the PSG's bus moved");
            return;
        }
        self.sync_psg();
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
    /// SHORTCUT: only at the precision of a NOP (see `shortcut_fits`), never on the ticks.
    #[inline]
    fn shortcut_psg_bus_as_the_host_left_it(&mut self) {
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

/// The inputs of the PSG's bus the last time `sync_psg` ran under the stepper, and whether it
/// left them as it found them (it then does nothing until one moves).
#[derive(Debug, Clone, Copy, Default)]
pub(super) struct PsgBus {
    inputs: (u8, Option<u8>, u8, u8),
    settled: bool,
}
