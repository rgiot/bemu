//! When nothing but the machine's own pace makes the user wait: a host may run it faster then.

use std::sync::atomic::Ordering;

use super::{Input, Machine};

/// What of the waits is skipped.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Hurry {
    /// None: as a CPC.
    #[default]
    No,
    /// The boot, until the program is started, and the tapes: of any program.
    Start,
    /// The discs too, each time one is read: of a game. (A demo plays while it loads.)
    Loads,
}

/// A drive not read for this long is not loading any more (the files of a program follow each
/// other, and a directory is thought over), in T-states: 1.2 s.
const IDLE: usize = 4_800_000;

/// What was seen at the last look.
#[derive(Default)]
pub(super) struct Seen {
    motor: bool,
    /// When a disc was last read.
    read: Option<usize>,
    tape: f64,
}

impl Machine {
    /// Whether the user only waits now, to ask every few frames: never while they hold a key or the
    /// joystick.
    pub fn waiting(&mut self, hurry: Hurry, input: &Input) -> bool {
        let now = self.motherboard.t_state_counter().value();
        let tape = self.motherboard.tape_deck().map_or(0.0, |deck| deck.position_seconds());
        let moved = tape > self.seen.tape;
        self.seen.tape = tape;
        let fdc = self.motherboard.fdc();
        let motor = fdc.motor();
        // (the motor just started: the drive gets to its speed)
        let reads = motor && (!self.seen.motor || fdc.busy());
        self.seen.motor = motor;
        if reads {
            self.seen.read = Some(now);
        }
        let held = input.joysticks.iter().any(|joystick| joystick.load(Ordering::Relaxed) != 0) || input.keys.iter().any(|line| line.load(Ordering::Relaxed) != 0);
        if held || hurry == Hurry::No {
            return false;
        }
        // (a machine restarted counts from 0 again)
        let disc = motor && self.seen.read.is_some_and(|read| (read..read + IDLE).contains(&now));
        self.typing() || moved || hurry == Hurry::Loads && disc
    }
}

#[cfg(test)]
mod tests {
    use super::super::Config;
    use super::*;

    /// The seconds of a CPC waited, of the first `seconds` of `name`; whether the machine waits at the end.
    fn waited(name: &str, bytes: Vec<u8>, hurry: Hurry, seconds: usize) -> (f64, bool) {
        let sd = std::env::temp_dir().join(format!("bemu-waiting-{}", std::process::id()));
        let mut machine = Machine::new(Config::default(), sd).unwrap();
        machine.load(name, bytes).unwrap();
        let input = Input::default();
        let (mut waited, mut last) = (0, false);
        for _ in 0..seconds * 50 / 4 {
            last = machine.waiting(hurry, &input);
            waited += usize::from(last);
            (0..4).for_each(|_| machine.run_frame_hidden(&input));
        }
        (waited as f64 * 0.08, last)
    }

    #[test]
    fn a_disc_is_waited_for_and_then_its_game_is_played() {
        let disc = || super::super::tests::game_disc();
        assert_eq!(waited("game.dsk", disc(), Hurry::No, 8).0, 0.0);
        let (boot, last) = waited("game.dsk", disc(), Hurry::Start, 8);
        assert!(boot > 1.0 && !last, "{boot}");
        let (loads, last) = waited("game.dsk", disc(), Hurry::Loads, 8);
        assert!(loads > boot + 1.0 && !last, "{loads} {boot}");
    }

    #[test]
    fn a_tape_is_waited_for_by_any_program() {
        let tape = bemu_media::tape::cdt_of_binary("GAME", 0x4000, 0x4000, &[0xf3, 0x18, 0xfe], 2000);
        let (seconds, last) = waited("game.cdt", tape, Hurry::Start, 30);
        assert!(seconds > 8.0 && !last, "{seconds}");
    }

    #[test]
    fn a_key_held_is_answered_at_the_pace_of_a_cpc() {
        let sd = std::env::temp_dir().join(format!("bemu-waiting-{}", std::process::id()));
        let mut machine = Machine::new(Config::default(), sd).unwrap();
        machine.load("game.dsk", super::super::tests::game_disc()).unwrap();
        let input = Input::default();
        assert!(machine.waiting(Hurry::Start, &input));
        input.joystick(1, super::super::JOY_UP);
        assert!(!machine.waiting(Hurry::Start, &input));
    }
}
