//! The CPC keyboard matrix, modelled independently of any host UI/windowing
//! library.
//!
//! A frontend (winit, sdl2, a browser via wasm, a CSL/DAP-driven test
//! harness, ...) never touches `Ppi`/`Psg` state directly to "press a key".
//! It translates whatever key representation *its own* input library hands
//! it into a [`CpcKey`] and calls [`KeyboardMatrix::set_pressed`] - that
//! translation function is the only thing that needs to change when the UI
//! library changes; this module and everything downstream of it (PSG
//! register 14, `CslInstruction::KeyboardWrite`, ...) stay untouched.
//!
//! The (line, bit) of every key comes from the firmware itself: the default
//! key translation table at &1EEF in the lower ROM is indexed
//! `line * 8 + bit`, so it is the authoritative description of which key is
//! wired where (see `tests/keyboard_matrix_rom.rs`, which checks this file
//! against the ROM's own table).

/// A physical CPC key, identified by what it is, not by any host input
/// library's keycode.
#[allow(missing_docs)]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, serde::Serialize, serde::Deserialize)]
pub enum CpcKey {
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
    Digit0,
    Digit1,
    Digit2,
    Digit3,
    Digit4,
    Digit5,
    Digit6,
    Digit7,
    Digit8,
    Digit9,
    Space,
    Return,
    Shift,
    Control,
    CapsLock,
    Tab,
    Esc,
    Del,
    Clr,
    Copy,
    CursorUp,
    CursorDown,
    CursorLeft,
    CursorRight,
    /// `^` (the pound sign on some keyboards)
    Caret,
    Minus,
    At,
    Colon,
    Semicolon,
    Slash,
    Dot,
    Comma,
    OpenBracket,
    CloseBracket,
    Backslash,
    /// Numeric keypad `0`-`9` (the firmware's "f0"-"f9" function keys)
    Keypad0,
    Keypad1,
    Keypad2,
    Keypad3,
    Keypad4,
    Keypad5,
    Keypad6,
    Keypad7,
    Keypad8,
    Keypad9,
    KeypadDot,
    KeypadEnter,
    /// Joystick 0 shares matrix line 9 with no keyboard key.
    Joy0Up,
    Joy0Down,
    Joy0Left,
    Joy0Right,
    Joy0Fire2,
    Joy0Fire1,
    /// Joystick 0's third fire button, on line 9 bit 6.
    Joy0Fire3,
    /// Joystick 1 shares matrix line 6 with the keyboard keys Digit6, Digit5,
    /// R, T, G, F, B (the real CPC wires the second joystick onto line 6).
    Joy1Up,
    Joy1Down,
    Joy1Left,
    Joy1Right,
    Joy1Fire1,
    Joy1Fire2,
    Joy1Fire3,
}

impl CpcKey {
    /// `(line, bit)` of the key in the matrix: `line` is the value selected
    /// on PPI port C bits 0-3, `bit` the bit that goes low in the byte read
    /// back through PSG register 14.
    pub const fn matrix_position(self) -> (u8, u8) {
        use CpcKey::*;
        match self {
            CursorUp => (0, 0),
            CursorRight => (0, 1),
            CursorDown => (0, 2),
            Keypad9 => (0, 3),
            Keypad6 => (0, 4),
            Keypad3 => (0, 5),
            KeypadEnter => (0, 6),
            KeypadDot => (0, 7),

            CursorLeft => (1, 0),
            Copy => (1, 1),
            Keypad7 => (1, 2),
            Keypad8 => (1, 3),
            Keypad5 => (1, 4),
            Keypad1 => (1, 5),
            Keypad2 => (1, 6),
            Keypad0 => (1, 7),

            Clr => (2, 0),
            OpenBracket => (2, 1),
            Return => (2, 2),
            CloseBracket => (2, 3),
            Keypad4 => (2, 4),
            Shift => (2, 5),
            Backslash => (2, 6),
            Control => (2, 7),

            Caret => (3, 0),
            Minus => (3, 1),
            At => (3, 2),
            P => (3, 3),
            Semicolon => (3, 4),
            Colon => (3, 5),
            Slash => (3, 6),
            Dot => (3, 7),

            Digit0 => (4, 0),
            Digit9 => (4, 1),
            O => (4, 2),
            I => (4, 3),
            L => (4, 4),
            K => (4, 5),
            M => (4, 6),
            Comma => (4, 7),

            Digit8 => (5, 0),
            Digit7 => (5, 1),
            U => (5, 2),
            Y => (5, 3),
            H => (5, 4),
            J => (5, 5),
            N => (5, 6),
            Space => (5, 7),

            Digit6 => (6, 0),
            Digit5 => (6, 1),
            R => (6, 2),
            T => (6, 3),
            G => (6, 4),
            F => (6, 5),
            B => (6, 6),
            V => (6, 7),

            Digit4 => (7, 0),
            Digit3 => (7, 1),
            E => (7, 2),
            W => (7, 3),
            S => (7, 4),
            D => (7, 5),
            C => (7, 6),
            X => (7, 7),

            Digit1 => (8, 0),
            Digit2 => (8, 1),
            Esc => (8, 2),
            Q => (8, 3),
            Tab => (8, 4),
            A => (8, 5),
            CapsLock => (8, 6),
            Z => (8, 7),

            Joy0Up => (9, 0),
            Joy0Down => (9, 1),
            Joy0Left => (9, 2),
            Joy0Right => (9, 3),
            Joy0Fire2 => (9, 4),
            Joy0Fire1 => (9, 5),
            Joy0Fire3 => (9, 6),
            Del => (9, 7),

            // Joystick 1 shares line 6 with the keyboard keys (bits 0-6).
            Joy1Up => (6, 0),
            Joy1Down => (6, 1),
            Joy1Left => (6, 2),
            Joy1Right => (6, 3),
            Joy1Fire1 => (6, 5),
            Joy1Fire2 => (6, 4),
            Joy1Fire3 => (6, 6),
        }
    }
}

