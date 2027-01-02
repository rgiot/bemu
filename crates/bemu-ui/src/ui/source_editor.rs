//! The source editor of the Assembler, Build and CSL script windows: a file's text with its lines
//! numbered, and with cpclib-lsp ([`bemu_commands::language_server`]) in colours, its errors
//! underlined while it is typed, what may be typed proposed ([`super::completion`]).

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

use bemu_commands::ansi;
use bemu_commands::commands::{CommandBus, CommandTarget};
use bemu_commands::cpclib_tools::{self, Tool};
use bemu_commands::language_server::{self, Candidate, Definition, Language, Problem, Run, Server};
pub(super) use bemu_commands::source_map::moved;
use bemu_commands::source_map::same_lines;

use super::completion::{self, Completion};
use super::theme;
use super::widgets;

/// Seconds between two looks at the file, which another editor may write.
const LOOK: f64 = 1.0;

pub struct SourceEditor {
    pub text: String,
    pub file: Option<PathBuf>,
    /// Its name while it is in no file, no other source's.
    unsaved: PathBuf,
    /// The text is not what the file has.
    pub changed: bool,
    /// The line to go to at the next frame, from 1.
    pub go: Option<usize>,
    /// Whether the server's errors are shown: it knows basm's syntax, not the other assemblers'.
    pub checked: bool,
    /// The lines the machine is at, from 1: over a background, kept in view when `follow` says so.
    pub at: BTreeSet<usize>,
    pub follow: bool,
    /// The breakpoints of its lines, from 1, whether the debugger has each (`None`: it has no
    /// column for them).
    pub breakpoints: Option<BTreeMap<usize, bool>>,
    /// What is wrong in its lines, from 1, that the language server does not say: shown as what it
    /// says, over a background, the first one brought in view when it is new.
    pub told: BTreeMap<usize, String>,
    told_last: BTreeMap<usize, String>,
    /// The line begun, whose number is asked to the server: from 0, with the line above it.
    begun: Option<(usize, String)>,
    /// The line whose breakpoint was clicked.
    pub break_clicked: Option<usize>,
    /// Whether what can be run from its lines is offered, and what was clicked (a project's).
    pub runnable: bool,
    pub run_clicked: Option<Run>,
    /// Whether it is typed in.
    pub focused: bool,
    /// The line followed last.
    followed: Option<usize>,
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
    /// Which server it is was looked for so (see [`language_server::is_own`]).
    own: bool,
    /// The source in colours, and what it was made of.
    colours: Option<(u64, egui::text::LayoutJob)>,
    completion: Completion,
    /// What may be typed is to be asked while the cursor is there, in characters.
    ask: Option<usize>,
    /// Where the cursor was, in characters.
    completed_at: usize,
    /// Another tab is asked for, for a source with no file yet.
    pub another: bool,
    /// The text drawn, for its menu, and the word its menu was opened on.
    sheet: Option<egui::Response>,
    pointed: String,
    /// The symbol whose definition is to be asked, and whether its instruction is shown already.
    sought: Option<(String, bool)>,
    /// The one asked, when nothing is shown yet.
    seeking: Option<String>,
    /// The file and the line found.
    elsewhere: Option<(PathBuf, usize)>,
    /// Its "Save as…" was clicked: the file being asked is for it.
    pub saving: bool,
    /// The other sources are to be written.
    pub save_others: bool,
    waiting: Option<Opened>,
    answered: Option<Opened>,
}

/// A source to open: its file, its text, the line to go to.
type Opened = (PathBuf, String, Option<usize>);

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

/// The width of the breakpoints' column.
const BREAKPOINTS: f32 = 16.0;

/// The breakpoint of a line in its `column`, `set` in the debugger, waiting for a program or not
/// there (`None`); whether it was clicked.
fn breakpoint(ui: &egui::Ui, column: egui::Rect, id: egui::Id, set: Option<&bool>) -> bool {
    let response = ui.interact(column, id, egui::Sense::click());
    let (center, color) = (column.center(), theme::breakpoint(ui.visuals()));
    let radius = (column.height().min(column.width()) * 0.35).min(5.0);
    match set {
        Some(true) => {
            ui.painter().circle_filled(center, radius, color);
        }
        Some(false) => {
            ui.painter()
                .circle_stroke(center, radius, egui::Stroke::new(1.5_f32, color));
        }
        None if response.hovered() => {
            ui.painter()
                .circle_filled(center, radius, color.gamma_multiply(0.4));
        }
        None => {}
    }
    response
        .on_hover_text(match set {
            Some(true) => "Remove the breakpoint",
            Some(false) => {
                "This breakpoint waits for its line to be assembled (by basm). Click to remove it"
            }
            None => "Add a breakpoint",
        })
        .clicked()
}

/// What can be run from a line in its `column`; what was clicked.
fn run_button(
    ui: &egui::Ui,
    column: egui::Rect,
    id: egui::Id,
    runs: &[Run],
    enabled: bool,
) -> Option<Run> {
    let response = ui.interact(column, id, egui::Sense::click());
    let colour = if !enabled {
        ui.visuals().weak_text_color()
    } else if response.hovered() {
        ui.visuals().strong_text_color()
    } else {
        theme::run(ui.visuals())
    };
    let (center, size) = (
        column.center(),
        (column.height().min(column.width()) * 0.3).min(5.0),
    );
    // (a command is a part of its rule: smaller)
    let size = if runs.iter().all(|run| run.command.is_some()) {
        size * 0.75
    } else {
        size
    };
    let points = vec![
        center + egui::vec2(-size * 0.8, -size),
        center + egui::vec2(size, 0.0),
        center + egui::vec2(-size * 0.8, size),
    ];
    ui.painter().add(egui::Shape::convex_polygon(
        points,
        colour,
        egui::Stroke::NONE,
    ));
    let told = |run: &Run| match run.command {
        None => format!("Build {}", run.target),
        Some(command) => format!("Run only command {} of {}", command + 1, run.target),
    };
    let hover = if enabled {
        runs.iter().map(told).collect::<Vec<_>>().join("\n")
    } else {
        "A build is running, or the project has no file yet".to_owned()
    };
    let response = response.on_hover_text(hover);
    if !enabled {
        return None;
    }
    if let [run] = runs {
        return response.clicked().then(|| run.clone());
    }
    // (a template's line makes several rules)
    let mut chosen = None;
    egui::Popup::menu(&response).show(|ui| {
        egui::ScrollArea::vertical()
            .max_height(300.0)
            .show(ui, |ui| {
                for run in runs {
                    if ui.button(told(run)).clicked() {
                        chosen = Some(run.clone());
                    }
                }
            });
    });
    chosen
}

/// The word of `text` its byte `at` is in, or ends.
fn word_at(text: &str, at: usize) -> &str {
    let is_not = |c: char| !(c.is_ascii_alphanumeric() || "_.@$".contains(c));
    let start = text[..at].rfind(is_not).map_or(0, |before| before + text[before..].chars().next().map_or(1, char::len_utf8));
    let end = text[at..].find(is_not).map_or(text.len(), |after| at + after);
    &text[start..end]
}

/// [`moved`], a line changed being still a line: `None` only when it was taken out.
pub(super) fn kept(was: &str, now: &str, line: usize) -> Option<usize> {
    moved(was, now, line).or_else(|| {
        let (was, now): (Vec<&str>, Vec<&str>) = (was.lines().collect(), now.lines().collect());
        let (_, under) = same_lines(&was, &now);
        // (it is after the lines that are the same above)
        (line <= now.len() - under).then_some(line)
    })
}

