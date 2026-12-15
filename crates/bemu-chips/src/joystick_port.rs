//! The joystick port, and what the host's mouse gives the CPC's pointing devices.
//!
//! A joystick's switches are wired into the keyboard's matrix (line 9 for joystick 1, line 6 for
//! joystick 2): the keyboard models them. A [`JoystickPortDevice`] is something else plugged on
//! the port in place of joystick 1 (an AMX mouse, a light gun): it answers matrix line 9 itself.
//!
//! [`Pointer`] is the host's mouse as a frontend reports it, measured on the CPC's picture: the
//! devices that follow it (on this port, or on the expansion port: a Kempston mouse) turn it
//! into their own units.

use std::any::Any;

/// The picture's width, in mode 1 pixels: a [`Pointer`]'s `dx` of 1 is that many.
pub const PICTURE_MODE1_PIXELS: f32 = 384.0;
/// The picture's height, in scanlines: a [`Pointer`]'s `dy` of 1 is that many.
pub const PICTURE_LINES: f32 = 272.0;

/// The host's mouse since the last poll, on the CPC's picture (the monitor's whole picture,
/// border included).
#[derive(Clone, Copy, Debug, Default, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct Pointer {
    /// How far it moved across, in picture widths, right positive.
    pub dx: f32,
    /// How far it moved down, in picture heights, down positive.
    pub dy: f32,
    /// Left, right, middle: held, or pressed since the last poll.
    pub buttons: [bool; 3],
    /// Where it points on the picture, 0..1 from its top left corner; `None` when it is off the
    /// picture (or over the interface).
    pub at: Option<(f32, f32)>,
}

impl Pointer {
    /// The move in mode 1 pixels (right positive) and scanlines (down positive), to a 1024th of
    /// one: a whole number of them stays whole (a 10th of the picture is not exact in floats).
    pub fn moved_in_pixels(&self) -> (f32, f32) {
        let snap = |v: f32| (v * 1024.0).round() / 1024.0;
        (snap(self.dx * PICTURE_MODE1_PIXELS), snap(self.dy * PICTURE_LINES))
    }
}

/// The picture as the beam draws it, for a light sensor.
pub trait Screen {
    /// Its size, in pixels.
    fn size(&self) -> (usize, usize);

    /// Pixel (`x`, `y`) of the frame being drawn, once the beam drew it (`None`: still to come
    /// in this frame).
    fn drawn(&self, x: usize, y: usize) -> Option<[u8; 3]>;

    /// The picture's line the beam is drawing (`None`: above the picture, the frame not started
    /// on it yet).
    fn beam_line(&self) -> Option<usize>;
}

/// A device on the joystick port, in place of joystick 1.
pub trait JoystickPortDevice: Any {
    /// Its name, for the interface.
    fn name(&self) -> &'static str;

    /// Its state, as [`crate::expansion_port::ExpansionDevice::device_state`].
    fn device_state(&self) -> Option<&dyn crate::expansion_port::DeviceState> {
        None
    }

    /// The same, to restore it.
    fn device_state_mut(&mut self) -> Option<&mut dyn crate::expansion_port::DeviceState> {
        None
    }

    /// Matrix line 9 at `now` (in T-states), `keyboard` being the keyboard's (its bit 7, DEL, is
    /// not the port's).
    fn line(&self, keyboard: u8, now: u64) -> u8;

    /// The host's mouse moved it at `now`, once a poll.
    fn pointer(&mut self, _pointer: &Pointer, _now: u64) {}

    /// It follows the mouse's moves, not where it points (a mouse, not a light gun): the host
    /// can capture its pointer for it.
    fn relative_pointer(&self) -> bool {
        false
    }

    /// The beam drew some more of `screen` (after each instruction).
    fn beam(&mut self, _screen: &dyn Screen) {}

    /// It sees the screen (a light gun): a frame not drawn is a frame it is blind in.
    fn sees_the_screen(&self) -> bool {
        false
    }

    fn as_any(&self) -> &dyn Any;
    fn as_any_mut(&mut self) -> &mut dyn Any;
}
