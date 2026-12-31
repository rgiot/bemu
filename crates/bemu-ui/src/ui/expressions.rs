//! The fields an expression is typed in (a breakpoint's condition, a counter's trigger, a watch):
//! what may be typed is proposed while it is, or when it is asked (Ctrl+Space), and the pointer on a
//! name tells where it comes from, its role and its value now.

use std::sync::{Arc, Mutex};

use bemu_base::symbols::SymbolTable;
use bemu_commands::candidate::Candidate;
use bemu_commands::commands::CommandTarget;
use bemu_debug::condition::Condition;
use bemu_debug::vocabulary;

use super::completion::{Completion, Key};

/// The most labels proposed at once.
const LABELS: usize = 200;

/// An expression to type.
pub(super) struct Field<'a> {
    pub target: &'a dyn CommandTarget,
    pub hint: &'a str,
    /// What the field is for, told where the pointer is on no name.
    pub about: &'a str,
    pub width: f32,
    /// `VALUE`, `ADDRESS` and `OLDVALUE` are known there.
    pub access: bool,
    /// A label alone is taken too.
    pub labels: Option<&'a SymbolTable>,
}

#[derive(Default)]
struct State {
    completion: Completion,
    /// Where the cursor was, in characters.
    at: usize,
}

impl Field<'_> {
    /// The field of `text`, `id_salt` its own in this part of the window.
    pub fn show(&self, ui: &mut egui::Ui, id_salt: &str, text: &mut String) -> egui::Response {
        let ctx = ui.ctx().clone();
        let id = ui.make_persistent_id(id_salt);
        let state: Arc<Mutex<State>> = ctx.data_mut(|data| {
            data.get_temp_mut_or_default::<Arc<Mutex<State>>>(id)
                .clone()
        });
        let mut state = state.lock().unwrap_or_else(|broken| broken.into_inner());
        let mut asked = false;
        let mut accepted = false;
        // the keys of the list, before the field sees them
        if ctx.memory(|memory| memory.has_focus(id)) {
            if let Some(cursor) = cursor(&ctx, id) {
                match state.completion.keys(&ctx, &text[..byte(text, cursor)]) {
                    Key::Nothing => {}
                    Key::Ask => asked = true,
                    Key::Accept(candidate, over) => {
                        accept(&ctx, id, &mut state, text, &candidate, over);
                        accepted = true;
                    }
                }
            }
        }
        let output = egui::TextEdit::singleline(text)
            .id(id)
            .hint_text(self.hint)
            .desired_width(self.width)
            .show(ui);
        let mut response = output.response.response;
        // a click on the list takes the focus from the field, for a moment
        let focused = response.has_focus() || state.completion.under_pointer(&ctx);
        let place = output
            .cursor_range
            .filter(|range| range.is_empty() && focused);
        if let Some(range) = place {
            let cursor = range.primary.index.0;
            let before = &text[..byte(text, cursor)];
            let mut look = asked;
            if response.changed() {
                let typed = ctx.input(|input| {
                    let is_text = |event: &egui::Event| matches!(event, egui::Event::Text(_));
                    input.events.iter().any(is_text)
                });
                let in_word = before.ends_with(|c: char| !c.is_whitespace());
                if in_word && (typed || state.completion.open()) {
                    look = true;
                } else {
                    state.completion.close();
                }
            } else if state.at != cursor && !asked {
                state.completion.close();
            }
            state.at = cursor;
            if look {
                state.completion.want(asked);
                state.completion.set(self.candidates(before));
            }
            state.completion.fit(false, before);
            if state.completion.open() {
                // Tab and Escape are the list's
                let keep = egui::EventFilter {
                    tab: true,
                    horizontal_arrows: true,
                    vertical_arrows: true,
                    escape: true,
                };
                ctx.memory_mut(|memory| memory.set_focus_lock_filter(id, keep));
            }
            let at = output
                .galley
                .pos_from_cursor(range.primary)
                .translate(output.galley_pos.to_vec2());
            if let Some((candidate, over)) = state.completion.show(ui, id, at) {
                accept(&ctx, id, &mut state, text, &candidate, over);
                accepted = true;
            }
        } else {
            state.completion.close();
        }
        if accepted {
            response.mark_changed();
        }
        if state.completion.open() {
            return response;
        }
        let at = byte_under_pointer(&response, &output.galley, output.galley_pos, text);
        let name = at.and_then(|at| vocabulary::name_at(text, at));
        match name.and_then(|name| told(self.target, name)) {
            Some(told) => response.on_hover_text_at_pointer(told),
            None if !self.about.is_empty() => response.on_hover_text(self.about),
            None => response,
        }
    }

    /// What may be typed after `before`.
    fn candidates(&self, before: &str) -> Vec<Candidate> {
        let default = Default::default();
        let bank = self
            .target
            .debugger()
            .map_or(&default, |debugger| debugger.counter_bank());
        let candidate = |label: String, detail: String| Candidate {
            cursor: label.len(),
            insert: label.clone(),
            label,
            detail,
        };
        let proposals = vocabulary::proposals(before, bank, self.access);
        let typed = before[proposals.start..].to_ascii_lowercase();
        let alone = before[..proposals.start].trim().is_empty() && !typed.is_empty();
        let words = proposals.words.into_iter();
        let mut candidates: Vec<_> = words.map(|word| candidate(word.text, word.role)).collect();
        if let Some(labels) = self.labels.filter(|_| alone) {
            let labels = labels.iter().filter(|(label, _)| {
                label
                    .get(..typed.len())
                    .is_some_and(|start| start.eq_ignore_ascii_case(&typed))
            });
            candidates.extend(labels.take(LABELS).map(|(label, address)| {
                candidate(
                    label.to_owned(),
                    format!("Label: the byte at 0x{address:04X}"),
                )
            }));
        }
        candidates
    }
}

