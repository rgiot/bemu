//! Where the beam is, the breakpoints on it, and the time counted in NOPs.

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

/// A named counter of emulated NOPs (T-states / 4), running or stopped.
#[derive(Clone, Debug)]
pub(super) struct NopCounter {
    pub(super) t_states: u64,
    pub(super) running: bool,
    /// What it had when it was last started.
    pub(super) started_at: u64,
    pub(super) laps: Laps,
}

impl NopCounter {
    pub(super) fn new(running: bool) -> Self {
        Self { t_states: 0, running, started_at: 0, laps: Laps::default() }
    }

    pub(super) fn start(&mut self) {
        (self.running, self.started_at) = (true, self.t_states);
    }

    /// The time since it was started is a lap.
    pub(super) fn stop(&mut self) {
        if std::mem::take(&mut self.running) {
            self.laps.add((self.t_states - self.started_at) / T_STATES_PER_NOP as u64);
        }
    }
}

/// The times a counter ran, each from a start to the stop after it, in NOPs.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Laps {
    pub count: u64,
    pub last: u64,
    pub least: u64,
    pub most: u64,
    pub total: u64,
}

impl Laps {
    fn add(&mut self, nops: u64) {
        self.least = if self.count == 0 { nops } else { self.least.min(nops) };
        self.most = self.most.max(nops);
        (self.last, self.count, self.total) = (nops, self.count + 1, self.total + nops);
    }

    /// Their mean, 0 without any.
    pub fn mean(&self) -> f64 {
        self.total as f64 / self.count.max(1) as f64
    }
}