impl SourceEditor {
    pub fn new(language: Language, text: &str) -> Self {
        static COUNT: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(1);
        let number = COUNT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        Self {
            text: text.into(),
            file: None,
            unsaved: format!("unsaved-{number}.asm").into(),
            changed: false,
            go: None,
            checked: true,
            at: BTreeSet::new(),
            follow: false,
            breakpoints: None,
            told: BTreeMap::new(),
            told_last: BTreeMap::new(),
            begun: None,
            break_clicked: None,
            runnable: false,
            run_clicked: None,
            focused: false,
            followed: None,
            language,
            modified: None,
            looked: f64::NEG_INFINITY,
            trouble: None,
            program: None,
            server: Colours::Unasked,
            own: language_server::is_own(),
            colours: None,
            completion: Completion::default(),
            ask: None,
            completed_at: 0,
            another: false,
            sheet: None,
            pointed: String::new(),
            sought: None,
            seeking: None,
            elsewhere: None,
            saving: false,
            save_others: false,
            waiting: None,
            answered: None,
        }
    }

    /// Its file's name, marked when it has not the changes made here.
    pub fn name(&self) -> Option<String> {
        let name = self.file.as_ref()?.file_name()?.to_string_lossy();
        Some(format!("{name}{}", if self.changed { "*" } else { "" }))
    }

    /// Its file, or the name that stands for it.
    pub fn path(&self) -> &Path {
        self.file.as_ref().unwrap_or(&self.unsaved)
    }

    /// Whether it is `file` that it has.
    pub fn is_of(&self, file: &Path) -> bool {
        let same = |own: &PathBuf| own == file || own.canonicalize().is_ok_and(|own| file.canonicalize().is_ok_and(|file| own == file));
        self.file.as_ref().is_some_and(same)
    }

    /// Whether another source may take its place.
    pub fn is_blank(&self) -> bool {
        self.file.is_none() && !self.changed
    }

    /// The line that defines `symbol` is wanted, `known` being whether its instruction's is shown.
    pub fn seek(&mut self, symbol: &str, known: bool) {
        self.sought = Some((symbol.to_owned(), known));
    }

    /// The file and the line of what was followed, when it is not in this source.
    pub fn followed_to(&mut self) -> Option<(PathBuf, usize)> {
        self.elsewhere.take()
    }

    pub fn warn(&mut self, why: String) {
        self.trouble = Some(why);
    }

    pub fn new_button(&mut self, ui: &mut egui::Ui) {
        self.another |= ui.button("New").on_hover_text("Another tab, for a source with no file yet").clicked();
    }

    /// Whether the source `text` of `file` has to wait: this one has changes that no file has, what
    /// becomes of them is asked first.
    pub fn hold(&mut self, file: &Path, text: &str, line: Option<usize>) -> bool {
        if self.changed {
            self.waiting = Some((file.to_owned(), text.to_owned(), line));
        }
        self.changed
    }

    /// The source that waited, once the answer is to open it.
    pub fn opened(&mut self) -> Option<Opened> {
        self.answered.take()
    }

    fn ask_waiting(&mut self, ui: &mut egui::Ui) {
        let Some((file, ..)) = &self.waiting else { return };
        let name = file.file_name().unwrap_or(file.as_os_str()).to_string_lossy();
        let question = format!("Open {name}? The changes made here are not saved");
        let mut open = false;
        ui.horizontal_wrapped(|ui| {
            widgets::warning(ui, question);
            if self.file.is_some() && ui.button("Save and open").clicked() {
                open = self.save_now();
            }
            open |= ui.button("Open without saving").clicked();
            if ui.button("Cancel").clicked() {
                self.waiting = None;
            }
        });
        if open {
            self.answered = self.waiting.take();
            ui.ctx().request_repaint();
        }
    }

    /// The source `text` of `file` in place of this one.
    pub fn set_file(&mut self, file: &Path, text: String) {
        self.text = text;
        self.file = Some(file.to_owned());
        self.modified = modified(file);
        self.changed = false;
        self.trouble = None;
        self.completion.close();
    }

    /// `file` is its file from now on: the text, to be written there ([`Self::write`]).
    pub fn save_as(&mut self, file: &Path) -> Vec<u8> {
        self.file = Some(file.to_owned());
        // not written yet
        self.modified = None;
        self.changed = true;
        self.trouble = None;
        self.text.clone().into_bytes()
    }

