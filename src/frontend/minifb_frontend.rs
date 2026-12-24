//! [`Frontend`](super::Frontend) on minifb.

use super::Frontend;
use bemu::commands::{ChordKey, KeyPressed, Modifier, Press, Shortcuts, Taken};
use bemu::input::{HostInput, HostKey, HostLayout, HostPlaces};
use bemu::joystick::Joysticks;
use minifb::{InputCallback, Key, Window, WindowOptions};
use std::cell::RefCell;
use std::rc::Rc;

/// Characters typed, as resolved by the OS under the active layout and
/// modifiers (`Xutf8LookupString` on X11). A `Clone` handle sharing the same
/// queue, since minifb needs to own a boxed callback while the frontend also
/// drains it.
#[derive(Default, Clone)]
struct CharQueue(Rc<RefCell<Vec<char>>>);

impl InputCallback for CharQueue {
    fn add_char(&mut self, uni_char: u32) {
        // Code points that are not valid characters should not happen.
        if let Some(c) = char::from_u32(uni_char) {
            self.0.borrow_mut().push(c);
        }
    }
}

pub struct MinifbFrontend {
    window: Window,
    typed: CharQueue,
    /// Where the keys are, on Linux: minifb names them after the host's layout there (X11's
    /// and Wayland's symbols); Windows' scancodes and macOS's key codes are places already.
    /// `None`: the layout not given.
    places: Option<HostPlaces>,
    /// Right Alt, the emulator's modifier.
    modifier: Modifier,
    shortcuts: Shortcuts,
    presses: Vec<Press>,
    /// The keys down at the last poll, and those the shortcuts took, until they are up.
    last: Vec<Key>,
    taken: Vec<Key>,
}

impl MinifbFrontend {
    /// `host_layout`: the host keyboard's, for the positional keyboard on Linux.
    pub fn open(
        title: &str,
        width: usize,
        height: usize,
        host_layout: Option<HostLayout>,
    ) -> Result<Self, String> {
        let mut window = Window::new(
            title,
            width,
            height,
            WindowOptions {
                resize: true,
                ..WindowOptions::default()
            },
        )
        .map_err(|e| format!("failed to open a window: {e}"))?;
        let typed = CharQueue::default();
        window.set_input_callback(Box::new(typed.clone()));
        Ok(Self {
            window,
            typed,
            places: host_layout.map(HostPlaces::new),
            modifier: Modifier::default(),
            shortcuts: Shortcuts::default(),
            presses: Vec::new(),
            last: Vec::new(),
            taken: Vec::new(),
        })
    }
}

impl MinifbFrontend {
    /// The keys pressed since the last poll that are the shortcuts'.
    fn shortcuts(&mut self, keys: &[Key], typed: &mut Vec<char>) {
        let last = std::mem::replace(&mut self.last, keys.to_vec());
        self.taken.retain(|key| keys.contains(key));
        if keys.contains(&Key::RightAlt) {
            self.modifier.press();
        } else {
            // (no menus here for the modifier alone)
            self.modifier.release();
        }
        let shift = keys.contains(&Key::LeftShift) || keys.contains(&Key::RightShift);
        let modifies = [Key::RightAlt, Key::LeftShift, Key::RightShift, Key::LeftCtrl, Key::RightCtrl];
        for key in keys.iter().filter(|key| !last.contains(key) && !modifies.contains(key)) {
            let name = format!("{key:?}");
            let pressed = KeyPressed {
                key: ChordKey::named(name.strip_prefix("Key").unwrap_or(&name)),
                shift,
                typed: typed.last().copied(),
                on_picture: true,
                in_field: false,
                asked: false,
            };
            match self.modifier.take(pressed, &self.shortcuts) {
                Taken::No => continue,
                Taken::Chord(chord) => {
                    typed.pop();
                    self.presses.push(Press::Chord { chord, on_picture: true });
                }
                Taken::Dropped => drop(typed.pop()),
                Taken::Character(_) => {}
            }
            self.taken.push(*key);
        }
    }
}

impl Frontend for MinifbFrontend {
    fn set_shortcuts(&mut self, shortcuts: &Shortcuts, _asked: bool) {
        self.shortcuts = shortcuts.clone();
    }

    fn take_presses(&mut self) -> Vec<Press> {
        std::mem::take(&mut self.presses)
    }

    /// Until the window is closed.
    fn is_open(&self) -> bool {
        self.window.is_open()
    }

    fn set_target_fps(&mut self, fps: usize) {
        self.window.set_target_fps(fps);
    }

    fn knows_key_places(&self) -> bool {
        !NAMES_BY_LAYOUT || self.places.is_some()
    }

    fn set_host_layout(&mut self, layout: Option<HostLayout>) {
        self.places = layout.map(HostPlaces::new);
    }

    fn poll_input(&mut self) -> HostInput {
        let mut typed = std::mem::take(&mut *self.typed.0.borrow_mut());
        let keys = self.window.get_keys();
        self.shortcuts(&keys, &mut typed);
        let down: Vec<HostKey> = keys
            .into_iter()
            .filter(|key| !self.taken.contains(key))
            .filter_map(host_key)
            .collect();
        let placed = match &mut self.places {
            Some(places) if NAMES_BY_LAYOUT => places.places(&down, &typed),
            _ => down.clone(),
        };
        HostInput {
            down,
            typed,
            repeated: Vec::new(),
            placed,
            joysticks: Joysticks::default(),
            mouse: Default::default(),
        }
    }

    fn present(&mut self, pixels: &[u32], (width, height): (usize, usize)) -> Result<(), String> {
        self.window
            .update_with_buffer(pixels, width, height)
            .map_err(|e| format!("failed to redraw the window: {e}"))
    }
}

/// Whether minifb names the keys after the host's layout (Linux: the keys' symbols), rather
/// than by their places (Windows' scancodes, macOS's key codes).
const NAMES_BY_LAYOUT: bool = !cfg!(any(target_os = "windows", target_os = "macos"));

/// Lists keys named the same in minifb's `Key` and `HostKey`.
macro_rules! same_names {
    ($($name:ident),* $(,)?) => {
        fn host_key(key: Key) -> Option<HostKey> {
            match key {
                $(Key::$name => Some(HostKey::$name),)*
                _ => None
            }
        }
    };
}

same_names!(
    A,
    B,
    C,
    D,
    E,
    F,
    G,
    H,
    I,
    J,
    K,
    L,
    M,
    N,
    O,
    P,
    Q,
    R,
    S,
    T,
    U,
    V,
    W,
    X,
    Y,
    Z,
    Key0,
    Key1,
    Key2,
    Key3,
    Key4,
    Key5,
    Key6,
    Key7,
    Key8,
    Key9,
    Space,
    Enter,
    LeftShift,
    RightShift,
    LeftCtrl,
    RightCtrl,
    LeftAlt,
    CapsLock,
    Tab,
    Escape,
    Backspace,
    Delete,
    Up,
    Down,
    Left,
    Right,
    Minus,
    LeftBracket,
    RightBracket,
    Backslash,
    Semicolon,
    Apostrophe,
    Comma,
    Period,
    Slash,
    Backquote,
    Equal,
    NumPad0,
    NumPad1,
    NumPad2,
    NumPad3,
    NumPad4,
    NumPad5,
    NumPad6,
    NumPad7,
    NumPad8,
    NumPad9,
    NumPadDot,
    NumPadEnter,
    F4,
    F5,
    F6,
    F7,
    F8,
    F9,
    F10,
);
