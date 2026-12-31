//! What may be typed at the cursor of a source, as cpclib-lsp knows it, or of an expression: a list under the cursor,
//! while a word is typed or when it is asked (Ctrl+Space). The arrows choose, Tab or Enter types
//! the one chosen, Escape closes the list.

use bemu_commands::candidate::Candidate;
#[cfg(all(feature = "assembler", not(target_arch = "wasm32")))]
use bemu_commands::language_server::Language;

/// The most lines shown at once.
const ROWS: usize = 9;

/// The width of the list, in points.
const WIDTH: f32 = 400.0;

#[derive(Default)]
pub(super) struct Completion {
    /// What the server gave last.
    all: Vec<Candidate>,
    /// A list is wanted where the cursor is.
    wanted: bool,
    /// Asked for, not only typed into: what starts with nothing of the text is shown too.
    asked: bool,
    /// The candidates shown: their places in `all`, and how many bytes before the cursor each
    /// replaces.
    shown: Vec<(usize, usize)>,
    chosen: usize,
    /// The one chosen changed by a key: its line comes into view.
    follow: bool,
    /// The first line shown, in points from the top of the list.
    offset: f32,
    area: Option<egui::Rect>,
}

/// What a key did.
pub(super) enum Key {
    Nothing,
    /// The list is asked where the cursor is.
    Ask,
    /// That candidate is typed in place of so many bytes before the cursor.
    Accept(Candidate, usize),
}

impl Completion {
    pub fn open(&self) -> bool {
        self.wanted && !self.shown.is_empty()
    }

    pub fn close(&mut self) {
        *self = Self::default();
    }

    /// A list is wanted where the cursor is, `asked` for or not.
    pub fn want(&mut self, asked: bool) {
        if asked || !self.wanted {
            self.asked = asked;
        }
        self.wanted = true;
    }

    pub fn set(&mut self, candidates: Vec<Candidate>) {
        if self.wanted {
            self.all = candidates;
        }
    }

    /// Whether the pointer is on the list.
    pub fn under_pointer(&self, ctx: &egui::Context) -> bool {
        let pointer = ctx.input(|input| input.pointer.latest_pos());
        self.open() && self.area.zip(pointer).is_some_and(|(area, at)| area.contains(at))
    }

    /// Take the keys of the list before the source sees them; it was drawn for the text before the
    /// cursor, `before`.
    pub fn keys(&mut self, ctx: &egui::Context, before: &str) -> Key {
        let ask = ctx.input_mut(|input| {
            let ask = input.consume_key(egui::Modifiers::CTRL, egui::Key::Space);
            if ask {
                input.events.retain(|event| !matches!(event, egui::Event::Text(text) if text == " "));
            }
            ask
        });
        if ask {
            return Key::Ask;
        }
        // what is typed in the same frame comes first: the list is not of that text
        let typed = ctx.input(|input| input.events.iter().any(|e| matches!(e, egui::Event::Text(_) | egui::Event::Paste(_))));
        if !self.open() || typed {
            return Key::Nothing;
        }
        let pressed = |key| ctx.input_mut(|input| input.consume_key(egui::Modifiers::NONE, key));
        let last = self.shown.len() - 1;
        let chosen = self.chosen;
        if pressed(egui::Key::ArrowDown) {
            self.chosen = if chosen == last { 0 } else { chosen + 1 };
        }
        if pressed(egui::Key::ArrowUp) {
            self.chosen = if chosen == 0 { last } else { chosen - 1 };
        }
        if pressed(egui::Key::PageDown) {
            self.chosen = (chosen + ROWS).min(last);
        }
        if pressed(egui::Key::PageUp) {
            self.chosen = chosen.saturating_sub(ROWS);
        }
        self.follow |= self.chosen != chosen;
        if pressed(egui::Key::Escape) {
            self.close();
            return Key::Nothing;
        }
        let Some((candidate, over)) = self.candidate(self.chosen) else { return Key::Nothing };
        // typed already: the key is the source's
        let whole = candidate.insert.trim_end();
        if before.ends_with(whole) && over == whole.len() {
            return Key::Nothing;
        }
        if pressed(egui::Key::Tab) || pressed(egui::Key::Enter) {
            self.close();
            return Key::Accept(candidate, over);
        }
        Key::Nothing
    }

