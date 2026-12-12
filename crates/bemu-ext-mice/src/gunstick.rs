//! The Gunstick, MHT's light gun, on the joystick port.

use std::any::Any;

use bemu_chips::joystick_port::{JoystickPortDevice, Pointer, Screen};

/// The Gunstick, on the joystick port (matrix line 9): its trigger is bit 4 (the host's left
/// button), its light sensor bit 1, both low when active. The sensor sees the screen where the
/// host's pointer is: the pixel of the frame being drawn once the beam drew it, else the last
/// frame's.
#[derive(Clone, Debug, Default)]
pub struct Gunstick {
    trigger: bool,
    /// Where it aims on the CPC's picture, 0..1 from its top left (`None`: off the screen).
    aim: Option<(f32, f32)>,
    /// The sensor sees light.
    light: bool,
    /// The screen under the gun, as the beam last drew it.
    seen: [u8; 3],
}

impl Gunstick {
    /// How bright the screen must be under the gun for the sensor to see it (the luminance,
    /// 0..1): grey targets count, red and blue ones don't.
    pub const THRESHOLD: f32 = 0.45;

    /// Where it aims, in the pixels of a picture of `size` (`None`: off the screen).
    pub fn aim(&self, (width, height): (usize, usize)) -> Option<(usize, usize)> {
        let (x, y) = self.aim?;
        let (x, y) = ((x * width as f32) as usize, (y * height as f32) as usize);
        (x < width && y < height).then_some((x, y))
    }

    /// The screen under the gun is `rgb`: the sensor sees it if it is bright enough.
    fn sense(&mut self, rgb: [u8; 3]) {
        let [r, g, b] = rgb.map(f32::from);
        self.light = (0.299 * r + 0.587 * g + 0.114 * b) / 255.0 > Self::THRESHOLD;
    }
}

impl JoystickPortDevice for Gunstick {
    fn name(&self) -> &'static str {
        "Gunstick"
    }

    fn line(&self, keyboard: u8, _now: u64) -> u8 {
        let mut line = 0x7f | (keyboard & 0x80);
        if self.light {
            line &= !0x02;
        }
        if self.trigger {
            line &= !0x10;
        }
        line
    }

    fn pointer(&mut self, pointer: &Pointer, _now: u64) {
        self.trigger = pointer.buttons[0];
        self.aim = pointer.at;
    }

    fn beam(&mut self, screen: &dyn Screen) {
        let rgb = match self.aim(screen.size()) {
            Some((x, y)) => {
                if let Some(drawn) = screen.drawn(x, y) {
                    self.seen = drawn;
                }
                self.seen
            }
            None => [0; 3],
        };
        self.sense(rgb);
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

    /// A screen of one colour, drawn down to line `beam`.
    struct Flat {
        rgb: [u8; 3],
        beam: usize,
    }

    impl Screen for Flat {
        fn size(&self) -> (usize, usize) {
            (768, 272)
        }

        fn drawn(&self, _x: usize, y: usize) -> Option<[u8; 3]> {
            (y < self.beam).then_some(self.rgb)
        }
    }

    fn aimed(at: Option<(f32, f32)>, trigger: bool) -> Pointer {
        Pointer { buttons: [trigger, false, false], at, ..Default::default() }
    }

    #[test]
    fn it_fires_and_sees_the_light() {
        let mut gun = Gunstick::default();
        assert_eq!(gun.line(0xff, 0), 0xff);
        gun.pointer(&aimed(Some((0.5, 0.25)), true), 0);
        assert_eq!(gun.line(0xff, 0), 0xff & !0x10, "the trigger");
        assert_eq!(gun.aim((768, 272)), Some((384, 68)));
        gun.beam(&Flat { rgb: [0x80; 3], beam: 272 });
        assert_eq!(gun.line(0x7f, 0), 0x7f & !0x10 & !0x02, "grey: light; DEL kept");
        for dark in [[0xff, 0, 0], [0, 0, 0xff], [0, 0, 0x80], [0, 0, 0]] {
            gun.beam(&Flat { rgb: dark, beam: 272 });
            assert_eq!(gun.line(0xff, 0) & 0x02, 0x02, "{dark:?}: no light");
        }
        gun.beam(&Flat { rgb: [0xff, 0xff, 0x80], beam: 272 });
        assert_eq!(gun.line(0xff, 0) & 0x02, 0, "yellow");
        gun.pointer(&aimed(None, false), 0);
        gun.beam(&Flat { rgb: [0xff; 3], beam: 272 });
        assert_eq!(gun.line(0xff, 0), 0xff, "off the screen: no light");
    }

    #[test]
    fn it_sees_the_last_frame_until_the_beam_draws_its_pixel() {
        let mut gun = Gunstick::default();
        gun.pointer(&aimed(Some((0.5, 0.5)), false), 0);
        gun.beam(&Flat { rgb: [0xff; 3], beam: 272 });
        assert_eq!(gun.line(0xff, 0) & 0x02, 0, "white");
        // a black frame starts: above the gun, then past it
        gun.beam(&Flat { rgb: [0; 3], beam: 10 });
        assert_eq!(gun.line(0xff, 0) & 0x02, 0, "the white frame still");
        gun.beam(&Flat { rgb: [0; 3], beam: 200 });
        assert_eq!(gun.line(0xff, 0) & 0x02, 0x02, "black, once drawn");
    }
}
