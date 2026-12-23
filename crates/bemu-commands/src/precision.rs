//! What a machine at the auto precision gives up on a host that does not keep up, and when it
//! takes it back.
//!
//! At the auto precision the machine gives what the Gate Array's ticks give. A host too slow
//! for that gives up, in this order: the detail of the picture (the machine runs at the
//! precision of a NOP: the same program, the same sound), then what it gave up before there
//! was a precision (the CRT's rendering on a phone, then the picture of some frames). It
//! takes them back the other way round.
//!
//! The host tells [`AutoPrecision`], frame by frame, how long the emulation took and whether
//! it is behind real time, by its own measure (the sound queued for the device, the time of
//! its loop). Plain figures in, a decision out: no clock here, so that it is tested as it is.

use bemu_core::motherboard::{Fallback, Motherboard, Precision};

/// A CPC frame, in milliseconds (50.08 Hz).
const FRAME_MS: f64 = 19.968;

/// Frames behind in a row before the detail is given up: half a second, not one late frame.
const FALL_AFTER: u32 = 25;

/// Frames keeping up in a row before the detail is taken back: 5 s to start with.
const RETURN_AFTER: u32 = 250;

/// The wait doubles each time the detail is given up again soon after it came back (the host
/// did not afford it after all, and each try is a moment behind real time): up to a minute.
const LONGEST_WAIT: u32 = 3000;

/// "Soon after": within 10 s.
const SOON: u32 = 500;

/// With the detail for 30 s in a row, the wait is short again.
const SETTLED: u32 = 1500;

/// The share of a frame's time the emulation with the detail may be expected to take for the
/// detail to come back (the rest is the host's: the picture to draw, the sound).
const AFFORDABLE: f64 = 0.8;

/// What a frame with the detail costs for one without, before it was measured on this host and
/// this program, and the bounds a measure is kept in (a program that changed between the two
/// measures gives any figure).
const DETAIL_COST: f64 = 1.3;
const DETAIL_COST_BOUNDS: (f64, f64) = (1.05, 2.5);

/// Frames without the detail before their cost is compared with the cost of those with: 1 s.
const COMPARED_AFTER: u32 = 50;

/// Whether a machine at the auto precision keeps the detail of its picture, as the frames of its
/// host say (see the module).
#[derive(Debug, Clone)]
pub struct AutoPrecision {
    too_slow: bool,
    /// Frames behind in a row (with the detail), keeping up in a row (without).
    behind: u32,
    keeping_up: u32,
    /// Frames keeping up asked for before the detail comes back.
    wait: u32,
    /// Frames in a row with the detail, without it.
    detailed: u32,
    coarse: u32,
    /// Whether the detail came back once (a fall soon after is then a try that failed).
    came_back: bool,
    /// The emulation's time for a frame, smoothed: with the detail, without it (0: none yet).
    detailed_ms: f64,
    coarse_ms: f64,
    /// What a frame with the detail costs for one without.
    detail_cost: f64,
}

impl Default for AutoPrecision {
    fn default() -> Self {
        Self {
            too_slow: false,
            behind: 0,
            keeping_up: 0,
            wait: RETURN_AFTER,
            detailed: 0,
            coarse: 0,
            came_back: false,
            detailed_ms: 0.0,
            coarse_ms: 0.0,
            detail_cost: DETAIL_COST,
        }
    }
}

/// `average` moved a tenth of the way to `value` (`value` itself the first time).
fn smoothed(average: f64, value: f64) -> f64 {
    if average == 0.0 { value } else { average + (value - average) * 0.1 }
}

impl AutoPrecision {
    /// Whether the host is too slow for the detail, for now.
    pub fn too_slow(&self) -> bool {
        self.too_slow
    }

    /// A frame ran at the real speed: the emulation took `emulation_ms` of the host's time, and
    /// the host is `behind` real time or not. True while the detail is given up.
    pub fn frame(&mut self, emulation_ms: f64, behind: bool) -> bool {
        if self.too_slow {
            self.coarse = self.coarse.saturating_add(1);
            self.coarse_ms = smoothed(self.coarse_ms, emulation_ms);
            if self.coarse == COMPARED_AFTER && self.detailed_ms > 0.0 && self.coarse_ms > 0.0 {
                let (least, most) = DETAIL_COST_BOUNDS;
                self.detail_cost = (self.detailed_ms / self.coarse_ms).clamp(least, most);
            }
            self.keeping_up = if behind { 0 } else { self.keeping_up + 1 };
            // (an estimate, not a try: a try that fails is a moment behind real time)
            let affordable = self.coarse_ms * self.detail_cost < AFFORDABLE * FRAME_MS;
            if self.keeping_up >= self.wait && self.coarse >= COMPARED_AFTER && affordable {
                self.too_slow = false;
                self.came_back = true;
                self.detailed = 0;
                self.detailed_ms = 0.0;
                self.behind = 0;
            }
        } else {
            self.detailed = self.detailed.saturating_add(1);
            self.detailed_ms = smoothed(self.detailed_ms, emulation_ms);
            if self.detailed >= SETTLED {
                self.wait = RETURN_AFTER;
            }
            self.behind = if behind { self.behind + 1 } else { 0 };
            if self.behind >= FALL_AFTER {
                if self.came_back && self.detailed < SOON {
                    self.wait = (self.wait * 2).min(LONGEST_WAIT);
                }
                self.too_slow = true;
                self.coarse = 0;
                self.coarse_ms = 0.0;
                self.keeping_up = 0;
            }
        }
        self.too_slow
    }

