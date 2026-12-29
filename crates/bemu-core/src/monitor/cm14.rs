//! How an Amstrad CM14 moves its picture with the line syncs that are not one a line: measured on the
//! captures of a real one, on a 6128+, showing the ten pictures of MONSYNC
//! (`validation/hardware_tests/monsync`, which has the measures and the tool that made them).
//!
//! It is not the CTM 644's way (see `MonitorOf::discriminate`). Left alone, its line oscillator runs a
//! little fast: the picture slides to the right, where the CTM's slides to the left. A second sync
//! up to 29 usec after the line's holds the picture some 20 ticks to the left, and it does not creep
//! on. One from 30 usec after on, which is one ahead of the next line's sync, pulls it to the right
//! and leaves it to slide there. Two short syncs 5 usec apart do not bend it (Shaker D1).
//!
//! The pulses measured are of 4 usec, on 64 lines at most, 7, 19, 29 and 30 usec after the line sync
//! and 13 and 7 before it. NOT MEASURED, and taken from there: the places in between (a straight line
//! from one to the next), the shorter pulses (their pull shrinks as on the CTM), several other pulses
//! a line (see [`Syncs::of`]), and more than 64 lines (the picture slides no further).

use super::interpolate;

/// 1/256 tick: what positions and rates are counted in.
const ONE: i32 = 256;
/// The other pulses closer than this to the line sync, in ticks, are part of it.
const SAME_SYNC: i64 = 6 * 16;
/// Two pulses are as close to the line syncs within this (ticks).
const AS_CLOSE: i64 = 16;
/// The slide without any sync: how much on its first line (1/256 tick), and how much more on each
/// line than on the one before (1/4096 tick).
const SILENT: (i32, i32) = (166, 35);
/// How long the picture was seen to slide.
const SLIDE_LINES: i32 = 64;
/// With one sync a line the picture goes back half of what is left each line, this much at most.
const BACK: i32 = 6 * ONE;

/// Where a second sync takes the picture, by how far after the line sync it starts (ticks): there it
/// is held (1/256 tick), and how fast it goes there at most, in 1/256 tick a line.
const HELD: [(i64, i64); 4] = [
    (6 * 16, -22 * 256),
    (19 * 16, -22 * 256),
    (29 * 16, -19 * 256),
    (30 * 16 - 1, -19 * 256),
];
const HELD_REACH: [(i64, i64); 4] = [
    (6 * 16, 1664),
    (19 * 16, 1664),
    (29 * 16, 512),
    (30 * 16 - 1, 512),
];
/// From 30 usec after it is the next line sync it is ahead of, by so many ticks (34 usec then): the
/// step it makes, how fast at most, and the slide it leaves, as [`SILENT`].
const AHEAD: i64 = 30 * 16;
const STEP: [(i64, i64); 4] = [
    (6 * 16, 15 * 256),
    (7 * 16, 15 * 256),
    (13 * 16, 16 * 256),
    (34 * 16, 11 * 256),
];
const STEP_REACH: [(i64, i64); 4] = [
    (6 * 16, 1664),
    (7 * 16, 1664),
    (13 * 16, 1664),
    (34 * 16, 307),
];
const SLIDE: [(i64, i64); 4] = [(6 * 16, 243), (7 * 16, 243), (13 * 16, 154), (34 * 16, 113)];
const SLIDE_MORE: [(i64, i64); 4] = [(6 * 16, 16), (7 * 16, 16), (13 * 16, 24), (34 * 16, 82)];
/// A pulse's pull, against a 4 usec one's: the CTM's law, nothing at 9 ticks and in proportion.
const DEAD_WIDTH: i32 = 9;
const FULL_WIDTH: i32 = 64;

/// What the syncs of a line do.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Syncs {
    /// The line's own, alone or with another inside its sync complex.
    One,
    /// Another one too.
    Two(Other),
    /// None at all.
    None,
}

/// A sync that is not the line's, `width` ticks long: it starts `after` ticks from the line sync
/// before it and `before` the one that comes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Other {
    pub after: i64,
    pub before: i64,
    pub width: i32,
}

impl Syncs {
    /// The line's own sync and the `others`. Of several, the closest to a line sync counts, and two as
    /// close, one on each side, undo each other: eight syncs a line, as far from one another, leave
    /// the picture straight. That is seen on the photos of Shaker D4, on another CPC+'s monitor than the
    /// CM14 measured; those of AT F (three syncs, the closest ahead of the line's) slide to the right.
    pub(super) fn of(others: impl Iterator<Item = Other> + Clone) -> Self {
        // (inside the sync complex: part of the line's)
        let others = others.filter(|other| other.after > SAME_SYNC && other.before > SAME_SYNC);
        let after = others.clone().map(|other| other.after).min();
        let before = others.clone().map(|other| other.before).min();
        let Some((after, before)) = after.zip(before) else {
            return Self::One;
        };
        if others.clone().count() > 1 && (after - before).abs() <= AS_CLOSE {
            return Self::One;
        }
        others
            .min_by_key(|other| other.after.min(other.before))
            .map_or(Self::One, Self::Two)
    }
}

