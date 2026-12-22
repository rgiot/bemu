//! The AMX mouse, on the joystick port.

use std::any::Any;

use bemu_input::joystick_port::{JoystickPortDevice, Pointer};

/// The T-states of one AMX step: the mouse sends a direction for 1/300 s for each step (the
/// AMX's software counts the directions it sees on each of the firmware's interrupts).
const STEP_T_STATES: u64 = 4_000_000 / 300;

/// The steps an AMX mouse keeps to send, at most: what a fast move left beyond them is lost
/// (as the real one does), not sent late.
const MAX_STEPS: u64 = 12;

/// One axis of an AMX mouse: the direction it sends, until when.
#[derive(Clone, Copy, Debug, Default, serde::Serialize, serde::Deserialize)]
struct Axis {
    /// -1 (left, up), 0 or 1 (right, down).
    sign: i8,
    /// The T-state its direction stops at.
    until: u64,
    /// The move not sent yet (below one step).
    rest: f32,
}

impl Axis {
    fn moved(&mut self, by: f32, now: u64) {
        let by = self.rest + by;
        let steps = by.trunc();
        self.rest = by - steps;
        if steps == 0.0 {
            return;
        }
        let sign = steps.signum() as i8;
        // the same way: after the steps still to send; the other way: from now on
        let from = if sign == self.sign { self.until.max(now) } else { now };
        self.sign = sign;
        self.until = (from + steps.abs() as u64 * STEP_T_STATES).min(now + MAX_STEPS * STEP_T_STATES);
    }

    /// Its direction at `now`: -1, 0 or 1.
    fn at(&self, now: u64) -> i8 {
        if now < self.until {
            self.sign
        } else {
            0
        }
    }
}

/// The AMX mouse, on the joystick port (matrix line 9): while it moves, the direction bits (0
/// up, 1 down, 2 left, 3 right) are low for 1/300 s a step, a step being a mode 1 pixel across or
/// a scanline down; its buttons are bits 4 (left), 5 (right) and 6 (middle), low when held.
#[derive(Clone, Debug, Default, serde::Serialize, serde::Deserialize)]
pub struct AmxMouse {
    x: Axis,
    y: Axis,
    buttons: [bool; 3],
}

bemu_chips::device_state!(AmxMouse, b"AMX ");

impl JoystickPortDevice for AmxMouse {
    bemu_chips::device_state_hooks!();

    fn name(&self) -> &'static str {
        "AMX mouse"
    }

    fn line(&self, keyboard: u8, now: u64) -> u8 {
        let mut line = 0x7f | (keyboard & 0x80);
        match self.y.at(now) {
            -1 => line &= !0x01,
            1 => line &= !0x02,
            _ => {}
        }
        match self.x.at(now) {
            -1 => line &= !0x04,
            1 => line &= !0x08,
            _ => {}
        }
        for (bit, held) in self.buttons.iter().enumerate() {
            if *held {
                line &= !(0x10 << bit);
            }
        }
        line
    }

    fn pointer(&mut self, pointer: &Pointer, now: u64) {
        let (dx, dy) = pointer.moved_in_pixels();
        self.x.moved(dx, now);
        self.y.moved(dy, now);
        self.buttons = pointer.buttons;
    }

    fn relative_pointer(&self) -> bool {
        true
    }

    fn as_any(&self) -> &dyn Any {
        self
    }

    fn as_any_mut(&mut self) -> &mut dyn Any {
        self
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use bemu_input::joystick_port::{PICTURE_LINES, PICTURE_MODE1_PIXELS};

    const STEP: u64 = STEP_T_STATES;

    /// A move of `dx` mode 1 pixels, `dy` scanlines.
    fn moved(dx: f32, dy: f32) -> Pointer {
        Pointer { dx: dx / PICTURE_MODE1_PIXELS, dy: dy / PICTURE_LINES, ..Default::default() }
    }

    #[test]
    fn it_sends_a_direction_for_each_step() {
        let mut amx = AmxMouse::default();
        assert_eq!(amx.line(0xff, 0), 0xff);
        assert_eq!(amx.line(0x7f, 0), 0x7f, "DEL is the keyboard's");
        // 3 pixels right, 1 line up
        amx.pointer(&moved(3.0, -1.0), 1000);
        assert_eq!(amx.line(0xff, 1000), 0xff & !0x08 & !0x01);
        assert_eq!(amx.line(0xff, 1000 + STEP), 0xff & !0x08, "up for one step");
        assert_eq!(amx.line(0xff, 1000 + 3 * STEP - 1), 0xff & !0x08);
        assert_eq!(amx.line(0xff, 1000 + 3 * STEP), 0xff, "right for three");
        // left, down
        amx.pointer(&moved(-1.0, 1.0), 10 * STEP);
        assert_eq!(amx.line(0xff, 10 * STEP), 0xff & !0x04 & !0x02);
    }

    #[test]
    fn it_adds_the_moves_the_same_way_and_drops_too_many() {
        let mut amx = AmxMouse::default();
        amx.pointer(&moved(2.0, 0.0), 0);
        amx.pointer(&moved(2.0, 0.0), STEP);
        assert_eq!(amx.line(0xff, 4 * STEP - 1), 0xff & !0x08, "after the first ones");
        assert_eq!(amx.line(0xff, 4 * STEP), 0xff);
        // the other way: from now on
        amx.pointer(&moved(-1.0, 0.0), 5 * STEP);
        amx.pointer(&moved(1.0, 0.0), 5 * STEP + 10);
        assert_eq!(amx.line(0xff, 5 * STEP + 10), 0xff & !0x08);
        // a fast move: no more than MAX_STEPS
        amx.pointer(&moved(0.0, 1000.0), 100 * STEP);
        assert_eq!(amx.line(0xff, (100 + MAX_STEPS) * STEP - 1), 0xff & !0x02);
        assert_eq!(amx.line(0xff, (100 + MAX_STEPS) * STEP), 0xff);
    }

    #[test]
    fn its_buttons_are_bits_4_to_6() {
        let mut amx = AmxMouse::default();
        amx.pointer(&Pointer { buttons: [true, false, true], ..Default::default() }, 0);
        assert_eq!(amx.line(0xff, 0), 0xff & !0x10 & !0x40);
        amx.pointer(&Pointer { buttons: [false, true, false], ..Default::default() }, 0);
        assert_eq!(amx.line(0xff, 0), 0xff & !0x20);
    }
}