    fn candidate(&self, shown: usize) -> Option<(Candidate, usize)> {
        let (at, over) = *self.shown.get(shown)?;
        Some((self.all[at].clone(), over))
    }

    /// Choose what fits `before`, the line up to the cursor; nothing does in a comment
    /// ([`commented`]).
    pub fn fit(&mut self, commented: bool, before: &str) {
        let was = self.shown.get(self.chosen).map(|(at, _)| self.all.get(*at).cloned());
        self.shown.clear();
        if !self.wanted || commented {
            return;
        }
        let in_word = before.ends_with(is_word);
        let mut fitting: Vec<(usize, usize)> = self
            .all
            .iter()
            .enumerate()
            .map(|(at, candidate)| (at, overlap(before, &candidate.label).max(overlap(before, &candidate.insert))))
            .filter(|(_, over)| *over > 0 || self.asked && !in_word)
            .collect();
        // what is typed whole first, then the longest part of the text, then the shortest name
        fitting.sort_by_key(|(at, over)| {
            let label = &self.all[*at].label;
            (label.len() != *over, usize::MAX - over, if *over > 0 { label.len() } else { 0 }, *at)
        });
        let mut seen = std::collections::HashSet::new();
        fitting.retain(|(at, _)| seen.insert((&self.all[*at].label, &self.all[*at].insert)));
        self.shown = fitting;
        // the one chosen stays, if it was chosen
        let kept = self
            .shown
            .iter()
            .position(|(at, _)| self.chosen > 0 && was.as_ref().is_some_and(|was| was.as_ref() == Some(&self.all[*at])));
        self.follow |= kept.is_none() && self.chosen > 0;
        self.chosen = kept.unwrap_or(0);
    }

    /// Draw the list at the cursor (`at`, in the window): the candidate clicked, and the bytes
    /// it replaces.
    pub fn show(&mut self, ui: &egui::Ui, id: egui::Id, at: egui::Rect) -> Option<(Candidate, usize)> {
        if !self.open() {
            self.area = None;
            return None;
        }
        let font = egui::TextStyle::Monospace.resolve(ui.style());
        let small = egui::TextStyle::Small.resolve(ui.style());
        let row = ui.text_style_height(&egui::TextStyle::Monospace) + 4.0;
        let rows = self.shown.len().min(ROWS);
        let height = row * rows as f32;
        // under the line, or over it where there is no place under
        let under = at.bottom() + height + 14.0 <= ui.ctx().content_rect().bottom();
        let (pivot, corner) = if under {
            (egui::Align2::LEFT_TOP, at.left_bottom() + egui::vec2(0.0, 2.0))
        } else {
            (egui::Align2::LEFT_BOTTOM, at.left_top() - egui::vec2(0.0, 2.0))
        };
        if std::mem::take(&mut self.follow) {
            let top = row * self.chosen as f32;
            self.offset = self.offset.clamp((top + row - height).max(0.0), top);
        }
        let mut clicked = None;
        let area = egui::Area::new(id.with("completion"))
            .order(egui::Order::Foreground)
            .pivot(pivot)
            .fixed_pos(corner)
            .constrain(true)
            .show(ui.ctx(), |ui| {
                egui::Frame::popup(ui.style()).inner_margin(3.0).show(ui, |ui| {
                    ui.spacing_mut().item_spacing.y = 0.0;
                    ui.set_width(WIDTH.min(ui.ctx().content_rect().width() - 24.0));
                    let output = egui::ScrollArea::vertical()
                        .max_height(height)
                        .min_scrolled_height(height)
                        .auto_shrink([false, true])
                        .vertical_scroll_offset(self.offset)
                        .show_rows(ui, row, self.shown.len(), |ui, lines| {
                            for line in lines {
                                let candidate = &self.all[self.shown[line].0];
                                let size = egui::vec2(ui.available_width(), row);
                                let (rect, response) = ui.allocate_exact_size(size, egui::Sense::click());
                                draw(ui, rect, candidate, &font, &small, line == self.chosen, response.hovered());
                                if response.on_hover_text(told(candidate)).clicked() {
                                    clicked = Some(line);
                                }
                            }
                        });
                    self.offset = output.state.clamped_offset().y;
                });
            });
        self.area = Some(area.response.rect);
        let accepted = self.candidate(clicked?);
        self.close();
        accepted
    }