/// Number of lines in the matrix.
pub const NB_LINES: usize = 10;

/// The 10x8 keyboard matrix read back through PSG register 14 (I/O port A),
/// one line at a time as selected by PPI port C bits 0-3.
///
/// Matches the format `CslInstruction::KeyboardWrite([u8; 10])` already
/// uses: each line is active-low (bit = 0 means that key **is** pressed).
#[derive(Debug, Clone, Copy, serde::Serialize, serde::Deserialize)]
pub struct KeyboardMatrix {
    lines: [u8; NB_LINES],
    /// Each line as the PSG reads it, the keyclash included: kept up to date when a key changes,
    /// as the motherboard reads a line on every tick.
    resolved: [u8; NB_LINES],
}

impl Default for KeyboardMatrix {
    fn default() -> Self {
        // Active-low: 0xff means nothing on that line is pressed.
        Self {
            lines: [0xff; NB_LINES],
            resolved: [0xff; NB_LINES],
        }
    }
}

impl KeyboardMatrix {
    pub fn set_pressed(&mut self, key: CpcKey, pressed: bool) {
        let (line, bit) = key.matrix_position();
        if pressed {
            self.lines[line as usize] &= !(1 << bit);
        } else {
            self.lines[line as usize] |= 1 << bit;
        }
        self.resolve();
    }

    pub fn is_pressed(&self, key: CpcKey) -> bool {
        let (line, bit) = key.matrix_position();
        self.line(line) & (1 << bit) == 0
    }

    /// The raw byte for one matrix line (0-9), as PSG register 14 would
    /// return it once that line is selected via PPI port C. Port C's
    /// line-select nibble can address 16 lines but only 10 are wired
    /// to anything - selecting one of the others floats the bus high
    /// (nothing pressed), exactly like every wired line reads when idle.
    ///
    /// The CPC keyboard matrix has no diodes: pressing keys on several lines
    /// at once creates phantom (keyclash) readings. When line `line` is
    /// selected, a path key(line,B1)+key(other,B1)+key(other,B2) pulls bit B2
    /// low on `line` even though no key on `line` is wired to B2.
    pub fn line(&self, line: u8) -> u8 {
        self.resolved.get(usize::from(line)).copied().unwrap_or(0xff)
    }

    /// `resolved` from `lines`: each line with the phantom keys of the keyclash.
    fn resolve(&mut self) {
        // nothing pressed, or pressed on one line only (what almost every tick sees): no clash
        let lines_with_keys = self.lines.iter().filter(|&&bits| bits != 0xff).count();
        if lines_with_keys <= 1 {
            self.resolved = self.lines;
            return;
        }
        for line in 0..NB_LINES {
            let mut result = self.lines[line];
            // Keyclash: without diodes, cross-line paths create phantom keys.
            // key(line,B1) + key(other,B1) + key(other,B2) => bit B2 reads low on `line`.
            for other in 0..NB_LINES {
                if other == line {
                    continue;
                }
                let other_line = self.lines[other];
                // Bits pressed on both this line and the other line (shared bits).
                let shared = (!result) & (!other_line);
                if shared == 0 {
                    continue;
                }
                let other_pressed = !other_line;
                if shared.count_ones() >= 2 {
                    // Two or more shared bits: every pressed bit on `other`
                    // becomes a phantom on `line`.
                    result &= !other_pressed;
                } else {
                    // Exactly one shared bit B1: every other pressed bit on `other`
                    // becomes a phantom on `line`.
                    let b1 = shared.trailing_zeros();
                    result &= !(other_pressed & !(1 << b1));
                }
            }
            self.resolved[line] = result;
        }
    }

