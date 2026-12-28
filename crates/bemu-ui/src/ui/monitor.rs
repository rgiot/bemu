//! The Monitor window: the commands of VICE's monitor typed at a prompt, as `bemu --console`
//! and `POST /api/monitor` take them (see `bemu_debug_server::debug_server`'s `monitor`), with
//! what they answered above. The debugger keeps the console; the window types into it through
//! the command `monitor-run`, so a line run from the palette or a script is told here too.
//!
//! At the prompt: Enter runs the line (an empty one, the line before again), Tab completes the
//! word at the cursor, the arrows bring back the lines typed.

use bemu_commands::commands::Arg;
use bemu_debug_server::debug_server::{DebugServer, MonitorLine, MonitorLineKind};

use super::widgets;
use super::window::{Cx, ViewWindow};

/// The most candidates listed under the prompt.
const CHOICES: usize = 60;

#[derive(Default)]
pub(super) struct MonitorWindow {
    line: String,
    /// The lines run, the last one last, and the one the Up and Down keys brought back.
    past: Vec<String>,
    /// The lines of `past` that are an earlier session's: the arrows bring them back, an empty
    /// Enter does not run one again.
    before: usize,
    at: Option<usize>,
    /// The console's lines before this one are not shown (Clear).
    cleared: u64,
    /// What Tab found when the word could be several things.
    choices: Vec<String>,
    /// Where the cursor goes, in characters: the line was changed by a key that is not typing.
    cursor: Option<usize>,
}

/// As far as all of `candidates` agree, from their start.
fn shared(candidates: &[String]) -> &str {
    let Some(first) = candidates.first() else {
        return "";
    };
    let mut end = first.len();
    for candidate in &candidates[1..] {
        let same = first.char_indices().zip(candidate.chars()).find(|((_, a), b)| a != b);
        end = end.min(same.map_or(first.len().min(candidate.len()), |((at, _), _)| at));
    }
    &first[..end]
}

impl MonitorWindow {
    /// Tab at `cursor` (a place of the line, in characters): the word there becomes what it can
    /// only be, or goes as far as its candidates agree, which are then listed.
    fn complete(&mut self, debugger: &DebugServer, cursor: usize) {
        let at = self.line.char_indices().nth(cursor).map_or(self.line.len(), |(at, _)| at);
        let completion = debugger.monitor_completer().complete(&self.line[..at]);
        let agreed = shared(&completion.candidates).to_owned();
        // (a word already as long as what they share is left as typed: its case too)
        if agreed.len() > at - completion.start {
            self.line.replace_range(completion.start..at, &agreed);
            self.cursor = Some(self.line[..completion.start + agreed.len()].chars().count());
        }
        self.choices = match completion.candidates.len() {
            0 | 1 => Vec::new(),
            _ => completion.candidates,
        };
    }

    /// Enter: the line is run (an empty one: the line before again, `help` at first).
    fn run(&mut self, cx: &mut Cx) {
        let typed = std::mem::take(&mut self.line);
        let typed = typed.trim();
        // (after `a` the lines are instructions, and an empty one ends them)
        let assembling = cx.target.debugger().is_some_and(|debugger| debugger.monitor_assembling().is_some());
        let line = match typed {
            "" if !assembling => self.past[self.before.min(self.past.len())..].last().cloned().unwrap_or_else(|| "help".to_owned()),
            typed => typed.to_owned(),
        };
        if !typed.is_empty() && (self.past.len() <= self.before || self.past.last() != Some(&line)) {
            self.past.push(line.clone());
        }
        (self.at, self.cursor) = (None, None);
        self.choices.clear();
        cx.bus.push_with("monitor-run", Some(Arg::Text(line)));
    }

