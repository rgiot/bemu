//! Where the board's picture goes.

use bemu_base::shortcut::Shortcuts;
use bemu_chips::ga::{RgbLevels, Sync};

/// What takes the board's picture as an instruction runs: a monitor, or whatever a host does
/// with each tick (any `FnMut((RgbLevels, Sync))` is one).
pub trait VideoOut {
    /// One tick of the Gate Array: what it shows, and the syncs it sends.
    fn tick(&mut self, shown: (RgbLevels, Sync));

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
}

impl<F: FnMut((RgbLevels, Sync))> VideoOut for F {
    #[inline(always)]
    fn tick(&mut self, shown: (RgbLevels, Sync)) {
        self(shown)
    }
}
