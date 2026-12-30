//! Text typed on the CPC keyboard as if by hand: `--type`, `--basic` and the autorun of the
//! frontends (see [`crate::autorun`]). One character after the other, each held for 2 frames then
//! released for 2 frames, with `\(WAIT n)` pauses.

use bemu_base::counter::reached;
use std::collections::VecDeque;

use bemu_input::keyboard::{CpcKey, KeyboardLayout};
use cpclib_csl::{KeyElement, SpecialKey};
use bemu_core::motherboard::Motherboard;

/// The CPC's clock: T-states (µs) per second.
pub const T_STATES_PER_SECOND: usize = 4_000_000;

/// `--type`: the text typed on the CPC keyboard, one character after the
/// other, each held for 2 frames then released for 2 frames.
pub struct Typist {
    /// `--basic`'s listing, put in memory (then RUN typed) when the typing starts.
    basic: Option<String>,
    keys: VecDeque<Step>,
    /// T-state at which the next press or release is due.
    next_at: usize,
    pressed: Option<Vec<CpcKey>>,
    /// The modifiers of the next keys are down already, ahead of the others.
    ahead: bool,
    /// [`Self::when_waiting_for_a_key`]: the typing waits for the firmware to wait for a key, or
    /// for this T-state at the latest.
    waiting_for_a_key: Option<usize>,
    /// The address the machine watches for it.
    watched: Option<u16>,
    /// What to do when the firmware first waits for a key (see [`Self::with_inject`]), until the
    /// machine has it.
    inject: Option<bemu_core::motherboard::PcTrigger>,
    /// The T-state the waiting starts at (a machine already running): its delays count from it.
    base: usize,
}

/// The firmware's jumpblock entry of KM WAIT CHAR: `RST 1` (&CF) and the address of the routine in
/// the lower ROM (the 464's, 664's or 6128's: the entry says).
const KM_WAIT_CHAR_ENTRY: u16 = 0xbb06;

/// How long after the firmware first waits for a key the typing starts: a key pressed during its
/// first scans of the keyboard is lost (measured: at 20 ms after, not at 50 ms).
const KEY_SETTLE_T_STATES: usize = T_STATES_PER_SECOND / 10;

/// The same on a CPC+: its firmware reaches that routine at about 0.87 s but takes until about
/// 1.4 s to take keys (measured: a line typed at 1.2 s is lost, at 1.4 s it is read).
const KEY_SETTLE_PLUS_T_STATES: usize = T_STATES_PER_SECOND * 6 / 10;

/// Before this, the jumpblock may not be set up yet: its bytes mean nothing.
const JUMPBLOCK_READY: usize = T_STATES_PER_SECOND / 4;

/// The lower ROM's KM WAIT CHAR, as the jumpblock says, once it is set up.
pub fn km_wait_char(motherboard: &Motherboard) -> Option<u16> {
    let entry = |offset| motherboard.read_byte(KM_WAIT_CHAR_ENTRY + offset);
    // RST 1 (LOW JUMP): an address of the lower ROM (its top bits: the ROM selection)
    (entry(0) == 0xcf).then(|| (u16::from(entry(1)) | u16::from(entry(2)) << 8) & 0x3fff)
}

/// 40ms: 2 frames, long enough for the firmware's keyboard scan.
pub const KEY_T_STATES: usize = T_STATES_PER_SECOND / 25;

/// What `--type` does next: press keys together, or wait (`\(WAIT n)`, n seconds).
pub enum Step {
    Keys(Vec<CpcKey>),
    Pause(usize),
}

/// `text`'s keys, with its `\(WAIT n)` pauses (n seconds: a program's prompt to wait for).
pub(crate) fn steps_of_text(
    text: &str,
    layout: bemu_input::keyboard::KeyboardLayout,
) -> Result<Vec<Step>, String> {
    const WAIT: &str = "\\(WAIT ";
    let mut steps = Vec::new();
    let mut rest = text;
    loop {
        let (keys, after) = match rest.find(WAIT) {
            Some(start) => (&rest[..start], Some(&rest[start + WAIT.len()..])),
            None => (rest, None),
        };
        steps.extend(
            keys_of_text(keys, layout)?
                .into_iter()
                .map(Step::Keys),
        );
        let Some(after) = after else {
            return Ok(steps);
        };
        let end = after
            .find(')')
            .ok_or_else(|| format!("{WAIT}... without its )"))?;
        let seconds: f64 = after[..end]
            .trim()
            .parse()
            .map_err(|_| format!("{WAIT}{}): not a number of seconds", &after[..end]))?;
        steps.push(Step::Pause((seconds * T_STATES_PER_SECOND as f64) as usize));
        rest = &after[end + 1..];
    }
}