/// The byte of `text` its character `cursor` starts at.
fn byte(text: &str, cursor: usize) -> usize {
    text.char_indices()
        .nth(cursor)
        .map_or(text.len(), |(at, _)| at)
}

/// The cursor of the field, in characters, when nothing is selected.
fn cursor(ctx: &egui::Context, id: egui::Id) -> Option<usize> {
    let state = egui::text_edit::TextEditState::load(ctx, id)?;
    let range = state.cursor.char_range().filter(|range| range.is_empty())?;
    Some(range.primary.index.0)
}

/// Type `candidate` in place of the `over` bytes before the cursor.
fn accept(
    ctx: &egui::Context,
    id: egui::Id,
    state: &mut State,
    text: &mut String,
    candidate: &Candidate,
    over: usize,
) {
    let Some(at) = cursor(ctx, id).map(|cursor| byte(text, cursor)) else {
        return;
    };
    let start = at.saturating_sub(over);
    text.replace_range(start..at, &candidate.insert);
    state.at = text[..start + candidate.insert.len()].chars().count();
    let mut field = egui::text_edit::TextEditState::load(ctx, id).unwrap_or_default();
    let cursor = egui::text::CCursor::new(state.at);
    field
        .cursor
        .set_char_range(Some(egui::text::CCursorRange::one(cursor)));
    field.store(ctx, id);
    ctx.memory_mut(|memory| memory.request_focus(id));
    ctx.request_repaint();
}

/// The byte of `text` the pointer is on, in the field that shows it.
pub(super) fn byte_under_pointer(
    response: &egui::Response,
    galley: &egui::Galley,
    galley_pos: egui::Pos2,
    text: &str,
) -> Option<usize> {
    let at = response.hover_pos()? - galley_pos;
    if text.is_empty() || !(0.0..=galley.size().x).contains(&at.x) {
        return None;
    }
    Some(byte(text, galley.cursor_from_pos(at).index.0))
}

/// What `name` is and its value now.
pub(super) fn told(target: &dyn CommandTarget, name: &str) -> Option<String> {
    let default = Default::default();
    let debugger = target.debugger();
    let bank = debugger.map_or(&default, |debugger| debugger.counter_bank());
    let mut told = format!("{name}\n{}", vocabulary::role(name, bank)?);
    let written = bank
        .variable(name)
        .is_none_or(|id| bank.variable_value(id).is_some());
    // (what only an access has is nothing now, an operator is not a value)
    let read = Condition::parse_with(name, bank).ok();
    let read = read.filter(|read| written && !read.reads_access());
    if let (Some(debugger), Some(read)) = (debugger, read) {
        let value = debugger.expression_value(target.motherboard(), &read);
        told.push_str(&format!("\nNow {value}"));
        if value >= 10 {
            told.push_str(&format!(" (0x{value:X})"));
        }
        if bank.counter(name).is_some_and(|id| !bank.is_running(id)) {
            told.push_str(", stopped");
        }
    }
    Some(told)
}

/// Each name of the expression in `text`, a line each, where the pointer is on what shows it.
pub(super) fn explain(
    response: egui::Response,
    target: &dyn CommandTarget,
    text: &str,
) -> egui::Response {
    if !response.hovered() {
        return response;
    }
    let default = Default::default();
    let bank = target
        .debugger()
        .map_or(&default, |debugger| debugger.counter_bank());
    let told = vocabulary::explained(text, bank);
    if told.is_empty() {
        response
    } else {
        response.on_hover_text(told)
    }
}

