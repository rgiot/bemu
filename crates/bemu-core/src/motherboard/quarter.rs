//! The board stepped on the Z80's clock.
//!
//! [`Board::tick`] steps the whole machine at 16 MHz, a period of the Gate Array's sequencer at
//! a time: it is the reference. The stepper of this file runs the same chips, wired by the same
//! pins, a quarter of a microsecond at a time: the four ticks that start with a T-state of the
//! Z80. It must leave the board and its chips in the state the four ticks leave them in (see
//! `tests/precision.rs`, which runs the two side by side): what it saves is the work a tick
//! does to find out that nothing happens on it.
//!
//! An instruction starts on any of the four T-states of a microsecond, so the quarter is the
//! unit, not the microsecond.

use super::*;

/// How finely the board is stepped.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Precision {
    /// Every tick of the Gate Array (16 MHz): the reference.
    #[default]
    Ga,
    /// On the Z80's clock, a quarter of a microsecond at a time; the picture is made a NOP's
    /// worth at a time where ticks would show more.
    Nop,
    /// On the Z80's clock where that gives what the ticks give, on the ticks elsewhere.
    Auto,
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

    /// Whether the instruction that starts is stepped on the Z80's clock: the precision asks
    /// for it, nothing forces the ticks, and the next tick is a T-state of the Z80 (it is at
    /// every instruction boundary but the first one after a reset).
    #[inline]
    pub(super) fn quarters_fit(&self) -> bool {
        self.precision != Precision::Ga
            && self.expansion_port.is_none()
            && self.cpu.is_activated()
    }

    /// One instruction, a quarter of a microsecond at a time: what the loop of ticks of
    /// `execute_next_opcode_internal` does, which looks for the instruction's end after each
    /// tick. Only a T-state and the fall of the Z80's clock move the Z80, the first and the
    /// third tick of a quarter, and an instruction ends where the next tick is a T-state: the
    /// end is looked for once per quarter.
    #[inline]
    pub(super) fn instruction_in_quarters<F>(&mut self, on_tick: &mut F)
    where
        F: FnMut((RgbLevels, Sync)),
    {
        let mut started = false;
        loop {
            started |= self.quarter(on_tick);
            debug_assert!(self.cpu.is_activated(), "a quarter ends before a T-state");
            if started && self.cpu.at_instruction_start() {
                break;
            }
        }
    }

    /// A quarter of a microsecond: the T-state of the Z80 and the three ticks after it. True
    /// when the T-state left the Z80 inside an instruction.
    #[inline]
    fn quarter<F>(&mut self, on_tick: &mut F) -> bool
    where
        F: FnMut((RgbLevels, Sync)),
    {
        self.quarters_run += 1;
        on_tick(self.tick());
        let inside = !self.cpu.at_instruction_start();
        on_tick(self.tick());
        on_tick(self.tick());
        on_tick(self.tick());
        inside
    }
}