    /// The Up and Down keys: the lines run, one at a time, then the empty line again.
    fn recall(&mut self, step: isize) {
        let last = self.past.len();
        if step == 0 || last == 0 {
            return;
        }
        let at = self.at.unwrap_or(last).saturating_add_signed(step).min(last);
        self.line = self.past.get(at).cloned().unwrap_or_default();
        self.at = Some(at);
        self.cursor = Some(self.line.chars().count());
        self.choices.clear();
    }

    fn console(&self, ui: &mut egui::Ui, debugger: &DebugServer) {
        let lines: Vec<&MonitorLine> = debugger
            .monitor_console()
            .filter(|line| line.number >= self.cleared)
            .collect();
        let space = (ui.available_height() - 70.0).max(80.0);
        let row = ui.text_style_height(&egui::TextStyle::Monospace);
        egui::ScrollArea::both()
            .id_salt("monitor-console")
            .max_height(space)
            .min_scrolled_height(space)
            .auto_shrink([false, false])
            .stick_to_bottom(true)
            .show_rows(ui, row, lines.len().max(1), |ui, rows| {
                if lines.is_empty() {
                    ui.weak("The monitor: VICE's commands, typed below. help lists them, Tab completes them.");
                    return;
                }
                for line in &lines[rows] {
                    let text = egui::RichText::new(&line.text).monospace();
                    let text = match line.kind {
                        MonitorLineKind::Typed => text.strong(),
                        MonitorLineKind::Said => text,
                        MonitorLineKind::Wrong => text.color(ui.visuals().error_fg_color),
                    };
                    ui.add(egui::Label::new(text).extend());
                }
            });
    }

    fn prompt(&mut self, ui: &mut egui::Ui, cx: &mut Cx, debugger: &DebugServer) {
        let id = ui.make_persistent_id("monitor-line");
        let field = ui
            .horizontal(|ui| {
                let prompt = debugger.monitor_prompt(cx.target.motherboard());
                ui.label(egui::RichText::new(prompt.trim_end()).monospace());
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if ui.button("Clear").on_hover_text("Empty the console").clicked() {
                        self.cleared = debugger.monitor_console().last().map_or(self.cleared, |line| line.number + 1);
                    }
                    // (the focus is kept when Tab is pressed: it completes)
                    ui.add(
                        egui::TextEdit::singleline(&mut self.line)
                            .id(id)
                            .lock_focus(true)
                            .hint_text("step 3, mem c000, break bb5a if A = 0…")
                            .font(egui::TextStyle::Monospace)
                            .desired_width(f32::INFINITY),
                    )
                })
                .inner
            })
            .inner;
        if field.changed() {
            self.choices.clear();
            self.at = None;
        }
        if field.has_focus() {
            let (step, tab) = ui.input(|i| {
                let step = isize::from(i.key_pressed(egui::Key::ArrowDown)) - isize::from(i.key_pressed(egui::Key::ArrowUp));
                (step, i.key_pressed(egui::Key::Tab))
            });
            self.recall(step);
            if tab {
                let typed = self.line.chars().count();
                let cursor = egui::TextEdit::load_state(ui.ctx(), id)
                    .and_then(|state| state.cursor.char_range())
                    .map_or(typed, |range| range.primary.index.0.min(typed));
                self.complete(debugger, cursor);
            }
        }
        if widgets::submitted(&field) {
            self.run(cx);
            field.request_focus();
        }
        if let Some(cursor) = self.cursor.take() {
            if let Some(mut state) = egui::TextEdit::load_state(ui.ctx(), id) {
                let cursor = egui::text::CCursor::new(cursor);
                state.cursor.set_char_range(Some(egui::text::CCursorRange::one(cursor)));
                state.store(ui.ctx(), id);
            }
        }
        if !self.choices.is_empty() {
            let more = self.choices.len().saturating_sub(CHOICES);
            let mut listed = self.choices.iter().take(CHOICES).map(|choice| choice.trim_end()).collect::<Vec<_>>().join("   ");
            if more > 0 {
                listed.push_str(&format!("   … {more} more"));
            }
            ui.add(egui::Label::new(egui::RichText::new(listed).monospace().weak()).wrap());
        }
    }
}