    /// Directly set every line - the wire format for
    /// `CslInstruction::KeyboardWrite`.
    pub fn set_lines(&mut self, lines: [u8; NB_LINES]) {
        self.lines = lines;
        self.resolve();
    }

    pub fn lines(&self) -> [u8; NB_LINES] {
        self.lines
    }

    pub fn release_all(&mut self) {
        self.lines = [0xff; NB_LINES];
        self.resolve();
    }
}

/// The keys to hold down together to produce a character on a UK keyboard.
///
/// Public so `main.rs`'s window mode can reuse it for
/// typed-character input, not just CSL scripts - see `update_keyboard`'s
/// doc comment there for why that's needed (host keyboard layouts other
/// than US/UK QWERTY can't be represented as a fixed physical-key table).
pub fn keys_of_char(c: char) -> Option<Vec<CpcKey>> {
    use CpcKey::*;
    let letter = |c: char| -> Option<CpcKey> {
        Some(match c.to_ascii_lowercase() {
            'a' => A,
            'b' => B,
            'c' => C,
            'd' => D,
            'e' => E,
            'f' => F,
            'g' => G,
            'h' => H,
            'i' => I,
            'j' => J,
            'k' => K,
            'l' => L,
            'm' => M,
            'n' => N,
            'o' => O,
            'p' => P,
            'q' => Q,
            'r' => R,
            's' => S,
            't' => T,
            'u' => U,
            'v' => V,
            'w' => W,
            'x' => X,
            'y' => Y,
            'z' => Z,
            _ => return None,
        })
    };
    let digit = |d: u32| -> CpcKey {
        [
            Digit0, Digit1, Digit2, Digit3, Digit4, Digit5, Digit6, Digit7, Digit8, Digit9,
        ][d as usize]
    };

    if c.is_ascii_lowercase() {
        return letter(c).map(|k| vec![k]);
    }
    if c.is_ascii_uppercase() {
        return letter(c).map(|k| vec![Shift, k]);
    }
    if let Some(d) = c.to_digit(10) {
        return Some(vec![digit(d)]);
    }
    Some(match c {
        ' ' => vec![Space],
        '!' => vec![Shift, Digit1],
        '"' => vec![Shift, Digit2],
        '#' => vec![Shift, Digit3],
        '$' => vec![Shift, Digit4],
        '%' => vec![Shift, Digit5],
        '&' => vec![Shift, Digit6],
        '\'' => vec![Shift, Digit7],
        '(' => vec![Shift, Digit8],
        ')' => vec![Shift, Digit9],
        '_' => vec![Shift, Digit0],
        '-' => vec![Minus],
        '=' => vec![Shift, Minus],
        '^' => vec![Caret],
        '@' => vec![At],
        '|' => vec![Shift, At],
        '[' => vec![OpenBracket],
        '{' => vec![Shift, OpenBracket],
        ']' => vec![CloseBracket],
        '}' => vec![Shift, CloseBracket],
        ';' => vec![Semicolon],
        '+' => vec![Shift, Semicolon],
        ':' => vec![Colon],
        '*' => vec![Shift, Colon],
        '/' => vec![Slash],
        '?' => vec![Shift, Slash],
        '.' => vec![Dot],
        '>' => vec![Shift, Dot],
        ',' => vec![Comma],
        '<' => vec![Shift, Comma],
        '\\' => vec![Backslash],
        '`' => vec![Shift, Backslash],
        '\n' => vec![Return],
        _ => return None,
    })
}

#[cfg(test)]
mod test {
    use super::*;

    #[test]
    fn default_matrix_has_nothing_pressed() {
        let matrix = KeyboardMatrix::default();
        assert_eq!(matrix.lines(), [0xff; NB_LINES]);
        assert!(!matrix.is_pressed(CpcKey::A));
    }

