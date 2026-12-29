//! CPCs of a link run together in one program, each as far as it does not look at the others.
//!
//! A CPC sees the link where it reads the PPI's port B, nowhere else, and changes it where it
//! writes the printer's. So each runs freely to its next such `IN`, and does that one when no
//! other can still change the link before the microsecond it is read at. What a CPC does to the link
//! is dated (see `bemu_ext_link`): it reads what it would have if all had run a tick each in turn.
//!
//! The order of all this only depends on the machines, not on the computer nor on what is shown:
//! bemus that start from the same machines and are given the same keys have the same machines.

use std::collections::BTreeMap;

use bemu_chips::ga::{RgbLevels, Sync};
use bemu_core::monitor::AnyMonitor;
use bemu_core::motherboard::Motherboard;
use bemu_input::keyboard::NB_LINES;
use image::RgbImage;

use crate::machine::fingerprint;

/// The lines of a CPC's keyboard, its joysticks included.
pub type Keys = [u8; NB_LINES];
/// No key.
pub const NO_KEY: Keys = [0xff; NB_LINES];

/// T-states of a microsecond.
const US: u64 = 4;
/// T-states of a turn, for which each CPC has the same keys: a fiftieth of a second.
pub const TURN: u64 = 20_000 * US;
/// The most a CPC runs ahead of the others in one go: less than the changes of a line that are
/// kept.
const STRETCH: u64 = 1_000 * US;
/// An input instruction is over by then: what it reads was there before.
const INPUT: u64 = 6 * US;
/// The machines are compared once in this many turns.
const COMPARED_EVERY: u64 = 50;

/// Where a CPC is.
struct Seat {
    /// T-states since the session's start.
    at: u64,
    /// The turn it runs.
    turn: u64,
    /// It is about to read the wire.
    reads: bool,
    /// The keys of the turns to come.
    keys: BTreeMap<u64, Keys>,
    /// Those of its turn.
    held: Keys,
}

/// Why the CPCs stopped.
pub enum Stop {
    /// A frame of this bemu's CPC.
    Frame(RgbImage),
    /// The keys of that CPC did not come yet.
    Keys(usize),
    /// Every CPC is at the start of the turn asked for.
    Barrier,
}

/// The CPCs of a session: this bemu's (its owner keeps it) and the others'.
pub struct Together {
    seats: Vec<Seat>,
    me: usize,
    /// The others, by their place (`None`: this bemu's).
    others: Vec<Option<Box<Motherboard>>>,
    /// The keys pressed at a turn count that many later.
    delay: u64,
    /// The turn they are to stop before.
    pub barrier: Option<u64>,
    /// The keys pressed here, for the others: the turn they count for.
    pub pressed: Vec<(u64, Keys)>,
    /// The machines compared: the turn, and the fingerprint of each.
    pub sums: BTreeMap<u64, Vec<Option<u64>>>,
}

impl Together {
    /// `others` (`None` at the place `me`), each `ahead` T-states past the others' start.
    pub fn new(
        others: Vec<Option<Box<Motherboard>>>,
        ahead: &[u64],
        me: usize,
        delay: u64,
    ) -> Self {
        let seats = ahead
            .iter()
            .map(|at| Seat {
                at: *at,
                turn: 0,
                reads: false,
                keys: (1..delay).map(|turn| (turn, NO_KEY)).collect(),
                held: NO_KEY,
            })
            .collect();
        let mut together = Self {
            seats,
            me,
            others,
            delay,
            barrier: None,
            pressed: Vec::new(),
            sums: BTreeMap::new(),
        };
        for machine in together.others.iter_mut().flatten() {
            machine.keyboard_mut().set_lines(NO_KEY);
        }
        together.press(delay, NO_KEY);
        together
    }

    pub fn len(&self) -> usize {
        self.seats.len()
    }

    /// The others' CPCs, by their place (`None`: this bemu's).
    pub fn others(&self) -> &[Option<Box<Motherboard>>] {
        &self.others
    }

    /// (a test spoils one)
    #[cfg(test)]
    pub(crate) fn others_mut(&mut self) -> &mut [Option<Box<Motherboard>>] {
        &mut self.others
    }

    /// The place of this bemu's CPC.
    pub fn me(&self) -> usize {
        self.me
    }

    /// The turn this bemu's CPC runs.
    pub fn turn(&self) -> u64 {
        self.seats[self.me].turn
    }

    /// What the CPC of `place` ran of its turn.
    pub fn ahead(&self, place: usize) -> u64 {
        self.seats[place].at % TURN
    }

    pub fn delay(&self) -> u64 {
        self.delay
    }

    fn press(&mut self, turn: u64, keys: Keys) {
        self.seats[self.me].keys.insert(turn, keys);
        self.pressed.push((turn, keys));
    }

    /// The keys of the CPC of `place` at `turn`: `false` when they cannot be (past, or of a turn
    /// far away).
    pub fn give_keys(&mut self, place: usize, turn: u64, keys: Keys) -> bool {
        match self.seats.get_mut(place) {
            Some(seat) if turn > seat.turn && turn <= seat.turn + 1_000 => {
                seat.keys.insert(turn, keys);
                true
            }
            _ => false,
        }
    }

