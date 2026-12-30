//! How an Amstrad CM14 moves its picture with the line syncs that are not one a line: measured on the
//! captures of a real one, on a 6128+, showing the pictures of MONSYNC and of MULTISYNC
//! (`validation/hardware_tests`, which has the measures and the tools that made them).
//!
//! One law gives them all, that of the phase comparator of its LA7800. Every sync pulse pulls the picture by
//! some 6 ticks a line, whatever its distance: to the left when it comes in the first 29 usec of the
//! line as the monitor draws it, to the right after. So each pulls the start of the drawn line to
//! itself, and their pulls add up, through a slow filter. Alone, the line oscillator runs a little
//! fast: the picture slides to the right (where a CTM 644's slides to the left, see
//! `MonitorOf::discriminate`). Hence:
//!
//! - with the line's own pulse only, the picture is in its place, or on its way back there;
//! - a second one less than 29 usec after it holds the picture some 20 ticks to the left, where the
//!   line's own pulls back as much; a later one lets the picture slide to the right;
//! - two of them there win over the line's own: the picture goes to the closest one ahead, and is
//!   locked on it (Shaker AT F, 24 characters to the right).
//!
//! The pulses measured are of 4 usec, on 88 lines at most, and up to 64 lines had none. NOT MEASURED:
//! the shorter pulses (their pull shrinks as on the CTM), and what comes after those lines (the same
//! law goes on). Two syncs 5 usec apart are one (Shaker D1, seen not to bend).

/// The other pulses closer than this to the line sync, in ticks, are part of it.
const SAME_SYNC: i64 = 6 * 16;
/// A line (ticks).
const LINE: f32 = 1024.0;
/// Where the start of a pulse is pulled to, from the start of the line's own on a picture in its place.
const CENTRE: f32 = -2.51;
/// From there, where the side the pulses pull to changes.
const FLIP: f32 = 471.8;
/// How far from both a pulse has its full pull.
const FULL_FROM: f32 = 20.02;
/// The full pull (ticks a line), by how far from [`CENTRE`] the pulse is.
const PULL: [(f32, f32); 8] = [
    (-544.0, 6.39),
    (-384.0, 6.39),
    (-208.0, 5.82),
    (-100.0, 6.42),
    (0.0, 6.04),
    (112.0, 6.46),
    (300.0, 6.77),
    (460.0, 5.85),
];
/// How fast the picture would slide to the right in the end, never held (ticks a line). It starts at
/// some 0.75: what the line's own sync had stored against it leaks slowly.
const FREE_RUN: f32 = 5.937;
/// The filter, from the comparator's output (pin 1 of the LA7800) to the oscillator (pin 2). Not
/// fitted: worked out from the CM14's diagram (Plus service manual). The captures are drawn as well
/// with it as with three numbers chosen for them. On the output are C413 (0.01 uF), R418 (8.2K) in
/// series with C414 (1 uF), and R417 (56K), which goes to the oscillator.
///
/// How much of a change of the pull shows on each line, 1 - exp(-64 usec / (C413 * (R418 // R417))):
const FOLLOWED: f32 = 0.591;
/// how much of it C414 stores, 64 usec / (C414 * R418) by R417's share of both resistors:
const STORED: f32 = 0.0068;
/// and how much of that leaks through both, 64 usec / (C414 * (R418 + R417)).
const LEAK: f32 = 0.000997;
/// A pulse's pull, against a 4 usec one's: the CTM's law, nothing at 9 ticks and in proportion.
const DEAD_WIDTH: i32 = 9;
const FULL_WIDTH: i32 = 64;

/// A sync that is not the line's, `width` ticks long: it starts `after` ticks from the line sync
/// before it and `before` the one that comes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Other {
    pub after: i64,
    pub before: i64,
    pub width: i32,
}

impl Other {
    /// Its pull against a 4 usec pulse's. (Inside the sync complex it is part of the line's.)
    fn strength(&self) -> f32 {
        if self.after <= SAME_SYNC || self.before <= SAME_SYNC {
            return 0.0;
        }
        (self.width.min(FULL_WIDTH) - DEAD_WIDTH).max(0) as f32 / (FULL_WIDTH - DEAD_WIDTH) as f32
    }
}

/// The same place in the line, within half a line of its start.
fn within_a_line(at: f32) -> f32 {
    if at >= LINE / 2.0 {
        at - LINE
    } else if at < -LINE / 2.0 {
        at + LINE
    } else {
        at
    }
}

/// How a pulse that starts so many ticks after the start of the line drawn pulls the picture (ticks a
/// line, `+` to the right).
fn pull(after: f32) -> f32 {
    let from = within_a_line(after - CENTRE);
    // (how much of it is past a place: it does not go from one side to the other at once)
    let past = |place: f32| ((from - place + FULL_FROM) / (2.0 * FULL_FROM)).clamp(0.0, 1.0);
    let side = 2.0 * (past(0.0) - past(FLIP)) - 1.0;
    let full =
        PULL.windows(2)
            .find(|pair| from < pair[1].0)
            .map_or(PULL[PULL.len() - 1].1, |pair| {
                let ((x0, y0), (x1, y1)) = (pair[0], pair[1]);
                y0 + (y1 - y0) * (from - x0) / (x1 - x0)
            });
    -side * full
}