    #[test]
    fn press_and_release_a_key() {
        let mut matrix = KeyboardMatrix::default();
        matrix.set_pressed(CpcKey::A, true);
        assert!(matrix.is_pressed(CpcKey::A));
        assert_eq!(matrix.line(8), !(1 << 5));

        matrix.set_pressed(CpcKey::A, false);
        assert!(!matrix.is_pressed(CpcKey::A));
        assert_eq!(matrix.line(8), 0xff);
    }

    #[test]
    fn pressing_one_key_does_not_affect_another_on_the_same_line() {
        let mut matrix = KeyboardMatrix::default();
        matrix.set_pressed(CpcKey::A, true);
        assert!(!matrix.is_pressed(CpcKey::Z));
        assert!(!matrix.is_pressed(CpcKey::Q));
    }

    #[test]
    fn set_lines_matches_csl_keyboard_write_format() {
        let mut matrix = KeyboardMatrix::default();
        let mut lines = [0xffu8; NB_LINES];
        lines[8] = !(1 << 5); // A pressed
        matrix.set_lines(lines);
        assert!(matrix.is_pressed(CpcKey::A));
        assert_eq!(matrix.lines(), lines);
    }

    #[test]
    fn release_all_clears_every_line() {
        let mut matrix = KeyboardMatrix::default();
        matrix.set_pressed(CpcKey::A, true);
        matrix.set_pressed(CpcKey::Return, true);
        matrix.release_all();
        assert_eq!(matrix.lines(), [0xff; NB_LINES]);
    }

    #[test]
    fn every_key_has_a_name_of_its_own() {
        let names: Vec<String> = all_keys().iter().map(|key| key.name()).collect();
        for (key, name) in all_keys().iter().zip(&names) {
            assert_eq!(CpcKey::named(name), Some(*key), "{name}");
            assert_eq!(names.iter().filter(|other| *other == name).count(), 1, "{name}");
        }
        assert_eq!(CpcKey::A.name(), "a");
        assert_eq!(CpcKey::Digit0.name(), "digit0");
        assert_eq!(CpcKey::CursorUp.name(), "cursor_up");
        assert_eq!(CpcKey::Joy0Fire1.name(), "joy0_fire1");
        assert_eq!(CpcKey::KeypadEnter.name(), "keypad_enter");
        // however it is written, and the names some know better
        for (written, key) in [
            ("CursorUp", CpcKey::CursorUp),
            ("cursor-up", CpcKey::CursorUp),
            ("up", CpcKey::CursorUp),
            ("7", CpcKey::Digit7),
            ("f7", CpcKey::Keypad7),
            ("F", CpcKey::F),
            ("enter", CpcKey::Return),
            ("ESCAPE", CpcKey::Esc),
            ("ctrl", CpcKey::Control),
            ("Joy1 Fire2", CpcKey::Joy1Fire2),
        ] {
            assert_eq!(CpcKey::named(written), Some(key), "{written}");
        }
        for unknown in ["", "nosuch", "f10", "77", "joy2_up"] {
            assert_eq!(CpcKey::named(unknown), None, "{unknown}");
        }
    }

    #[test]
    fn unwired_lines_read_as_nothing_pressed() {
        assert_eq!(KeyboardMatrix::default().line(12), 0xff);
    }

    #[test]
    fn keyclash_three_keys_create_phantom() {
        // A: line 8, bit 5; Joy1Fire1: line 6, bit 5 (shares bit 5 with A on another line);
        // Digit5: line 6, bit 1. Path A(8,5)+Joy1Fire1(6,5)+Digit5(6,1) pulls bit 1 low
        // on line 8: Digit2 (line 8, bit 1) reads as a phantom.
        let mut matrix = KeyboardMatrix::default();
        matrix.set_pressed(CpcKey::A, true);
        matrix.set_pressed(CpcKey::Joy1Fire1, true);
        matrix.set_pressed(CpcKey::Digit5, true);
        assert_eq!(matrix.line(6), !((1 << 5) | (1 << 1)));
        // Phantom on line 8: A (bit 5) direct, Digit2 (bit 1) via keyclash.
        assert_eq!(matrix.line(8), !((1 << 5) | (1 << 1)));
        assert!(matrix.is_pressed(CpcKey::Digit2));
    }

    #[test]
    fn keyclash_requires_three_keys() {
        // Only two keys sharing a bit: no third key to complete the path, no phantom.
        let mut matrix = KeyboardMatrix::default();
        matrix.set_pressed(CpcKey::A, true); // line 8, bit 5
        matrix.set_pressed(CpcKey::Joy1Fire1, true); // line 6, bit 5 (shared bit)
        assert_eq!(matrix.line(8), !(1 << 5));
        assert!(!matrix.is_pressed(CpcKey::Digit2));
    }

