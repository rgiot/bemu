//! The head: Recalibrate, Seek, and what Sense Interrupt Status and Sense Drive Status say of it.

use super::*;

/// A head going from a track to another (see [`Fdc::take_head_moves`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct HeadMove {
    /// When it starts (see [`Fdc::time_us`]).
    pub at_us: u64,
    pub steps: u8,
    /// To a higher track.
    pub inwards: bool,
    /// The time of a step.
    pub step_us: u64,
}

/// The steps of a Recalibrate before it gives up: a drive of 80 tracks may need two.
const RECALIBRATE_STEPS: u8 = 77;

/// What the chip knows of a unit (R08-R0B, and R0C-R0F for its cylinder).
#[derive(Default, Clone, Copy, Debug, serde::Serialize, serde::Deserialize)]
pub(super) struct HeadUnit {
    /// Sense Interrupt Status has something to tell: the end of a move, a READY line that changed.
    pub(super) pending: bool,
    /// The READY line as last seen.
    pub(super) ready: bool,
    /// Recalibrate did not find track 0 (yet).
    pub(super) recalibrates: bool,
    /// The rounds of the drives until the next step.
    pub(super) ticks: u8,
    /// The cylinder the chip believes its head is over (PCN).
    pub(super) cylinder: u8,
}

impl Fdc {
    /// Tell the moves of the heads from now on (`true`), or not.
    pub fn watch_head_moves(&mut self, watch: bool) {
        if watch != self.head_moves.is_some() {
            self.head_moves = watch.then(Vec::new);
        }
    }

    /// The moves of the heads since the last time, those of a Gotek left out: it has none.
    pub fn take_head_moves(&mut self) -> Vec<HeadMove> {
        self.head_moves.as_mut().map(std::mem::take).unwrap_or_default()
    }

    pub(super) fn note_head_move(&mut self, unit: usize, to: u8) {
        /// (nobody takes them while the machine runs without its sound)
        const KEPT: usize = 32;
        let from = self.drives[unit].track;
        let turns = self.turns(unit);
        let at_us = if self.timing { self.written_at } else { self.now_us };
        let step_us = (16 - u64::from(self.specify[0] >> 4)) * TICK_US;
        if let Some(moves) = self.head_moves.as_mut().filter(|moves| turns && from != to && moves.len() < KEPT) {
            moves.push(HeadMove { at_us, steps: from.abs_diff(to), inwards: to > from, step_us });
        }
    }

    /// `unit` (0 = A, 1 = B) is a drive with a motor and a head, not a Gotek.
    pub(super) fn turns(&self, unit: usize) -> bool {
        self.drives[unit].kind != DriveKind::Gotek && !matches!(self.devices.get(unit), Some(Some(_)))
    }

    /// The motors turn, and one is heard: the drive A's, or the drive B's when it has a disc.
    pub fn motor_heard(&self) -> bool {
        self.motor && (self.turns(0) || (self.turns(1) && self.drives[1].disc.is_some()))
    }

    // ---- Recalibrate / Seek ----

    pub(super) fn do_seek_like(&mut self) {
        if !self.timing {
            self.start_seek();
            self.drives[drive_of(self.unit())].cursor = 0;
            // the whole move at once
            while self.seeking & (1 << self.unit()) != 0 && !self.units[self.unit()].pending {
                self.units[self.unit()].ticks = 0;
                self.poll_unit(self.unit());
            }
            self.idle();
            return;
        }
        let seen = self.seen();
        self.st = msr::CB;
        // (Recalibrate reads its unit again: RQM only rises then)
        let begins = if self.current_cmd == Cmd::Seek {
            self.st |= msr::RQM;
            seen + 20
        } else {
            self.at(seen + 28, Step::Status(msr::RQM | msr::CB));
            seen + 48
        };
        self.xfer.seek = std::mem::take(&mut self.command);
        self.at(begins, Step::StartSeek);
        self.at(begins + 30, Step::Idle);
    }

    /// The unit's move is ready to begin (17B): its first step is for the next round of the
    /// drives. What was pending for that unit is forgotten.
    pub(super) fn start_seek(&mut self) {
        let command = if self.timing { std::mem::take(&mut self.xfer.seek) } else { self.command.clone() };
        let (unit, recalibrates) = (usize::from(command[CMD_UNIT] & 3), command.len() == 2);
        let drive = drive_of(unit);
        let ready = self.ready_line(drive);
        let state = &mut self.units[unit];
        if recalibrates {
            state.cylinder = 0;
        }
        self.regs[unit] = command.get(CMD_C).copied().unwrap_or(RECALIBRATE_STEPS);
        *state = HeadUnit { ready, recalibrates: recalibrates && ready, cylinder: state.cylinder, ..HeadUnit::default() };
        self.seeking |= 1 << unit;
        // (R has a second use too: the unit's bit)
        self.r = 1 << unit;
        if ready && !recalibrates && state.cylinder == self.regs[unit] {
            // it is there: the head stays loaded
            state.pending = true;
            return;
        }
        self.head_loaded = false;
        self.head_count = 0;
        if !ready {
            state.pending = true;
            return;
        }
        let from = self.drives[drive].track;
        let steps = if recalibrates {
            -i16::from(RECALIBRATE_STEPS)
        } else {
            i16::from(self.regs[unit]) - i16::from(self.units[unit].cylinder)
        };
        let to = (i16::from(from) + steps).clamp(0, i16::from(self.last_cylinder(drive)));
        self.note_head_move(drive, to as u8);
    }

