//! The menu bar from the keyboard: the emulator's modifier alone goes to it, a letter
//! (underlined) runs its item or opens its menu, Left and Right go from a menu of the bar to
//! the next. The arrows within a menu, Enter and Escape are egui's.

use std::collections::VecDeque;

/// An entry of a menu open, or a menu of the bar (`depth` 0).
#[derive(Clone)]
struct Entry {
    id: egui::Id,
    label: String,
    depth: usize,
    submenu: bool,
    enabled: bool,
    /// Its letter: where it is in the label, in characters.
    letter: Option<(usize, char)>,
}

impl Entry {
    /// The popup of a menu of the bar.
    fn popup(&self) -> egui::Id {
        self.id.with("popup")
    }
}

/// Kept in the context, from one frame to the next.
#[derive(Clone, Default)]
struct State {
    /// The bar is being drawn: its entries are noted (the status bar's menus have none).
    noting: bool,
    noted: Vec<Entry>,
    /// The entries of the last frame, with their letters.
    entries: Vec<Entry>,
    /// The keys to press, one a frame (`None`: a frame without, for a menu to be laid out).
    keys: VecDeque<Option<egui::Key>>,
    /// The keyboard goes to the bar once it is drawn (hidden until then).
    wanted: bool,
}

fn with<R>(ctx: &egui::Context, f: impl FnOnce(&mut State) -> R) -> R {
    ctx.data_mut(|data| f(data.get_temp_mut_or_default::<State>(egui::Id::unique("menu-keys"))))
}

/// The first letter or digit of each label no other entry before it has.
fn give_letters(entries: &mut [Entry]) {
    let mut taken: Vec<(usize, char)> = Vec::new();
    for entry in entries {
        entry.letter = entry
            .label
            .chars()
            .enumerate()
            .map(|(at, c)| (at, c.to_ascii_uppercase()))
            .find(|(_, c)| c.is_ascii_alphanumeric() && !taken.contains(&(entry.depth, *c)));
        taken.extend(entry.letter.map(|(_, c)| (entry.depth, c)));
    }
}

/// The bar starts to be drawn.
pub(super) fn begin(ctx: &egui::Context) {
    with(ctx, |state| {
        state.noting = true;
        state.noted.clear();
    });
}

pub(super) fn end(ctx: &egui::Context) {
    with(ctx, |state| {
        state.noting = false;
        state.entries = std::mem::take(&mut state.noted);
        give_letters(&mut state.entries);
    });
    let wanted = with(ctx, |state| {
        let first = state.entries.first().map(|entry| entry.id)?;
        std::mem::take(&mut state.wanted).then_some(first)
    });
    if let Some(first) = wanted {
        ctx.memory_mut(|memory| memory.request_focus(first));
        ctx.request_repaint();
    }
}

/// The bar is hidden.
pub(super) fn hidden(ctx: &egui::Context) {
    with(ctx, |state| state.entries.clear());
}

/// The label of an entry of depth `depth`, its letter underlined while the menus are used.
pub(super) fn label(ui: &egui::Ui, depth: usize, label: &str) -> egui::WidgetText {
    let letter = active(ui.ctx())
        .then(|| {
            with(ui.ctx(), |state| {
                let noting = state.noting;
                state
                    .entries
                    .iter()
                    .find(|entry| noting && entry.depth == depth && entry.label == label)
                    .and_then(|entry| entry.letter)
            })
        })
        .flatten();
    let Some((at, _)) = letter else {
        return label.into();
    };
    let format = egui::TextFormat::simple(
        egui::TextStyle::Button.resolve(ui.style()),
        egui::Color32::PLACEHOLDER,
    );
    let line = egui::Stroke::new(1.0, ui.visuals().text_color());
    let mut job = egui::text::LayoutJob::default();
    for (n, c) in label.chars().enumerate() {
        let underline = if n == at { line } else { egui::Stroke::NONE };
        job.append(c.encode_utf8(&mut [0; 4]), 0.0, egui::TextFormat { underline, ..format.clone() });
    }
    job.into()
}

/// An entry was drawn.
pub(super) fn note(response: &egui::Response, depth: usize, label: &str, submenu: bool) {
    with(&response.ctx, |state| {
        if state.noting {
            state.noted.push(Entry {
                id: response.id,
                label: label.to_owned(),
                depth,
                submenu,
                enabled: response.enabled(),
                letter: None,
            });
        }
    });
}

/// Whether a menu of the bar is open, or has the keyboard.
pub(super) fn active(ctx: &egui::Context) -> bool {
    let focused = ctx.memory(|memory| memory.focused());
    with(ctx, |state| {
        state.entries.iter().any(|entry| entry.depth > 0 || Some(entry.id) == focused)
    })
}

/// The emulator's modifier alone: the keyboard to the menu bar, or back.
pub(super) fn toggle(ctx: &egui::Context) {
    if active(ctx) {
        egui::Popup::close_all(ctx);
        ctx.memory_mut(|memory| {
            if let Some(focused) = memory.focused() {
                memory.surrender_focus(focused);
            }
        });
    } else {
        with(ctx, |state| state.wanted = true);
    }
    ctx.request_repaint();
}