/// Where the picture is, `+` to the right.
#[derive(Clone, Copy, Debug, Default)]
pub(super) struct Bend {
    /// The step of a second sync, or what is left of a bend that is over; and the slide. 1/256 tick.
    pull: i32,
    slide: i32,
    /// Lines the slide has lasted.
    lines: i32,
    /// Where the next line is drawn (ticks): the picture follows a line late.
    next: i32,
}

impl Bend {
    /// A line with those `syncs`: how far (ticks) from its place the next one is drawn.
    pub(super) fn line(&mut self, syncs: Syncs) -> i32 {
        // (the slide's first line and what the others add, where the step goes, how fast at most)
        let ((rate, more), target, reach) = match syncs {
            Syncs::Two(Other {
                after,
                before,
                width,
            }) => {
                let width = (width.min(FULL_WIDTH) - DEAD_WIDTH).max(0);
                let pulled = |table: &[(i64, i64)], at| {
                    interpolate(table, at) as i32 * width / (FULL_WIDTH - DEAD_WIDTH)
                };
                if after < AHEAD {
                    (
                        (0, 0),
                        pulled(&HELD, after),
                        interpolate(&HELD_REACH, after) as i32,
                    )
                } else {
                    let slide = (pulled(&SLIDE, before), pulled(&SLIDE_MORE, before));
                    (
                        slide,
                        pulled(&STEP, before),
                        interpolate(&STEP_REACH, before) as i32,
                    )
                }
            }
            Syncs::None => (SILENT, self.pull, 0),
            _ => ((0, 0), 0, BACK),
        };
        if rate == 0 {
            // (held, or going back: from wherever it had slid to)
            self.pull += std::mem::take(&mut self.slide);
            self.lines = 0;
        } else if self.lines < SLIDE_LINES {
            self.slide += rate + more * self.lines / 16;
            self.lines += 1;
        }
        self.pull += ((target - self.pull) / 2).clamp(-reach, reach);
        std::mem::replace(
            &mut self.next,
            (self.pull + self.slide + ONE / 2).div_euclid(ONE),
        )
    }
}

#[cfg(test)]
mod test {
    use super::*;

    /// A pulse of 4 usec, so many usec from the line syncs.
    fn other(after: i64, before: i64) -> Other {
        Other {
            after: after * 16,
            before: before * 16,
            width: 64,
        }
    }

    /// `lines` lines of `syncs`, then lines with one sync: the picture on each.
    fn bent(syncs: Syncs, lines: usize) -> Vec<i32> {
        let mut bend = Bend::default();
        (0..lines + 24)
            .map(|l| bend.line(if l < lines { syncs } else { Syncs::One }))
            .collect()
    }

    /// The real CM14's pictures: after 8, 16, 32 and 62 lines (within 3 ticks), and back in its place
    /// 20 lines after the end.
    #[test]
    fn the_picture_bends_as_the_real_one() {
        let two = |after: i64, before: i64| Syncs::Two(other(after, before));
        for (syncs, photo) in [
            (two(7, 57), [-24., -24.5, -24., -25.]),
            (two(19, 45), [-23., -22.7, -22., -21.5]),
            (two(29, 35), [-15., -19.7, -19.2, -18.8]),
            (two(30, 34), [15.3, 21.1, 37.6, 73.]),
            (two(51, 13), [21.6, 26.7, 40., 65.]),
            (two(57, 7), [23.6, 31.7, 49.5, 81.]),
            (Syncs::None, [6., 12.1, 26.8, 56.5]),
        ] {
            let bent = bent(syncs, 64);
            for (line, photo) in [8, 16, 32, 62].into_iter().zip(photo) {
                let here = f64::from(bent[line]);
                assert!(
                    (here - photo).abs() <= 3.,
                    "{syncs:?}, line {line}: {here} for {photo}"
                );
            }
            assert_eq!(bent[64 + 20], 0, "{syncs:?}");
        }
    }

    /// Shaker D1: two syncs of 2 usec, 5 usec apart, on every line.
    #[test]
    fn a_pair_of_short_syncs_does_nothing() {
        let near = Other {
            after: 80,
            before: 944,
            width: 32,
        };
        let bent = bent(Syncs::of([near].into_iter()), 312);
        assert!(bent.iter().all(|&at| at == 0));
    }

    /// Shaker D4: eight syncs a line, 8 usec apart; and AT F: the closest of two is ahead.
    #[test]
    fn of_several_syncs_the_closest_counts() {
        let train = (1..8).map(|n| other(n * 8, 64 - n * 8));
        assert_eq!(Syncs::of(train), Syncs::One);
        let (first, second) = (other(29, 35), other(40, 24));
        assert_eq!(Syncs::of([first, second].into_iter()), Syncs::Two(second));
        assert_eq!(Syncs::of([first].into_iter()), Syncs::Two(first));
        // (alone in the middle: nothing undoes it)
        assert_eq!(
            Syncs::of([other(32, 32)].into_iter()),
            Syncs::Two(other(32, 32))
        );
    }
}
