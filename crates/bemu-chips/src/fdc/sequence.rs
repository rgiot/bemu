//! The chip with drive timing: what it does, one step after the other, and its 2.048 ms clock.

use super::*;

/// Something the chip does at a given time.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub(super) enum Step {
    /// The main status register (without its drive bits) becomes this.
    Status(u8),
    /// The byte in the data register is taken.
    TakeByte,
    /// Seek and Recalibrate: the unit's bit rises, its head will move from the next round on.
    StartSeek,
    /// Sense Interrupt Status: the unit's bit falls.
    SeekTold(u8),
    /// A data command looks for its first sector.
    Execute,
    /// What became of the sector transferred is known.
    SectorEnds,
    /// EXM falls, the head's unload time starts.
    ExecutionEnds,
    /// A byte of the result is there.
    Result,
    /// CB falls.
    Idle,
}

impl Fdc {
    /// Let `us` microseconds pass.
    pub fn advance(&mut self, us: u64) {
        if !self.timing {
            return;
        }
        let end = self.now_us + us;
        while self.wake_at <= end {
            self.now_us = self.now_us.max(self.wake_at);
            self.act();
            self.set_wake();
        }
        self.now_us = end;
    }

    /// `step` at `at_us`, after what is already due then.
    pub(super) fn at(&mut self, at_us: u64, step: Step) {
        let index = self.plan.partition_point(|&(t, _)| t <= at_us);
        self.plan.insert(index, (at_us, step));
    }

    pub(super) fn set_wake(&mut self) {
        let step = self.plan.front().map_or(u64::MAX, |&(t, _)| t);
        self.wake_at = step.min(self.next_byte_at).min(self.tick_at);
    }

    /// One thing that is due.
    fn act(&mut self) {
        let now = self.now_us;
        if let Some(&(_, step)) = self.plan.front().filter(|&&(t, _)| t <= now) {
            self.plan.pop_front();
            self.take_step(step);
        } else if self.next_byte_at <= now {
            self.next_byte();
        } else {
            self.tick_clock();
        }
    }

    fn take_step(&mut self, step: Step) {
        match step {
            Step::Status(st) => {
                self.st = st;
                self.looks_from = self.now_us;
            }
            Step::TakeByte => self.take_byte(),
            Step::StartSeek => self.start_seek(),
            Step::SeekTold(unit) => self.seeking &= !(1 << unit),
            Step::Execute => self.execute(),
            Step::SectorEnds if self.current_cmd == Cmd::FormatTrack => self.finish_format(self.now_us),
            Step::SectorEnds => self.finish_sector(),
            Step::ExecutionEnds => {
                self.st = msr::CB;
                self.next_byte_at = u64::MAX;
                self.tick_at = self.now_us + TICK_US;
                self.tick_pending = false;
                self.head_count = self.specify[0] << 4;
            }
            Step::Result => self.result_byte(),
            Step::Idle => self.idle(),
        }
    }

    /// When the chip, which looks every `every` microseconds, sees what happened at `at_us`.
    pub(super) fn seen_at(&self, at_us: u64, every: u64) -> u64 {
        let from = at_us.max(self.looks_from);
        from + (every - (from - self.looks_from) % every) % every
    }

    /// A command byte is there and the chip is idle.
    pub(super) fn command_seen(&mut self) {
        let seen = self.seen_at(self.now_us.max(self.busy_until), 4);
        self.at(seen + COMMAND_CB_US, Step::Status(msr::CB));
        self.at(seen + COMMAND_TAKEN_US, Step::TakeByte);
    }

    // ---- The clock ----

    fn tick_clock(&mut self) {
        self.tick_at += TICK_US;
        let idle = self.phase == Phase::Command && self.st & msr::RQM != 0 && self.st & msr::CB == 0;
        if idle {
            self.serve_tick();
        } else if self.phase == Phase::Result && self.result_is_long() {
            self.count_head_down();
        } else {
            // (it remembers one)
            self.tick_pending = true;
        }
    }

    /// A tick with no command under way: the drives polled, unless the head is still to be
    /// unloaded.
    pub(super) fn serve_tick(&mut self) {
        if self.head_count == 0 {
            self.poll_drives();
        } else {
            self.count_head_down();
        }
    }

    /// (A count already at zero goes on from 255: half a second without a look at the drives, as
    /// measured on a CPC after a command on a drive that is not ready.)
    pub(super) fn count_head_down(&mut self) {
        self.head_count = self.head_count.wrapping_sub(1);
        if self.head_count == 0 {
            self.head_loaded = false;
        }
    }

    /// A round of the four units: their READY lines, a step of those that seek.
    fn poll_drives(&mut self) {
        let mut at = self.now_us;
        let now = self.now_us;
        for (unit, us) in POLL_US.into_iter().enumerate() {
            // (each selected in turn: the LEDs)
            self.now_us = at;
            self.select(unit as u8);
            self.now_us = now;
            at += us + self.poll_unit(unit);
        }
        self.now_us = at;
        self.count_led();
        self.now_us = now;
        self.busy_until = at + POLL_END_US;
        self.looks_from = self.busy_until;
    }

    /// How long until the head is loaded (it is from then on): a tick that fell while the
    /// parameters came counts.
    pub(super) fn load_head(&mut self, from: u64) -> u64 {
        if std::mem::replace(&mut self.head_loaded, true) {
            return from;
        }
        let mut ticks = u64::from(self.specify[1] & 0xfe);
        if ticks == 0 {
            ticks = 256;
        }
        if self.tick_pending {
            ticks -= 1;
        }
        if ticks == 0 {
            from
        } else {
            from.max(self.tick_at + (ticks - 1) * TICK_US)
        }
    }
}