    /// Whether `file` is what [`Self::save_as`] gave it, not written yet.
    pub fn is_to_write(&self, file: &Path) -> bool {
        self.changed && self.modified.is_none() && self.file.as_deref() == Some(file)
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
        match bemu_base::file::write_whole(&file, &self.text) {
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

    /// What went wrong with its file.
    pub fn trouble(&self) -> Option<&str> {
        self.trouble.as_deref()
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
        // (what the CPC has in memory is not taken away by another program)
        if self.changed || self.language == Language::Basic {
            self.trouble = Some(OVERTAKEN.into());
        } else if let Ok(bytes) = std::fs::read(&file) {
            self.text = String::from_utf8_lossy(&bytes).into_owned();
            self.modified = modified;
        }
    }

    /// What the server says of the rules of the project `text` (`None`: not known, or not yet).
    pub fn rules(&mut self, text: &str) -> Option<&[language_server::Rule]> {
        match &mut self.server {
            Colours::Running(server) => server.rules(text),
            _ => None,
        }
    }

    pub fn server_program(&self) -> Option<&Path> {
        self.program.as_deref()
    }

    /// The language server is `program` from now on.
    pub fn set_server(&mut self, program: &Path) {
        self.program = Some(program.to_owned());
        self.server = Colours::Unasked;
    }

    pub fn closed(&mut self) {
        self.server = Colours::Unasked;
        self.completion.close();
    }

    /// Its file, and why it has no colours.
    pub fn file_row(&mut self, ui: &mut egui::Ui, target: &dyn CommandTarget, bus: &mut CommandBus) {
        self.look(ui.ctx());
        let basic = self.language == Language::Basic;
        let name = self.file.as_ref().map_or("No file".to_owned(), |file| file.display().to_string());
        ui.horizontal_wrapped(|ui| {
            if basic {
                let changed = if self.changed { " (changed)" } else { "" };
                let file = self.file.as_ref().and_then(|file| file.file_name());
                let file = file.map(|file| format!(", {}{changed}", file.to_string_lossy()));
                ui.weak(format!("The program in the machine's memory{}", file.unwrap_or_default()));
            } else {
                ui.weak(format!("{name}{}", if self.changed { " (changed)" } else { "" }));
            }
            let missing = matches!(self.server, Colours::Missing);
            // the one of the PATH, or chosen, is the user's own to replace
            let ours = self.program.is_none()
                && (missing || Tool::Lsp.downloaded().is_some_and(|ours| language_server::find() == Some(ours)));
            let download = follow(ui, target, Tool::Lsp, ours, missing);
            if missing && download == cpclib_tools::State::Done && language_server::find().is_some() {
                self.server = Colours::Unasked;
            }
            let why = match &self.server {
                Colours::Missing if self.own => Some("bemu has not downloaded its cpclib-lsp"),
                Colours::Missing => Some("cpclib-lsp is not on this machine"),
                Colours::None(why) => Some(why.as_str()),
                _ => None,
            };
            if let Some(why) = why {
                ui.separator();
                ui.weak(format!("No colours: {why}"));
                if missing && !matches!(download, cpclib_tools::State::Running(..)) {
                    widgets::command_button(ui, target, bus, name!("cpclib-tools-download"), "Download it");
                }
                widgets::command_button(ui, target, bus, name!("assembler-language-server"), "Choose cpclib-lsp…");
                if ui.button("Try again").on_hover_text("Start it again, or look for it on the PATH").clicked() {
                    self.server = Colours::Unasked;
                }
                if self.program.is_some()
                    && ui
                        .button(if self.own {
                            "Use bemu's"
                        } else {
                            "Use the PATH's"
                        })
                        .on_hover_text("Forget the program chosen")
                        .clicked()
                {
                    self.program = None;
                    self.server = Colours::Unasked;
                }
            }
        });
        if let Some(trouble) = &self.trouble {
            widgets::error(ui, trouble);
        }
        self.ask_waiting(ui);
    }

    /// The server is the one downloaded, or this machine's: looked for again when that changed.
    fn served_by(&mut self, own: bool) {
        if std::mem::replace(&mut self.own, own) != own && self.program.is_none() {
            self.server = Colours::Unasked;
        }
    }

    /// Give the source to the language server, take what it said.
    fn ask_server(&mut self, ctx: &egui::Context) {
        self.served_by(language_server::is_own());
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
        self.follow_definition(ctx);
    }

    /// Ask the definition wanted, and go to the one found.
    fn follow_definition(&mut self, ctx: &egui::Context) {
        let Colours::Running(server) = &mut self.server else {
            // (the instruction's line is what there is)
            if let Some((symbol, false)) = self.sought.take() {
                self.trouble = Some(format!(
                    "{symbol}: its definition is not known without cpclib-lsp"
                ));
            }
            return;
        };
        if let Some((symbol, known)) = self.sought.take_if(|(symbol, _)| server.define(symbol)) {
            self.seeking = Some(symbol).filter(|_| !known);
        }
        let Some(found) = server.definition() else {
            return;
        };
        let seeking = self.seeking.take();
        match found {
            Some(Definition { file: None, line }) => self.go = Some(line),
            Some(Definition {
                file: Some(file),
                line,
            }) => self.elsewhere = Some((file, line)),
            None => {
                if let Some(symbol) = seeking {
                    self.trouble = Some(format!("{symbol}: cpclib-lsp finds no definition"));
                }
            }
        }
        ctx.request_repaint();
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
        // the lines of BASIC have numbers of their own
        let numbered = self.language != Language::Basic;
        let dots = if self.breakpoints.is_some() || self.language == Language::Bndbuild {
            BREAKPOINTS
        } else {
            0.0
        };
        let gutter = dots
            + if numbered {
                glyph * digits as f32 + 10.0
            } else {
                10.0
            };
        self.ask_server(ui.ctx());
        let go = self.go.take();
        let first = self.at.first().copied();
        let follow = first.filter(|_| self.follow && go.is_none() && first != self.followed);
        self.followed = first;
        let visuals = ui.visuals().clone();
        // the lines in error, from 1, with what is said of them
        let mut wrong: BTreeMap<usize, (bool, String)> = self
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
        for (number, why) in &self.told {
            let (error, said) = wrong.entry(*number).or_default();
            *error = true;
            *said = if said.is_empty() {
                why.clone()
            } else {
                format!("{why}\n{said}")
            };
        }
        let new = (self.told != self.told_last)
            .then(|| self.told.keys().next().copied())
            .flatten();
        self.told_last.clone_from(&self.told);
        let (mut server, none) = match std::mem::take(&mut self.server) {
            Colours::Running(server) => (Some(server), Colours::Unasked),
            other => (None, other),
        };
        // what each line can run, from 1
        let mut runs: BTreeMap<usize, Vec<Run>> = BTreeMap::new();
        if let Some(server) = server
            .as_mut()
            .filter(|_| self.language == Language::Bndbuild)
        {
            for run in server.runs(&self.text) {
                runs.entry(run.line).or_default().push(run);
            }
        }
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
        self.completion_keys(ui.ctx(), id);
        if self.language == Language::Bndbuild && ui.memory(|memory| memory.has_focus(id)) {
            // YAML has no tabs
            ui.input_mut(|input| {
                if input.consume_key(egui::Modifiers::NONE, egui::Key::Tab) {
                    input.events.push(egui::Event::Text("  ".into()));
                }
            });
        }
        // where the cursor is: in the text, and on the screen
        let mut cursor = None;
        // what is followed: its line, from 0, and its byte there
        let mut pointed = None;
        egui::ScrollArea::both()
            .id_salt("source-editor")
            .auto_shrink([false, false])
            .show(ui, |ui| {
                ui.horizontal_top(|ui| {
                    ui.add_space(gutter);
                    // under the text: its background, the lines the machine is at
                    let under = ui.painter().add(egui::Shape::Noop);
                    let mut marks = Vec::new();
                    let output = egui::TextEdit::multiline(&mut self.text)
                        .id(id)
                        .code_editor()
                        .background_color(egui::Color32::TRANSPARENT)
                        .layouter(&mut layouter)
                        .desired_width(f32::INFINITY)
                        .desired_rows(8)
                        .show(ui);
                    self.focused = output.response.response.has_focus();
                    if output.response.response.secondary_clicked() {
                        let at = super::expressions::byte_under_pointer(
                            &output.response.response,
                            &output.galley,
                            output.galley_pos,
                            &self.text,
                        );
                        self.pointed = at.map(|at| word_at(&self.text, at).to_owned()).unwrap_or_default();
                    }
                    // a symbol, an include: followed with Ctrl or Cmd (on a Mac, Ctrl makes it the
                    // other button)
                    let response = &output.response.response;
                    if matches!(self.language, Language::Basm | Language::Bndbuild)
                        && ui.input(|i| i.modifiers.ctrl || i.modifiers.command)
                    {
                        let at = super::expressions::byte_under_pointer(
                            response,
                            &output.galley,
                            output.galley_pos,
                            &self.text,
                        );
                        if let Some(at) = at.filter(|at| !word_at(&self.text, *at).is_empty()) {
                            ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
                            if response.clicked() || response.secondary_clicked() {
                                let before = &self.text[..at];
                                let start = before.rfind('\n').map_or(0, |end| end + 1);
                                pointed = Some((before.matches('\n').count(), at - start));
                            }
                        }
                    }
                    self.sheet = Some(output.response.response.clone());
                    let changed = output.response.response.changed();
                    if changed {
                        self.changed = true;
                    }
                    cursor = output.cursor_range.filter(|range| range.is_empty()).map(|range| {
                        let at = output.galley.pos_from_cursor(range.primary);
                        (range.primary.index.0, at.translate(output.galley_pos.to_vec2()), changed)
                    });
                    let left = output.response.response.rect.left() - 6.0;
                    let clip = ui.clip_rect();
                    let mut number = 1;
                    let mut starts = true;
                    for row in &output.galley.rows {
                        let rect = row.rect().translate(output.galley_pos.to_vec2());
                        if self.at.contains(&number) {
                            let line = egui::Rect::from_x_y_ranges(left - gutter + 6.0..=clip.right(), rect.y_range());
                            let bar = line.with_max_x(line.left() + 3.0);
                            marks.push(egui::Shape::rect_filled(line, 0.0, theme::current_line(&visuals)));
                            marks.push(egui::Shape::rect_filled(bar, 0.0, theme::current_line_bar(&visuals)));
                        }
                        if self.told.contains_key(&number) {
                            let line = egui::Rect::from_x_y_ranges(
                                left - gutter + 6.0..=clip.right(),
                                rect.y_range(),
                            );
                            let paper = visuals.error_fg_color.gamma_multiply(0.18);
                            marks.push(egui::Shape::rect_filled(line, 0.0, paper));
                        }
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
                                if let Some(breakpoints) = &self.breakpoints {
                                    let at = egui::pos2(left - gutter + 6.0, rect.top());
                                    let column = egui::Rect::from_min_size(
                                        at,
                                        egui::vec2(dots, rect.height()),
                                    );
                                    if breakpoint(
                                        ui,
                                        column,
                                        id.with(("breakpoint", number)),
                                        breakpoints.get(&number),
                                    ) {
                                        self.break_clicked = Some(number);
                                    }
                                }
                                if let Some(runs) = runs.get(&number) {
                                    let at = egui::pos2(left - gutter + 6.0, rect.top());
                                    let column = egui::Rect::from_min_size(
                                        at,
                                        egui::vec2(dots, rect.height()),
                                    );
                                    let clicked = run_button(
                                        ui,
                                        column,
                                        id.with(("run", number)),
                                        runs,
                                        self.runnable,
                                    );
                                    self.run_clicked = clicked.or(self.run_clicked.take());
                                }
                                let mark = if numbered {
                                    number.to_string()
                                } else if color == ui.visuals().weak_text_color() {
                                    String::new()
                                } else {
                                    "!".to_owned()
                                };
                                ui.painter().text(
                                    egui::pos2(left, rect.center().y),
                                    egui::Align2::RIGHT_CENTER,
                                    mark,
                                    font.clone(),
                                    color,
                                );
                            }
                            if [go, follow, new].contains(&Some(number)) {
                                ui.scroll_to_rect(rect, Some(egui::Align::Center));
                            }
                        }
                        starts = row.ends_with_newline;
                        number += usize::from(starts);
                    }
                    let paper = output.response.response.rect;
                    marks.insert(0, egui::Shape::rect_filled(paper, 2.0, visuals.text_edit_bg_color()));
                    ui.painter().set(under, egui::Shape::Vec(marks));
                });
            });
        if let (Some((number, column)), Some(server)) = (pointed, &mut server) {
            server.define_at(number, column);
        }
        if let Some(server) = server
            .as_deref_mut()
            .filter(|_| self.language == Language::Basic)
        {
            self.number_line(ui.ctx(), id, server, cursor);
        }
        let accepted = self.complete(ui, id, server.as_deref_mut(), cursor);
        self.server = server.map_or(none, Colours::Running);
        self.colours = colours;
        if let Some((candidate, over)) = accepted {
            self.accept(ui.ctx(), id, &candidate, over);
        }
    }

