//! How a Sony Trinitron television of the CPC's years moves its picture with the line syncs that are not
//! one a line. DEDUCED from the diagram of one European set, the KV-2096UB (chassis XE-4), and
//! from the data sheet of the chip that follows its sync, a Philips TDA2579: NOT MEASURED, nobody
//! has filmed one.
//!
//! What the data sheet says of a clean signal, as a CPC's is: the phase detector listens to every
//! pulse, wherever it is (it has a gate, closed by noise only), and gives the same current for as
//! long as the pulse lasts: one way before the middle of the line's own sync, the other way after.
//! The two change places half a line away. Hence, whatever [`GAIN`] is:
//!
//! - one more pulse of 4 usec anywhere pulls as much as the line's own can hold: the picture goes
//!   some 32 ticks aside, to the right for a pulse less than half a line ahead, to the left for one
//!   less than half a line behind, and barely holds there; a pulse of 2 usec, half as far;
//! - two pulses on each side undo each other: Shaker AT F and Madness are straight;
//! - two on the same side win: the picture slides until it is locked on one of them;
//! - without any sync the oscillator keeps its speed, and the picture its place.
//!
//! Other Trinitrons have other chips (a KV-2585AS a Sony CXA1213, a KV-29E1D a Philips TDA9160), whose
//! papers do not say when they listen: they may bend otherwise.

/// The other pulses closer than this to the line sync, in ticks, are part of it.
const SAME_SYNC: i64 = 6 * 16;
/// A line, and the line's own sync (ticks).
const LINE: f32 = 1024.0;
const OWN: f32 = 64.0;
/// The filter between the detector and the oscillator (pin 8): C507 (0.15 uF), and R512 (820 ohms) in
/// series with C508 and C509 (10 and 4.7 uF).
///
/// How much of a change of the pull shows on each line, 1 - exp(-64 usec / (R512 * C507)):
const FOLLOWED: f32 = 0.406;
/// and how much of it the big capacitors store, 64 usec / (R512 * 14.7 uF).
const STORED: f32 = 0.00531;
/// How far the picture goes in a line for each tick of a pulse on one side: 1.35 mA (the two
/// detectors at work on a clean signal, 0.35 and 1 mA) through R512 by the oscillator's speed
/// against the 15625 lines a second (a tick is 1/1024 of the line in both, so it goes away). ESTIMATED: no paper gives that speed. 500 Hz a volt is among those
/// (some 370 to 800) that make a steady loop of these parts, and reach the 800 Hz of
/// the holding range within the volts of that pin. It sets how fast the picture goes, not where.
const GAIN: f32 = 1.35e-3 * 820.0 * 500.0 / 15625.0;

/// A sync that is not the line's: `after` ticks from the line sync before it and `before` the one that
/// comes, `width` ticks long.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Other {
    pub after: i64,
    pub before: i64,
    pub width: i32,
}

/// The same place in the line, within half a line of the detector's reference.
fn within_a_line(at: f32) -> f32 {
    (at + LINE / 2.0).rem_euclid(LINE) - LINE / 2.0
}

/// The ticks of a pulse before the reference, less those after it.
fn pull(start: f32, width: f32) -> f32 {
    within_a_line(start).abs() - within_a_line(start + width).abs()
}

/// Where the picture is, `+` to the right.
#[derive(Clone, Copy, Debug, Default)]
pub(super) struct Bend {
    /// Ticks from its place, within half a line.
    place: f32,
    /// What the detector gives as it comes out of the filter, and what is stored of it (ticks a line).
    pulled: f32,
    stored: f32,
}

impl Bend {
    /// A line with its own sync and `others`: how far (ticks) from its place it is drawn.
    pub(super) fn line(&mut self, others: impl Iterator<Item = Other>) -> i32 {
        let shown = self.place.round() as i32;
        let start = self.place - OWN / 2.0;
        let others: f32 = others
            .filter(|other| other.after > SAME_SYNC && other.before > SAME_SYNC)
            .map(|other| pull(start + other.after as f32, other.width as f32))
            .sum();
        let now = GAIN * (pull(start, OWN) + others);
        self.pulled += FOLLOWED * (now - self.pulled);
        self.stored += STORED * now;
        self.place = within_a_line(self.place + self.pulled + self.stored);
        shown
    }
}

#[cfg(test)]
mod test {
    use super::*;

    /// 88 lines with pulses so many usec ahead of the line's own, then 60 ordinary ones.
    fn bent(ahead: &[i64], width: i32) -> Vec<i32> {
        let mut bend = Bend::default();
        (0..148)
            .map(|line| {
                let others = ahead.iter().filter(|_| line < 88).map(|ahead| Other {
                    after: LINE as i64 - ahead * 16,
                    before: ahead * 16,
                    width,
                });
                bend.line(others)
            })
            .collect()
    }

    /// The voltages of the filter worked out every quarter of a microsecond, with the values of the parts
    /// (the same circuit, not a real set): the picture on lines 8, 16, 40 and 87, then 20 lines after.
    #[test]
    fn a_line_at_once_is_as_the_circuit_step_by_step() {
        for (ahead, width, circuit) in [
            (&[24][..], 64, [14.8, 24.2, 32.9, 39.9, 8.7]),
            (&[40], 64, [-13.4, -23.6, -32.7, -39.8, -9.2]),
            (&[16], 32, [7.5, 12.1, 16.0, 17.8, 3.6]),
        ] {
            let bent = bent(ahead, width);
            for (line, circuit) in [8, 16, 40, 87, 108].into_iter().zip(circuit) {
                assert!(
                    (bent[line] as f32 - circuit).abs() <= 2.5,
                    "{ahead:?}, line {line}: {} for {circuit}",
                    bent[line]
                );
            }
        }
    }

    /// Shaker AT F and Madness.
    #[test]
    fn pulses_on_each_side_undo_each_other() {
        for (ahead, width) in [(&[35, 24][..], 64), (&[44, 12], 48)] {
            assert!(bent(ahead, width).iter().all(|at| at.abs() <= 3));
        }
    }

    #[test]
    fn two_pulses_ahead_take_the_picture() {
        let bent = bent(&[24, 16], 64);
        assert!(bent[87] > 100, "{bent:?}");
    }
}