impl Typist {
    pub fn new(text: &str, at_seconds: f64, layout: bemu_input::keyboard::KeyboardLayout) -> Self {
        let keys = steps_of_text(text, layout)
            .unwrap_or_else(|e| {
                eprintln!("--type: {e}");
                Vec::new()
            })
            .into();
        Self {
            basic: None,
            keys,
            next_at: (at_seconds * T_STATES_PER_SECOND as f64) as usize,
            pressed: None,
            ahead: false,
            waiting_for_a_key: None,
            watched: None,
            inject: None,
            base: 0,
        }
    }

    /// `--basic`: the listing goes in memory at `at_seconds`, then RUN and `text` are typed.
    pub fn with_basic(
        text: &str,
        basic: String,
        at_seconds: f64,
        layout: bemu_input::keyboard::KeyboardLayout,
    ) -> Self {
        let mut typist = Self::new(&format!("RUN\n{text}"), at_seconds, layout);
        typist.basic = Some(basic);
        typist
    }

    /// Press or release the keys that are due. Cheap: call it as often as
    /// wanted (every instruction or every frame).
    /// `text`, typed as soon as the firmware waits for a key (BASIC's prompt, booted: the PC reaches
    /// KM WAIT CHAR), or at `max_seconds` at the latest. Keys typed before are lost when the ROMs
    /// boot for long (UniDOS, the M4): this does not guess how long.
    pub fn when_waiting_for_a_key(
        text: &str,
        max_seconds: f64,
        layout: bemu_input::keyboard::KeyboardLayout,
    ) -> Self {
        let mut typist = Self::new(text, 0.0, layout);
        typist.waiting_for_a_key = Some((max_seconds * T_STATES_PER_SECOND as f64) as usize);
        typist
    }

    /// Run `inject` on the machine at the instant the firmware first waits for a key (BASIC's
    /// prompt, booted), as the typing starts: a program put in memory, started... From the
    /// mainline of the firmware, not an interrupt. Without that moment (`max_seconds`
    /// reached) it runs when the typing starts anyway.
    pub fn with_inject(mut self, inject: bemu_core::motherboard::PcTrigger) -> Self {
        self.inject = Some(inject);
        self
    }

    /// The waiting of [`Self::when_waiting_for_a_key`] starts at `t_states` (the machine's counter
    /// now, when it is not at its start): its delays count from there.
    pub(crate) fn starting_at(mut self, t_states: usize) -> Self {
        self.base = t_states;
        if let Some(latest) = &mut self.waiting_for_a_key {
            *latest = latest.wrapping_add(t_states);
        }
        self
    }

    /// Whether the typing has begun (it does not wait for the firmware any more).
    pub fn started(&self) -> bool {
        self.waiting_for_a_key.is_none()
    }

    /// Whether the typing still waits for the firmware (see [`Self::when_waiting_for_a_key`]).
    fn wait_for_a_key(&mut self, motherboard: &mut Motherboard, now: usize) -> bool {
        let Some(latest) = self.waiting_for_a_key else {
            return false;
        };
        let since = now.saturating_sub(self.base);
        let waiting = since >= JUMPBLOCK_READY && motherboard.pc_watch_hit();
        if waiting || reached(now, latest) {
            motherboard.watch_pc(None);
            // the moment did not come: the machine does it now
            motherboard.fire_pc_trigger();
            if let Some(inject) = self.inject.take() {
                inject(motherboard);
            }
            self.waiting_for_a_key = None;
            // a key pressed in the first scans after it is lost (between 20 and 50 ms): 100 ms
            let settle = if motherboard.model().is_plus() { KEY_SETTLE_PLUS_T_STATES } else { KEY_SETTLE_T_STATES };
            self.next_at = now.wrapping_add(if waiting { settle } else { 0 });
            return false;
        }
        // the jumpblock set up (or changed: another firmware), its routine watched
        if since >= JUMPBLOCK_READY {
            if let Some(address) = km_wait_char(motherboard) {
                if !motherboard.pc_watch_hit() && self.watched != Some(address) {
                    motherboard.watch_pc(Some(address));
                    self.watched = Some(address);
                    if let Some(inject) = self.inject.take() {
                        motherboard.on_pc(address, inject);
                    }
                }
            }
        }
        true
    }