    /// The chip minds unit `unit` in its round of the drives (14F). How long that took beyond
    /// the usual.
    pub(super) fn poll_unit(&mut self, unit: usize) -> u64 {
        let drive = drive_of(unit);
        let ready = self.ready_line(drive);
        let state = &mut self.units[unit];
        if self.seeking & (1 << unit) == 0 {
            if ready != state.ready {
                state.ready = ready;
                state.pending = true;
            }
            return 0;
        }
        if state.pending {
            return 0;
        }
        if state.ticks > 0 {
            state.ticks -= 1;
            return 0;
        }
        // from now on, 16 rounds unless a step says otherwise
        state.ticks = 15;
        if !ready {
            state.ready = false;
            state.pending = true;
            return 0;
        }
        let inwards = if state.recalibrates {
            if self.drives[drive].track == 0 {
                state.recalibrates = false;
                state.pending = true;
                return 0;
            }
            let (left, none) = self.regs[unit].overflowing_sub(1);
            self.regs[unit] = left;
            if none {
                // no track 0: the end of a recalibrate that did not end
                state.pending = true;
                return 0;
            }
            false
        } else {
            let target = self.regs[unit];
            if target == state.cylinder {
                state.pending = true;
                return 0;
            }
            let inwards = target > state.cylinder;
            state.cylinder = if inwards { state.cylinder + 1 } else { state.cylinder - 1 };
            inwards
        };
        state.ticks = 15 - (self.specify[0] >> 4);
        self.step_head(drive, inwards);
        if inwards {
            STEP_IN_US
        } else {
            STEP_OUT_US
        }
    }

    /// A pulse on the drive's step line. (Against its stop the head stays where it is, and the
    /// chip does not know.)
    fn step_head(&mut self, drive: usize, inwards: bool) {
        let last = self.last_cylinder(drive);
        let head = &mut self.drives[drive];
        head.track = if inwards { head.track.saturating_add(1).min(last) } else { head.track.saturating_sub(1) };
        head.cursor = 0;
        let track = head.track;
        self.tell_device(drive, |device| device.head_moved(track));
    }

    pub(super) fn do_sense_interrupt_status(&mut self) {
        let seen = self.seen_or_now();
        let Some(unit) = self.units.iter().position(|unit| unit.pending) else {
            // No interrupt pending: the chip treats this as an invalid
            // command and answers with the single byte ST0 = &80.
            self.give_result(seen + SENSE_INTERRUPT_NOTHING_US, vec![st0::IC_INVALID]);
            return;
        };
        let sought = self.seeking & (1 << unit) != 0;
        let state = &mut self.units[unit];
        state.pending = false;
        let mut st0 = unit as u8;
        if !sought {
            st0 |= st0::IC_READY_CHANGED;
        } else {
            st0 |= st0::SE;
            if state.recalibrates {
                st0 |= st0::IC_ABNORMAL | st0::EC;
            }
        }
        if !state.ready {
            st0 |= st0::IC_ABNORMAL | st0::NR;
        }
        let result = vec![st0, state.cylinder];
        if !self.timing {
            self.seeking &= !(1 << unit);
        }
        self.give_result(seen + SENSE_INTERRUPT_US + SENSE_INTERRUPT_UNIT_US * unit as u64, result);
    }

    pub(super) fn do_sense_drive_status(&mut self) {
        let drive = drive_of(self.unit());
        // HD, US1, US0 are echoed back from the command's HD/US byte
        let mut st3 = self.command[CMD_UNIT] & 0x07;
        // (no drive holds the lines of one that is not there)
        let connected = self.is_connected(drive);
        if connected && self.drives[drive].track == 0 {
            st3 |= st3::T0;
        }
        // (the two-side input is wired to the same line; a 3" drive holds it with no disc in it)
        let protected = self.drives[drive].protected
            || (self.drives[drive].kind == DriveKind::ThreeInch && !self.has_medium(drive));
        if connected && protected {
            st3 |= st3::WP | st3::TS;
        }
        if self.ready_line(drive) {
            st3 |= st3::RY;
        }
        self.give_result(self.seen_or_now() + SENSE_DRIVE_US, vec![st3]);
    }
}
