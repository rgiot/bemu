//! The MultiPlay (TotO), on the expansion port: two more ports, each for a joystick or for an Amiga or
//! Atari ST mouse, as its switch says.
//!
//! &F990 reads the port A and &F991 the port B, a bit set for what is held: up, down, left, right, then
//! three buttons; the bit 7 is 0. The mouse of the port A has its moves since they were last read at
//! &F992 (right positive) and &F993 (down positive), that of the port B at &F994 and &F995. (As the
//! drivers of FutureOS and of SymbOS read them; SymbOS finds the card because a second reading gives 0,
//! and takes its mouse on the port B.)
//!
//! It does not decode A8: &F890 to &F895 are the same registers.

use std::any::Any;

use bemu_base::shortcut::Shortcuts;
use bemu_chips::expansion_port::{ExpansionDevice, ExpansionPort};
use bemu_input::joystick::JoystickState;
use bemu_input::joystick_port::Pointer;

/// The longest move a reading gives (FutureOS's manual); what is left is for the next one.
const LONGEST: f32 = 15.0;

/// The address line the card leaves out.
const A8: u16 = 0x0100;

/// One of its two ports.
#[derive(Clone, Copy, Debug, Default, serde::Serialize, serde::Deserialize)]
struct Port {
    /// Its switch: a mouse, not a joystick.
    mouse: bool,
    /// The moves not read yet, in mode 1 pixels and scanlines.
    moved: [f32; 2],
    /// What it reads: the directions of a joystick, the buttons.
    held: u8,
}

#[derive(Clone, Debug, Default, serde::Serialize, serde::Deserialize)]
pub struct MultiPlay {
    ports: [Port; 2],
    /// The byte read by the IN under way.
    read_latch: Option<u8>,
}

impl MultiPlay {
    /// The switches of the ports A and B: a mouse there, or a joystick.
    pub fn new(mice: [bool; 2]) -> Self {
        Self { ports: mice.map(|mouse| Port { mouse, ..Port::default() }), read_latch: None }
    }

    pub fn mice(&self) -> [bool; 2] {
        self.ports.map(|port| port.mouse)
    }

    pub fn set_mouse(&mut self, port: usize, mouse: bool) {
        self.ports[port] = Port { mouse, ..Port::default() };
    }

    /// What each port reads now (&F990, &F991).
    pub fn held(&self) -> [u8; 2] {
        self.ports.map(|port| port.held)
    }

    /// The joysticks in the ports: those of the ports with a mouse are left out.
    pub fn set_joysticks(&mut self, joysticks: [JoystickState; 2]) {
        for (port, joystick) in self.ports.iter_mut().zip(joysticks).filter(|(port, _)| !port.mouse) {
            // (the main button of a CPC's joystick is its Fire 2)
            let [second, main, third] = joystick.fire;
            let held = [joystick.y < 0, joystick.y > 0, joystick.x < 0, joystick.x > 0, main, second, third];
            port.held = (0u8..).zip(held).map(|(bit, held)| u8::from(held) << bit).sum();
        }
    }

    /// The register at `address`, read: a move is given once.
    fn read(&mut self, address: u16) -> Option<u8> {
        match address | A8 {
            0xf990 | 0xf991 => Some(self.ports[usize::from(address & 1)].held),
            0xf992..=0xf995 => {
                let register = usize::from((address | A8) - 0xf992);
                let rest = &mut self.ports[register / 2].moved[register % 2];
                let step = rest.trunc().clamp(-LONGEST, LONGEST);
                *rest -= step;
                Some(step as i8 as u8)
            }
            _ => None,
        }
    }
}

bemu_chips::device_state!(MultiPlay, b"MPLA");

impl ExpansionDevice for MultiPlay {
    fn name(&self) -> &'static str {
        "MultiPlay"
    }

    bemu_chips::device_state_hooks!();

    /// It only answers its ports.
    ///
    /// SHORTCUT: only at the precision of a NOP, never on the ticks.
    fn shortcut_rests(&self, _permit: Shortcuts, _upper_rom: bool) -> bool {
        true
    }

    fn tick(&mut self, port: &mut ExpansionPort) {
        let Some(address) = port.io_read() else {
            return;
        };
        // (once per IN, when it begins, and held on the bus until the Z80 latches it)
        if port.io_read_started() {
            self.read_latch = self.read(address);
        }
        if let Some(value) = self.read_latch.filter(|_| matches!(address | A8, 0xf990..=0xf995)) {
            port.drive_data(value);
        }
    }

    fn pointer(&mut self, pointer: &Pointer) {
        let (dx, dy) = pointer.moved_in_pixels();
        for port in self.ports.iter_mut().filter(|port| port.mouse) {
            port.moved[0] += dx;
            port.moved[1] += dy;
            port.held = (4u8..).zip(pointer.buttons).map(|(bit, held)| u8::from(held) << bit).sum();
        }
    }

    fn relative_pointer(&self) -> bool {
        self.ports.iter().any(|port| port.mouse)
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

    #[test]
    fn a_joystick_in_a_port() {
        let mut card = MultiPlay::default();
        assert_eq!((card.read(0xf990), card.read(0xf991), card.read(0xf98f)), (Some(0), Some(0), None));
        let up_left = JoystickState { x: -1, y: -1, fire: [false, true, false] };
        let down_right = JoystickState { x: 1, y: 1, fire: [true, false, true] };
        card.set_joysticks([up_left, down_right]);
        assert_eq!((card.read(0xf990), card.read(0xf991)), (Some(0b001_0101), Some(0b110_1010)));
        assert_eq!((card.read(0xf992), card.relative_pointer()), (Some(0), false));
    }

    #[test]
    fn a_mouse_in_a_port_gives_its_moves_once() {
        let moved = |dx: f32, dy: f32| Pointer {
            dx: dx / PICTURE_MODE1_PIXELS,
            dy: dy / PICTURE_LINES,
            buttons: [true, false, false],
            ..Default::default()
        };
        let mut card = MultiPlay::new([false, true]);
        card.pointer(&moved(20.0, -3.0));
        assert_eq!((card.read(0xf992), card.read(0xf993), card.read(0xf990)), (Some(0), Some(0), Some(0)));
        assert_eq!((card.read(0xf994), card.read(0xf995), card.read(0xf991)), (Some(15), Some(0xfd), Some(0x10)));
        assert_eq!((card.read(0xf994), card.read(0xf994), card.read(0xf995)), (Some(5), Some(0), Some(0)));
        // (a joystick is not read in its place)
        card.set_joysticks([JoystickState { x: 1, ..Default::default() }; 2]);
        assert_eq!((card.read(0xf990), card.read(0xf991)), (Some(0x08), Some(0x10)));
    }

    #[test]
    fn its_registers_are_at_f890_too() {
        let mut card = MultiPlay::new([false, true]);
        card.set_joysticks([JoystickState { x: 1, ..Default::default() }; 2]);
        card.pointer(&Pointer { dx: 3.0 / PICTURE_MODE1_PIXELS, ..Default::default() });
        assert_eq!((card.read(0xf890), card.read(0xf891)), (Some(0x08), Some(0)));
        assert_eq!((card.read(0xf894), card.read(0xf994)), (Some(3), Some(0)), "the same move, given once");
        assert_eq!((card.read(0xf896), card.read(0xfa90), card.read(0xf790)), (None, None, None));
    }
}