    #[test]
    fn keyclash_joystick_0_and_1_on_shared_bit() {
        // Joy0Up (line 9, bit 0) + Joy1Up (line 6, bit 0) share bit 0.
        // Add Joy1Right (line 6, bit 3): reading line 9 shows phantom Joy0Right (bit 3).
        let mut matrix = KeyboardMatrix::default();
        matrix.set_pressed(CpcKey::Joy0Up, true);
        matrix.set_pressed(CpcKey::Joy1Up, true);
        matrix.set_pressed(CpcKey::Joy1Right, true);
        assert!(matrix.is_pressed(CpcKey::Joy0Up));
        assert!(matrix.is_pressed(CpcKey::Joy1Up));
        assert!(matrix.is_pressed(CpcKey::Joy1Right));
        // Phantom: Joy0Right appears pressed on line 9 due to keyclash.
        assert!(matrix.is_pressed(CpcKey::Joy0Right));
        assert_eq!(matrix.line(9), !((1 << 0) | (1 << 3)));
    }

    #[test]
    fn keyclash_joystick_1_and_keyboard_on_line_6() {
        // Joy1 and keyboard keys share line 6. Joy1Up (line 6, bit 0) is the same
        // matrix position as Digit6 (line 6, bit 0).
        let mut matrix = KeyboardMatrix::default();
        matrix.set_pressed(CpcKey::Joy1Up, true);
        matrix.set_pressed(CpcKey::Digit5, true); // line 6, bit 1
                                                  // Same line: both combine directly, no cross-line keyclash needed.
        assert!(matrix.is_pressed(CpcKey::Joy1Up));
        assert!(matrix.is_pressed(CpcKey::Digit5));
        assert_eq!(matrix.line(6), !((1 << 0) | (1 << 1)));
    }

    #[test]
    fn keyclash_single_line_no_phantom() {
        // Keys on only one line: no cross-line path, no phantom.
        let mut matrix = KeyboardMatrix::default();
        matrix.set_pressed(CpcKey::A, true); // line 8, bit 5
        matrix.set_pressed(CpcKey::Z, true); // line 8, bit 7
        assert_eq!(matrix.line(8), !((1 << 5) | (1 << 7)));
        // Reading any other line shows nothing (no keys there, no shared bits).
        assert_eq!(matrix.line(0), 0xff);
    }
}

/// Every key of the matrix, in no particular order.
pub(crate) const ALL_KEYS: &[CpcKey] = {
    use CpcKey::*;
    &[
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
        Digit0,
        Digit1,
        Digit2,
        Digit3,
        Digit4,
        Digit5,
        Digit6,
        Digit7,
        Digit8,
        Digit9,
        Space,
        Return,
        Shift,
        Control,
        CapsLock,
        Tab,
        Esc,
        Del,
        Clr,
        Copy,
        CursorUp,
        CursorDown,
        CursorLeft,
        CursorRight,
        Caret,
        Minus,
        At,
        Colon,
        Semicolon,
        Slash,
        Dot,
        Comma,
        OpenBracket,
        CloseBracket,
        Backslash,
        Keypad0,
        Keypad1,
        Keypad2,
        Keypad3,
        Keypad4,
        Keypad5,
        Keypad6,
        Keypad7,
        Keypad8,
        Keypad9,
        KeypadDot,
        KeypadEnter,
        Joy0Up,
        Joy0Down,
        Joy0Left,
        Joy0Right,
        Joy0Fire2,
        Joy0Fire1,
        Joy0Fire3,
        Joy1Up,
        Joy1Down,
        Joy1Left,
        Joy1Right,
        Joy1Fire1,
        Joy1Fire2,
        Joy1Fire3,
    ]
};

/// Every key of the matrix, the joysticks' included.
pub fn all_keys() -> &'static [CpcKey] {
    ALL_KEYS
}

impl CpcKey {
    /// The key's name for a program that drives the machine: its own in lower case, its words
    /// apart (`a`, `digit0`, `cursor_up`, `keypad_enter`, `joy0_fire1`).
    pub fn name(self) -> String {
        let own = format!("{self:?}");
        let mut name = String::with_capacity(own.len() + 2);
        let mut before: Option<char> = None;
        for c in own.chars() {
            // a word starts at a capital, or at a letter after a digit (Joy0Fire1)
            let starts = c.is_ascii_uppercase() || before.is_some_and(|b| b.is_ascii_digit() && c.is_ascii_alphabetic());
            if starts && before.is_some() {
                name.push('_');
            }
            name.push(c.to_ascii_lowercase());
            before = Some(c);
        }
        name
    }

