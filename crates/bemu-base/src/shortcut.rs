//! The permit of the short cuts.
//!
//! The emulator steps the machine a tick of the Gate Array at a time, every chip talking
//! through its pins: that is the reference (the precision `ga`). The precision of a NOP steps
//! it faster by short cuts: work the ticks do that a program cannot tell is left out, a
//! register is asked what a pin would have said, several ticks are made in one step. Every
//! function that takes such a short cut is named `shortcut_`, says so in its comment, and
//! takes a [`Shortcuts`]: the stepper on the ticks has none to give, so it cannot call one.

/// The permit to take the short cuts of the precision of a NOP: every `shortcut_` function of
/// the chips and of the board asks for it.
///
/// Only the stepper at the precision of a NOP makes one ([`Shortcuts::at_the_precision_of_a_nop`],
/// called where the board has checked that this precision is in force), and hands it down. The
/// stepper on the ticks has none: a short cut written into it does not compile.
#[derive(Debug, Clone, Copy)]
pub struct Shortcuts {
    _made_by_the_stepper_at_the_precision_of_a_nop: (),
}

impl Shortcuts {
    /// The permit. To be called by the board's stepper at the precision of a NOP only, where it
    /// has checked that this precision is in force (`Board::shortcut_permit` in `bemu_core`):
    /// a test reads the whole repository for any other call. A test of a `shortcut_` function
    /// goes through the board.
    #[inline(always)]
    pub fn at_the_precision_of_a_nop() -> Self {
        Self { _made_by_the_stepper_at_the_precision_of_a_nop: () }
    }
}

/// How a piece of the machine that the two precisions share is stepped: as the ticks do
/// ([`OnTheTicks`], the reference), or with the short cuts ([`Shortcuts`], the permit itself).
///
/// It is a type and not a flag: a shared function is compiled once for each, tests nothing when
/// it runs, and where it takes a short cut it needs the permit that [`Stepping::shortcuts`] only
/// gives to the precision of a NOP.
///
/// The trait is sealed: these two are the only ways of stepping. No other type can say
/// `SHORTCUTS` without being the permit, so where a shared function leaves out work of the
/// ticks under `S::SHORTCUTS`, a permit was made for it.
pub trait Stepping: Copy + sealed::Sealed {
    /// Whether the short cuts are taken.
    const SHORTCUTS: bool;

    /// The permit, when the short cuts are taken.
    fn shortcuts(self) -> Option<Shortcuts>;
}

mod sealed {
    /// What keeps [`super::Stepping`] to its two types.
    pub trait Sealed {}
    impl Sealed for super::OnTheTicks {}
    impl Sealed for super::Shortcuts {}
}

/// The reference: every tick of the Gate Array, every chip through its pins. No short cut.
#[derive(Debug, Clone, Copy)]
pub struct OnTheTicks;

impl Stepping for OnTheTicks {
    const SHORTCUTS: bool = false;

    #[inline(always)]
    fn shortcuts(self) -> Option<Shortcuts> {
        None
    }
}

impl Stepping for Shortcuts {
    const SHORTCUTS: bool = true;

    #[inline(always)]
    fn shortcuts(self) -> Option<Shortcuts> {
        Some(self)
    }
}
