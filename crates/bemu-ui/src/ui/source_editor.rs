//! The source editor of the Assembler and Build windows: a file's text with its lines numbered,
//! and with cpclib-lsp ([`bemu_commands::language_server`]) in colours, its errors underlined while it
//! is typed.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

use bemu_commands::commands::{CommandBus, CommandTarget};
use bemu_commands::cpclib_tools::{self, Tool};
use bemu_commands::language_server::{self, Language, Problem, Server};

use super::theme;
use super::widgets;

/// The longest source kept with the windows (a longer one is in a file).
const KEPT: usize = 256 * 1024;

/// Seconds between two looks at the file, which another editor may write.
const LOOK: f64 = 1.0;

pub(super) struct SourceEditor {
    pub text: String,
    pub file: Option<PathBuf>,
    /// The text is not what the file has.
    pub changed: bool,
    /// The line to go to at the next frame, from 1.
    pub go: Option<usize>,
    /// Whether the server's errors are shown: it knows basm's syntax, not the other assemblers'.
    pub checked: bool,
    language: Language,
    /// When the file read or written was modified (`None`: as it is at the next look).
    modified: Option<SystemTime>,
    /// The time of the last look at it.
    looked: f64,
    /// What could not be read or written.
    trouble: Option<String>,
    /// The language server chosen (`None`: the one of the `PATH`).
    program: Option<PathBuf>,
    server: Colours,
    /// The source in colours, and what it was made of.
    colours: Option<(u64, egui::text::LayoutJob)>,
}

/// The language server, looked for when the window is first drawn.
#[derive(Default)]
enum Colours {
    #[default]
    Unasked,
    Running(Box<Server>),
    /// The source is plain text: there is no server.
    Missing,
    /// The source is plain text, and why.
    None(String),
}

impl SourceEditor {
    pub fn new(language: Language, text: &str) -> Self {
        Self {
            text: text.into(),
            file: None,
            changed: false,
            go: None,
            checked: true,
            language,
            modified: None,
            looked: f64::NEG_INFINITY,
            trouble: None,
            program: None,
            server: Colours::Unasked,
            colours: None,
        }
    }

    /// The source `text` of `file` in place of this one.
    pub fn set_file(&mut self, file: &Path, text: String) {
        self.text = text;
        self.file = Some(file.to_owned());
        self.modified = modified(file);
        self.changed = false;
        self.trouble = None;
    }

    /// The text, to be written to `file`: its file from now on.
    pub fn save_as(&mut self, file: &Path) -> Vec<u8> {
        self.file = Some(file.to_owned());
        // not written yet
        self.modified = None;
        self.changed = false;
        self.trouble = None;
        self.text.clone().into_bytes()
    }

    /// Its file written, if it has one and the text is not what it has. `false`: it could not be,
    /// or another program wrote it since.
    pub fn save_now(&mut self) -> bool {
        let Some(file) = self.file.clone().filter(|_| self.changed) else { return true };
        if self.modified.is_some() && modified(&file).is_some_and(|now| Some(now) != self.modified) {
            self.trouble = Some(OVERTAKEN.into());
            return false;
        }
        self.write()
    }

    /// Its file written, whatever it has.
    pub fn write(&mut self) -> bool {
        let Some(file) = self.file.clone() else { return false };
        match std::fs::write(&file, &self.text) {
            Ok(()) => {
                self.modified = modified(&file);
                self.changed = false;
                self.trouble = None;
                true
            }
            Err(e) => {
                self.trouble = Some(format!("{}: {e}", file.display()));
                false
            }
        }
    }

    /// The file, and when it was modified: what changes when it is written, here or elsewhere.
    pub fn version(&self) -> Option<(PathBuf, Option<SystemTime>)> {
        self.file.clone().map(|file| (file, self.modified))
    }