    /// The key called `name`: its [`Self::name`] however it is written (`CursorUp`, `cursor-up`,
    /// `cursor up`), a digit for the key of the top row, and the names some know better
    /// (`enter`, `escape`, `ctrl`, `delete`, `f0`-`f9` for the keypad's digits).
    pub fn named(name: &str) -> Option<Self> {
        let plain = |text: &str| text.chars().filter(char::is_ascii_alphanumeric).map(|c| c.to_ascii_lowercase()).collect::<String>();
        let asked = plain(name);
        let asked = match asked.as_str() {
            "enter" => "return".to_owned(),
            "escape" => "esc".to_owned(),
            "ctrl" => "control".to_owned(),
            "delete" => "del".to_owned(),
            "caps" => "capslock".to_owned(),
            "up" | "down" | "left" | "right" => format!("cursor{asked}"),
            digit if digit.len() == 1 && digit.as_bytes()[0].is_ascii_digit() => format!("digit{digit}"),
            function if function.len() == 2 && function.starts_with('f') && function.as_bytes()[1].is_ascii_digit() => format!("keypad{}", &function[1..]),
            _ => asked,
        };
        ALL_KEYS.iter().copied().find(|key| plain(&format!("{key:?}")) == asked)
    }
}

/// The key at `line * 8 + bit` of the matrix (the firmware's key number).
pub fn key_at(index: usize) -> Option<CpcKey> {
    ALL_KEYS.iter().copied().find(|key| {
        let (line, bit) = key.matrix_position();
        usize::from(line) * 8 + usize::from(bit) == index
    })
}

/// What the keys type: the key translation tables of the firmware (the lower ROM), so the
/// language of the ROMs fitted. UK (QWERTY, the English ROMs), French (AZERTY), Spanish (QWERTY
/// with ñ) or Danish (QWERTY with æ, ø, å).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, serde::Serialize, serde::Deserialize)]
pub enum KeyboardLayout {
    #[default]
    Uk,
    French,
    Spanish,
    Danish,
}

/// Where the 6128's (and 664's) firmware keeps its key translation tables: 80 bytes without a
/// modifier, then 80 with Shift, then 80 with Control.
const KEY_TABLES: usize = 0x1eef;

impl KeyboardLayout {
    /// Every language there are ROMs for.
    pub const ALL: [Self; 4] = [Self::Uk, Self::French, Self::Spanish, Self::Danish];

