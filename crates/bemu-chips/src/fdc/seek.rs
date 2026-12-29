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
        let (at_us, step_us) = (self.now_us, self.step_us);
        if let Some(moves) = self.head_moves.as_mut().filter(|moves| turns && from != to && moves.len() < KEPT) {
            moves.push(HeadMove { at_us, steps: from.abs_diff(to), inwards: to > from, step_us });
        }
    }

    /// `unit` is a drive with a motor and a head, not a Gotek.
    pub(super) fn turns(&self, unit: usize) -> bool {
        self.drives[unit].kind != DriveKind::Gotek && !matches!(self.devices.get(unit), Some(Some(_)))
    }

    /// The motors turn, and one is heard: the drive A's, or the drive B's when it has a disc.
    pub fn motor_heard(&self) -> bool {
        self.motor && (self.turns(0) || (self.turns(1) && self.drives[1].disc.is_some()))
    }

    /// Real hardware steps the head one track at a time and takes a
    /// variable number of milliseconds; we jump straight to the target and
    /// raise the "seek end" interrupt Sense Interrupt Status reports.
    pub(super) fn do_seek_like(&mut self, target_track: u8) {
        let unit = self.unit();
        self.note_head_move(unit, target_track.min(self.last_cylinder(unit)));
        if self.timing {
            let from = self.drives[unit].track;
            let to = target_track.min(self.last_cylinder(unit));
            let steps = u64::from(from.abs_diff(to));
            // The READY line is tied high on a CPC: even without a disc the seek ends normally
            let st0 = st0::SE | unit as u8;
            let done = self.now_us
                + self.drives[unit].kind.seek_us(
                    steps,
                    self.step_us,
                    self.now_us.saturating_sub(self.motor_on_at),
                );
            self.seeks.retain(|seek| seek.1 != unit);
            self.seeks.push((done, unit, to, st0));
            self.seeking |= 1 << unit;
            self.go_to_command_phase();
            return;
        }
        let track = target_track.min(self.last_cylinder(unit));
        self.drives[unit].track = track;
        self.drives[unit].cursor = 0;
        self.tell_device(unit, |device| device.head_moved(track));

        // The READY line is tied high on a CPC: even without a disc the seek ends normally
        let st0 = st0::SE | unit as u8;
        self.pending_interrupt[unit] = Some(st0);
        self.go_to_command_phase();
    }

    pub(super) fn do_sense_interrupt_status(&mut self) {
        match self.pending_interrupt.iter().position(Option::is_some) {
            Some(unit) => {
                let st0 = self.pending_interrupt[unit].take().unwrap_or(0);
                self.seeking &= !(1 << unit);
                self.result = vec![st0, self.drives[unit].track];
            }
            // No interrupt pending: the chip treats this as an invalid
            // command and answers with the single byte ST0 = &80.
            None => self.result = vec![st0::IC_INVALID],
        }
        self.go_to_result_phase();
    }

    pub(super) fn do_sense_drive_status(&mut self) {
        let unit = self.unit();
        let drive = &self.drives[unit];

        // HD, US1, US0 are echoed back from the command's HD/US byte
        let mut st3 = self.command[CMD_UNIT] & 0x07;
        if drive.track == 0 {
            st3 |= st3::T0;
        }
        // the drive's two-side signal
        if drive.kind.is_double_sided() {
            st3 |= st3::TS;
        }
        if self.ready_line(unit) {
            st3 |= st3::RY;
        }

        self.result = vec![st3];
        self.go_to_result_phase();
    }
}
