//! Pointing devices: the host's mouse ([`HostMouse`], as a frontend reports it) and the CPC's
//! devices it moves. The Kempston mouse sits on the expansion port, the AMX mouse and the
//! Gunstick (a light gun) on the joystick port ([`JoystickPortDevice`]).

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

/// The T-states of one AMX step: the mouse sends a direction for 1/300 s for each step (the
/// firmware's interrupts: the AMX's software counts the directions it sees on each).
const AMX_STEP_T_STATES: u64 = 4_000_000 / 300;

/// The steps an AMX mouse keeps to send, at most: what a fast move left beyond them is lost
/// (as the real one does), not sent late.
const AMX_MAX_STEPS: u64 = 12;

/// One axis of an AMX mouse: the direction it sends, until when.
#[derive(Clone, Copy, Debug, Default)]
struct AmxAxis {
    /// -1 (left, up), 0 or 1 (right, down).
    sign: i8,
    /// The T-state its direction stops at.
    until: u64,
    /// The move not sent yet (below one step).
    rest: f32,
}

impl AmxAxis {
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
        self.until = (from + steps.abs() as u64 * AMX_STEP_T_STATES)
            .min(now + AMX_MAX_STEPS * AMX_STEP_T_STATES);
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
/// up, 1 down, 2 left, 3 right) are low for 1/300 s a step; its buttons are bits 4 (left), 5
/// (right) and 6 (middle), low when held. Bit 7 stays the keyboard's (DEL).
#[derive(Clone, Debug, Default)]
pub struct AmxMouse {
    x: AmxAxis,
    y: AmxAxis,
    buttons: [bool; 3],
}

impl AmxMouse {
    /// The host's mouse moved it at `now` (T-states), and holds its buttons. A step is a mode 1
    /// pixel across, a scanline down.
    pub fn update(&mut self, mouse: &HostMouse, now: u64) {
        self.x.moved(mouse.dx, now);
        self.y.moved(mouse.dy, now);
        self.buttons = mouse.buttons;
    }

    /// Matrix line 9 at `now`, `keyboard` the keyboard's (its bit 7, DEL, kept).
    pub fn line(&self, keyboard: u8, now: u64) -> u8 {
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
}

/// The Gunstick, MHT's light gun, on the joystick port (matrix line 9): its trigger is bit 4 (the
/// host's left button), its light sensor bit 1, both low when active. The sensor sees the
/// screen where the host's pointer is; [`Gunstick::sense`] tells it what is there, as the beam
/// draws it.
#[derive(Clone, Debug, Default)]
pub struct Gunstick {
    trigger: bool,
    /// Where it aims on the CPC's picture, 0..1 from its top left (`None`: off the screen).
    aim: Option<(f32, f32)>,
    /// The sensor sees light.
    light: bool,
    /// The screen under the gun in the last frame: what the sensor sees until the beam draws it
    /// again.
    last_frame: [u8; 3],
}

impl Gunstick {
    /// How bright the screen must be under the gun for the sensor to see it (the luminance,
    /// 0..1): grey targets count, red and blue ones don't.
    pub const THRESHOLD: f32 = 0.45;

    /// The host's mouse moved it (where it aims) and holds its trigger.
    pub fn update(&mut self, mouse: &HostMouse) {
        self.trigger = mouse.buttons[0];
        self.aim = mouse.at;
    }

    /// Where it aims, in the picture's pixels of `size` (`None`: off the screen).
    pub fn aim(&self, (width, height): (usize, usize)) -> Option<(usize, usize)> {
        let (x, y) = self.aim?;
        let (x, y) = ((x * width as f32) as usize, (y * height as f32) as usize);
        (x < width && y < height).then_some((x, y))
    }

    /// The screen under the gun is `rgb`: the sensor sees it if it is bright enough.
    pub fn sense(&mut self, rgb: [u8; 3]) {
        let [r, g, b] = rgb.map(f32::from);
        self.light = (0.299 * r + 0.587 * g + 0.114 * b) / 255.0 > Self::THRESHOLD;
    }

    /// What the sensor sees while the beam draws a frame of `size` pixels: what `drawn` gives
    /// under the gun (the frame's pixel, once the beam drew it), else the last frame's.
    pub fn watch(&mut self, size: (usize, usize), drawn: impl Fn(usize, usize) -> Option<[u8; 3]>) {
        let rgb = match self.aim(size) {
            Some((x, y)) => drawn(x, y).unwrap_or(self.last_frame),
            None => [0; 3],
        };
        self.sense(rgb);
    }

    /// A frame is complete: `pixel` gives its pixels, of `size`.
    pub fn frame_done(&mut self, size: (usize, usize), pixel: impl Fn(usize, usize) -> [u8; 3]) {
        self.last_frame = self.aim(size).map_or([0; 3], |(x, y)| pixel(x, y));
    }