    /// Follow what another program writes in the file.
    fn look(&mut self, ctx: &egui::Context) {
        let Some(file) = self.file.clone() else { return };
        let now = ctx.input(|i| i.time);
        if now - self.looked < LOOK {
            return;
        }
        self.looked = now;
        ctx.request_repaint_after(Duration::from_secs_f64(LOOK));
        let modified = modified(&file);
        if self.modified.is_none() {
            self.modified = modified;
        }
        if modified.is_none() || modified == self.modified {
            return;
        }
        if self.changed {
            self.trouble = Some(OVERTAKEN.into());
        } else if let Ok(bytes) = std::fs::read(&file) {
            self.text = String::from_utf8_lossy(&bytes).into_owned();
            self.modified = modified;
        }
    }

    pub fn server_program(&self) -> Option<&Path> {
        self.program.as_deref()
    }

    /// The language server is `program` from now on.
    pub(super) fn set_server(&mut self, program: &Path) {
        self.program = Some(program.to_owned());
        self.server = Colours::Unasked;
    }

    pub fn closed(&mut self) {
        self.server = Colours::Unasked;
    }

    /// Its file, and why it has no colours.
    pub fn file_row(&mut self, ui: &mut egui::Ui, target: &dyn CommandTarget, bus: &mut CommandBus) {
        self.look(ui.ctx());
        let name = self.file.as_ref().map_or("No file".to_owned(), |file| file.display().to_string());
        ui.horizontal_wrapped(|ui| {
            ui.weak(format!("{name}{}", if self.changed { " (changed)" } else { "" }));
            let missing = matches!(self.server, Colours::Missing);
            // the one of the PATH, or chosen, is the user's own to replace
            let ours = self.program.is_none()
                && (missing || Tool::Lsp.downloaded().is_some_and(|ours| language_server::find() == Some(ours)));
            let download = follow(ui, target, Tool::Lsp, ours, missing);
            if missing && download == cpclib_tools::State::Done && language_server::find().is_some() {
                self.server = Colours::Unasked;
            }
            let why = match &self.server {
                Colours::Missing => Some("cpclib-lsp is not on this machine"),
                Colours::None(why) => Some(why.as_str()),
                _ => None,
            };
            if let Some(why) = why {
                ui.separator();
                ui.weak(format!("No colours: {why}"));
                if missing && !matches!(download, cpclib_tools::State::Running(..)) {
                    widgets::command_button(ui, target, bus, "cpclib-tools-download", "Download it");
                }
                widgets::command_button(ui, target, bus, "assembler-language-server", "Choose cpclib-lsp…");
                if ui.button("Try again").on_hover_text("Start it again, or look for it on the PATH").clicked() {
                    self.server = Colours::Unasked;
                }
                if self.program.is_some()
                    && ui.button("Use the PATH's").on_hover_text("Forget the program chosen").clicked()
                {
                    self.program = None;
                    self.server = Colours::Unasked;
                }
            }
        });
        if let Some(trouble) = &self.trouble {
            widgets::error(ui, trouble);
        }
    }

    /// Give the source to the language server, take what it said.
    fn ask_server(&mut self, ctx: &egui::Context) {
        if matches!(self.server, Colours::Unasked) {
            let ctx = ctx.clone();
            self.server = match self.program.clone().or_else(language_server::find) {
                None => Colours::Missing,
                Some(program) => match Server::start(&program, self.language, move || ctx.request_repaint()) {
                    Ok(server) => Colours::Running(Box::new(server)),
                    Err(e) => Colours::None(format!("{}: {e}", program.display())),
                },
            };
        }
        if let Colours::Running(server) = &mut self.server {
            if !server.update(self.file.as_deref(), &self.text) {
                self.server = Colours::None("cpclib-lsp stopped".into());
            }
        }
    }

    /// What the server says of line `number`, from 0.
    fn problems<'a>(&'a self, number: usize, line: &'a str) -> impl Iterator<Item = &'a Problem> {
        let server = match &self.server {
            Colours::Running(server) if self.checked => Some(server),
            _ => None,
        };
        server.into_iter().flat_map(move |server| server.problems(number, line))
    }