/// The keys of the menus, taken from what the frame is given.
pub(super) fn take(ctx: &egui::Context, raw: &mut egui::RawInput) {
    use egui::{Event, Key};
    if active(ctx) {
        let mut letter_taken = false;
        let events = std::mem::take(&mut raw.events);
        for event in events {
            let key = match &event {
                Event::Key { key, pressed: true, modifiers, .. } if !modifiers.any() => Some(*key),
                _ => None,
            };
            let taken = match key {
                Some(Key::ArrowLeft) => across(ctx, false),
                Some(Key::ArrowRight) => across(ctx, true),
                Some(Key::ArrowDown) => down(ctx),
                Some(key) => {
                    let found = letter(ctx, key);
                    letter_taken |= found;
                    found
                }
                None => letter_taken && matches!(event, Event::Text(_)),
            };
            if !taken {
                raw.events.push(event);
            }
        }
    }
    if let Some(key) = with(ctx, |state| state.keys.pop_front()) {
        for (pressed, key) in [true, false].into_iter().filter_map(|pressed| Some((pressed, key?))) {
            raw.events.push(Event::Key {
                key,
                physical_key: None,
                pressed,
                repeat: false,
                modifiers: egui::Modifiers::NONE,
            });
        }
        ctx.request_repaint();
    }
}

fn press(ctx: &egui::Context, keys: &[Option<egui::Key>]) {
    with(ctx, |state| state.keys = keys.iter().copied().collect());
    ctx.request_repaint();
}

fn focused_entry(ctx: &egui::Context) -> (Vec<Entry>, Option<Entry>) {
    let entries = with(ctx, |state| state.entries.clone());
    let focused = ctx.memory(|memory| memory.focused());
    let entry = entries.iter().find(|entry| Some(entry.id) == focused).cloned();
    (entries, entry)
}

/// Left or Right, from a menu of the bar to another: whether it is that.
fn across(ctx: &egui::Context, right: bool) -> bool {
    let (entries, focused) = focused_entry(ctx);
    let tops: Vec<&Entry> = entries.iter().filter(|entry| entry.depth == 0).collect();
    let open = tops.iter().position(|top| egui::Popup::is_id_open(ctx, top.popup()));
    let at = match &focused {
        Some(entry) if entry.depth == 0 => tops.iter().position(|top| top.id == entry.id),
        // in a menu: Right enters a submenu, Left leaves one
        Some(entry) if right && !entry.submenu => open,
        Some(entry) if !right && entry.depth == 1 => open,
        Some(_) => None,
        None => open,
    };
    let Some(at) = at else { return false };
    let next = tops[if right { at + 1 } else { at + tops.len() - 1 } % tops.len()];
    ctx.memory_mut(|memory| memory.request_focus(next.id));
    if open.is_some() {
        egui::Popup::open_id(ctx, next.popup());
        press(ctx, &[None, None, Some(egui::Key::ArrowDown)]);
    }
    true
}

/// Down on a menu of the bar that is closed opens it, on its first item.
fn down(ctx: &egui::Context) -> bool {
    let (_, focused) = focused_entry(ctx);
    let Some(top) = focused.filter(|entry| entry.depth == 0) else {
        return false;
    };
    if egui::Popup::is_id_open(ctx, top.popup()) {
        return false;
    }
    press(ctx, &[Some(egui::Key::Enter), None, Some(egui::Key::ArrowDown)]);
    true
}

/// A letter: the entry that has it, in the menu the keyboard is in.
fn letter(ctx: &egui::Context, key: egui::Key) -> bool {
    let mut name = key.symbol_or_name().chars();
    let (Some(typed), None) = (name.next(), name.next()) else {
        return false;
    };
    let (entries, focused) = focused_entry(ctx);
    let deepest = entries.iter().map(|entry| entry.depth).max().unwrap_or(0);
    let depth = focused.map(|entry| entry.depth).filter(|depth| *depth > 0).unwrap_or(deepest);
    let Some(entry) = entries
        .iter()
        .filter(|entry| entry.depth == depth)
        .find(|entry| entry.letter.is_some_and(|(_, c)| c == typed.to_ascii_uppercase()))
    else {
        return false;
    };
    if entry.enabled {
        ctx.memory_mut(|memory| memory.request_focus(entry.id));
        if entry.depth == 0 {
            press(ctx, &[Some(egui::Key::Enter), None, Some(egui::Key::ArrowDown)]);
        } else {
            press(ctx, &[Some(egui::Key::Enter)]);
        }
    }
    true
}

/// The letter of an entry, for the tests.
#[cfg(test)]
pub(super) fn letter_of(ctx: &egui::Context, depth: usize, label: &str) -> Option<char> {
    let entries = with(ctx, |state| state.entries.clone());
    let entry = entries.iter().find(|entry| entry.depth == depth && entry.label == label)?;
    entry.letter.map(|(_, c)| c)
}

#[cfg(test)]
pub(super) fn focused_label(ctx: &egui::Context) -> Option<String> {
    focused_entry(ctx).1.map(|entry| entry.label)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_letter_is_of_one_entry_of_its_menu() {
        let entry = |label: &str, depth| Entry {
            id: egui::Id::new(label),
            label: label.to_owned(),
            depth,
            submenu: false,
            enabled: true,
            letter: None,
        };
        let mut entries = [entry("File", 0), entry("Open file", 1), entry("Open music", 1), entry("…", 1)];
        give_letters(&mut entries);
        let letters: Vec<_> = entries.iter().map(|entry| entry.letter).collect();
        assert_eq!(letters, [Some((0, 'F')), Some((0, 'O')), Some((1, 'P')), None]);
    }
}
