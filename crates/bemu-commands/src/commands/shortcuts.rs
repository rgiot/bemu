//! The keyboard shortcuts: a chord of the emulator's modifier (right Alt, a key the CPC has
//! not) and a key, the commands they run (`crates/bemu-commands/menu-ui.csv`, changed in the Keyboard shortcuts
//! window), and what a host does with a key pressed. See `doc/SHORTCUTS.md`.

use std::collections::BTreeMap;
use std::fmt;
use std::sync::{Arc, OnceLock};

use serde_json::{json, Value};

use super::{spec, COMMANDS};

/// The keys of the chords. The letters are the layout's, the digits their row's places (an
/// AZERTY host types them with Shift).
const KEYS: [&str; 56] = [
    "F1", "F2", "F3", "F4", "F5", "F6", "F7", "F8", "F9", "F10", "F11", "F12", "Enter", "Insert", "Home",
    "End", "PageUp", "PageDown", "Pause", "Space", "0", "1", "2", "3", "4", "5", "6", "7", "8", "9", "A", "B",
    "C", "D", "E", "F", "G", "H", "I", "J", "K", "L", "M", "N", "O", "P", "Q", "R", "S", "T", "U", "V", "W",
    "X", "Y", "Z",
];

/// A key of a chord.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct ChordKey(u8);

impl ChordKey {
    /// `F1` to `F12`, `Enter`, `Pause`, a digit or a letter (any case)...
    pub fn named(name: &str) -> Option<Self> {
        KEYS.iter()
            .position(|key| key.eq_ignore_ascii_case(name))
            .map(|index| Self(index as u8))
    }

    pub fn name(self) -> &'static str {
        KEYS[usize::from(self.0)]
    }

    /// Whether the key types a character (Space too): a field's, with or without a picture.
    fn types(self) -> bool {
        self.name().len() == 1 || self.name() == "Space"
    }

    /// Whether the key alone may be a shortcut on the CPC's picture: the CPC has none of it.
    /// F1 to F10 are its numeric keys.
    fn free(self) -> bool {
        matches!(
            self.name(),
            "F11" | "F12" | "Insert" | "Home" | "End" | "PageUp" | "PageDown" | "Pause"
        )
    }

    /// Whether the system or the browser keeps the key alone for itself.
    fn hosts(self) -> bool {
        match self.name() {
            "F11" => cfg!(any(target_os = "macos", target_arch = "wasm32")),
            "F12" => cfg!(target_arch = "wasm32"),
            _ => false,
        }
    }
}

/// A key chord: the emulator's modifier, Shift, a key. Written `Emu+Shift+F5`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct Chord {
    pub emu: bool,
    pub shift: bool,
    pub key: ChordKey,
}

/// The emulator's modifier as its key is called.
const MODIFIER: &str = if cfg!(target_os = "macos") { "Right Option" } else { "Right Alt" };

impl Chord {
    pub fn parse(text: &str) -> Option<Self> {
        let (mut emu, mut shift, mut key) = (false, false, None);
        for part in text.split('+').map(str::trim) {
            match part {
                "Emu" => emu = true,
                "Shift" => shift = true,
                name if key.is_none() => key = Some(ChordKey::named(name)?),
                _ => return None,
            }
        }
        Some(Self { emu, shift, key: key? })
    }

    /// The chord a shortcut can be: with the modifier unless its key is one the CPC has not.
    pub fn bindable(self) -> Self {
        Self {
            emu: self.emu || !self.key.free() || self.key.hosts(),
            ..self
        }
    }

    /// As the keyboard says it: in a window without the CPC's picture (`bare`), without the
    /// modifier where it is not needed.
    pub fn shown(self, bare: bool) -> String {
        let emu = self.emu && !(bare && !self.key.types() && !self.key.hosts());
        let shift = if self.shift { "Shift+" } else { "" };
        let modifier = if emu { format!("{MODIFIER}+") } else { String::new() };
        format!("{modifier}{shift}{}", self.key.name())
    }
}

/// As the settings have it.
impl fmt::Display for Chord {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        let emu = if self.emu { "Emu+" } else { "" };
        let shift = if self.shift { "Shift+" } else { "" };
        write!(f, "{emu}{shift}{}", self.key.name())
    }
}