    #[cfg(test)]
    pub fn labels(&self) -> Vec<&str> {
        if !self.wanted {
            return Vec::new();
        }
        self.shown.iter().map(|(at, _)| self.all[*at].label.as_str()).collect()
    }
}

/// A line of the list: the name, and what it is at the right, as much as there is place for.
fn draw(
    ui: &egui::Ui,
    rect: egui::Rect,
    candidate: &Candidate,
    font: &egui::FontId,
    small: &egui::FontId,
    chosen: bool,
    hovered: bool,
) {
    let visuals = ui.visuals();
    let (fill, text, weak) = if chosen {
        let text = visuals.selection.stroke.color;
        (visuals.selection.bg_fill, text, text)
    } else if hovered {
        (visuals.widgets.hovered.weak_bg_fill, visuals.text_color(), visuals.weak_text_color())
    } else {
        (egui::Color32::TRANSPARENT, visuals.text_color(), visuals.weak_text_color())
    };
    let painter = ui.painter().with_clip_rect(rect.intersect(ui.clip_rect()));
    painter.rect_filled(rect, 2.0, fill);
    let cut = |text: &str, font: &egui::FontId, colour, width: f32| {
        let mut job = egui::text::LayoutJob::simple_singleline(text.to_owned(), font.clone(), colour);
        job.wrap = egui::text::TextWrapping::truncate_at_width(width.max(0.0));
        ui.fonts_mut(|fonts| fonts.layout_job(job))
    };
    let name = cut(&candidate.label, font, text, rect.width() * 0.7);
    let centred = |galley: &egui::Galley| rect.center().y - galley.size().y / 2.0;
    let left = rect.left() + 4.0 + name.size().x;
    painter.galley(egui::pos2(rect.left() + 4.0, centred(&name)), name, text);
    let detail = candidate.detail.lines().next().unwrap_or_default();
    let detail = cut(detail, small, weak, rect.right() - left - 16.0);
    painter.galley(egui::pos2(rect.right() - 4.0 - detail.size().x, centred(&detail)), detail, weak);
}

/// What a candidate is, whole.
fn told(candidate: &Candidate) -> String {
    let mut told = candidate.detail.clone();
    if candidate.insert != candidate.label {
        if !told.is_empty() {
            told.push_str("\n\n");
        }
        told.push_str(&candidate.insert);
    }
    if told.is_empty() { candidate.label.clone() } else { told }
}

pub(super) fn is_word(c: char) -> bool {
    c.is_alphanumeric() || c == '_'
}

/// How many bytes at the end of `before` are the start of `candidate`, whatever the case: the
/// most there are, from the start of a word.
fn overlap(before: &str, candidate: &str) -> usize {
    let mut most = 0;
    let mut starts = before.char_indices().rev().peekable();
    for _ in candidate.chars() {
        let Some((at, c)) = starts.next() else { break };
        let previous = starts.peek().map(|(_, c)| *c);
        if is_word(c) && previous.is_some_and(is_word) {
            continue;
        }
        let typed = &before[at..];
        let mut given = candidate.chars().flat_map(char::to_lowercase);
        if typed.chars().flat_map(char::to_lowercase).all(|c| given.next() == Some(c)) {
            most = typed.len();
        }
    }
    most
}