    /// The source, its lines numbered; `lit` ones as in error.
    pub(super) fn show(&mut self, ui: &mut egui::Ui, lit: &BTreeSet<usize>) {
        let font = egui::TextStyle::Monospace.resolve(ui.style());
        let digits = self.text.lines().count().max(1).to_string().len().max(3);
        let glyph = ui.fonts_mut(|fonts| fonts.glyph_width(&font, '0'));
        let gutter = glyph * digits as f32 + 10.0;
        let go = self.go.take();
        self.ask_server(ui.ctx());
        // the lines in error, from 1, with what is said of them
        let wrong: BTreeMap<usize, (bool, String)> = self
            .text
            .split('\n')
            .enumerate()
            .filter_map(|(number, line)| {
                let mut error = false;
                let said: Vec<&str> = self
                    .problems(number, line)
                    .inspect(|problem| error |= problem.error)
                    .map(|problem| problem.message.as_str())
                    .collect();
                (!said.is_empty()).then(|| (number + 1, (error, said.join("\n"))))
            })
            .collect();
        let (mut server, none) = match std::mem::take(&mut self.server) {
            Colours::Running(server) => (Some(server), Colours::Unasked),
            other => (None, other),
        };
        let mut colours = self.colours.take();
        let basm = self.checked;
        let paint = font.clone();
        let mut layouter = |ui: &egui::Ui, text: &dyn egui::TextBuffer, width: f32| {
            let text = text.as_str();
            let key = key(text, server.as_ref().map_or(0, |server| server.changes), ui.visuals().dark_mode, basm, paint.size);
            let (_, job) = match colours.take() {
                Some(made) if made.0 == key => colours.insert(made),
                _ => colours.insert((key, coloured(ui.visuals(), &paint, text, server.as_deref_mut(), basm))),
            };
            let mut job = job.clone();
            job.wrap.max_width = width;
            ui.fonts_mut(|fonts| fonts.layout_job(job))
        };
        let id = ui.make_persistent_id("source");
        if let Some(line) = go {
            // the cursor at the start of the line
            let at: usize = self.text.split_inclusive('\n').take(line - 1).map(|l| l.chars().count()).sum();
            let mut state = egui::text_edit::TextEditState::load(ui.ctx(), id).unwrap_or_default();
            let cursor = egui::text::CCursor::new(at);
            state.cursor.set_char_range(Some(egui::text::CCursorRange::one(cursor)));
            state.store(ui.ctx(), id);
            ui.memory_mut(|memory| memory.request_focus(id));
        }
        if self.language == Language::Bndbuild && ui.memory(|memory| memory.has_focus(id)) {
            // YAML has no tabs
            ui.input_mut(|input| {
                if input.consume_key(egui::Modifiers::NONE, egui::Key::Tab) {
                    input.events.push(egui::Event::Text("  ".into()));
                }
            });
        }
        egui::ScrollArea::both()
            .id_salt("source-editor")
            .auto_shrink([false, false])
            .show(ui, |ui| {
                ui.horizontal_top(|ui| {
                    ui.add_space(gutter);
                    let output = egui::TextEdit::multiline(&mut self.text)
                        .id(id)
                        .code_editor()
                        .layouter(&mut layouter)
                        .desired_width(f32::INFINITY)
                        .desired_rows(8)
                        .show(ui);
                    if output.response.response.changed() {
                        self.changed = true;
                    }
                    let left = output.response.response.rect.left() - 6.0;
                    let clip = ui.clip_rect();
                    let mut number = 1;
                    let mut starts = true;
                    for row in &output.galley.rows {
                        let rect = row.rect().translate(output.galley_pos.to_vec2());
                        if starts {
                            if rect.bottom() >= clip.top() && rect.top() <= clip.bottom() {
                                let said = wrong.get(&number);
                                let color = if lit.contains(&number) || said.is_some_and(|(error, _)| *error) {
                                    ui.visuals().error_fg_color
                                } else if said.is_some() {
                                    ui.visuals().warn_fg_color
                                } else {
                                    ui.visuals().weak_text_color()
                                };
                                if let Some((_, said)) = said {
                                    let line = egui::Rect::from_x_y_ranges(left - gutter..=clip.right(), rect.y_range());
                                    ui.interact(line, id.with(number), egui::Sense::hover()).on_hover_text_at_pointer(said);
                                }
                                ui.painter().text(
                                    egui::pos2(left, rect.center().y),
                                    egui::Align2::RIGHT_CENTER,
                                    number,
                                    font.clone(),
                                    color,
                                );
                            }
                            if go == Some(number) {
                                ui.scroll_to_rect(rect, Some(egui::Align::Center));
                            }
                        }
                        starts = row.ends_with_newline;
                        number += usize::from(starts);
                    }
                });
            });
        self.server = server.map_or(none, Colours::Running);
        self.colours = colours;
    }

