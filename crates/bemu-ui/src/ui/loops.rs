//! The loops of a run of instructions, folded: a wait loop of 4 instructions run 4096 times is
//! a pass and "again × 4095", not 16384 rows.

/// A loop found: its first pass starts at `start`, its body is `period` instructions, run
/// `passes` times in a row (the whole: `start .. start + period * passes`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Loop {
    pub start: usize,
    pub period: usize,
    pub passes: usize,
}

/// The longest body looked for.
pub const LONGEST_BODY: usize = 16;
/// The fewest passes folded.
const FEWEST_PASSES: usize = 3;

/// The loops of `pcs` (the addresses of the instructions run, in order): at each place, the body
/// covering the most instructions (the shortest when equal), none overlapping.
pub fn find(pcs: &[u16]) -> Vec<Loop> {
    let mut loops = Vec::new();
    let mut at = 0;
    while at < pcs.len() {
        let best = (1..=LONGEST_BODY)
            .filter(|&period| at + period * FEWEST_PASSES <= pcs.len())
            .map(|period| {
                // how far the body repeats, in whole passes
                let same = (at + period..pcs.len()).take_while(|&i| pcs[i] == pcs[i - period]).count();
                (period, (same + period) / period)
            })
            .filter(|&(_, passes)| passes >= FEWEST_PASSES)
            .max_by_key(|&(period, passes)| (period * passes, std::cmp::Reverse(period)));
        match best {
            Some((period, passes)) => {
                loops.push(Loop { start: at, period, passes });
                at += period * passes;
            }
            None => at += 1,
        }
    }
    loops
}

#[cfg(test)]
mod test {
    use super::*;

    /// A wait loop between two straight runs; a loop of one instruction (a DJNZ to itself).
    #[test]
    fn a_wait_loop_is_one_pass_and_a_count() {
        let mut pcs = vec![0x8000, 0x8001, 0x8004];
        for _ in 0..100 {
            pcs.extend([0x8007, 0x8008, 0x8009, 0x800a]);
        }
        pcs.extend([0x800c, 0x800d]);
        pcs.extend([0x9000; 10]);
        pcs.push(0x9002);
        assert_eq!(
            find(&pcs),
            [Loop { start: 3, period: 4, passes: 100 }, Loop { start: 405, period: 1, passes: 10 }]
        );
        // twice is no loop
        assert!(find(&[1, 2, 1, 2, 3]).is_empty());
    }

    /// A body that ends half-way (the loop's exit) leaves the half pass out.
    #[test]
    fn a_pass_cut_short_is_left_out() {
        let mut pcs = Vec::new();
        for _ in 0..5 {
            pcs.extend([10, 11, 12]);
        }
        pcs.extend([10, 11, 20]);
        assert_eq!(find(&pcs), [Loop { start: 0, period: 3, passes: 5 }]);
    }
}