/// Whether the end of `before` is in a comment, where nothing is proposed.
#[cfg(all(feature = "assembler", not(target_arch = "wasm32")))]
pub(super) fn commented(language: Language, before: &str) -> bool {
    let mut quote = None;
    let mut last = ' ';
    for c in before.chars() {
        match quote {
            Some(open) if c == open => quote = None,
            Some(_) => {}
            // the quote of AF'
            None if c == '\'' && is_word(last) => {}
            None if c == '"' || c == '\'' => quote = Some(c),
            None => {
                let starts = match language {
                    Language::Basm => c == ';' || (last, c) == ('/', '/'),
                    Language::Csl => c == ';',
                    Language::Bndbuild => c == '#' && last.is_whitespace(),
                    Language::Basic => c == '\'',
                };
                if starts {
                    return true;
                }
            }
        }
        last = c;
    }
    false
}

#[cfg(all(test, feature = "assembler", not(target_arch = "wasm32")))]
mod test {
    use super::*;

    fn candidate(label: &str) -> Candidate {
        Candidate { label: label.into(), detail: String::new(), insert: label.into(), cursor: label.len() }
    }

    #[test]
    fn a_candidate_replaces_what_it_starts_with() {
        for (before, candidate, over) in [
            ("\tl", "ld", 1),
            ("\tLD", "ld", 2),
            ("\tld a,mess", "message", 4),
            ("  - basm --sn", "--snapshot", 4),
            ("  dep: src/ma", "src/main.asm", 6),
            ("  dep: src/ma", "main.asm", 2),
            ("dep: {{ro", "{{root}}", 4),
            ("\tjr .vs", ".vsync", 3),
            ("\tcall mold", "ld", 0),
            ("\tcall mold", "old", 0),
            ("", "ld", 0),
            ("key_output 'RUN\\(R", "\\(RET)", 3),
            ("é", "É", 2),
        ] {
            assert_eq!(overlap(before, candidate), over, "{before:?} {candidate:?}");
        }
    }

    #[test]
    fn what_fits_is_shown_what_is_typed_first() {
        let mut completion = Completion::default();
        completion.want(false);
        completion.set(["reti", "ret", "rst", "ld", "ret"].map(candidate).to_vec());
        completion.fit(commented(Language::Basm, "\tret"), "\tret");
        assert_eq!(completion.labels(), ["ret", "reti"]);
        completion.fit(commented(Language::Basm, "\tr"), "\tr");
        assert_eq!(completion.labels(), ["ret", "rst", "reti"]);
        for before in ["\t", "\t; r", "\tx"] {
            completion.fit(commented(Language::Basm, before), before);
            assert!(!completion.open(), "{before:?}");
        }
        // asked for, all of them
        completion.want(true);
        completion.fit(commented(Language::Basm, "\t"), "\t");
        assert_eq!(completion.labels().len(), 4);
        completion.fit(
            commented(Language::Basm, "\tex af,af' : r"),
            "\tex af,af' : r",
        );
        assert_eq!(completion.labels().len(), 3);
        completion.close();
        assert!(!completion.open());
    }

    #[test]
    fn comments_are_told() {
        for (language, before, comment) in [
            (Language::Basm, " db \";\" ; x", true),
            (Language::Basm, " db \"; x", false),
            (Language::Basm, " ex af,af' ; x", true),
            (Language::Bndbuild, "a: b # x", true),
            (Language::Bndbuild, "# x", true),
            (Language::Bndbuild, "a: b#x", false),
            (Language::Csl, "wait 1;x", true),
        ] {
            assert_eq!(commented(language, before), comment, "{before}");
        }
    }
}