    /// Start again: the machine or what is asked of the host changed (another speed, a pause).
    pub fn reset(&mut self) {
        *self = Self::default();
    }

    /// What the machine is told ([`Motherboard::set_fallback`]): `accelerated` when the host runs
    /// it faster than a CPC (the detail is given up whatever the host can do: nobody reads a
    /// picture at 400 %).
    pub fn fallback(&self, accelerated: bool) -> Fallback {
        if accelerated {
            Fallback::Accelerated
        } else if self.too_slow {
            Fallback::TooSlow
        } else {
            Fallback::None
        }
    }

    /// Whether a host behind real time may give up more than the detail (the CRT's rendering,
    /// the picture of some frames): at once at a precision chosen by hand, and at the auto
    /// precision once the detail is given up.
    pub fn may_give_up_more(&self, motherboard: &Motherboard) -> bool {
        motherboard.precision() != Precision::Auto || self.too_slow
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// `frames` frames of `ms` each, behind or not: whether the detail is given up after them.
    fn run(auto: &mut AutoPrecision, frames: u32, ms: f64, behind: bool) -> bool {
        (0..frames).fold(auto.too_slow(), |_, _| auto.frame(ms, behind))
    }

    #[test]
    fn a_late_frame_is_not_a_slow_host() {
        let mut auto = AutoPrecision::default();
        for _ in 0..20 {
            assert!(!run(&mut auto, FALL_AFTER - 1, 12.0, true));
            assert!(!run(&mut auto, 1, 12.0, false));
        }
    }

    #[test]
    fn a_host_behind_for_half_a_second_gives_up_the_detail_and_says_so() {
        let mut auto = AutoPrecision::default();
        assert_eq!(auto.fallback(false), Fallback::None);
        assert!(run(&mut auto, FALL_AFTER, 24.0, true));
        assert_eq!(auto.fallback(false), Fallback::TooSlow);
        // (faster than a CPC: the detail is given up whatever the host can do)
        assert_eq!(AutoPrecision::default().fallback(true), Fallback::Accelerated);
    }

    #[test]
    fn the_detail_comes_back_when_the_program_got_lighter() {
        let mut auto = AutoPrecision::default();
        // 24 ms with the detail, 18 without: the host keeps up without it
        assert!(run(&mut auto, FALL_AFTER + 50, 24.0, true));
        assert!(run(&mut auto, 20 * RETURN_AFTER, 18.0, false), "24 ms again with the detail");
        // the program asks for less: 10 ms without the detail, 13.3 expected with it
        run(&mut auto, 100, 10.0, false);
        assert!(!run(&mut auto, RETURN_AFTER, 10.0, false));
        assert_eq!(auto.fallback(false), Fallback::None);
    }

    #[test]
    fn a_try_that_fails_makes_the_next_wait_longer() {
        let mut auto = AutoPrecision::default();
        // the emulation is cheap, the host is behind for another reason (its drawing): the
        // estimate cannot say so, the tries do
        assert!(run(&mut auto, FALL_AFTER, 8.0, true));
        let mut waits = Vec::new();
        for _ in 0..4 {
            let mut waited = 0;
            while run(&mut auto, 1, 7.0, false) {
                waited += 1;
            }
            waits.push(waited + 1);
            assert!(run(&mut auto, FALL_AFTER, 8.0, true));
        }
        assert_eq!(waits, [RETURN_AFTER, 2 * RETURN_AFTER, 4 * RETURN_AFTER, 8 * RETURN_AFTER]);
        // and a host that then holds the detail for a while is given short waits again
        while run(&mut auto, 1, 7.0, false) {}
        assert!(!run(&mut auto, SETTLED, 8.0, false));
        assert!(run(&mut auto, FALL_AFTER, 8.0, true));
        let mut waited = 1;
        while run(&mut auto, 1, 7.0, false) {
            waited += 1;
        }
        assert_eq!(waited, RETURN_AFTER);
    }

    #[test]
    fn more_is_given_up_only_after_the_detail() {
        use bemu_core::motherboard::MotherboardBuilder;
        let mut machine = MotherboardBuilder::default().build();
        let mut auto = AutoPrecision::default();
        machine.set_precision(Precision::Auto);
        assert!(!auto.may_give_up_more(&machine));
        run(&mut auto, FALL_AFTER, 24.0, true);
        assert!(auto.may_give_up_more(&machine));
        // a precision chosen by hand: the host does as it always did
        machine.set_precision(Precision::Ga);
        assert!(AutoPrecision::default().may_give_up_more(&machine));
    }
}