    /// Matrix line 9, `keyboard` the keyboard's (its bit 7, DEL, kept).
    pub fn line(&self, keyboard: u8) -> u8 {
        let mut line = 0x7f | (keyboard & 0x80);
        if self.light {
            line &= !0x02;
        }
        if self.trigger {
            line &= !0x10;
        }
        line
    }
}

/// A device on the joystick port (in place of joystick 1: it answers matrix line 9).
#[derive(Clone, Debug)]
pub enum JoystickPortDevice {
    AmxMouse(AmxMouse),
    Gunstick(Gunstick),
}

impl JoystickPortDevice {
    /// Its name, for the interface.
    pub fn name(&self) -> &'static str {
        match self {
            Self::AmxMouse(_) => "AMX mouse",
            Self::Gunstick(_) => "Gunstick",
        }
    }

    /// Matrix line 9 at `now` (T-states), `keyboard` the keyboard's.
    pub fn line(&self, keyboard: u8, now: u64) -> u8 {
        match self {
            Self::AmxMouse(amx) => amx.line(keyboard, now),
            Self::Gunstick(gun) => gun.line(keyboard),
        }
    }
}

/// The host's mouse to the CPC's pointing devices plugged, once a poll.
pub fn apply(motherboard: &mut Motherboard, mouse: &HostMouse) {
    let now = motherboard.t_state_counter().value() as u64;
    match motherboard.joystick_port_device_mut() {
        Some(JoystickPortDevice::AmxMouse(amx)) => amx.update(mouse, now),
        Some(JoystickPortDevice::Gunstick(gun)) => gun.update(mouse),
        None => {}
    }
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

    const STEP: u64 = AMX_STEP_T_STATES;

    #[test]
    fn the_amx_sends_a_direction_for_each_step() {
        let mut amx = AmxMouse::default();
        assert_eq!(amx.line(0xff, 0), 0xff);
        assert_eq!(amx.line(0x7f, 0), 0x7f, "DEL is the keyboard's");
        // 3 pixels right, 1 line up
        amx.update(&moved(3.0, -1.0), 1000);
        assert_eq!(amx.line(0xff, 1000), 0xff & !0x08 & !0x01);
        assert_eq!(amx.line(0xff, 1000 + STEP), 0xff & !0x08, "up for one step");
        assert_eq!(amx.line(0xff, 1000 + 3 * STEP - 1), 0xff & !0x08);
        assert_eq!(amx.line(0xff, 1000 + 3 * STEP), 0xff, "right for three");
        // left, down
        amx.update(&moved(-1.0, 1.0), 10 * STEP);
        assert_eq!(amx.line(0xff, 10 * STEP), 0xff & !0x04 & !0x02);
    }

    #[test]
    fn the_amx_adds_the_moves_the_same_way_and_drops_too_many() {
        let mut amx = AmxMouse::default();
        amx.update(&moved(2.0, 0.0), 0);
        amx.update(&moved(2.0, 0.0), STEP);
        assert_eq!(amx.line(0xff, 4 * STEP - 1), 0xff & !0x08, "after the first ones");
        assert_eq!(amx.line(0xff, 4 * STEP), 0xff);
        // the other way: from now on
        amx.update(&moved(-1.0, 0.0), 5 * STEP);
        amx.update(&moved(1.0, 0.0), 5 * STEP + 10);
        assert_eq!(amx.line(0xff, 5 * STEP + 10), 0xff & !0x08);
        // a fast move: no more than AMX_MAX_STEPS
        amx.update(&moved(0.0, 1000.0), 100 * STEP);
        assert_eq!(amx.line(0xff, (100 + AMX_MAX_STEPS) * STEP - 1), 0xff & !0x02);
        assert_eq!(amx.line(0xff, (100 + AMX_MAX_STEPS) * STEP), 0xff);
    }

    #[test]
    fn the_amx_buttons_are_bits_4_to_6() {
        let mut amx = AmxMouse::default();
        amx.update(&HostMouse { buttons: [true, false, true], ..Default::default() }, 0);
        assert_eq!(amx.line(0xff, 0), 0xff & !0x10 & !0x40);
        amx.update(&HostMouse { buttons: [false, true, false], ..Default::default() }, 0);
        assert_eq!(amx.line(0xff, 0), 0xff & !0x20);
    }

    #[test]
    fn the_gunstick_fires_and_sees_the_light() {
        let mut gun = Gunstick::default();
        assert_eq!(gun.line(0xff), 0xff);
        gun.update(&HostMouse { buttons: [true, false, false], at: Some((0.5, 0.25)), ..Default::default() });
        assert_eq!(gun.line(0xff), 0xff & !0x10, "the trigger");
        assert_eq!(gun.aim((768, 272)), Some((384, 68)));
        gun.sense([0x80, 0x80, 0x80]);
        assert_eq!(gun.line(0x7f), 0x7f & !0x10 & !0x02, "grey: light; DEL kept");
        for dark in [[0xff, 0, 0], [0, 0, 0xff], [0, 0, 0x80], [0, 0, 0]] {
            gun.sense(dark);
            assert_eq!(gun.line(0xff) & 0x02, 0x02, "{dark:?}: no light");
        }
        gun.sense([0xff, 0xff, 0x80]);
        assert_eq!(gun.line(0xff) & 0x02, 0, "yellow");
        gun.update(&HostMouse::default());
        assert_eq!(gun.aim((768, 272)), None, "off the screen");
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
