//! The Gunstick, MHT's light gun, on the joystick port.

use std::any::Any;

use bemu_chips::joystick_port::{JoystickPortDevice, Pointer, Screen};

/// The Gunstick, on the joystick port (matrix line 9): its trigger is bit 4 (the host's left
/// button), its light sensor bit 1, both low when active. The sensor sees the screen where the
/// host's pointer is, as a phototransistor does: a flash as the beam draws a bright pixel
/// there, for [`Self::LIT_LINES`], then dark until the next frame draws it. A game counts the
/// lit samples over a frame (Target Plus, in an 8-bit counter a whole lit frame wraps to 0).
#[derive(Clone, Debug, Default, serde::Serialize, serde::Deserialize)]
pub struct Gunstick {
    trigger: bool,
    /// Where it aims on the CPC's picture, 0..1 from its top left (`None`: off the screen).
    aim: Option<(f32, f32)>,
    /// The sensor sees light.
    light: bool,
}

impl Gunstick {
    /// How bright the screen must be under the gun for the sensor to see it (the luminance,
    /// 0..1): grey targets count, red and blue ones don't.
    pub const THRESHOLD: f32 = 0.45;

    /// How many lines the sensor sees light once the beam drew the pixel it aims at: the glow
    /// of the phosphor, and the lines around the pixel in its field.
    pub const LIT_LINES: usize = 8;

    /// Where it aims, in the pixels of a picture of `size` (`None`: off the screen).
    pub fn aim(&self, (width, height): (usize, usize)) -> Option<(usize, usize)> {
        let (x, y) = self.aim?;
        let (x, y) = ((x * width as f32) as usize, (y * height as f32) as usize);
        (x < width && y < height).then_some((x, y))
    }

    /// `rgb` is bright enough for the sensor.
    fn bright(rgb: [u8; 3]) -> bool {
        let [r, g, b] = rgb.map(f32::from);
        (0.299 * r + 0.587 * g + 0.114 * b) / 255.0 > Self::THRESHOLD
    }
}

bemu_chips::device_state!(Gunstick, b"GUNS");

impl JoystickPortDevice for Gunstick {
    bemu_chips::device_state_hooks!();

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

    fn sees_the_screen(&self) -> bool {
        true
    }

    fn beam(&mut self, screen: &dyn Screen) {
        self.light = self.aim(screen.size()).is_some_and(|(x, y)| {
            // drawn this frame, and the beam still close enough under it
            screen.beam_line().is_some_and(|line| line < y + Self::LIT_LINES)
                && screen.drawn(x, y).is_some_and(Self::bright)
        });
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

        fn beam_line(&self) -> Option<usize> {
            Some(self.beam)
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
        gun.beam(&Flat { rgb: [0x80; 3], beam: 70 });
        assert_eq!(gun.line(0x7f, 0), 0x7f & !0x10 & !0x02, "grey: light; DEL kept");
        for dark in [[0xff, 0, 0], [0, 0, 0xff], [0, 0, 0x80], [0, 0, 0]] {
            gun.beam(&Flat { rgb: dark, beam: 70 });
            assert_eq!(gun.line(0xff, 0) & 0x02, 0x02, "{dark:?}: no light");
        }
        gun.beam(&Flat { rgb: [0xff, 0xff, 0x80], beam: 70 });
        assert_eq!(gun.line(0xff, 0) & 0x02, 0, "yellow");
        gun.pointer(&aimed(None, false), 0);
        gun.beam(&Flat { rgb: [0xff; 3], beam: 70 });
        assert_eq!(gun.line(0xff, 0), 0xff, "off the screen: no light");
    }

    #[test]
    fn it_sees_a_flash_as_the_beam_draws_its_pixel() {
        let mut gun = Gunstick::default();
        gun.pointer(&aimed(Some((0.5, 0.5)), false), 0);
        let lit = |gun: &Gunstick| gun.line(0xff, 0) & 0x02 == 0;
        // white, the beam above the gun (it is on line 136), on it, then past it
        let mut lines = Vec::new();
        for beam in [100, 136, 137, 140, 144, 145, 200] {
            gun.beam(&Flat { rgb: [0xff; 3], beam });
            lines.push(lit(&gun));
        }
        assert_eq!(lines, [false, false, true, true, false, false, false]);
        gun.beam(&Flat { rgb: [0; 3], beam: 140 });
        assert!(!lit(&gun), "black");
    }
}