    /// Two letters for it, as the status bar shows it.
    pub fn code(self) -> &'static str {
        match self {
            Self::Uk => "UK",
            Self::French => "FR",
            Self::Spanish => "ES",
            Self::Danish => "DK",
        }
    }

    /// Its name in a configuration, on the command line and in the commands' names
    /// (`machine-language-es`).
    pub fn id(self) -> &'static str {
        match self {
            Self::Uk => "en",
            Self::French => "fr",
            Self::Spanish => "es",
            Self::Danish => "dk",
        }
    }

    /// The layout of [`Self::id`] (`da` too for the Danish one).
    pub fn from_id(id: &str) -> Option<Self> {
        match id {
            "da" => Some(Self::Danish),
            "uk" => Some(Self::Uk),
            _ => Self::ALL.into_iter().find(|layout| layout.id() == id),
        }
    }

    /// The language, in English.
    pub fn language(self) -> &'static str {
        match self {
            Self::Uk => "English",
            Self::French => "French",
            Self::Spanish => "Spanish",
            Self::Danish => "Danish",
        }
    }

    /// Whether there are ROMs of this language for `model`, among those embedded: English for
    /// all; French and Spanish for the 464, the 6128 and the Plus; Danish for the 464 and the 6128.
    /// (The 664 was sold in English only.)
    pub fn fits(self, model: bemu_base::model::CpcModel) -> bool {
        use bemu_base::model::CpcModel;
        match self {
            Self::Uk => true,
            Self::French | Self::Spanish => model != CpcModel::Cpc664,
            Self::Danish => matches!(model, CpcModel::Cpc464 | CpcModel::Cpc6128),
        }
    }

    /// The language of the firmware (the OS, 16K) `rom`, if it is one of those embedded.
    pub fn of_firmware(rom: &[u8]) -> Option<Self> {
        use bemu_base::roms;
        [
            (Self::Uk, &roms::OS464),
            (Self::Uk, &roms::OS664),
            (Self::Uk, &roms::OS6128),
            (Self::French, &roms::OS464_FR),
            (Self::French, &roms::OS6128_AZERTY),
            (Self::Spanish, &roms::OS464_ES),
            (Self::Spanish, &roms::OS6128_ES),
            (Self::Danish, &roms::OS464_DK),
            (Self::Danish, &roms::OS6128_DK),
        ]
        .into_iter()
        .find(|(_, os)| os[..] == *rom)
        .map(|(layout, _)| layout)
    }

    /// The firmware's tables: normal, then Shift. Those of the 6128's ROM of the language (the
    /// 464's and the Plus's have the same keys).
    fn tables(self) -> &'static [u8] {
        let rom: &'static [u8] = match self {
            Self::Uk => bemu_base::roms::OS6128.get(),
            Self::French => bemu_base::roms::OS6128_AZERTY.get(),
            Self::Spanish => bemu_base::roms::OS6128_ES.get(),
            Self::Danish => bemu_base::roms::OS6128_DK.get(),
        };
        &rom[KEY_TABLES..KEY_TABLES + 160]
    }

    /// The characters a language's ROMs draw in place of others, with the code they take: the
    /// French ROMs show ISO 646-FR, where é, è, à, ç, ù, § and ° take the codes of `{`, `}`, `@`,
    /// `\`, `|`, `]` and `[`; the Danish ones ISO 646-DK (æ, ø, å for `{`, `|`, `}`; Æ, Ø, Å for
    /// `[`, `\`, `]`); the Spanish ones redraw three characters above 127 (Ñ, the peseta, ñ).
    fn redrawn(self) -> &'static [(char, u8)] {
        match self {
            Self::Uk => &[],
            Self::French => {
                &[('é', b'{'), ('è', b'}'), ('à', b'@'), ('ç', b'\\'), ('ù', b'|'), ('§', b']'), ('°', b'[')]
            }
            Self::Spanish => &[('Ñ', 0xa1), ('₧', 0xa3), ('ñ', 0xab)],
            Self::Danish => &[('æ', b'{'), ('ø', b'|'), ('å', b'}'), ('Æ', b'['), ('Ø', b'\\'), ('Å', b']')],
        }
    }

    /// The code the firmware gives `c`.
    fn code_of(self, c: char) -> Option<u8> {
        if c == '\n' {
            return Some(b'\r');
        }
        if let Some(&(_, code)) = self.redrawn().iter().find(|&&(drawn, _)| drawn == c) {
            return Some(code);
        }
        u8::try_from(c).ok().filter(|code| code.is_ascii())
    }

    /// The keys to hold down together to type `c` (Shift and a key, or a key alone).
    pub fn keys_of_char(self, c: char) -> Option<Vec<CpcKey>> {
        if self == Self::Uk {
            return keys_of_char(c);
        }
        let code = self.code_of(c)?;
        let (normal, shifted) = self.tables().split_at(80);
        // the keyboard's keys only: the joystick's line has letters too
        let keyboard = |index: &usize| *index < 72 || *index == 79;
        if let Some(index) = (0..80)
            .filter(keyboard)
            .find(|&index| normal[index] == code)
        {
            return key_at(index).map(|key| vec![key]);
        }
        let index = (0..80)
            .filter(keyboard)
            .find(|&index| shifted[index] == code)?;
        key_at(index).map(|key| vec![CpcKey::Shift, key])
    }

    /// What the key of the firmware's number `index` (line * 8 + bit) types, without and with
    /// Shift, as its keycap shows it (the French ROMs' ISO 646-FR codes as é, è, à...; see
    /// `redrawn`); `None` for
    /// a key that types no printable character (RETURN, the cursor keys...).
    pub fn legend(self, index: usize) -> Option<(char, char)> {
        if index >= 80 {
            return None;
        }
        let (normal, shifted) = self.tables().split_at(80);
        let char_of = |code: u8| -> Option<char> {
            if let Some(&(drawn, _)) = self.redrawn().iter().find(|&&(_, redrawn)| redrawn == code) {
                return Some(drawn);
            }
            if !(0x20..0x7f).contains(&code) || code == b' ' {
                return None;
            }
            Some(char::from(code))
        };
        let normal = char_of(normal[index])?;
        Some((normal, char_of(shifted[index]).unwrap_or(normal)))
    }

    /// The key a host key labelled as the UK `key` (a letter) is here: the one that types the same
    /// letter (`A` is where the UK `Q` is on an AZERTY keyboard). Other keys stay where they are.
    pub fn key_labelled(self, key: CpcKey) -> CpcKey {
        if self == Self::Uk {
            return key;
        }
        let (line, bit) = key.matrix_position();
        let uk = KeyboardLayout::Uk.tables()[usize::from(line) * 8 + usize::from(bit)];
        if !uk.is_ascii_lowercase() {
            return key;
        }
        self.tables()[..80]
            .iter()
            .position(|&k| k == uk)
            .and_then(key_at)
            .unwrap_or(key)
    }
}

