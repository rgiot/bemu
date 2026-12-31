//! Where the beam is, and the breakpoints on it.

use super::*;

/// The beam: where the monitor draws, in its ticks (16 per NOP, 1024 for a
/// 64 NOP line) and lines since the frame started, with the origin of the
/// visible picture (what the screenshot shows).
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Beam {
    pub x: usize,
    pub line: usize,
    pub crop_x: isize,
    pub crop_y: usize,
}

impl Beam {
    /// Where `monitor`'s beam is, and the origin of its cropped picture.
    pub fn of(monitor: &dyn AnyMonitor) -> Self {
        let (x, line) = monitor.beam();
        let (crop_x, crop_y) = monitor.crop_origin();
        Self {
            x,
            line,
            crop_x,
            crop_y,
        }
    }
}

/// Ticks of the monitor in one NOP (1us), NOPs in a line and lines in a
/// standard frame: 64 NOPs a line, 19968 a frame.
pub(crate) const BEAM_TICKS_PER_NOP: usize = 16;

pub(crate) const NOPS_PER_LINE: usize = 64;

pub(crate) const LINES_PER_FRAME: usize = 312;

pub(super) const BEAM_TICKS_PER_LINE: usize = BEAM_TICKS_PER_NOP * NOPS_PER_LINE;

impl Beam {
    /// Ticks since the frame started (lines counted as 1024 ticks).
    fn linear(&self) -> usize {
        self.line * BEAM_TICKS_PER_LINE + self.x
    }

    pub(super) fn nop(&self) -> usize {
        self.x / BEAM_TICKS_PER_NOP
    }

    pub(super) fn event_beam(&self) -> EventBeam {
        EventBeam {
            x: self.x as u64,
            y: self.line as u64,
            nop: self.nop() as u64,
            line: self.line as u64,
            frame_nop: (self.line * NOPS_PER_LINE + self.nop()) as u64,
        }
    }

    /// The beam, `x` and `y` relative to the visible picture with `crop`.
    pub(super) fn state(&self, crop: bool) -> BeamState {
        let (x, y) = if crop {
            (self.x as i64 - self.crop_x as i64, self.line as i64 - self.crop_y as i64)
        } else {
            (self.x as i64, self.line as i64)
        };
        BeamState {
            x,
            y,
            nop: self.nop() as u64,
            line: self.line as u64,
            frame_nop: (self.line * NOPS_PER_LINE + self.nop()) as u64,
            cx: self.crop_x as i64,
            cy: self.crop_y as i64,
            cw: SCREENSHOT_SIZE.0 as u64,
            ch: SCREENSHOT_SIZE.1 as u64,
        }
    }
}

/// A beam breakpoint: a position in the frame, or (no line) a position in
/// every line.
#[derive(Clone, Debug)]
pub(super) struct RasterBreakpoint {
    /// The line; `None`: every line.
    pub(super) line: Option<usize>,
    /// In monitor ticks.
    pub(super) x: usize,
    /// Shown in its stop event.
    pub(super) name: Option<String>,
}

impl RasterBreakpoint {
    /// Whether the beam went past it between `before` and `after` (one
    /// instruction).
    pub(super) fn passed(&self, before: Beam, after: Beam) -> bool {
        match self.line {
            Some(line) => {
                let target = line * BEAM_TICKS_PER_LINE + self.x;
                let (before, after) = (before.linear(), after.linear());
                if after >= before {
                    before < target && target <= after
                } else if before - after < BEAM_TICKS_PER_LINE {
                    // the monitor's oscillator pulled the picture back a little: nothing was crossed
                    false
                } else {
                    // A new frame started.
                    target > before || target <= after
                }
            }
            None if after.line == before.line && after.x >= before.x => {
                before.x < self.x && self.x <= after.x
            }
            // pulled back within the line by the monitor's oscillator
            None if after.line == before.line => false,
            None => self.x > before.x || self.x <= after.x,
        }
    }

    pub(super) fn typed(&self, index: usize) -> api::RasterBreakpoint {
        api::RasterBreakpoint {
            index: index as u64,
            x: self.x as u64,
            nop: (self.x / BEAM_TICKS_PER_NOP) as u64,
            name: self.name.clone(),
            y: self.line.map(|line| line as u64),
            line: self.line.map(|line| line as u64),
            frame_nop: self
                .line
                .map(|line| (line * NOPS_PER_LINE + self.x / BEAM_TICKS_PER_NOP) as u64),
        }
    }
}