    /// Its part of what a workspace keeps.
    pub fn save(&self, saved: &mut serde_json::Value) {
        // the text of a file unchanged is read from it again
        let text = (self.changed || self.file.is_none()).then_some(&self.text);
        saved["text"] = serde_json::json!(text.filter(|text| text.len() <= KEPT));
        saved["file"] = serde_json::json!(self.file);
        saved["modified"] = serde_json::json!(self.modified.and_then(millis));
        saved["languageServer"] = serde_json::json!(self.program);
    }

    pub fn load(&mut self, saved: &serde_json::Value) {
        self.file = saved["file"].as_str().map(PathBuf::from);
        if let Some(text) = saved["text"].as_str() {
            self.text = text.to_owned();
            self.changed = self.file.is_some();
            // as it was when it was read: written by another program since, it is not written over
            self.modified = saved["modified"]
                .as_u64()
                .and_then(|then| {
                    let now = modified(self.file.as_deref()?)?;
                    Some(if millis(now) == Some(then) { now } else { SystemTime::UNIX_EPOCH })
                });
        } else if let Some(file) = self.file.clone() {
            match std::fs::read(&file) {
                Ok(bytes) => self.set_file(&file, String::from_utf8_lossy(&bytes).into_owned()),
                Err(e) => {
                    self.trouble = Some(format!("{}: {e}", file.display()));
                    self.file = None;
                }
            }
        }
        self.program = saved["languageServer"].as_str().map(PathBuf::from);
        self.server = Colours::Unasked;
    }
}

const OVERTAKEN: &str = "Another program wrote the file since: Save writes over it, Open… takes what it has";

fn modified(file: &Path) -> Option<SystemTime> {
    std::fs::metadata(file).ok()?.modified().ok()
}

fn millis(time: SystemTime) -> Option<u64> {
    time.duration_since(SystemTime::UNIX_EPOCH).ok()?.as_millis().try_into().ok()
}

/// Download `tool` if that is wanted: `ours` (none is the user's own), and `missing` or not looked at
/// for a day. Draws where the download is.
pub(super) fn follow(
    ui: &mut egui::Ui,
    target: &dyn CommandTarget,
    tool: Tool,
    ours: bool,
    missing: bool,
) -> cpclib_tools::State {
    let state = cpclib_tools::state(tool);
    let wanted = target.settings().is_some_and(|settings| settings.download_tools);
    // the tests download nothing
    if ours && wanted && !cfg!(test) && state == cpclib_tools::State::Idle && (missing || tool.due()) {
        tool.download();
    }
    match &state {
        cpclib_tools::State::Running(had, of) => {
            ui.ctx().request_repaint_after(Duration::from_millis(200));
            if missing {
                let megabytes = |bytes: &u64| format!("{:.1} MB", *bytes as f64 / 1e6);
                let had = if *of == 0 { String::new() } else { format!(": {} of {}", megabytes(had), megabytes(of)) };
                ui.weak(format!("Downloading {}{had}", tool.name()));
            }
        }
        // a newer one that cannot be had is not missed
        cpclib_tools::State::Failed(why) if missing => {
            widgets::error(ui, format!("{} is not downloaded: {why}", tool.name()));
        }
        _ => {}
    }
    state
}

