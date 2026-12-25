//! A USB mouse in the Albireo's USB port, moved by the host's.
//!
//! What it says is the report of the HID class's "boot protocol": its buttons (bit 0 left, 1 right,
//! 2 middle), its moves right and down since the last one, and its wheel. It has nothing to say
//! while it rests.

use bemu_input::joystick_port::Pointer;

#[derive(Clone, Debug, Default, serde::Serialize, serde::Deserialize)]
pub(crate) struct UsbMouse {
    /// The moves not said yet, in mode 1 pixels and scanlines.
    dx: f32,
    dy: f32,
    buttons: u8,
    /// The buttons last said.
    said: u8,
}

impl UsbMouse {
    pub(crate) fn update(&mut self, pointer: &Pointer) {
        let (dx, dy) = pointer.moved_in_pixels();
        self.dx += dx;
        self.dy += dy;
        self.buttons = (0u8..).zip(pointer.buttons).map(|(bit, held)| u8::from(held) << bit).sum();
    }

    /// The next report, if there is something to say. (A move longer than one holds goes on in the
    /// next.)
    pub(crate) fn report(&mut self) -> Option<[u8; 4]> {
        let step = |rest: &mut f32| {
            let step = rest.trunc().clamp(-127.0, 127.0);
            *rest -= step;
            step as i8 as u8
        };
        let (dx, dy) = (step(&mut self.dx), step(&mut self.dy));
        if (dx, dy) == (0, 0) && self.buttons == self.said {
            return None;
        }
        self.said = self.buttons;
        Some([self.buttons, dx, dy, 0])
    }
}

#[cfg(test)]
mod test {
    use super::*;
    use bemu_input::joystick_port::{PICTURE_LINES, PICTURE_MODE1_PIXELS};

    #[test]
    fn it_says_its_moves_and_its_buttons() {
        let moved = |dx: f32, dy: f32, left| Pointer {
            dx: dx / PICTURE_MODE1_PIXELS,
            dy: dy / PICTURE_LINES,
            buttons: [left, false, false],
            ..Default::default()
        };
        let mut mouse = UsbMouse::default();
        assert_eq!(mouse.report(), None);
        mouse.update(&moved(3.0, -2.0, false));
        assert_eq!(mouse.report(), Some([0, 3, 0xfe, 0]));
        assert_eq!(mouse.report(), None);
        // half a pixel at a time, and more than a report holds
        mouse.update(&moved(0.5, 0.0, false));
        assert_eq!(mouse.report(), None);
        mouse.update(&moved(200.5, 0.0, true));
        assert_eq!([mouse.report(), mouse.report(), mouse.report()], [Some([1, 127, 0, 0]), Some([1, 74, 0, 0]), None]);
        mouse.update(&moved(0.0, 0.0, false));
        assert_eq!(mouse.report(), Some([0, 0, 0, 0]));
    }
}