    pub fn update(&mut self, motherboard: &mut Motherboard) {
        let now = motherboard.t_state_counter().value();
        if self.wait_for_a_key(motherboard, now) {
            return;
        }
        if reached(now, self.next_at) {
            if let Some(source) = self.basic.take() {
                // as LOAD would (BASIC is up by now: --type-at); what the tokenizer can't read
                // is typed instead (slower: the firmware tokenizes it)
                if let Err(error) = crate::basic_program::load(motherboard, &source) {
                    eprintln!("--basic: {error}\n--basic: typing the listing instead");
                    let layout = motherboard.keyboard_layout();
                    let typed = source
                        .lines()
                        .map(|line| format!("{line}\n"))
                        .collect::<String>();
                    match keys_of_text(&typed, layout) {
                        Ok(keys) => {
                            for key in keys.into_iter().rev() {
                                self.keys.push_front(Step::Keys(key));
                            }
                        }
                        Err(error) => {
                            eprintln!("--basic: {error}");
                            self.keys.clear();
                        }
                    }
                }
            }
        }
        if !reached(now, self.next_at) {
            // Held keys stay pressed even if something else (the window's
            // host keyboard) released them meanwhile.
            for &key in self.pressed.iter().flatten() {
                motherboard.keyboard_mut().set_pressed(key, true);
            }
            return;
        }
        let (keys, pressed) = match self.pressed.take() {
            Some(keys) => (keys, false),
            None => match self.keys.pop_front() {
                // the modifiers first, a frame ahead (see `needs_modifier_ahead`)
                Some(Step::Keys(keys)) if !self.ahead && needs_modifier_ahead(&keys) => {
                    for &key in keys.iter().filter(|key| is_modifier(**key)) {
                        motherboard.keyboard_mut().set_pressed(key, true);
                    }
                    self.keys.push_front(Step::Keys(keys));
                    self.ahead = true;
                    self.next_at = now.wrapping_add(MODIFIER_AHEAD_T_STATES);
                    return;
                }
                Some(Step::Keys(keys)) => {
                    self.ahead = false;
                    (keys, true)
                }
                Some(Step::Pause(t_states)) => {
                    self.next_at = now.wrapping_add(t_states);
                    return;
                }
                None => return,
            },
        };
        for &key in &keys {
            motherboard.keyboard_mut().set_pressed(key, pressed);
        }
        if pressed {
            self.pressed = Some(keys);
        }
        self.next_at = now.wrapping_add(KEY_T_STATES);
    }
}

/// SHIFT and CONTROL: what the firmware reads as a modifier of the other keys.
pub fn is_modifier(key: CpcKey) -> bool {
    matches!(key, CpcKey::Shift | CpcKey::Control)
}

/// Whether `keys`, typed together, are a key with its modifier: the modifier must then be down
/// before the key. The firmware scans the keyboard a line at a time (33 usec each), the
/// modifiers' line (2) before most of the others, and gives a key the modifiers of the scan that
/// first sees it: pressed at the same instant, between the reads of line 2 and of the key's
/// line, the key is taken without its SHIFT (`-` for `=`, `2` for `"`).
pub fn needs_modifier_ahead(keys: &[CpcKey]) -> bool {
    keys.iter().any(|key| is_modifier(*key)) && keys.iter().any(|key| !is_modifier(*key))
}

/// How long before its key a modifier is pressed: a frame, so a whole scan has it.
pub const MODIFIER_AHEAD_T_STATES: usize = 4_000_000 / 50;

impl Typist {
    /// Whether everything was typed (nothing pressed, nothing left).
    pub fn is_done(&self) -> bool {
        self.waiting_for_a_key.is_none()
            && self.basic.is_none()
            && self.keys.is_empty()
            && self.pressed.is_none()
    }

    /// The keys held now: a frontend that sets the whole matrix each frame keeps them pressed.
    pub fn held(&self) -> &[CpcKey] {
        match (&self.pressed, self.keys.front()) {
            (Some(keys), _) => keys,
            // modifiers pressed ahead of their key
            (None, Some(Step::Keys(keys))) if self.ahead => keys,
            _ => &[],
        }
    }
}

// ---- the keys of a text in CSL's `key_output` syntax (`\\(RET)`...) ----
fn keys_of_special(key: SpecialKey, layout: KeyboardLayout) -> Option<Vec<CpcKey>> {
    use CpcKey::*;
    Some(match key {
        SpecialKey::Esc => vec![Esc],
        SpecialKey::Tab => vec![Tab],
        SpecialKey::CapsLock => vec![CapsLock],
        SpecialKey::Shift => vec![Shift],
        SpecialKey::Ctrl => vec![Control],
        SpecialKey::Copy => vec![Copy],
        SpecialKey::Clr => vec![Clr],
        SpecialKey::Del => vec![Del],
        SpecialKey::Return => vec![Return],
        SpecialKey::Enter => vec![KeypadEnter],
        SpecialKey::ArrowLeft => vec![CursorLeft],
        SpecialKey::ArrowRight => vec![CursorRight],
        SpecialKey::ArrowUp => vec![CursorUp],
        SpecialKey::ArrowDown => vec![CursorDown],
        SpecialKey::F0 => vec![Keypad0],
        SpecialKey::F1 => vec![Keypad1],
        SpecialKey::F2 => vec![Keypad2],
        SpecialKey::F3 => vec![Keypad3],
        SpecialKey::F4 => vec![Keypad4],
        SpecialKey::F5 => vec![Keypad5],
        SpecialKey::F6 => vec![Keypad6],
        SpecialKey::F7 => vec![Keypad7],
        SpecialKey::F8 => vec![Keypad8],
        SpecialKey::F9 => vec![Keypad9],
        SpecialKey::LeftBrace => return layout.keys_of_char('{'),
        SpecialKey::RightBrace => return layout.keys_of_char('}'),
        SpecialKey::Backslash => return layout.keys_of_char('\\'),
        SpecialKey::Quote => return layout.keys_of_char('\''),
        SpecialKey::NoDelayNextKey => return None,
    })
}