    /// A line begun with Return has its number, as `AUTO` gives it: the server says which.
    fn number_line(
        &mut self,
        ctx: &egui::Context,
        id: egui::Id,
        server: &mut Server,
        cursor: Option<(usize, egui::Rect, bool)>,
    ) {
        if let Some((cursor, _, true)) = cursor {
            let (number, column, _) = place(&self.text, cursor);
            let returned = ctx.input(|input| input.key_pressed(egui::Key::Enter));
            if returned
                && column == 0
                && number > 0
                && server.update(self.file.as_deref(), &self.text)
            {
                let above = self.text.split('\n').nth(number - 1).unwrap_or_default();
                self.begun = Some((number, above.to_owned()));
                server.line_begun(number);
            }
        }
        let Some((number, start)) = server.line_start() else {
            return;
        };
        let Some((begun, above)) = self.begun.take().filter(|(begun, _)| *begun == number) else {
            return;
        };
        let Some(cursor) = Self::cursor(ctx, id) else {
            return;
        };
        let (text, cursor) = match numbered(&self.text, begun, &above, &start, cursor) {
            Some(numbered) => numbered,
            None => return,
        };
        self.text = text;
        self.changed = true;
        self.completed_at = cursor;
        let mut state = egui::text_edit::TextEditState::load(ctx, id).unwrap_or_default();
        state
            .cursor
            .set_char_range(Some(egui::text::CCursorRange::one(
                egui::text::CCursor::new(cursor),
            )));
        state.store(ctx, id);
        ctx.request_repaint();
    }

    /// The menu of the source drawn: the runs of the label under the pointer are counted.
    pub(super) fn count_menu(&mut self, target: &dyn CommandTarget, bus: &mut CommandBus) {
        if let Some(sheet) = self.sheet.take() {
            super::counters::countable(sheet, target, bus, || super::counters::labels_in(target, &self.pointed));
        }
    }

    /// The cursor of the source, in characters, when nothing is selected.
    fn cursor(ctx: &egui::Context, id: egui::Id) -> Option<usize> {
        let state = egui::text_edit::TextEditState::load(ctx, id)?;
        let range = state.cursor.char_range().filter(|range| range.is_empty())?;
        Some(range.primary.index.0)
    }

    /// What may be typed in the last line is shown, once the server has said it.
    #[cfg(test)]
    pub fn propose(&mut self) {
        self.go = Some(self.text.split('\n').count());
        self.completion.want(true);
        self.ask = Some(self.text.rsplit_once('\n').map_or(0, |(above, _)| above.chars().count() + 1));
    }

    /// The keys that are the list's, not the source's.
    fn completion_keys(&mut self, ctx: &egui::Context, id: egui::Id) {
        if !ctx.memory(|memory| memory.has_focus(id)) {
            return;
        }
        let Some(cursor) = Self::cursor(ctx, id) else { return };
        let (_, _, at) = place(&self.text, cursor);
        match self.completion.keys(ctx, &self.text[..at]) {
            completion::Key::Nothing => {}
            completion::Key::Ask => {
                self.completion.want(true);
                self.ask = Some(cursor);
            }
            completion::Key::Accept(candidate, over) => self.accept(ctx, id, &candidate, over),
        }
    }

    /// Ask what may be typed at the cursor, show it: what is clicked, and the bytes it replaces.
    fn complete(
        &mut self,
        ui: &egui::Ui,
        id: egui::Id,
        server: Option<&mut Server>,
        cursor: Option<(usize, egui::Rect, bool)>,
    ) -> Option<(Candidate, usize)> {
        // a click on the list takes the focus from the source, for a moment
        let clicked = self.completion.under_pointer(ui.ctx());
        let focused = ui.memory(|memory| memory.has_focus(id)) || clicked;
        let (Some(server), Some((cursor, rect, changed)), true) = (server, cursor, focused) else {
            if self.ask.is_none() {
                self.completion.close();
            }
            return None;
        };
        let (number, column, at) = place(&self.text, cursor);
        let before = &self.text[at - column..at];
        let mut ask = self.ask.take() == Some(cursor);
        if changed {
            let typed = ui.input(|input| input.events.iter().any(|event| matches!(event, egui::Event::Text(_))));
            match before.chars().next_back() {
                Some(last) if typed && !last.is_whitespace() => {
                    self.completion.want(false);
                    ask = true;
                }
                // a letter taken back: the list goes on
                Some(last) if !typed && !last.is_whitespace() && self.completion.open() => ask = true,
                _ => self.completion.close(),
            }
        } else if self.completed_at != cursor && !ask {
            // moved
            self.completion.close();
        }
        self.completed_at = cursor;
        if ask && server.update(self.file.as_deref(), &self.text) {
            // asked again until the server is ready
            self.ask = (!server.complete(number, column)).then_some(cursor);
        }
        if let Some(candidates) = server.candidates() {
            self.completion.set(candidates);
        }
        self.completion
            .fit(completion::commented(self.language, before), before);
        if self.completion.open() {
            // Escape is the list's: the source keeps the focus
            let keep = egui::EventFilter {
                tab: true,
                horizontal_arrows: true,
                vertical_arrows: true,
                escape: true,
            };
            ui.memory_mut(|memory| memory.set_focus_lock_filter(id, keep));
        }
        self.completion.show(ui, id, rect)
    }

