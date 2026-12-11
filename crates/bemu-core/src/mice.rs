//! Pointing devices: the host's mouse ([`HostMouse`], as a frontend reports it) and the CPC's
//! devices it moves. The Kempston mouse sits on the expansion port.

use bemu_chips::expansion_port::{ExpansionDevice, ExpansionPort};
use std::any::Any;

use crate::motherboard::Motherboard;

/// The host's mouse since the last poll, as a frontend reports it.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct HostMouse {
    /// How far it moved, in the CPC's mode 1 pixels (a 384th of the picture's width), right
    /// positive.
    pub dx: f32,
    /// How far it moved, in scanlines (a 272nd of the picture's height), down positive.
    pub dy: f32,
    /// Left, right, middle: held, or pressed since the last poll.
    pub buttons: [bool; 3],
    /// Where it points on the CPC's picture, 0..1 from its top left corner; `None` when it is
    /// off the picture (or over the interface).
    pub at: Option<(f32, f32)>,
}

/// The Kempston mouse: two counters the mouse's moves add to, and its buttons, read at &FBEE (X),
/// &FBEF (Y) and &FAEF (buttons).
///
/// X counts up to the right, Y up towards the top (the mouse moved up). The buttons' byte is
/// &FF at rest, bit 0 cleared while the left one is held, bit 1 the right one. The counters wrap:
/// the software takes the difference of two reads.
#[derive(Clone, Debug, Default)]
pub struct KempstonMouse {
    x: u8,
    y: u8,
    /// The moves not counted yet (below one step).
    rest: (f32, f32),
    /// Left, right.
    buttons: [bool; 2],
}

impl KempstonMouse {
    pub const X_PORT: u16 = 0xfbee;
    pub const Y_PORT: u16 = 0xfbef;
    pub const BUTTONS_PORT: u16 = 0xfaef;

    /// The host's mouse moved it (and holds its buttons).
    pub fn update(&mut self, mouse: &HostMouse) {
        let (x, y) = (self.rest.0 + mouse.dx, self.rest.1 - mouse.dy);
        let (whole_x, whole_y) = (x.trunc(), y.trunc());
        self.rest = (x - whole_x, y - whole_y);
        self.x = self.x.wrapping_add(whole_x as i32 as u8);
        self.y = self.y.wrapping_add(whole_y as i32 as u8);
        self.buttons = [mouse.buttons[0], mouse.buttons[1]];
    }

    /// The X counter.
    pub fn x(&self) -> u8 {
        self.x
    }

    /// The Y counter.
    pub fn y(&self) -> u8 {
        self.y
    }

    /// The byte read at &FAEF: active low, bit 0 the left button, bit 1 the right one.
    pub fn buttons(&self) -> u8 {
        0xff & !u8::from(self.buttons[0]) & !(u8::from(self.buttons[1]) << 1)
    }

    /// An IN of the CPU at `port`: the card's answer, if the port is one of its.
    pub fn read(&self, port: u16) -> Option<u8> {
        match port {
            Self::X_PORT => Some(self.x),
            Self::Y_PORT => Some(self.y),
            Self::BUTTONS_PORT => Some(self.buttons()),
            _ => None,
        }
    }
}

impl ExpansionDevice for KempstonMouse {
    fn tick(&mut self, port: &mut ExpansionPort) {
        if let Some(value) = port.io_read().and_then(|address| self.read(address)) {
            port.drive_data(value);
        }
    }

    fn reset(&mut self) {
        // the counters are the mouse's: a reset of the CPC leaves them
    }

    fn as_any(&self) -> &dyn Any {
        self
    }

    fn as_any_mut(&mut self) -> &mut dyn Any {
        self
    }
}

/// The host's mouse to the CPC's pointing devices plugged, once a poll.
pub fn apply(motherboard: &mut Motherboard, mouse: &HostMouse) {
    if let Some(kempston) = motherboard
        .expansion_port_mut()
        .and_then(|port| port.device_mut::<KempstonMouse>())
    {
        kempston.update(mouse);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn moved(dx: f32, dy: f32) -> HostMouse {
        HostMouse { dx, dy, ..Default::default() }
    }

    #[test]
    fn the_kempston_counters_follow_the_mouse() {
        let mut mouse = KempstonMouse::default();
        mouse.update(&moved(3.0, -2.0));
        // up: Y counts up
        assert_eq!((mouse.x(), mouse.y()), (3, 2));
        mouse.update(&moved(-5.0, 4.0));
        assert_eq!((mouse.x(), mouse.y()), (254, 254), "they wrap");
    }

    #[test]
    fn the_kempston_counters_keep_the_fractions() {
        let mut mouse = KempstonMouse::default();
        for _ in 0..4 {
            mouse.update(&moved(0.25, -0.5));
        }
        assert_eq!((mouse.x(), mouse.y()), (1, 2));
        for _ in 0..4 {
            mouse.update(&moved(-0.25, 0.0));
        }
        assert_eq!(mouse.x(), 0);
    }

    #[test]
    fn the_kempston_buttons_are_active_low() {
        let mut mouse = KempstonMouse::default();
        assert_eq!(mouse.read(0xfaef), Some(0xff));
        mouse.update(&HostMouse { buttons: [true, false, true], ..Default::default() });
        assert_eq!(mouse.read(0xfaef), Some(0xfe));
        mouse.update(&HostMouse { buttons: [false, true, false], ..Default::default() });
        assert_eq!(mouse.read(0xfaef), Some(0xfd));
        assert_eq!(mouse.read(0xfbee), Some(0));
        assert_eq!(mouse.read(0xfbed), None, "the other ports are not its");
    }
}