/// `Emu+F5, Emu+F8`: its chords (none: an empty text), `None` when one is not a chord.
pub fn parse_chords(text: &str) -> Option<Vec<Chord>> {
    text.split(',')
        .map(str::trim)
        .filter(|chord| !chord.is_empty())
        .map(|chord| Chord::parse(chord).map(Chord::bindable))
        .collect()
}

/// The chords of each command by default, those the system keeps for itself left out.
fn defaults() -> &'static BTreeMap<&'static str, Vec<Chord>> {
    static DEFAULTS: OnceLock<BTreeMap<&'static str, Vec<Chord>>> = OnceLock::new();
    DEFAULTS.get_or_init(|| {
        let mut defaults: BTreeMap<&'static str, Vec<Chord>> = BTreeMap::new();
        for spec in COMMANDS {
            let Some(chords) = spec.shortcut else { continue };
            let chords = chords
                .split(',')
                .filter_map(Chord::parse)
                .filter(|chord| chord.emu || !chord.key.hosts())
                .collect();
            defaults.insert(spec.id, chords);
        }
        defaults
    })
}

/// The shortcuts of the commands: by default, but the ones changed.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Shortcuts {
    changed: Arc<BTreeMap<&'static str, Vec<Chord>>>,
}

impl Shortcuts {
    /// The chords of command `id`.
    pub fn of(&self, id: &str) -> &[Chord] {
        self.changed
            .get(id)
            .or_else(|| defaults().get(id))
            .map_or(&[], Vec::as_slice)
    }

    /// Whether the chords of command `id` are not the default ones.
    pub fn is_changed(&self, id: &str) -> bool {
        self.changed.contains_key(id)
    }

    /// The command of `chord`.
    pub fn holder(&self, chord: Chord) -> Option<&'static str> {
        COMMANDS
            .iter()
            .map(|spec| spec.id)
            .find(|id| self.of(id).contains(&chord))
    }

    /// The command the keys pressed run: on the CPC's picture the chord itself; elsewhere the
    /// keys are not the CPC's, and those that type nothing need no modifier.
    pub fn command(&self, chord: Chord, on_picture: bool) -> Option<&'static str> {
        self.holder(chord).or_else(|| {
            (!on_picture && !chord.emu && !chord.key.types() && !chord.key.hosts())
                .then(|| self.holder(Chord { emu: true, ..chord }))
                .flatten()
        })
    }

    /// Give command `id` these chords; a chord is taken from the command that had it.
    pub fn set(&mut self, id: &'static str, chords: Vec<Chord>) {
        for chord in &chords {
            while let Some(holder) = self.holder(*chord).filter(|holder| *holder != id) {
                let left = self.of(holder).iter().copied().filter(|c| c != chord).collect();
                self.write(holder, left);
            }
        }
        self.write(id, chords);
    }

    /// The default chords of command `id` again, taken from the commands that have them.
    pub fn reset(&mut self, id: &'static str) {
        self.set(id, defaults().get(id).cloned().unwrap_or_default());
    }

    fn write(&mut self, id: &'static str, mut chords: Vec<Chord>) {
        let mut seen = std::collections::HashSet::new();
        chords.retain(|chord| seen.insert(*chord));
        let changed = Arc::make_mut(&mut self.changed);
        if defaults().get(id).map_or(&[][..], Vec::as_slice) == chords {
            changed.remove(id);
        } else {
            changed.insert(id, chords);
        }
    }

    /// The chords changed, to keep.
    pub fn save(&self) -> Value {
        let chords = |chords: &[Chord]| chords.iter().map(Chord::to_string).collect::<Vec<_>>().join(", ");
        Value::Object(
            self.changed
                .iter()
                .map(|(id, own)| ((*id).to_owned(), json!(chords(own))))
                .collect(),
        )
    }

    /// The chords kept; what is not a command or a chord is left out, with a note.
    pub fn load(saved: &Value, notes: &mut Vec<String>) -> Self {
        let mut changed = BTreeMap::new();
        for (id, chords) in saved.as_object().into_iter().flatten() {
            match (spec(id), chords.as_str().and_then(parse_chords)) {
                (Some(spec), Some(chords)) => drop(changed.insert(spec.id, chords)),
                _ => notes.push(format!("shortcuts: {id}: {chords}")),
            }
        }
        Self { changed: Arc::new(changed) }
    }
}

/// What a host has from its keyboard for the shortcuts.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Press {
    /// The keys of a shortcut, on the CPC's picture or not.
    Chord { chord: Chord, on_picture: bool },
    /// The emulator's modifier alone: the menus from the keyboard.
    Modifier,
}