    /// Type `candidate` in place of the `over` bytes before the cursor.
    fn accept(&mut self, ctx: &egui::Context, id: egui::Id, candidate: &Candidate, over: usize) {
        let Some(cursor) = Self::cursor(ctx, id) else { return };
        let (_, column, at) = place(&self.text, cursor);
        let line = &self.text[at - column..at];
        let indent = &line[..line.len() - line.trim_start().len()];
        let indented = |text: &str| text.replace('\n', &format!("\n{indent}"));
        let (head, tail) = candidate.insert.split_at(candidate.cursor);
        let (head, tail) = (indented(head), indented(tail));
        let start = at - over;
        let cursor = self.text[..start].chars().count() + head.chars().count();
        self.text.replace_range(start..at, &(head + &tail));
        self.changed = true;
        self.completed_at = cursor;
        let mut state = egui::text_edit::TextEditState::load(ctx, id).unwrap_or_default();
        state.cursor.set_char_range(Some(egui::text::CCursorRange::one(egui::text::CCursor::new(cursor))));
        state.store(ctx, id);
        ctx.memory_mut(|memory| memory.request_focus(id));
        ctx.request_repaint();
    }

    /// Its part of what a workspace keeps.
    pub fn save(&self, saved: &mut serde_json::Value) {
        // the text of a file unchanged is read from it again, what no file has is kept whole
        let text = (self.changed || self.file.is_none()).then_some(&self.text);
        saved["text"] = serde_json::json!(text);
        saved["file"] = serde_json::json!(self.file);
        saved["modified"] = serde_json::json!(self.modified.and_then(millis));
        saved["languageServer"] = serde_json::json!(self.program);
    }

