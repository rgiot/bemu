//! The debugger's own counters, `VSYNC_NOPS_ELAPSED` and `VSYNC_LINES_ELAPSED`: the NOPs run and
//! the lines the monitor's beam started since the CRTC's last VSYNC. Each VSYNC resets them; what
//! they had is kept (`VSYNC_NOPS_LAST`, `VSYNC_LINES_LAST`): the length of the frame that ended.

use std::collections::VecDeque;
use std::fmt::Write as _;

use bemu_core::motherboard::Motherboard;

use super::{Beam, BEAM_TICKS_PER_LINE, BEAM_TICKS_PER_NOP, NOPS_PER_LINE, T_STATES_PER_NOP};

/// The frames kept: more than a minute of them.
const FRAMES_KEPT: usize = 4096;

/// From a VSYNC to the next one.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct VsyncFrame {
    pub nops: u64,
    /// The lines the beam started meanwhile (0 with no monitor).
    pub lines: u64,
}

impl VsyncFrame {
    /// `20096 NOPs (314 lines of 64 and 0 NOPs), 314 lines of the beam`.
    pub fn told(&self) -> String {
        let (lines, rest) = (
            self.nops / NOPS_PER_LINE as u64,
            self.nops % NOPS_PER_LINE as u64,
        );
        let rest = if rest == 0 {
            String::new()
        } else {
            format!(" and {rest} NOPs")
        };
        format!(
            "{} NOPs ({lines} x {NOPS_PER_LINE}{rest}), {} lines of the beam",
            self.nops, self.lines
        )
    }
}

/// The two counters, and the frames they measured.
#[derive(Clone, Debug, Default)]
pub(super) struct VsyncCounters {
    /// The T-state of the last VSYNC (none since they count: they are not known yet).
    since: Option<usize>,
    now: VsyncFrame,
    last: Option<VsyncFrame>,
    /// The frames measured, the oldest first.
    frames: VecDeque<VsyncFrame>,
}

impl VsyncCounters {
    /// An instruction was run, the beam going from `before` to `after`. Whether a VSYNC started
    /// in it.
    pub(super) fn instruction(
        &mut self,
        motherboard: &Motherboard,
        before: Option<Beam>,
        after: Option<Beam>,
    ) -> bool {
        let now = motherboard.t_state_counter().value();
        // (the machine went back in time, or was reset)
        if self.since.is_some_and(|since| since > now) {
            *self = Self::default();
        }
        // The beam started a line: its place went back by most of one (the monitor's oscillator
        // moves it by a little too). That was `x` ticks ago.
        let line_at = match (before, after) {
            (Some(before), Some(after)) if before.x >= after.x + BEAM_TICKS_PER_LINE / 2 => {
                Some(now.saturating_sub(after.x * T_STATES_PER_NOP / BEAM_TICKS_PER_NOP))
            }
            _ => None,
        };
        let vsync_at = motherboard
            .last_vsync()
            .filter(|at| Some(*at) != self.since);
        let Some(vsync_at) = vsync_at else {
            self.now.lines += u64::from(line_at.is_some());
            self.count(now);
            return false;
        };
        // a line started before the VSYNC is the frame's that ends
        let ends = line_at.is_some_and(|at| at < vsync_at);
        self.now.lines += u64::from(ends);
        self.count(vsync_at);
        if self.since.is_some() {
            if self.frames.len() == FRAMES_KEPT {
                self.frames.pop_front();
            }
            self.frames.push_back(self.now);
            self.last = Some(self.now);
        }
        self.since = Some(vsync_at);
        self.now = VsyncFrame {
            nops: 0,
            lines: u64::from(line_at.is_some() && !ends),
        };
        self.count(now);
        true
    }

    fn count(&mut self, now: usize) {
        if let Some(since) = self.since {
            self.now.nops =
                ((now.saturating_sub(since) + T_STATES_PER_NOP / 2) / T_STATES_PER_NOP) as u64;
        }
    }

    /// The counters now; `None` before the first VSYNC seen.
    pub(super) fn elapsed(&self) -> Option<VsyncFrame> {
        self.since.map(|_| self.now)
    }

    pub(super) fn last(&self) -> Option<VsyncFrame> {
        self.last
    }

    pub(super) fn frames(&self) -> &VecDeque<VsyncFrame> {
        &self.frames
    }

    /// Their values, by the names a condition knows them by.
    pub(super) fn named(&self) -> [(&'static str, u64); 4] {
        let (now, last) = (
            self.elapsed().unwrap_or_default(),
            self.last.unwrap_or_default(),
        );
        [
            ("VSYNC_NOPS_ELAPSED", now.nops),
            ("VSYNC_LINES_ELAPSED", now.lines),
            ("VSYNC_NOPS_LAST", last.nops),
            ("VSYNC_LINES_LAST", last.lines),
        ]
    }

    pub(super) fn variable(&self, name: &str) -> Option<i64> {
        self.named()
            .into_iter()
            .find(|(known, _)| *known == name)
            .map(|(_, value)| value as i64)
    }
}

/// The last `count` frames, those alike in a row told once: `60 x 20096 NOPs (...)`.
pub(super) fn listed(frames: &VecDeque<VsyncFrame>, count: usize) -> String {
    let mut runs: Vec<(usize, VsyncFrame)> = Vec::new();
    for frame in frames.iter().skip(frames.len().saturating_sub(count)) {
        match runs.last_mut() {
            Some((times, last)) if last == frame => *times += 1,
            _ => runs.push((1, *frame)),
        }
    }
    let mut out = String::new();
    for (times, frame) in runs {
        let _ = writeln!(out, "{times:>5} x {}", frame.told());
    }
    out
}
