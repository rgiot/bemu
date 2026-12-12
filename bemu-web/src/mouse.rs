//! The page's mouse over the canvas, for the CPC's pointing devices (a Kempston or AMX mouse, the
//! Gunstick): gathered between two frames, then measured on the picture.

use bemu::mice::Pointer;

/// The mouse between two frames, in the canvas's device pixels.
#[derive(Default, Debug)]
pub struct PageMouse {
    /// Where it is over the canvas; `None` when it left it.
    position: Option<(f32, f32)>,
    /// The moves since the last frame.
    moved: (f32, f32),
    /// The buttons held (left, right, middle), and those pressed since the last frame (a click
    /// shorter than a frame is not lost).
    held: [bool; 3],
    pressed: [bool; 3],
    /// It is over the interface (the menus, a debugger's window): the CPC does not see it.
    over_ui: bool,
    /// The page locked it to the canvas (Pointer Lock): only its moves count.
    locked: bool,
    /// A click asked for it to be locked, the page not told yet.
    lock_asked: bool,
}

impl PageMouse {
    /// A `PointerEvent` of `kind` ("move", "down", "up", "leave") at `at`, of `button` (as
    /// `PointerEvent.button`), `over_ui` when the interface is under it.
    pub fn event(&mut self, kind: &str, at: (f32, f32), button: u8, over_ui: bool) {
        // a locked pointer stays where it was locked: the interface under it is not under it
        self.over_ui = over_ui && !self.locked;
        let over_ui = self.over_ui;
        let index = match button {
            0 => Some(0),
            2 => Some(1),
            1 => Some(2),
            _ => None,
        };
        match kind {
            "leave" => {
                self.position = None;
                self.held = [false; 3];
                return;
            }
            "down" => {
                if let Some(b) = index.filter(|_| !over_ui) {
                    self.held[b] = true;
                    self.pressed[b] = true;
                }
            }
            "up" => {
                if let Some(b) = index {
                    self.held[b] = false;
                }
            }
            _ => {}
        }
        self.position = Some(at);
    }

    /// It moved by `by` (its `movementX` / `movementY`, so a locked pointer's moves count).
    pub fn moved_by(&mut self, by: (f32, f32)) {
        if !self.over_ui {
            self.moved.0 += by.0;
            self.moved.1 += by.1;
        }
    }

    pub fn locked(&self) -> bool {
        self.locked
    }

    pub fn set_locked(&mut self, locked: bool) {
        self.locked = locked;
        if !locked {
            // what was held while locked is let go with it
            self.held = [false; 3];
        }
    }

    pub fn ask_lock(&mut self) {
        self.lock_asked = true;
    }

    pub fn take_lock_request(&mut self) -> bool {
        std::mem::take(&mut self.lock_asked)
    }

    /// What it did since the last frame, measured on the picture drawn at `placed` (left, top,
    /// width, height, in device pixels).
    pub fn take(&mut self, placed: Option<[f32; 4]>) -> Pointer {
        let moved = std::mem::take(&mut self.moved);
        let pressed = std::mem::take(&mut self.pressed);
        let Some([left, top, width, height]) = placed.filter(|p| p[2] > 0.0 && p[3] > 0.0) else {
            return Pointer::default();
        };
        let at = self
            .position
            .filter(|_| !self.over_ui)
            .map(|(x, y)| ((x - left) / width, (y - top) / height))
            .filter(|(x, y)| (0.0..1.0).contains(x) && (0.0..1.0).contains(y));
        Pointer {
            dx: moved.0 / width,
            dy: moved.1 / height,
            buttons: std::array::from_fn(|b| self.held[b] || pressed[b]),
            at,
        }
    }
}

/// Whether `point` (device pixels) is on the picture drawn at `placed`.
pub fn on_picture((x, y): (f32, f32), placed: Option<[f32; 4]>) -> bool {
    placed.is_some_and(|[left, top, width, height]| {
        (left..left + width).contains(&x) && (top..top + height).contains(&y)
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    const PLACED: Option<[f32; 4]> = Some([100.0, 50.0, 768.0, 544.0]);

    #[test]
    fn the_mouse_moves_on_the_picture() {
        let mut mouse = PageMouse::default();
        mouse.event("move", (200.0, 200.0), 0, false);
        mouse.moved_by((20.0, -10.0));
        let pointer = mouse.take(PLACED);
        assert_eq!(pointer.moved_in_pixels(), (10.0, -5.0), "10 mode 1 pixels, 5 lines");
        assert_eq!(pointer.at, Some((100.0 / 768.0, 150.0 / 544.0)));
        assert_eq!(mouse.take(PLACED).dx, 0.0, "taken");
    }

    #[test]
    fn a_click_shorter_than_a_frame_is_seen() {
        let mut mouse = PageMouse::default();
        mouse.event("down", (200.0, 200.0), 2, false);
        mouse.event("up", (200.0, 200.0), 2, false);
        assert_eq!(mouse.take(PLACED).buttons, [false, true, false]);
        assert_eq!(mouse.take(PLACED).buttons, [false; 3]);
    }

    #[test]
    fn the_interface_keeps_its_moves_and_clicks() {
        let mut mouse = PageMouse::default();
        mouse.event("down", (200.0, 200.0), 0, true);
        mouse.moved_by((100.0, 0.0));
        let pointer = mouse.take(PLACED);
        assert_eq!((pointer.dx, pointer.buttons, pointer.at), (0.0, [false; 3], None));
        assert!(mouse.over_ui);
        assert!(!on_picture((50.0, 60.0), PLACED), "the border of the canvas");
        assert!(on_picture((100.0, 60.0), PLACED));
    }

    #[test]
    fn a_locked_pointer_is_never_over_the_interface() {
        let mut mouse = PageMouse::default();
        mouse.ask_lock();
        assert!(mouse.take_lock_request() && !mouse.take_lock_request(), "asked once");
        mouse.set_locked(true);
        mouse.event("down", (10.0, 10.0), 0, true);
        mouse.moved_by((20.0, 0.0));
        let pointer = mouse.take(PLACED);
        assert_eq!((pointer.moved_in_pixels().0, pointer.buttons[0]), (10.0, true));
        mouse.set_locked(false);
        assert_eq!(mouse.take(PLACED).buttons, [false; 3], "given back, let go");
    }
}