    pub fn load(&mut self, saved: &serde_json::Value) {
        self.file = saved["file"].as_str().map(PathBuf::from);
        if let Some(text) = saved["text"].as_str() {
            self.changed = self.file.is_some() || text != self.text;
            self.text = text.to_owned();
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

/// `text` with `start` at the start of its line `number`, from 0, and where its `cursor` is then. Typed
/// since, it may not be that line any more (`above`, the one before it, is another), or it has its
/// number: `None`.
fn numbered(
    text: &str,
    number: usize,
    above: &str,
    start: &str,
    cursor: usize,
) -> Option<(String, usize)> {
    let mut lines = text.split('\n').skip(number - 1);
    if lines.next()? != above
        || lines
            .next()?
            .trim_start()
            .starts_with(|c: char| c.is_ascii_digit())
    {
        return None;
    }
    let at: usize = text.split_inclusive('\n').take(number).map(str::len).sum();
    let moves = cursor >= text[..at].chars().count();
    let numbered = [&text[..at], start, &text[at..]].concat();
    Some((
        numbered,
        cursor + if moves { start.chars().count() } else { 0 },
    ))
}

/// Where the character `cursor` of `text` is: its line, from 0, its place in it and in the text,
/// in bytes.
fn place(text: &str, cursor: usize) -> (usize, usize, usize) {
    let at = text.char_indices().nth(cursor).map_or(text.len(), |(at, _)| at);
    let before = &text[..at];
    let line = before.rfind('\n').map_or(0, |end| end + 1);
    (before.matches('\n').count(), at - line, at)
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

/// A line a tool said: its text, the styles it has, whether it tells an error.
#[derive(Clone, Copy, Default)]
pub(super) struct Line<'a> {
    pub text: &'a str,
    pub styles: &'a [(std::ops::Range<usize>, ansi::Style)],
    pub error: bool,
}

impl<'a> From<&'a str> for Line<'a> {
    fn from(text: &'a str) -> Self {
        Self {
            text,
            ..Self::default()
        }
    }
}

impl Line<'_> {
    fn job(&self, ui: &egui::Ui) -> egui::text::LayoutJob {
        let visuals = ui.visuals();
        let colour = if self.error {
            visuals.error_fg_color
        } else {
            visuals.text_color()
        };
        let plain =
            egui::TextFormat::simple(egui::TextStyle::Monospace.resolve(ui.style()), colour);
        let mut job = egui::text::LayoutJob::default();
        let mut add = |part: &str, format| {
            if !part.is_empty() {
                job.append(part, 0.0, format);
            }
        };
        let mut at = 0;
        for (part, style) in self.styles {
            add(&self.text[at..part.start], plain.clone());
            let mut format = plain.clone();
            if let Some(colour) = style.colour {
                format.color = theme::terminal(visuals, colour);
            } else if style.bold && !self.error {
                // (the window's font has no bold)
                format.color = visuals.strong_text_color();
            }
            if style.weak {
                format.color = format.color.gamma_multiply(0.7);
            }
            format.italics = style.italic;
            if style.underlined {
                format.underline = egui::Stroke::new(1.0_f32, format.color);
            }
            add(&self.text[part.clone()], format);
            at = part.end;
        }
        add(&self.text[at..], plain);
        job
    }
}

/// What a tool said, line by line: the line clicked that leads somewhere. `new`: it was said just
/// now, its last line is shown wherever the one before was scrolled to.
pub(super) fn said<'a, T>(
    ui: &mut egui::Ui,
    lines: impl Iterator<Item = (Line<'a>, Option<(T, String)>)>,
    new: bool,
) -> Option<T> {
    let mut clicked = None;
    let mut area = egui::ScrollArea::vertical()
        .id_salt("said")
        .auto_shrink([false, false])
        .stick_to_bottom(true);
    if new {
        // (past the end: brought back to it once the lines are measured. Drawn again at once, else
        // what is shown stays until something else moves)
        area = area.vertical_scroll_offset(1e6);
        ui.ctx().request_discard("the end of what was said");
    }
    area.show(ui, |ui| {
        for (text, place) in lines {
            let text = text.job(ui);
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

    /// The number of a line begun goes before what was typed since, unless the line is another.
    #[test]
    fn a_line_begun_has_its_number() {
        let numbered = |text: &str, cursor| super::numbered(text, 1, "10 CLS", "20 ", cursor);
        assert_eq!(numbered("10 CLS\n", 7), Some(("10 CLS\n20 ".into(), 10)));
        assert_eq!(
            numbered("10 CLS\nPR\n30 END", 9),
            Some(("10 CLS\n20 PR\n30 END".into(), 12))
        );
        assert_eq!(numbered("10 CLS\n\n", 2), Some(("10 CLS\n20 \n".into(), 2)));
        assert_eq!(numbered("10 CLS\n15 ", 10), None);
        assert_eq!(numbered("5 CLS\n\n", 6), None);
        assert_eq!(numbered("10 CLS", 6), None);
    }

    #[test]
    fn the_word_pointed_is_the_whole_label() {
        let text = "é main.loop: call .two";
        for at in [3, 7, 12] {
            assert_eq!(word_at(text, at), "main.loop", "{at}");
        }
        assert_eq!(word_at(text, text.len()), ".two");
        assert_eq!(word_at("", 0), "");
    }

    /// What was just said is shown to its end, even when what was said before was scrolled up.
    #[test]
    fn the_last_line_said_is_shown() {
        let ctx = egui::Context::default();
        let mut time = 0.0;
        let mut frame = |lines: &[String], mut new: bool, wheel: f32| {
            time += 0.02;
            let middle = egui::pos2(100.0, 50.0);
            let mut events = vec![egui::Event::PointerMoved(middle)];
            if wheel != 0.0 {
                events.push(egui::Event::MouseWheel {
                    unit: egui::MouseWheelUnit::Point,
                    delta: egui::vec2(0.0, wheel),
                    phase: egui::TouchPhase::Move,
                    source: egui::MouseWheelSource::Wheel,
                    modifiers: Default::default(),
                });
            }
            let input = egui::RawInput {
                time: Some(time),
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2(300.0, 100.0),
                )),
                events,
                ..Default::default()
            };
            let out = ctx.run_ui(input, |ui| {
                // (taken, as the window does: the frame may be drawn twice)
                said::<()>(
                    ui,
                    lines.iter().map(|line| (line.as_str().into(), None)),
                    std::mem::take(&mut new),
                );
            });
            let seen = |shape: &egui::epaint::ClippedShape| match &shape.shape {
                egui::Shape::Text(text) => shape
                    .clip_rect
                    .intersects(text.visual_bounding_rect())
                    .then(|| text.galley.text().to_owned()),
                _ => None,
            };
            let seen = out.shapes.iter().filter_map(seen).collect::<Vec<_>>();
            let mut out = out;
            out.textures_delta.clear();
            seen
        };
        let lines = |what: &str| (0..50).map(|n| format!("{what} {n}")).collect::<Vec<_>>();
        let (first, second) = (lines("first"), lines("second"));
        assert!(frame(&first, true, 0.0).contains(&"first 49".to_owned()));
        for _ in 0..40 {
            frame(&first, false, 200.0);
        }
        assert!(
            !frame(&first, false, 0.0).contains(&"first 49".to_owned()),
            "scrolled up"
        );
        assert!(
            frame(&second, true, 0.0).contains(&"second 49".to_owned()),
            "its end, at once"
        );
        assert!(
            frame(&second, false, 0.0).contains(&"second 49".to_owned()),
            "and it stays there"
        );
    }

    #[test]
    fn a_line_is_found_after_an_edit() {
        let was = "a\nb\nc\nd\n";
        assert_eq!(moved(was, was, 3), Some(3));
        assert_eq!(moved(was, "a\nnew\nb\nc\nd\n", 1), Some(1));
        assert_eq!(moved(was, "a\nnew\nb\nc\nd\n", 3), Some(4));
        assert_eq!(moved(was, "a\nb\nX\nd\n", 3), None);
        assert_eq!(moved(was, "a\nb\nX\nd\n", 4), Some(4));
        assert_eq!(moved(was, "c\nd\n", 4), Some(2));
        assert_eq!(moved(was, "c\nd\n", 1), None);
    }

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

    /// The server is looked for again when the other one is wanted, unless one was chosen here.
    #[test]
    fn the_server_follows_the_setting() {
        let mut editor = SourceEditor::new(Language::Csl, "reset\n");
        editor.served_by(false);
        editor.server = Colours::Missing;
        editor.served_by(false);
        assert!(matches!(editor.server, Colours::Missing));
        editor.served_by(true);
        assert!(matches!(editor.server, Colours::Unasked));
        editor.program = Some("chosen".into());
        editor.server = Colours::Missing;
        editor.served_by(false);
        assert!(matches!(editor.server, Colours::Missing));
    }

    /// The server bemu downloads colours a CSL script.
    #[test]
    #[ignore = "needs the cpclib-lsp downloaded by bemu"]
    fn the_server_downloaded_colours_a_script() {
        let program = Tool::Lsp.downloaded().expect("downloaded");
        let mut editor = SourceEditor::new(Language::Csl, "csl_version 1.5\nreset\nwait 1000\n");
        editor.set_server(&program);
        let ctx = egui::Context::default();
        let end = std::time::Instant::now() + Duration::from_secs(20);
        loop {
            editor.ask_server(&ctx);
            let Colours::Running(server) = &editor.server else {
                panic!("it does not run")
            };
            if !server.tokens(1, "reset").is_empty() {
                break;
            }
            assert!(std::time::Instant::now() < end, "no colours");
            std::thread::sleep(Duration::from_millis(20));
        }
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

    /// A source with the cursor at its end, driven by what the keyboard does.
    struct Typist {
        ctx: egui::Context,
        editor: SourceEditor,
        time: f64,
    }

    impl Typist {
        fn new(language: Language, text: &str) -> Self {
            let mut editor = SourceEditor::new(language, text);
            editor.go = Some(text.split('\n').count());
            let mut typist = Self { ctx: egui::Context::default(), editor, time: 0.0 };
            typist.frame(Vec::new());
            // (`go` is at the last line; Ctrl+End does nothing in egui on a Mac)
            typist.key(egui::Key::End, egui::Modifiers::NONE);
            typist
        }

        fn frame(&mut self, events: Vec<egui::Event>) {
            self.held(events, egui::Modifiers::NONE);
        }

        /// A frame with `modifiers` held.
        fn held(&mut self, mut events: Vec<egui::Event>, modifiers: egui::Modifiers) {
            events.insert(0, egui::Event::ModifiersChanged(modifiers));
            self.time += 0.02;
            let input = egui::RawInput {
                time: Some(self.time),
                screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(600.0, 400.0))),
                events,
                ..Default::default()
            };
            let editor = &mut self.editor;
            self.ctx.run_ui(input, |ui| editor.show(ui, &BTreeSet::new())).textures_delta.clear();
        }

        fn key(&mut self, key: egui::Key, modifiers: egui::Modifiers) {
            for pressed in [true, false] {
                self.frame(vec![egui::Event::Key { key, physical_key: None, pressed, repeat: false, modifiers }]);
            }
        }

        fn write(&mut self, text: &str) {
            for c in text.chars() {
                if c == '\n' {
                    self.key(egui::Key::Enter, egui::Modifiers::NONE);
                    continue;
                }
                self.frame(vec![egui::Event::Text(c.into())]);
            }
        }

        /// As if the server had answered.
        fn given(&mut self, labels: &[&str]) {
            let candidate = |label: &&str| Candidate {
                label: (*label).into(),
                detail: String::new(),
                insert: (*label).into(),
                cursor: label.len(),
            };
            self.editor.completion.set(labels.iter().map(candidate).collect());
            self.frame(Vec::new());
        }

        /// The list, once the server has given `label`.
        fn offered(&mut self, label: &str) {
            let end = std::time::Instant::now() + Duration::from_secs(20);
            while !self.editor.completion.labels().contains(&label) {
                assert!(std::time::Instant::now() < end, "{label}: {:?}", self.editor.completion.labels());
                std::thread::sleep(Duration::from_millis(10));
                self.frame(Vec::new());
            }
        }

        /// `label` chosen in the list, and typed.
        fn accept(&mut self, label: &str) {
            self.offered(label);
            let at = self.editor.completion.labels().iter().position(|shown| *shown == label).unwrap();
            for _ in 0..at {
                self.key(egui::Key::ArrowDown, egui::Modifiers::NONE);
            }
            self.key(egui::Key::Tab, egui::Modifiers::NONE);
        }
    }

    /// Return begins a line of BASIC with its number, typed on without waiting for it.
    #[test]
    #[ignore = "needs cpclib-lsp on the PATH"]
    fn the_server_numbers_the_lines_of_basic() {
        let mut typist = Typist::new(Language::Basic, "10 CLS\n50 END");
        let end = std::time::Instant::now() + Duration::from_secs(60);
        let until = |typist: &mut Typist, done: &dyn Fn(&SourceEditor) -> bool| {
            while !done(&typist.editor) {
                assert!(std::time::Instant::now() < end, "{}", typist.editor.text);
                std::thread::sleep(Duration::from_millis(5));
                typist.frame(Vec::new());
            }
        };
        let coloured = |editor: &SourceEditor| match &editor.server {
            Colours::Running(server) => !server.tokens(0, "10 CLS").is_empty(),
            _ => false,
        };
        until(&mut typist, &coloured);
        for number in (90..=890).step_by(40) {
            typist.write("\nREM");
            until(&mut typist, &|editor| {
                editor.text.ends_with(&format!("\n{number} REM"))
            });
            typist.write("x");
            assert!(
                typist.editor.text.ends_with(&format!("\n{number} REMx")),
                "the cursor"
            );
        }
        // between two lines, a number between theirs
        typist.editor.go = Some(1);
        typist.frame(Vec::new());
        typist.key(egui::Key::End, egui::Modifiers::NONE);
        typist.write("\n");
        until(&mut typist, &|editor| {
            editor.text.starts_with("10 CLS\n20 \n50 END\n")
        });
    }

    /// A click beside a line gives the line, and moves nothing in the text.
    #[test]
    fn a_breakpoint_is_clicked_beside_its_line() {
        let mut typist = Typist::new(Language::Basm, " nop\n nop\n ret");
        typist.editor.server = Colours::Missing;
        let plain = typist.editor.sheet.as_ref().unwrap().rect.left();
        typist.editor.breakpoints = Some([(2, true), (3, false)].into());
        typist.frame(Vec::new());
        let sheet = typist.editor.sheet.as_ref().unwrap().rect;
        assert_eq!(sheet.left(), plain + BREAKPOINTS);
        let font = egui::TextStyle::Monospace.resolve(&typist.ctx.style_of(egui::Theme::Dark));
        let row = typist.ctx.fonts_mut(|fonts| fonts.row_height(&font));
        for line in 1..=3 {
            let pos = egui::pos2(6.0, sheet.top() + 2.0 + row * (line as f32 - 0.5));
            typist.frame(vec![egui::Event::PointerMoved(pos)]);
            for pressed in [true, false] {
                let button = egui::PointerButton::Primary;
                typist.frame(vec![egui::Event::PointerButton {
                    pos,
                    button,
                    pressed,
                    modifiers: Default::default(),
                }]);
            }
            assert_eq!(typist.editor.break_clicked.take(), Some(line));
        }
        assert!(!typist.editor.changed);
    }

    /// Ctrl (Cmd) and a click on a symbol or the name of an include follow it; a plain click does not.
    #[test]
    #[ignore = "needs cpclib-lsp on the PATH"]
    fn a_definition_is_followed_with_ctrl_and_a_click() {
        let folder = std::env::temp_dir().join(format!("bemu_follow_{}", std::process::id()));
        std::fs::create_dir_all(folder.join("lib")).unwrap();
        let lib = folder.join("lib/a.asm");
        std::fs::write(&lib, " nop\naway ret\n").unwrap();
        let text = "here\n call here\n call away\n include \"lib/a.asm\"\n";
        let (plain, command, ctrl) = (
            egui::Modifiers::NONE,
            egui::Modifiers::COMMAND,
            egui::Modifiers::CTRL,
        );
        let (primary, secondary) = (egui::PointerButton::Primary, egui::PointerButton::Secondary);
        for (word, line, modifiers, button, gone, elsewhere) in [
            ("here", 2, plain, primary, None, None),
            ("here", 2, command, primary, Some(1), None),
            ("away", 3, ctrl, primary, None, Some(2)),
            // (what a Mac makes of it)
            ("lib/a", 4, ctrl, secondary, None, Some(1)),
            ("call", 2, command, primary, None, None),
        ] {
            let mut typist = Typist::new(Language::Basm, text);
            typist.editor.file = Some(folder.join("main.asm"));
            let sheet = typist.editor.sheet.as_ref().unwrap().rect;
            let font = egui::TextStyle::Monospace.resolve(&typist.ctx.style_of(egui::Theme::Dark));
            let (glyph, row) = typist
                .ctx
                .fonts_mut(|fonts| (fonts.glyph_width(&font, '0'), fonts.row_height(&font)));
            let column = text.lines().nth(line - 1).unwrap().find(word).unwrap() as f32 + 1.5;
            let pos = sheet.min + egui::vec2(4.0 + column * glyph, 2.0 + row * (line as f32 - 0.5));
            // the server is ready
            let end = std::time::Instant::now() + Duration::from_secs(20);
            loop {
                assert!(std::time::Instant::now() < end);
                if let Colours::Running(server) = &mut typist.editor.server {
                    if server.define_at(0, 0) {
                        break;
                    }
                }
                std::thread::sleep(Duration::from_millis(10));
                typist.frame(Vec::new());
            }
            for _ in 0..50 {
                std::thread::sleep(Duration::from_millis(10));
                typist.frame(vec![egui::Event::PointerMoved(pos)]);
            }
            typist.editor.followed_to();
            for pressed in [true, false] {
                typist.held(
                    vec![egui::Event::PointerButton {
                        pos,
                        button,
                        pressed,
                        modifiers,
                    }],
                    modifiers,
                );
            }
            let mut found = (None, None);
            for _ in 0..50 {
                std::thread::sleep(Duration::from_millis(10));
                typist.editor.ask_server(&typist.ctx.clone());
                found = (
                    found.0.or(typist.editor.go.take()),
                    found.1.or(typist.editor.followed_to()),
                );
            }
            let same = |file: &Path| file.canonicalize().unwrap() == lib.canonicalize().unwrap();
            assert!(
                found.1.as_ref().is_none_or(|(file, _)| same(file)),
                "{found:?}"
            );
            assert_eq!(
                (found.0, found.1.map(|(_, line)| line)),
                (gone, elsewhere),
                "{word}"
            );
        }
        std::fs::remove_dir_all(folder).unwrap();
    }

    /// The margin of a project runs its rules and their commands, and a Ctrl and a click on what a rule
    /// is made of goes to it.
    #[test]
    #[ignore = "needs cpclib-lsp on the PATH"]
    fn the_server_gives_a_project_its_buttons() {
        let folder = std::env::temp_dir().join(format!("bemu_runs_{}", std::process::id()));
        std::fs::create_dir_all(&folder).unwrap();
        std::fs::write(folder.join("a.asm"), " nop\n").unwrap();
        let text = "- tgt: all\n  dep: a.bin\n  phony: true\n\n- tgt: a.bin\n  dep: a.asm\n  cmd:\n    - echo one\n    - basm a.asm -o a.bin\n";
        let mut typist = Typist::new(Language::Bndbuild, text);
        typist.editor.file = Some(folder.join("bndbuild.yml"));
        typist.editor.runnable = true;
        let end = std::time::Instant::now() + Duration::from_secs(20);
        loop {
            assert!(std::time::Instant::now() < end);
            if let Colours::Running(server) = &mut typist.editor.server {
                if server.runs(text).iter().any(|run| run.command.is_some()) {
                    break;
                }
            }
            std::thread::sleep(Duration::from_millis(10));
            typist.frame(Vec::new());
        }
        let font = egui::TextStyle::Monospace.resolve(&typist.ctx.style_of(egui::Theme::Dark));
        let (glyph, row) = typist
            .ctx
            .fonts_mut(|fonts| (fonts.glyph_width(&font, '0'), fonts.row_height(&font)));
        typist.frame(Vec::new());
        let sheet = typist.editor.sheet.as_ref().unwrap().rect;
        let at = |line: usize| sheet.min.y + 2.0 + row * (line as f32 - 0.5);
        let click = |typist: &mut Typist, pos: egui::Pos2, modifiers: egui::Modifiers| {
            typist.held(vec![egui::Event::PointerMoved(pos)], modifiers);
            for pressed in [true, false] {
                let button = egui::PointerButton::Primary;
                typist.held(
                    vec![egui::Event::PointerButton {
                        pos,
                        button,
                        pressed,
                        modifiers,
                    }],
                    modifiers,
                );
            }
        };
        let margin = sheet.left() - (glyph * 3.0 + 10.0) - BREAKPOINTS * 0.5;
        for (line, command) in [(5, None), (8, Some(0)), (9, Some(1)), (6, Some(9))] {
            click(
                &mut typist,
                egui::pos2(margin, at(line)),
                egui::Modifiers::NONE,
            );
            let run = typist
                .editor
                .run_clicked
                .take()
                .map(|run| (run.target, run.command));
            // (nothing to run there)
            let wanted = (command != Some(9)).then(|| ("a.bin".to_owned(), command));
            assert_eq!(run, wanted, "line {line}");
        }
        for (line, word, here, elsewhere) in
            [(2, "a.bin", Some(5), None), (6, "a.asm", None, Some(1))]
        {
            let column = text.lines().nth(line - 1).unwrap().find(word).unwrap() as f32 + 1.5;
            click(
                &mut typist,
                egui::pos2(sheet.left() + 4.0 + column * glyph, at(line)),
                egui::Modifiers::COMMAND,
            );
            let mut found = (None, None);
            for _ in 0..100 {
                std::thread::sleep(Duration::from_millis(10));
                typist.editor.ask_server(&typist.ctx.clone());
                found = (
                    found.0.or(typist.editor.go.take()),
                    found.1.or(typist.editor.followed_to()),
                );
            }
            assert_eq!(
                (found.0, found.1.map(|(_, line)| line)),
                (here, elsewhere),
                "{word}"
            );
        }
        std::fs::remove_dir_all(folder).unwrap();
    }

    #[test]
    fn a_key_of_the_list_is_not_the_sources() {
        // a program that says nothing while it is given something (cat would answer with what it is
        // told): the list is there, the answers are given here
        let mut typist = Typist::new(Language::Basm, "\tnop\n\t");
        typist.editor.server = Colours::Running(Box::new(
            Server::start(Path::new("/usr/bin/wc"), Language::Basm, || {}).unwrap(),
        ));
        typist.write("ca");
        typist.given(&["call", "cp", "cat"]);
        assert_eq!(typist.editor.completion.labels(), ["cat", "call"]);
        typist.key(egui::Key::ArrowDown, egui::Modifiers::NONE);
        typist.key(egui::Key::Enter, egui::Modifiers::NONE);
        assert_eq!(typist.editor.text, "\tnop\n\tcall");
        assert!(typist.editor.changed && !typist.editor.completion.open());
        // the cursor follows, Escape closes the list and nothing else
        typist.write(" l");
        typist.given(&["loop"]);
        assert!(typist.editor.completion.open());
        typist.key(egui::Key::Escape, egui::Modifiers::NONE);
        assert!(!typist.editor.completion.open());
        typist.write("o");
        typist.given(&["loop"]);
        typist.key(egui::Key::Tab, egui::Modifiers::NONE);
        assert_eq!(typist.editor.text, "\tnop\n\tcall loop");
        // typed whole: Enter is a new line
        typist.key(egui::Key::Enter, egui::Modifiers::NONE);
        typist.write("ret");
        typist.given(&["ret", "reti"]);
        typist.key(egui::Key::Enter, egui::Modifiers::NONE);
        assert_eq!(typist.editor.text, "\tnop\n\tcall loop\nret\n");
        // asked for where nothing is typed
        typist.key(egui::Key::Space, egui::Modifiers::CTRL);
        typist.given(&["nop"]);
        typist.key(egui::Key::Enter, egui::Modifiers::NONE);
        assert_eq!(typist.editor.text, "\tnop\n\tcall loop\nret\nnop");
        // elsewhere, the list is not
        typist.write("x");
        typist.given(&["nopx1"]);
        assert!(typist.editor.completion.open());
        typist.key(egui::Key::ArrowLeft, egui::Modifiers::NONE);
        assert!(!typist.editor.completion.open());
    }

    /// Each language, with `cpclib-lsp` of the `PATH`.
    #[test]
    #[ignore = "needs cpclib-lsp on the PATH"]
    fn the_server_completes_each_language() {
        let mut basm = Typist::new(Language::Basm, "\torg &4000\nmessage db 1\n\t");
        basm.write("ld h");
        basm.accept("hl");
        basm.write(",me");
        basm.accept("message");
        basm.write(" : cal");
        basm.accept("call");
        assert_eq!(basm.editor.text, "\torg &4000\nmessage db 1\n\tld hl,message : call");
        let mut build = Typist::new(Language::Bndbuild, "- tgt: a.o\n  dep: a.asm\n  ");
        build.write("ph");
        build.accept("phony");
        assert!(build.editor.text.ends_with("\n  phony: true"), "{}", build.editor.text);
        build.write("\n  cmd: bas");
        build.accept("basm");
        build.write("$< --sn");
        build.accept("--snapshot");
        assert!(build.editor.text.ends_with("\n  cmd: basm $< --snapshot"), "{}", build.editor.text);
        let mut csl = Typist::new(Language::Csl, "csl_version 1.6\n");
        csl.write("key_o");
        csl.accept("key_output");
        csl.write(" 'RUN\\(R");
        csl.accept("\\(RET)");
        csl.write("'\njoystick 0,ri");
        csl.accept("right");
        assert_eq!(csl.editor.text, "csl_version 1.6\nkey_output 'RUN\\(RET)'\njoystick 0,right");
        // its colours, its errors
        csl.write("\nnot_one");
        let end = std::time::Instant::now() + Duration::from_secs(20);
        loop {
            csl.frame(Vec::new());
            let Colours::Running(server) = &csl.editor.server else { panic!("no server") };
            if !server.tokens(0, "csl_version 1.6").is_empty() && server.problems(3, "not_one").next().is_some() {
                break;
            }
            assert!(std::time::Instant::now() < end);
            std::thread::sleep(Duration::from_millis(10));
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