#[cfg(test)]
mod test {
    use super::*;
    use bemu_core::motherboard::Motherboard;
    use bemu_debug_server::debug_server::DebugServer;

    struct Target(Motherboard, DebugServer);

    impl CommandTarget for Target {
        fn motherboard(&self) -> &Motherboard {
            &self.0
        }
        fn motherboard_mut(&mut self) -> &mut Motherboard {
            &mut self.0
        }
        fn debugger(&self) -> Option<&DebugServer> {
            Some(&self.1)
        }
    }

    /// A field typed in.
    struct Typist {
        ctx: egui::Context,
        target: Target,
        text: String,
        time: f64,
        submitted: usize,
        rect: egui::Rect,
    }

    impl Typist {
        fn new() -> Self {
            let mut target = Target(Motherboard::default(), bemu_commands::commands::debugger());
            let Target(mb, debugger) = &mut target;
            debugger
                .change_counters(mb, |bank| {
                    bank.define_as("lines on line reset vsync backup size")
                })
                .unwrap();
            let mut typist = Self {
                ctx: egui::Context::default(),
                target,
                text: String::new(),
                time: 0.0,
                submitted: 0,
                rect: egui::Rect::NOTHING,
            };
            typist.frame(Vec::new());
            // (a click in it)
            let pos = typist.rect.left_center() + egui::vec2(5.0, 0.0);
            typist.frame(vec![egui::Event::PointerMoved(pos)]);
            for pressed in [true, false] {
                typist.frame(vec![egui::Event::PointerButton {
                    pos,
                    button: egui::PointerButton::Primary,
                    pressed,
                    modifiers: egui::Modifiers::NONE,
                }]);
            }
            typist
        }

        fn frame(&mut self, events: Vec<egui::Event>) {
            self.time += 0.02;
            let input = egui::RawInput {
                time: Some(self.time),
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2(600.0, 400.0),
                )),
                events,
                ..Default::default()
            };
            let Self {
                ctx,
                target,
                text,
                submitted,
                rect,
                ..
            } = self;
            ctx.run_ui(input, |ui| {
                let field = Field {
                    target,
                    hint: "",
                    about: "",
                    width: 300.0,
                    access: false,
                    labels: None,
                };
                let response = field.show(ui, "field", text);
                *rect = response.rect;
                *submitted += usize::from(super::super::widgets::submitted(&response));
            })
            .textures_delta
            .clear();
        }

        fn key(&mut self, key: egui::Key) {
            for pressed in [true, false] {
                self.frame(vec![egui::Event::Key {
                    key,
                    physical_key: None,
                    pressed,
                    repeat: false,
                    modifiers: egui::Modifiers::NONE,
                }]);
            }
        }

        fn write(&mut self, text: &str) {
            for c in text.chars() {
                self.frame(vec![egui::Event::Text(c.into())]);
            }
        }
    }

    #[test]
    fn a_name_is_completed_and_enter_gives_the_expression() {
        let mut typist = Typist::new();
        typist.write("vsync_l");
        // the second of the two: LINES_LAST
        typist.key(egui::Key::ArrowDown);
        typist.key(egui::Key::Tab);
        let first = typist.text.clone();
        assert!(first.starts_with("VSYNC_LINES_"), "{first}");
        typist.write(" > 3 an");
        typist.key(egui::Key::Enter);
        assert_eq!(
            (typist.text.as_str(), typist.submitted),
            (&*format!("{first} > 3 AND"), 0)
        );
        // a list closed by Escape keeps the field, a number has none
        typist.write(" peek(&40) = li");
        typist.key(egui::Key::Escape);
        assert!(
            typist.text.ends_with("AND peek(&40) = li"),
            "{}",
            typist.text
        );
        typist.write("nes");
        assert!(typist.text.ends_with("lines"), "{}", typist.text);
        // typed whole: Enter is the field's
        typist.key(egui::Key::Enter);
        assert_eq!(typist.submitted, 1);
    }

    #[test]
    fn a_name_tells_its_value_now() {
        let typist = Typist::new();
        let told = |name| told(&typist.target, name);
        assert!(told("PC").unwrap().contains("\nNow "));
        assert!(told("lines").unwrap().contains("Your counter: up at line"));
        assert!(told("lines").unwrap().ends_with("Now 0"));
        assert!(told("vsync_nops_elapsed")
            .unwrap()
            .ends_with("Now 0, stopped"));
        assert!(
            !told("size").unwrap().contains("Now"),
            "nothing is in it yet"
        );
        assert!(!told("VALUE").unwrap().contains("Now"));
        assert!(!told("AND").unwrap().contains("Now"));
        assert_eq!(told("nothing"), None);
    }
}