/// What a tool said, line by line: the line clicked that leads somewhere.
pub(super) fn said<'a, T>(
    ui: &mut egui::Ui,
    lines: impl Iterator<Item = (&'a str, Option<(T, String)>)>,
) -> Option<T> {
    let mut clicked = None;
    egui::ScrollArea::vertical()
        .id_salt("said")
        .auto_shrink([false, false])
        .stick_to_bottom(true)
        .show(ui, |ui| {
            for (text, place) in lines {
                let text = egui::RichText::new(text).monospace();
                let Some((place, name)) = place else {
                    ui.label(text);
                    continue;
                };
                let response = ui
                    .add(egui::Label::new(text).sense(egui::Sense::click()))
                    .on_hover_cursor(egui::CursorIcon::PointingHand)
                    .on_hover_text(format!("Go to {name}"));
                if response.clicked() {
                    clicked = Some(place);
                }
            }
        });
    clicked
}

/// What the source in colours is made of.
fn key(text: &str, said: u64, dark: bool, basm: bool, size: f32) -> u64 {
    use std::hash::{Hash, Hasher};
    let mut hasher = std::hash::DefaultHasher::new();
    (text, said, dark, basm, size.to_bits()).hash(&mut hasher);
    hasher.finish()
}

/// `text` with the colours of what the server knows of it, the errors underlined.
fn coloured(
    visuals: &egui::Visuals,
    font: &egui::FontId,
    text: &str,
    mut server: Option<&mut Server>,
    basm: bool,
) -> egui::text::LayoutJob {
    let plain = egui::TextFormat::simple(font.clone(), visuals.text_color());
    if let Some(server) = &mut server {
        server.follow(text);
    }
    let mut job = egui::text::LayoutJob::default();
    let mut lines = text.split('\n').enumerate().peekable();
    while let Some((number, line)) = lines.next() {
        let (tokens, problems) = match &server {
            Some(server) => (
                server.tokens(number, line),
                server.problems(number, line).filter(|_| basm).map(|p| (seen(line, p), p.error)).collect(),
            ),
            None => (Vec::new(), Vec::new()),
        };
        // the line cut where a colour or an underline starts or ends
        let mut cuts: BTreeSet<usize> = [0, line.len()].into();
        cuts.extend(tokens.iter().flat_map(|token| [token.start, token.end]));
        cuts.extend(problems.iter().flat_map(|((start, end), _)| [*start, *end]));
        let cuts: Vec<usize> = cuts.into_iter().collect();
        for cut in cuts.windows(2) {
            let mut format = plain.clone();
            let kind = tokens.iter().find(|token| token.start <= cut[0] && cut[1] <= token.end);
            if let Some(colour) = kind.and_then(|token| theme::source(visuals, token.kind)) {
                format.color = colour;
            }
            let mut over = problems.iter().filter(|((start, end), _)| *start <= cut[0] && cut[1] <= *end);
            if let Some((_, first)) = over.next() {
                let error = *first || over.any(|(_, error)| *error);
                let colour = if error { visuals.error_fg_color } else { visuals.warn_fg_color };
                format.underline = egui::Stroke::new(1.5, colour);
            }
            job.append(&line[cut[0]..cut[1]], 0.0, format);
        }
        if lines.peek().is_some() {
            job.append("\n", 0.0, plain.clone());
        }
    }
    job
}

/// Where a problem is underlined in `line`: a place alone is not seen, its line is.
fn seen(line: &str, problem: &Problem) -> (usize, usize) {
    if problem.start < problem.end {
        return (problem.start, problem.end);
    }
    let start = line.len() - line.trim_start().len();
    (start, line.trim_end().len().max(start))
}

#[cfg(test)]
mod test {
    use super::*;

    const EXAMPLE: &str = "\torg &4000\n\tld a,65\n\tcall &bb5a\t; an A\n\tret\n";