    /// The CPCs run on until one of [`Stop`], this bemu's (`mine`) with its picture on `monitor`.
    /// The keys its keyboard holds are those pressed now, and are left there.
    pub fn run(&mut self, mine: &mut Motherboard, monitor: &mut dyn AnyMonitor) -> Stop {
        let now = mine.keyboard().lines();
        mine.keyboard_mut().set_lines(self.seats[self.me].held);
        let stop = loop {
            if let Some(stop) = self.step(mine, monitor, now) {
                break stop;
            }
        };
        mine.keyboard_mut().set_lines(now);
        stop
    }

    /// The next stretch of one of the CPCs.
    fn step(
        &mut self,
        mine: &mut Motherboard,
        monitor: &mut dyn AnyMonitor,
        now: Keys,
    ) -> Option<Stop> {
        // the one that is the furthest behind, of those that are not at the barrier
        let behind = (0..self.seats.len())
            .filter(|place| !self.is_at_barrier(*place))
            .min_by_key(|place| (self.seats[*place].at, *place));
        let Some(behind) = behind else {
            return Some(Stop::Barrier);
        };
        if let Err(late) = self.begin_turn(behind, mine, now) {
            return Some(Stop::Keys(late));
        }
        let at = self.seats[behind].at;
        let others = |seats: &[Seat]| (0..seats.len()).filter(move |other| *other != behind);
        // what it reads until then, the others did
        let known = others(&self.seats)
            .filter(|other| !self.is_at_barrier(*other))
            .map(|other| match &self.seats[other] {
                // (one that starts an input writes no port before another's of the same time is over)
                seat if seat.reads => seat.at,
                seat => seat.at.saturating_sub(INPUT),
            })
            .min()
            .unwrap_or(u64::MAX);
        if !self.seats[behind].reads || at <= known {
            self.run_to_input(behind, mine, monitor, known, at + STRETCH);
            return monitor.take_frame().map(Stop::Frame);
        }
        // it reads the wire: the others go past what it will see, or to their own input
        for other in others(&self.seats) {
            let seat = &self.seats[other];
            if seat.reads || seat.at >= at + INPUT || self.is_at_barrier(other) {
                continue;
            }
            if let Err(late) = self.begin_turn(other, mine, now) {
                return Some(Stop::Keys(late));
            }
            self.run_to_input(other, mine, monitor, 0, at + INPUT);
        }
        monitor.take_frame().map(Stop::Frame)
    }

    /// Whether the CPC of `place` ran all the turns before the one they stop at.
    fn is_at_barrier(&self, place: usize) -> bool {
        let seat = &self.seats[place];
        self.barrier
            .is_some_and(|barrier| seat.turn + 1 >= barrier && seat.at >= barrier * TURN)
    }

    /// The CPC of `place`, when it ran its turn, starts the next one with its keys, once those of
    /// every CPC are there (none goes into a turn another may be asked to stop before): the CPC
    /// whose keys did not come is the error.
    fn begin_turn(&mut self, place: usize, mine: &mut Motherboard, now: Keys) -> Result<(), usize> {
        while self.seats[place].at >= (self.seats[place].turn + 1) * TURN {
            let turn = self.seats[place].turn + 1;
            let late = |seat: &Seat| seat.turn < turn && !seat.keys.contains_key(&turn);
            if let Some(late) = self.seats.iter().position(late) {
                return Err(late);
            }
            let seat = &mut self.seats[place];
            let keys = seat.keys.remove(&turn).expect("looked for above");
            (seat.turn, seat.held) = (turn, keys);
            let machine = match &mut self.others[place] {
                Some(machine) => machine,
                None => &mut *mine,
            };
            if turn % COMPARED_EVERY == 0 {
                let places = self.seats.len();
                let sum = fingerprint(machine);
                self.sums.entry(turn).or_insert_with(|| vec![None; places])[place] = Some(sum);
            }
            machine.keyboard_mut().set_lines(keys);
            if place == self.me {
                self.press(turn + self.delay, now);
            }
        }
        Ok(())
    }

    /// The CPC of `place` runs to its next input past `known`, to `end` or to the end of its turn.
    fn run_to_input(
        &mut self,
        place: usize,
        mine: &mut Motherboard,
        monitor: &mut dyn AnyMonitor,
        known: u64,
        end: u64,
    ) {
        let seat = &mut self.seats[place];
        let end = end.min((seat.turn + 1) * TURN);
        let machine = match &mut self.others[place] {
            Some(machine) => machine,
            None => &mut *mine,
        };
        // (its own count of the T-states started before the session)
        let from = machine.t_state_counter().value();
        let count = |at: u64| from.saturating_add(at.saturating_sub(seat.at) as usize);
        // (an input it is at that is not known: `known` is before it, and so before `from`)
        let free = if known >= seat.at {
            count(known)
        } else {
            from.saturating_sub(1)
        };
        seat.reads = if place == self.me {
            monitor.run_to_input(machine, free, count(end))
        } else {
            machine.run_to_input(&mut |_: (RgbLevels, Sync)| {}, free, count(end))
        };
        seat.at += (machine.t_state_counter().value() - from) as u64;
    }
}