/// Where the picture is, `+` to the right.
#[derive(Clone, Copy, Debug)]
pub(super) struct Bend {
    /// Ticks from its place, within half a line: further it is the line before's, or the next one's.
    place: f32,
    /// The pull as it comes out of the filter, and what it stored (ticks a line).
    pulled: f32,
    stored: f32,
    /// The two places before: the picture follows a line and a half late.
    before: [f32; 2],
}

/// A picture that has always been in its place: there the line's own sync holds it against the free run.
impl Default for Bend {
    fn default() -> Self {
        let pulled = -FREE_RUN / (1.0 + STORED / LEAK);
        Self {
            place: 0.0,
            pulled,
            stored: pulled * STORED / LEAK,
            before: [0.0; 2],
        }
    }
}

impl Bend {
    /// A line with its `own` sync or without, and with `others`: how far (ticks) from its place the
    /// next one is drawn.
    pub(super) fn line(&mut self, own: bool, others: impl Iterator<Item = Other>) -> i32 {
        let own = if own { pull(self.place) } else { 0.0 };
        let others: f32 = others
            .map(|other| (other.strength(), other.after as f32))
            .filter(|&(strength, _)| strength > 0.0)
            .map(|(strength, after)| strength * pull(within_a_line(self.place + after)))
            .sum();
        let now = own + others;
        self.stored += STORED * now - LEAK * self.stored;
        self.pulled += FOLLOWED * (now - self.pulled);
        self.place = within_a_line(self.place + self.pulled + self.stored + FREE_RUN);
        let [last, this] = self.before;
        self.before = [this, self.place];
        // (halfway from one to the other, by the shortest way)
        within_a_line(last + within_a_line(this - last) / 2.0).round() as i32
    }
}

#[cfg(test)]
mod test {
    use super::*;

    /// A pulse of 4 usec, so many usec after the line sync.
    fn other(after: i64) -> Other {
        Other {
            after: after * 16,
            before: (64 - after) * 16,
            width: 64,
        }
    }

    /// `lines` lines with `others`, and their own sync or not, then `more` ordinary ones: the
    /// picture on each.
    fn bent(own: bool, others: &[Other], lines: usize, more: usize) -> Vec<i32> {
        let mut bend = Bend::default();
        (0..lines + more)
            .map(|l| {
                let special = l < lines;
                let others = if special { others } else { &[] };
                bend.line(own || !special, others.iter().copied())
            })
            .collect()
    }

    /// The real CM14's pictures, after 16, 32 and 62 lines, and back in their place 24 lines after
    /// the end.
    #[test]
    fn the_picture_bends_as_the_real_one() {
        for (own, others, photo) in [
            (true, vec![other(19)], [-22.7, -22., -21.5]),
            (true, vec![other(29)], [-19.7, -19.2, -18.8]),
            (true, vec![other(30)], [21.1, 37.6, 73.]),
            (true, vec![other(40)], [27.6, 43.5, 74.4]),
            (true, vec![other(51)], [26.7, 40., 65.]),
            (true, vec![other(57)], [31.7, 49.5, 81.]),
            (
                true,
                (1..8).map(|n| other(n * 8)).collect(),
                [18.5, 25., 38.],
            ),
            (false, vec![], [12.1, 26.8, 56.5]),
        ] {
            let bent = bent(own, &others, 64, 64);
            for (line, photo) in [16, 32, 62].into_iter().zip(photo) {
                let here = f64::from(bent[line]);
                assert!(
                    (here - photo).abs() <= 5.,
                    "{others:?}, line {line}: {here} for {photo}"
                );
            }
            assert!(
                bent[64 + 24..].iter().all(|at| at.abs() <= 3),
                "{others:?}: {bent:?}"
            );
        }
    }

    /// Shaker AT F, three syncs a line: the picture leaves its own for the second of the others, 24
    /// usec ahead of it, stays there, and comes back. (It slides by 10 ticks a line: this is two
    /// lines. `tests/monsync.rs` is closer, with the real lines.)
    #[test]
    fn two_pulses_ahead_take_the_picture() {
        let bent = bent(true, &[other(29), other(40)], 88, 100);
        for (line, photo) in [
            (23, 138),
            (39, 258),
            (47, 320),
            (103, 328),
            (119, 243),
            (135, 148),
        ] {
            assert!(
                (bent[line] - photo).abs() <= 20,
                "line {line}: {} for {photo}",
                bent[line]
            );
        }
        assert!(
            bent[70..88].iter().all(|at| (386..=396).contains(at)),
            "{bent:?}"
        );
        // (the filter still has something of such a long way: it goes slowly)
        assert!(bent[180..].iter().all(|at| at.abs() <= 7), "{bent:?}");
    }

    /// An ordinary picture does not move, nor one with two syncs of 2 usec, 5 usec apart (Shaker D1).
    #[test]
    fn a_picture_in_its_place_stays_there() {
        let near = Other {
            after: 80,
            before: 944,
            width: 32,
        };
        for others in [&[][..], &[near]] {
            assert!(bent(true, others, 5000, 0).iter().all(|&at| at == 0));
        }
    }
}
