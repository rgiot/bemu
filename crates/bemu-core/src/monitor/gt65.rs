//! How an Amstrad GT65 moves its picture with the line syncs that are not one a line: the law of its
//! diagram, its numbers measured on the captures of a real one, on a 6128 with a CRTC 0, showing three
//! pictures of FARSYNC (`validation/hardware_tests/farsync`, which has the measures).
//!
//! It has no LA7800. Two diodes (D702 and D703) look at a sawtooth at each sync pulse, and that
//! sawtooth is the monitor's own flyback, integrated (R714 and C716). So a pulse pulls the picture by
//! the height of the sawtooth where it comes:
//!
//! - long before the line's own sync, to the right, and the more the closer;
//! - in the middle of the line, not at all, and past it to the left;
//! - so two pulses on each side of the middle undo each other.
//!
//! That is why some screens that bend on a CTM 644, whose pulses pull as much from everywhere, stand
//! nearly straight on a GT65 (Shaker AT F), and why others bend more on the GT65 (a pulse 16 usec
//! ahead: 33 ticks after 88 lines, where the CTM has 21).
//!
//! Without any sync the picture stays where it is (S&KOH's part 1, 285 lines without one).
//!
//! MEASURED: pulses of 4 usec, 16, 24 and 35 usec ahead; of 3 usec, 12 and 44 ahead together
//! (Madness). DEDUCED from the diagram: the other places and widths.

/// The other pulses closer than this to the line sync, in ticks, are part of it.
const SAME_SYNC: i64 = 6 * 16;
/// A line (ticks).
const LINE: i64 = 1024;
/// How far ahead of the line sync (ticks) the sawtooth is at its middle: half a line, to a microsecond.
const MIDDLE: f32 = 33.0 * 16.0;
/// The height of the sawtooth, by tick from there.
const SLOPE: f32 = SAW / 16.0;
const SAW: f32 = 0.337;
/// The flyback itself, where the line's own sync comes: how steep, and the ticks over which it is.
const FLYBACK: f32 = 0.499;
const FLYBACK_TICKS: f32 = 45.6;
/// C714, through which the pulses come, gives less for a pulse that follows another closely
/// (usec to fill it again), and for a short one (0.0068 uF and R711, 680 ohms).
const REFILL: f32 = 80.0 * 16.0;
const EMPTIES: f32 = 4.6 * 16.0;
/// The kick of one pulse a line more, or less, on the line where that changes.
const KICK: f32 = 6.53;
/// The filter to the oscillator (R716 to R718, C718, C719 and C721), line by line.
const FOLLOWED: f32 = 0.2224;
const THROUGH: f32 = 0.694;
const STORED: f32 = -0.0937;
const LEAK: f32 = 0.2224;

/// A sync that is not the line's: `after` ticks from the line sync before it, `width` ticks long.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Other {
    pub after: i64,
    pub width: i32,
}

/// What a pulse gives, against one of 4 usec a line after the last.
fn strength(since: i64, width: i32) -> f32 {
    let filled = |ticks: f32| 1.0 - (-ticks / REFILL).exp();
    let given = |ticks: f32| 1.0 - (-ticks / EMPTIES).exp();
    filled(since as f32) / filled(LINE as f32) * given(width.clamp(0, 64) as f32) / given(64.0)
}

/// Where the picture is, `+` to the right.
#[derive(Clone, Copy, Debug, Default)]
pub(super) struct Bend {
    /// Ticks from its place.
    place: f32,
    /// What the diodes give, as it comes out of the filter, and what is stored of it.
    pulled: f32,
    stored: f32,
    /// The other pulses of the last line, by their strength.
    others: f32,
}

impl Bend {
    /// The other pulses still have the picture away from its place.
    pub(super) fn is_away(&self) -> bool {
        self.place.abs() >= 1.0
    }

    /// A line of `length` ticks from its last sync to its own, with `others` between the two: how
    /// far (ticks) from its place it is drawn. `middle`: where the middle of its own sync would have it
    /// (a narrower sync, to the right).
    pub(super) fn line(
        &mut self,
        length: i64,
        middle: i32,
        others: impl Iterator<Item = Other>,
    ) -> i32 {
        let shown = self.place.round() as i32;
        let (mut last, mut count, mut pull) = (0, 0.0, 0.0);
        for other in others {
            // (how far ahead in the line the monitor draws: the sawtooth starts again at each)
            let ahead = (length - other.after).rem_euclid(LINE);
            if ahead <= SAME_SYNC || LINE - ahead <= SAME_SYNC {
                continue;
            }
            let given = strength(other.after - last, other.width);
            pull += given * SLOPE * (MIDDLE - ahead as f32);
            count += strength(LINE, other.width);
            last = other.after;
        }
        let away = self.place - middle as f32;
        let held = strength(length - last, 64) * FLYBACK * away
            / (1.0 + (away / FLYBACK_TICKS).powi(2)).sqrt();
        let now = pull - held + KICK * (count - self.others);
        self.others = count;
        self.pulled += FOLLOWED * (now - self.pulled);
        self.stored += STORED * self.pulled - LEAK * self.stored;
        self.place = (self.place + THROUGH * self.pulled + self.stored).clamp(-512.0, 512.0);
        shown
    }
}