/// The keys of a text in CSL's `key_output` syntax (`\\(RET)`, `\\(ESC)`, `\\(COP)`…, a newline
/// is RETURN), one entry per key stroke, as a `key_output` types them. `--type` uses it.
pub fn keys_of_text(text: &str, layout: KeyboardLayout) -> Result<Vec<Vec<CpcKey>>, String> {
    // `{\(CTR)h}`: the keys of a group are pressed together, as in a CSL script (the escapes
    // `\({)` and `\(})` are the characters themselves)
    let bracket = |text: &str, wanted: char| {
        text.char_indices()
            .find(|&(at, c)| c == wanted && !text[..at].ends_with("\\("))
            .map(|(at, _)| at)
    };
    let mut strokes = Vec::new();
    let mut rest = text;
    // only a group with a special key in it (`{\(CTR)h}`) is one: `{h}` stays the three characters
    // it always was
    let group = |text: &str| {
        let open = bracket(text, '{')?;
        let close = open + 1 + bracket(&text[open + 1..], '}')?;
        text[open..close].contains("\\(").then_some((open, close))
    };
    while let Some((open, close)) = group(rest) {
        let after = &rest[open + 1..];
        let close = close - open - 1;
        strokes.extend(keys_of_plain_text(&rest[..open], layout)?);
        let mut group: Vec<CpcKey> = Vec::new();
        for key in keys_of_plain_text(&after[..close], layout)?
            .into_iter()
            .flatten()
        {
            if !group.contains(&key) {
                group.push(key);
            }
        }
        strokes.push(group);
        rest = &after[close + 1..];
    }
    strokes.extend(keys_of_plain_text(rest, layout)?);
    Ok(strokes)
}

fn keys_of_plain_text(text: &str, layout: KeyboardLayout) -> Result<Vec<Vec<CpcKey>>, String> {
    if text.is_empty() {
        return Ok(Vec::new());
    }
    let output = cpclib_csl::KeyOutput::try_from(text)?;
    Ok(output
        .elements()
        .iter()
        .filter(|element| !matches!(element, KeyElement::Special(SpecialKey::NoDelayNextKey)))
        .filter_map(|element| {
            let keys = keys_of(element, layout);
            if keys.is_none() {
                eprintln!("cannot type {element}, skipped");
            }
            keys
        })
        .collect())
}

/// The keys of one element of a `key_output` (a group `{..}` is pressed together).
/// The keys of one element of a CSL `key_output` (a character, a special key, keys pressed
/// together).
pub fn keys_of(element: &KeyElement, layout: KeyboardLayout) -> Option<Vec<CpcKey>> {
    match element {
        KeyElement::Character(c) => layout.keys_of_char(*c),
        KeyElement::Special(key) => keys_of_special(*key, layout),
        KeyElement::Simultaneous(elements) => {
            let mut keys = Vec::new();
            for element in elements {
                for key in keys_of(element, layout)? {
                    if !keys.contains(&key) {
                        keys.push(key);
                    }
                }
            }
            Some(keys)
        }
    }
}


#[cfg(test)]
mod tests {
    use bemu_input::keyboard::KeyboardLayout;

    use super::{steps_of_text, Step, T_STATES_PER_SECOND};

    #[test]
    fn typed_text_waits_where_asked() {
        let steps = steps_of_text("ab\\(WAIT 1.5)c\\(RET)", KeyboardLayout::Uk).unwrap();
        let shape: Vec<Option<usize>> = steps
            .iter()
            .map(|step| match step {
                Step::Keys(_) => None,
                Step::Pause(t_states) => Some(*t_states),
            })
            .collect();
        assert_eq!(
            shape,
            [None, None, Some(T_STATES_PER_SECOND * 3 / 2), None, None]
        );
        assert!(steps_of_text("\\(WAIT x)a", KeyboardLayout::Uk).is_err());
        assert!(steps_of_text("\\(WAIT 2", KeyboardLayout::Uk).is_err());
    }
}