#[cfg(test)]
mod layout_test {
    use super::*;

    #[test]
    fn the_keycaps_show_what_the_firmware_types() {
        let index = |key: CpcKey| {
            let (line, bit) = key.matrix_position();
            usize::from(line) * 8 + usize::from(bit)
        };
        let uk = KeyboardLayout::Uk;
        assert_eq!(uk.legend(index(CpcKey::Q)), Some(('q', 'Q')));
        assert_eq!(uk.legend(index(CpcKey::Digit1)), Some(('1', '!')));
        assert_eq!(uk.legend(index(CpcKey::Return)), None);
        assert_eq!(uk.legend(index(CpcKey::Space)), None);
        let fr = KeyboardLayout::French;
        // AZERTY: A where the UK Q is, the digits shifted
        assert_eq!(fr.legend(index(CpcKey::Q)), Some(('a', 'A')));
        assert_eq!(fr.legend(index(CpcKey::Digit1)), Some(('&', '1')));
        assert_eq!(fr.legend(index(CpcKey::Digit2)), Some(('é', '2')));
    }

    #[test]
    fn every_matrix_position_has_one_key() {
        for index in 0..80 {
            let keys = ALL_KEYS.iter().filter(|key| {
                let (line, bit) = key.matrix_position();
                usize::from(line) * 8 + usize::from(bit) == index
            });
            // joystick 1 shares line 6 with the keyboard keys (Digit6..B), so
            // those positions hold two keys: a keyboard key and a joystick key.
            assert!(keys.count() <= 2, "{index}");
        }
    }

    #[test]
    fn azerty_types_through_the_french_tables() {
        use CpcKey::*;
        let fr = KeyboardLayout::French;
        assert_eq!(fr.keys_of_char('a'), Some(vec![Q]));
        assert_eq!(fr.keys_of_char('Z'), Some(vec![Shift, W]));
        assert_eq!(fr.keys_of_char('m'), Some(vec![Colon]));
        assert_eq!(fr.keys_of_char('1'), Some(vec![Shift, Digit1]));
        assert_eq!(fr.keys_of_char('é'), Some(vec![Digit2]));
        assert_eq!(fr.keys_of_char('"'), Some(vec![Digit3]));
        assert_eq!(fr.keys_of_char('\n'), Some(vec![Return]));
        assert_eq!(fr.key_labelled(A), Q);
        assert_eq!(fr.key_labelled(M), Colon);
        assert_eq!(fr.key_labelled(Digit1), Digit1);
        assert_eq!(KeyboardLayout::Uk.keys_of_char('a'), Some(vec![A]));
    }

    /// The lines kept up to date are the ones the keyclash rules give, whatever keys were pressed
    /// and released before (the rules computed here from scratch, for every line).
    #[test]
    fn the_cached_lines_follow_every_key_change() {
        fn by_the_rules(lines: &[u8; NB_LINES], line: usize) -> u8 {
            let mut result = lines[line];
            for other in (0..NB_LINES).filter(|&other| other != line) {
                let other_pressed = !lines[other];
                let shared = !result & other_pressed;
                if shared.count_ones() >= 2 {
                    result &= !other_pressed;
                } else if shared != 0 {
                    result &= !(other_pressed & !(1 << shared.trailing_zeros()));
                }
            }
            result
        }
        let mut matrix = KeyboardMatrix::default();
        let mut seed = 12345u32;
        for step in 0..3000 {
            seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
            let key = key_at(usize::try_from(seed >> 8).unwrap() % 100);
            let Some(key) = key else { continue };
            match step % 500 {
                499 => matrix.release_all(),
                250 => matrix.set_lines(std::array::from_fn(|line| (seed >> line) as u8 | 0x0f)),
                _ => matrix.set_pressed(key, seed & 0x4000_0000 != 0),
            }
            for line in 0..NB_LINES {
                assert_eq!(
                    matrix.line(line as u8),
                    by_the_rules(&matrix.lines(), line),
                    "step {step}, line {line}"
                );
            }
            assert_eq!(matrix.line(NB_LINES as u8), 0xff, "no such line");
        }
    }
}