    #[test]
    fn a_file_written_elsewhere_is_followed_not_written_over() {
        let file = std::env::temp_dir().join(format!("bemu-editor-test-{}.asm", std::process::id()));
        let write = |text: &str, second: u64| {
            std::fs::write(&file, text).unwrap();
            let to = std::fs::File::options().write(true).open(&file).unwrap();
            to.set_modified(SystemTime::UNIX_EPOCH + Duration::from_secs(1_000_000 + second)).unwrap();
        };
        let ctx = egui::Context::default();
        write("one", 0);
        let mut editor = SourceEditor::new(Language::Basm, "");
        editor.set_file(&file, "one".into());
        write("two", 1);
        editor.look(&ctx);
        assert_eq!((editor.text.as_str(), editor.changed), ("two", false));
        // typed here: written, and known to be
        editor.text = "three".into();
        editor.changed = true;
        assert!(editor.save_now());
        assert_eq!(std::fs::read(&file).unwrap(), b"three");
        editor.text = "four".into();
        editor.changed = true;
        let mut saved = serde_json::json!({});
        editor.save(&mut saved);
        write("five", 2);
        let mut again = SourceEditor::new(Language::Basm, "");
        again.load(&saved);
        for editor in [&mut editor, &mut again] {
            assert_eq!(editor.text, "four");
            assert!(!editor.save_now() && editor.trouble.is_some());
            assert_eq!(std::fs::read(&file).unwrap(), b"five");
        }
        assert!(editor.write());
        assert_eq!(std::fs::read(&file).unwrap(), b"four");
        let _ = std::fs::remove_file(&file);
    }

    /// The window's source drawn as it is typed, `turns` times at random.
    fn typed(program: Option<&Path>, turns: u32) -> SourceEditor {
        let ctx = egui::Context::default();
        let mut window = SourceEditor::new(Language::Basm, EXAMPLE);
        match program {
            Some(program) => window.set_server(program),
            None => window.server = Colours::Unasked,
        }
        let pieces = ["\n", "\r\n", "\tld a,", "é", "€𝄞", "\"", " ; ", "&40", "\n\n\n", "label ", "(", "\t"];
        let mut random = 12345u32;
        let mut next = move |below: usize| {
            random = random.wrapping_mul(1_103_515_245).wrapping_add(12345);
            (random >> 16) as usize % below
        };
        for turn in 0..turns {
            match next(8) {
                0 => window.text.clear(),
                1 | 2 => {
                    let at = |n: usize, text: &str| text.char_indices().nth(n).map_or(text.len(), |(at, _)| at);
                    let count = window.text.chars().count() + 1;
                    let (a, b) = (at(next(count), &window.text), at(next(count), &window.text));
                    window.text.replace_range(a.min(b)..a.max(b), "");
                }
                3 => window.text = EXAMPLE.repeat(1 + next(3)),
                _ => {
                    let count = window.text.chars().count() + 1;
                    let at = window.text.char_indices().nth(next(count)).map_or(window.text.len(), |(at, _)| at);
                    window.text.insert_str(at, pieces[next(pieces.len())]);
                }
            }
            let input = egui::RawInput {
                time: Some(f64::from(turn) * 0.02),
                screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(600.0, 400.0))),
                ..Default::default()
            };
            ctx.run_ui(input, |ui| window.show(ui, &BTreeSet::new())).textures_delta.clear();
            std::thread::sleep(std::time::Duration::from_millis(next(12) as u64));
        }
        window
    }

    #[test]
    fn what_is_not_a_server_leaves_a_plain_source() {
        let window = typed(Some(Path::new("/no/such/cpclib-lsp")), 20);
        assert!(matches!(&window.server, Colours::None(why) if why.contains("no/such")));
        let mut saved = serde_json::json!({});
        window.save(&mut saved);
        assert_eq!(saved["languageServer"], "/no/such/cpclib-lsp");
        // programs that end at once, that say anything, that give back what they are told
        #[cfg(unix)]
        for program in ["/bin/true", "/bin/ls", "/bin/cat"] {
            typed(Some(Path::new(program)), 60);
        }
    }

    /// `cpclib-lsp` itself, on the `PATH`.
    #[test]
    #[ignore = "needs cpclib-lsp on the PATH"]
    fn a_source_is_typed_with_the_server() {
        let window = typed(None, 1500);
        assert!(matches!(window.server, Colours::Running(_)));
    }
}