/// What becomes of a key pressed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Taken {
    /// It is not the shortcuts': a field's or the CPC's.
    No,
    /// It is nobody's: the modifier is held and no command has the chord.
    Dropped,
    /// The layout types a character with the modifier (its AltGr): the character alone counts.
    Character(char),
    Chord(Chord),
}

/// A key pressed, as a host sees it.
#[derive(Clone, Copy, Debug)]
pub struct KeyPressed {
    pub key: Option<ChordKey>,
    pub shift: bool,
    /// What the layout types with it and the modifiers held.
    pub typed: Option<char>,
    /// The CPC's picture has the keyboard.
    pub on_picture: bool,
    /// A field or a button of the interface has it (Enter is its own).
    pub in_field: bool,
    /// The Keyboard shortcuts window waits for a chord.
    pub asked: bool,
}

/// The emulator's modifier, from the presses and the releases of its key.
#[derive(Clone, Copy, Debug, Default)]
pub struct Modifier {
    held: bool,
    alone: bool,
}

impl Modifier {
    pub fn held(&self) -> bool {
        self.held
    }

    pub fn press(&mut self) {
        if !self.held {
            *self = Self { held: true, alone: true };
        }
    }

    /// Whether it was pressed and released with no other key between.
    pub fn release(&mut self) -> bool {
        let alone = self.held && self.alone;
        *self = Self::default();
        alone
    }

    /// The keyboard goes to another window.
    pub fn reset(&mut self) {
        *self = Self::default();
    }

    /// The pointer or another key is used with it: it is not alone.
    pub fn used(&mut self) {
        self.alone = false;
    }

