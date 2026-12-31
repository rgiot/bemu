//! Where the board's picture goes.

use bemu_base::shortcut::Shortcuts;
use bemu_chips::ga::{RgbLevels, Sync};

/// The lines and the frames a beam started: its x, its y went back to 0.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct BeamStarts {
    pub line: bool,
    pub frame: bool,
}

/// What takes the board's picture as an instruction runs: a monitor, or whatever a host does
/// with each tick (any `FnMut((RgbLevels, Sync))` is one).
///
/// Sealed: the two short cuts below are given the permit, which must not leave the stepper. A
/// monitor uses it at once and a closure never sees it; no other type can be one.
pub trait VideoOut: sealed::Sealed {
    /// One tick of the Gate Array: what it shows, and the syncs it sends.
    fn tick(&mut self, shown: (RgbLevels, Sync));

    /// What the beam started since the last call: nothing without a beam.
    #[inline(always)]
    fn take_beam_starts(&mut self) -> BeamStarts {
        BeamStarts::default()
    }

    /// The machine whose ticks come is a CPC+ (`plus`), or a CPC: said each time it starts to run.
    #[inline(always)]
    fn machine(&mut self, _plus: bool) {}

    /// Ticks in a row, with the same syncs through them, in one call: what [`Self::tick`]
    /// would get one by one. A monitor paints them at once.
    ///
    /// SHORTCUT: only at the precision of a NOP, never on the ticks.
    #[inline(always)]
    fn shortcut_row(&mut self, _permit: Shortcuts, row: &[RgbLevels], sync: Sync) {
        for &levels in row {
            self.tick((levels, sync));
        }
    }

    /// `ticks` ticks in a row that all show `levels`, with the same syncs: the border, a
    /// blanking, a plain background. A monitor fills them at once.
    ///
    /// SHORTCUT: only at the precision of a NOP, never on the ticks.
    #[inline(always)]
    fn shortcut_run(&mut self, _permit: Shortcuts, levels: RgbLevels, ticks: usize, sync: Sync) {
        for _ in 0..ticks {
            self.tick((levels, sync));
        }
    }

    /// Whether the next `ticks` ticks, not given yet, may end a frame, the last ones with `sync`:
    /// they are given at the end of the instruction then, for a run to stop where it does on
    /// the ticks.
    ///
    /// SHORTCUT: only at the precision of a NOP, never on the ticks.
    #[inline(always)]
    fn shortcut_frame_may_end(&self, _permit: Shortcuts, _ticks: usize, _sync: Sync) -> bool {
        false
    }
}

pub(crate) mod sealed {
    /// What keeps [`super::VideoOut`] to the monitor and the closures.
    pub trait Sealed {}
    impl<F: FnMut((super::RgbLevels, super::Sync))> Sealed for F {}
}

impl<F: FnMut((RgbLevels, Sync))> VideoOut for F {
    #[inline(always)]
    fn tick(&mut self, shown: (RgbLevels, Sync)) {
        self(shown)
    }
}
