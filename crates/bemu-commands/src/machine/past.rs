//! Going back while playing: the debugger's reverse, for a player. The same timeline
//! (`bemu-rewind`), kept the same way (a checkpoint a frame), gone back in by the same replay
//! ([`crate::frame::go_to`]). What differs: the machine run again after going back does not
//! replay the future it had, the player plays another one.

use std::time::{Duration, Instant};

use bemu_rewind::{Timeline, SECOND_T_STATES};
use image::RgbImage;

use super::Machine;

/// How far back a player is offered to go, in seconds.
const SECONDS: f32 = 120.0;
/// The memory kept at most: a program that writes much goes back less far.
const BUDGET: usize = 32 << 20;

/// The past of the machine, and what keeping it takes.
pub(super) struct Past {
    timeline: Timeline,
    /// The time the last frames took to be kept, and how many they are (see [`Machine::past_cost`]).
    spent: Duration,
    frames: u32,
}

impl Machine {
    /// Keep the past of the machine from now on, or forget it.
    pub fn keep_past(&mut self, keep: bool) {
        if keep != self.past.is_some() {
            self.past = keep.then(|| {
                let mut timeline = Timeline::drawn(BUDGET);
                // (every checkpoint whole for as long as the player can go back: a finger on the
                // slider does not wait for a replay)
                timeline.set_thinning(SECONDS as usize * SECOND_T_STATES, SECOND_T_STATES);
                Past { timeline, spent: Duration::ZERO, frames: 0 }
            });
        }
    }

    /// The machine is about to run a frame, given its input.
    pub(super) fn before_running(&mut self) {
        // (what types the autorun is not kept with the machine: nothing to go back to before it is done)
        if self.typist.is_none() {
            if let Some(past) = &mut self.past {
                let start = Instant::now();
                past.timeline.record(&mut self.motherboard);
                past.spent += start.elapsed();
                past.frames += 1;
            }
        }
    }

    /// The machine ran its frame.
    pub(super) fn after_running(&mut self) {
        if let Some(past) = &mut self.past {
            let start = Instant::now();
            past.timeline.ran(&self.motherboard);
            past.spent += start.elapsed();
        }
    }

    /// How many seconds the machine can go back, from the last time it ran. 0 when no past is
    /// kept (a program just started).
    pub fn past(&self) -> f32 {
        let kept = self.past.as_ref().filter(|_| self.typist.is_none());
        let ends = kept.and_then(|past| past.timeline.oldest_t_state().zip(past.timeline.newest_t_state()));
        ends.map_or(0.0, |(oldest, newest)| ((newest - oldest) as f32 / SECOND_T_STATES as f32).min(SECONDS))
    }

    /// What the past takes: milliseconds a frame (since the last call), and megabytes.
    pub fn past_cost(&mut self) -> Option<(f64, f64)> {
        let past = self.past.as_mut()?;
        let frames = std::mem::take(&mut past.frames).max(1);
        let spent = std::mem::take(&mut past.spent);
        Some((spent.as_secs_f64() * 1000.0 / f64::from(frames), past.timeline.bytes() as f64 / f64::from(1 << 20)))
    }

    /// The machine as it was `seconds` before the last time it ran (0: that time), and its
    /// picture then. It runs from there; until it does, it can go to any other time of the past.
    pub fn go_back(&mut self, seconds: f32) -> Result<Option<RgbImage>, String> {
        let past = &self.past.as_ref().ok_or("no past is kept")?.timeline;
        let newest = past.newest_t_state().ok_or("no past is kept")?;
        let t_state = newest.saturating_sub((seconds.max(0.0) * SECOND_T_STATES as f32) as usize);
        let (result, picture) = crate::frame::go_to(past, &mut self.motherboard, &mut self.monitor, t_state);
        result.map(|()| picture)
    }
}