impl ViewWindow for MonitorWindow {
    fn save(&self) -> serde_json::Value {
        // the last lines typed, for the arrows of the next session
        let from = self.past.len().saturating_sub(100);
        serde_json::json!({ "past": self.past[from..] })
    }

    fn load(&mut self, saved: &serde_json::Value) {
        let past = saved["past"].as_array().into_iter().flatten();
        self.past = past.filter_map(|line| line.as_str().map(str::to_owned)).collect();
        self.before = self.past.len();
    }

    fn ui(&mut self, ui: &mut egui::Ui, cx: &mut Cx) {
        let Some(debugger) = cx.target.debugger() else {
            ui.label("No debugger");
            return;
        };
        self.console(ui, debugger);
        widgets::rule(ui);
        self.prompt(ui, cx, debugger);
    }
}

#[cfg(test)]
mod test {
    use super::*;

    #[test]
    fn candidates_agree_as_far_as_their_common_start() {
        let texts = |words: &[&str]| words.iter().map(|word| (*word).to_owned()).collect::<Vec<_>>();
        assert_eq!(shared(&texts(&["registers ", "reset ", "return "])), "re");
        assert_eq!(shared(&texts(&["start", "stop"])), "st");
        assert_eq!(shared(&texts(&["disass "])), "disass ");
        assert_eq!(shared(&texts(&["hl = ", "hl' = "])), "hl");
        assert_eq!(shared(&texts(&["a", "b"])), "");
        assert_eq!(shared(&[]), "");
    }

    #[test]
    fn tab_completes_the_word_at_the_cursor() {
        let mut debugger = bemu_commands::commands::debugger();
        let mut symbols = bemu_base::symbols::SymbolTable::default();
        symbols.insert("start", 0x4000);
        symbols.insert("stop", 0x4010);
        debugger.add_symbols(&symbols);
        let mut window = MonitorWindow::default();
        let tab = |window: &mut MonitorWindow, line: &str, cursor: usize| {
            window.line = line.to_owned();
            window.cursor = None;
            window.complete(&debugger, cursor);
            (window.line.clone(), window.cursor, window.choices.clone())
        };
        // the only thing it can be: typed whole, the cursor after it
        assert_eq!(tab(&mut window, "mov", 3), ("move ".to_owned(), Some(5), Vec::new()));
        assert_eq!(tab(&mut window, "z", 1), ("step ".to_owned(), Some(5), Vec::new()));
        // several: as far as they agree, and their list
        let (line, cursor, choices) = tab(&mut window, "goto s", 6);
        assert_eq!((line.as_str(), cursor, choices.len()), ("goto st", Some(7), 2));
        let (line, cursor, choices) = tab(&mut window, "re", 2);
        assert_eq!((line.as_str(), cursor, choices.len()), ("re", None, 4));
        // in the middle of a line: what follows the cursor stays
        assert_eq!(tab(&mut window, "mem .p 4010", 6), ("mem .pc 4010".to_owned(), Some(7), Vec::new()));
        // nothing it can be: left as it is
        assert_eq!(tab(&mut window, "nosuch", 6), ("nosuch".to_owned(), None, Vec::new()));
    }

    #[test]
    fn the_lines_run_come_back_with_the_arrows() {
        let mut window = MonitorWindow::default();
        window.past = vec!["registers".to_owned(), "step 3".to_owned()];
        window.recall(-1);
        assert_eq!((window.line.as_str(), window.cursor), ("step 3", Some(6)));
        window.recall(-1);
        window.recall(-1);
        assert_eq!(window.line, "registers");
        window.recall(1);
        window.recall(1);
        assert_eq!(window.line, "");
        // kept for the next session, and read back
        let mut again = MonitorWindow::default();
        again.load(&window.save());
        assert_eq!(again.past, window.past);
    }
}