    /// Another key is pressed.
    pub fn take(&mut self, pressed: KeyPressed, shortcuts: &Shortcuts) -> Taken {
        self.used();
        let KeyPressed { key, shift, typed, on_picture, in_field, asked } = pressed;
        if !self.held {
            let Some(key) = key else { return Taken::No };
            let chord = Chord { emu: false, shift, key };
            let ours = if asked {
                !key.types() && key.name() != "Enter"
            } else {
                !(in_field && key.name() == "Enter") && shortcuts.command(chord, on_picture).is_some()
            };
            return if ours { Taken::Chord(chord) } else { Taken::No };
        }
        // right Alt is AltGr on most layouts: a character it types that the CPC has (the |, #
        // and @ of an AZERTY host) is typed, whatever the chord
        let other = typed.filter(|c| {
            !key.is_some_and(|key| key.name().eq_ignore_ascii_case(c.encode_utf8(&mut [0; 4])))
                && !c.is_control()
                && *c != ' '
        });
        if let Some(c) = other.filter(|c| c.is_ascii_graphic() || *c == '£') {
            return Taken::Character(c);
        }
        if let Some(key) = key {
            let chord = Chord { emu: true, shift, key };
            if asked || shortcuts.holder(chord).is_some() {
                return Taken::Chord(chord);
            }
        }
        other.map_or(Taken::Dropped, Taken::Character)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn chord(text: &str) -> Chord {
        Chord::parse(text).unwrap()
    }

    /// Every shortcut of the specification is a chord, of one command, that the CPC's keyboard
    /// does not have.
    #[test]
    fn a_shortcut_is_one_command() {
        let mut seen = std::collections::HashMap::new();
        for spec in COMMANDS {
            for text in spec.shortcut.into_iter().flat_map(|cell| cell.split(',')) {
                let chord = Chord::parse(text).unwrap_or_else(|| panic!("{}: {text}", spec.id));
                assert!(chord.emu || chord.key.free(), "{}: {text} is a key of the CPC", spec.id);
                if let Some(other) = seen.insert(chord, spec.id) {
                    panic!("{text}: {other} and {}", spec.id);
                }
            }
        }
        assert!(seen.len() > 25, "{seen:?}");
    }

    #[test]
    fn the_modifier_is_needed_on_the_picture_only() {
        let shortcuts = Shortcuts::default();
        let (run, bare) = (chord("Emu+F5"), chord("F5"));
        for on_picture in [true, false] {
            assert_eq!(shortcuts.command(run, on_picture), Some("debug-pause-toggle"));
        }
        assert_eq!(shortcuts.command(bare, true), None, "the CPC's f5");
        assert_eq!(shortcuts.command(bare, false), Some("debug-pause-toggle"));
        // a letter is typed in a window's fields
        assert_eq!(shortcuts.command(chord("Emu+P"), false), Some("palette-open"));
        assert_eq!(shortcuts.command(chord("P"), false), None);
        assert_eq!(run.shown(false), format!("{MODIFIER}+F5"));
        assert_eq!(run.shown(true), "F5");
        assert_eq!(chord("Emu+P").shown(true), format!("{MODIFIER}+P"));
    }

    #[test]
    fn a_chord_given_is_taken_from_its_command() {
        let mut shortcuts = Shortcuts::default();
        shortcuts.set("machine-reset-hard", vec![chord("Emu+F5")]);
        assert_eq!(shortcuts.holder(chord("Emu+F5")), Some("machine-reset-hard"));
        assert_eq!(shortcuts.of("debug-pause-toggle"), [chord("Emu+F8")]);
        // kept, and back
        let kept = shortcuts.save();
        let mut notes = Vec::new();
        assert_eq!(Shortcuts::load(&kept, &mut notes), shortcuts);
        assert!(notes.is_empty(), "{notes:?}");
        shortcuts.reset("debug-pause-toggle");
        assert_eq!(shortcuts.of("machine-reset-hard"), []);
        shortcuts.reset("machine-reset-hard");
        assert_eq!(shortcuts, Shortcuts::default());
        // what is not a command or a chord is said
        Shortcuts::load(&json!({"no-such": "Emu+F1", "exit": "Hyper+F1"}), &mut notes);
        assert_eq!(notes.len(), 2, "{notes:?}");
    }

    #[test]
    fn a_key_of_the_cpc_is_bound_with_the_modifier() {
        assert_eq!(parse_chords("F5, Emu+K"), Some(vec![chord("Emu+F5"), chord("Emu+K")]));
        assert_eq!(parse_chords("Pause"), Some(vec![chord("Pause")]));
        assert_eq!(parse_chords(""), Some(Vec::new()));
        assert_eq!(parse_chords("Ctrl+K"), None);
    }

    fn pressed(key: &str, typed: Option<char>) -> KeyPressed {
        KeyPressed {
            key: ChordKey::named(key),
            shift: false,
            typed,
            on_picture: true,
            in_field: false,
            asked: false,
        }
    }

    #[test]
    fn the_characters_of_altgr_are_typed() {
        let shortcuts = Shortcuts::default();
        let mut modifier = Modifier::default();
        assert_eq!(modifier.take(pressed("F5", None), &shortcuts), Taken::No, "the CPC's f5");
        modifier.press();
        assert_eq!(modifier.take(pressed("F5", None), &shortcuts), Taken::Chord(chord("Emu+F5")));
        assert_eq!(modifier.take(pressed("P", Some('p')), &shortcuts), Taken::Chord(chord("Emu+P")));
        // an AZERTY host: | is AltGr+6, a shortcut's key or not; @ is AltGr+Q on a QWERTZ one
        assert_eq!(modifier.take(pressed("6", Some('|')), &shortcuts), Taken::Character('|'));
        assert_eq!(modifier.take(pressed("Q", Some('@')), &shortcuts), Taken::Character('@'));
        // a character the CPC has not leaves its key to the shortcut, and is typed without one
        assert_eq!(modifier.take(pressed("P", Some('π')), &shortcuts), Taken::Chord(chord("Emu+P")));
        assert_eq!(modifier.take(pressed("J", Some('€')), &shortcuts), Taken::Character('€'));
        assert_eq!(modifier.take(pressed("X", Some('x')), &shortcuts), Taken::Dropped);
        assert!(!modifier.release(), "not alone");
        modifier.press();
        assert!(modifier.release(), "alone: the menus");
        assert!(!modifier.release());
    }

    #[test]
    fn enter_is_the_fields() {
        let shortcuts = Shortcuts::default();
        let mut modifier = Modifier::default();
        let enter = |in_field, on_picture| KeyPressed { in_field, on_picture, ..pressed("Enter", None) };
        assert_eq!(modifier.take(enter(false, true), &shortcuts), Taken::No, "the CPC's RETURN");
        assert_eq!(modifier.take(enter(true, false), &shortcuts), Taken::No);
        assert_eq!(modifier.take(enter(false, false), &shortcuts), Taken::Chord(chord("Enter")));
    }
}
