//! The Assembler window: a Z80 source typed here or read from a file, assembled by any of the
//! assemblers cpclib-bndbuild knows ([`bemu_commands::assembler`]) and put in the machine's
//! memory, started or not, its symbols given to the debugger. A click on a line the assembler
//! printed goes to the line of the source it is about. With cpclib-lsp on the `PATH`, the source
//! is in colours, and basm's errors are underlined while it is typed.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

use bemu_commands::assembler::{flavours, Job, Outcome, Program, Said, Source};
use bemu_commands::language_server::{self, Problem, Server};
use bemu_commands::commands::{Arg, CommandBus, CommandTarget};

use super::theme;
use super::widgets::{self, fmt};
use super::window::{Cx, ViewWindow, VirtualInput};

/// The longest source kept with the windows (a longer one is in a file).
const KEPT: usize = 256 * 1024;

/// The height of what the assembler printed, in lines.
const SAID_LINES: f32 = 7.0;

const EXAMPLE: &str = "\torg &4000\n\n\tld a,65\n\tcall &bb5a\t; the firmware prints an A\n\tret\n";

/// What is done with the program once it is assembled.
#[derive(Clone, Copy, PartialEq)]
enum Then {
    Load,
    Run,
}

pub(super) struct AssemblerWindow {
    text: String,
    file: Option<PathBuf>,
    /// The text is not what the file has.
    changed: bool,
    flavour: String,
    /// Where the program goes (empty: where its source says).
    address: String,
    reset: bool,
    symbols: bool,
    job: Option<(Job, Then)>,
    said: Vec<Said>,
    /// How the last run ended.
    result: Option<Result<String, String>>,
    /// The line to go to at the next frame, from 1.
    go: Option<usize>,
    /// What could not be read.
    trouble: Option<String>,
    /// The language server chosen (`None`: the one of the `PATH`).
    program: Option<PathBuf>,
    server: Language,
    /// The source in colours, and what it was made of.
    colours: Option<(u64, egui::text::LayoutJob)>,
}

/// The language server, looked for when the window is first drawn.
#[derive(Default)]
enum Language {
    #[default]
    Unasked,
    Running(Box<Server>),
    /// The source is plain text, and why.
    None(String),
}

impl Default for AssemblerWindow {
    fn default() -> Self {
        Self {
            text: EXAMPLE.into(),
            file: None,
            changed: false,
            flavour: "basm".into(),
            address: String::new(),
            reset: false,
            symbols: true,
            job: None,
            said: Vec::new(),
            result: None,
            go: None,
            trouble: None,
            program: None,
            server: Language::Unasked,
            colours: None,
        }
    }
}

impl AssemblerWindow {
    /// The source `text` of `file` in place of this one.
    pub(super) fn set_file(&mut self, file: &Path, text: String) {
        self.text = text;
        self.file = Some(file.to_owned());
        self.changed = false;
        self.said.clear();
        self.result = None;
        self.trouble = None;
    }

    #[cfg(test)]
    pub(super) fn assemble_now(&mut self, ctx: &egui::Context) {
        self.assemble(ctx, None, Then::Load);
    }

    fn assemble(&mut self, ctx: &egui::Context, address: Option<u16>, then: Then) {
        let source = Source {
            text: self.text.clone(),
            file: self.file.clone(),
            flavour: self.flavour.clone(),
            address,
        };
        self.said.clear();
        self.result = None;
        let ctx = ctx.clone();
        match Job::start(source, move || ctx.request_repaint()) {
            Ok(job) => self.job = Some((job, then)),
            Err(e) => self.result = Some(Err(e)),
        }
    }

    /// The run is over: its program goes in the machine.
    fn finished(&mut self, outcome: Outcome, then: Then, bus: &mut CommandBus) {
        self.said = outcome.said;
        self.result = Some(outcome.program.map(|program| self.put(program, then, bus)));
        if let Some(Err(_)) = &self.result {
            self.go = self.said.iter().find_map(|said| said.line);
        }
    }

    /// The language server is `program` from now on.
    pub(super) fn set_server(&mut self, program: &Path) {
        self.program = Some(program.to_owned());
        self.server = Language::Unasked;
    }

    fn put(&self, program: Program, then: Then, bus: &mut CommandBus) -> String {
        let data = program.amsdos();
        let Program { bytes, address, start, symbols, symbol_count } = program;
        let end = usize::from(address) + bytes.len().saturating_sub(1);
        let mut told = format!(
            "{} at {}-{}",
            fmt::plural(bytes.len(), "byte"),
            fmt::address(address),
            fmt::address(end as u16)
        );
        if self.symbols && symbol_count > 0 {
            told.push_str(&format!(", {}", fmt::plural(symbol_count, "symbol")));
            let arg = Arg::Bytes { name: "assembler".into(), data: symbols };
            bus.push_with("symbols-load", Some(arg));
        }
        let id = match then {
            Then::Load => "program-put",
            Then::Run => "program-start",
        };
        if then == Then::Run {
            told.push_str(&format!(", started at {}", fmt::address(start)));
            if self.reset {
                bus.push_id("machine-reset-soft");
            }
        }
        bus.push_with(id, Some(Arg::Bytes { name: "assembler".into(), data }));
        told
    }

    fn bar(&mut self, ui: &mut egui::Ui, target: &dyn CommandTarget, bus: &mut CommandBus) {
        ui.horizontal_wrapped(|ui| {
            widgets::command_button(ui, target, bus, "assembler-open", "Open…");
            if ui
                .add_enabled(self.file.is_some() && self.changed, egui::Button::new("Save"))
                .on_hover_text("Write the source to its file")
                .clicked()
            {
                if let Some(file) = &self.file {
                    let arg = Arg::Text(file.display().to_string());
                    bus.push_with("assembler-save", Some(arg));
                }
            }
            widgets::command_button(ui, target, bus, "assembler-save", "Save as…");
            ui.separator();
            egui::ComboBox::from_id_salt("assembler-flavour")
                .selected_text(&self.flavour)
                .show_ui(ui, |ui| {
                    for flavour in flavours() {
                        ui.selectable_value(&mut self.flavour, flavour.clone(), flavour);
                    }
                })
                .response
                .on_hover_text(
                    "The assembler. basm is in bemu, the others are downloaded the first time they are used",
                );
            ui.label("At");
            let symbols = target.debugger().map(|d| d.symbols());
            let why = "Not an address: &4000, 16384 or a symbol";
            let (field, address) =
                widgets::address_field(ui, &mut self.address, "ORG", 60.0, symbols, why);
            field.on_hover_text("Where the program goes: empty, where its source says (ORG)");
            let valid = self.address.trim().is_empty() || address.is_some();
            let ready = self.job.is_none() && valid && !self.text.trim().is_empty();
            let load = ui
                .add_enabled(ready, egui::Button::new("Assemble"))
                .on_hover_text("Assemble the source and put its program in memory");
            if load.clicked() {
                self.assemble(ui.ctx(), address, Then::Load);
            }
            let run = ui.add_enabled(ready, egui::Button::new("Run")).on_hover_text(
                "Assemble the source, put its program in memory and start it, once the firmware waits for a key",
            );
            if run.clicked() {
                self.assemble(ui.ctx(), address, Then::Run);
            }
            ui.checkbox(&mut self.reset, "Reset first")
                .on_hover_text("Reset the machine before Run: a program that never came back is over");
            ui.checkbox(&mut self.symbols, "Symbols")
                .on_hover_text("Give the program's symbols to the debugger's windows");
        });
        let name = self.file.as_ref().map_or("No file".to_owned(), |file| file.display().to_string());
        ui.horizontal_wrapped(|ui| {
            ui.weak(format!("{name}{}", if self.changed { " (changed)" } else { "" }));
            if let Language::None(why) = &self.server {
                ui.separator();
                ui.weak(format!("No colours: {why}"));
                widgets::command_button(ui, target, bus, "assembler-language-server", "Choose cpclib-lsp…");
                if ui.button("Try again").on_hover_text("Start it again, or look for it on the PATH").clicked() {
                    self.server = Language::Unasked;
                }
                if self.program.is_some()
                    && ui.button("Use the PATH's").on_hover_text("Forget the program chosen").clicked()
                {
                    self.program = None;
                    self.server = Language::Unasked;
                }
            }
        });
        if let Some(trouble) = &self.trouble {
            widgets::error(ui, trouble);
        }
    }

    /// What the assembler said, under the source.
    fn output(&mut self, ui: &mut egui::Ui) {
        if self.job.is_some() {
            ui.horizontal(|ui| {
                ui.spinner();
                ui.label(format!("{} assembles…", self.flavour));
            });
        }
        match &self.result {
            Some(Ok(told)) => {
                ui.label(told);
            }
            Some(Err(why)) => {
                widgets::error(ui, why);
            }
            None => {}
        }
        egui::ScrollArea::vertical()
            .id_salt("assembler-said")
            .auto_shrink([false, false])
            .show(ui, |ui| {
                for said in &self.said {
                    let text = egui::RichText::new(&said.text).monospace();
                    let Some(line) = said.line else {
                        ui.label(text);
                        continue;
                    };
                    let response = ui
                        .add(egui::Label::new(text).sense(egui::Sense::click()))
                        .on_hover_cursor(egui::CursorIcon::PointingHand)
                        .on_hover_text(format!("Go to line {line}"));
                    if response.clicked() {
                        self.go = Some(line);
                    }
                }
            });
    }

    /// Give the source to the language server, take what it said.
    fn ask_server(&mut self, ctx: &egui::Context) {
        if matches!(self.server, Language::Unasked) {
            let ctx = ctx.clone();
            self.server = match self.program.clone().or_else(language_server::find) {
                None => Language::None("cpclib-lsp is not on the PATH".into()),
                Some(program) => match Server::start(&program, move || ctx.request_repaint()) {
                    Ok(server) => Language::Running(Box::new(server)),
                    Err(e) => Language::None(format!("{}: {e}", program.display())),
                },
            };
        }
        if let Language::Running(server) = &mut self.server {
            if !server.update(self.file.as_deref(), &self.text) {
                self.server = Language::None("cpclib-lsp stopped".into());
            }
        }
    }

    /// What basm says of line `number`, from 0: its errors are for its own sources only.
    fn problems<'a>(&'a self, number: usize, line: &'a str) -> impl Iterator<Item = &'a Problem> {
        let server = match &self.server {
            Language::Running(server) if self.flavour == "basm" => Some(server),
            _ => None,
        };
        server.into_iter().flat_map(move |server| server.problems(number, line))
    }

    /// The source, its lines numbered; those the assembler complains about lit.
    fn editor(&mut self, ui: &mut egui::Ui) {
        let failed = matches!(self.result, Some(Err(_)));
        let lit: BTreeSet<usize> =
            self.said.iter().filter(|_| failed).filter_map(|said| said.line).collect();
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
            Language::Running(server) => (Some(server), Language::Unasked),
            other => (None, other),
        };
        let mut colours = self.colours.take();
        let basm = self.flavour == "basm";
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
        let id = ui.make_persistent_id("assembler-source");
        if let Some(line) = go {
            // the cursor at the start of the line
            let at: usize = self.text.split_inclusive('\n').take(line - 1).map(|l| l.chars().count()).sum();
            let mut state = egui::text_edit::TextEditState::load(ui.ctx(), id).unwrap_or_default();
            let cursor = egui::text::CCursor::new(at);
            state.cursor.set_char_range(Some(egui::text::CCursorRange::one(cursor)));
            state.store(ui.ctx(), id);
            ui.memory_mut(|memory| memory.request_focus(id));
        }
        egui::ScrollArea::both()
            .id_salt("assembler-editor")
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
        self.server = server.map_or(none, Language::Running);
        self.colours = colours;
    }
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

impl ViewWindow for AssemblerWindow {
    fn ui(&mut self, ui: &mut egui::Ui, cx: &mut Cx) {
        let (target, bus, _) = cx.parts();
        if let Some(outcome) = self.job.as_ref().and_then(|(job, _)| job.poll()) {
            let (_, then) = self.job.take().expect("a job");
            self.finished(outcome, then, bus);
        }
        self.bar(ui, target, bus);
        let said = ui.text_style_height(&egui::TextStyle::Monospace) * (SAID_LINES + 2.0);
        let source = (ui.available_height() - said).max(80.0);
        ui.allocate_ui(egui::vec2(ui.available_width(), source), |ui| self.editor(ui));
        self.output(ui);
    }

    fn file(&mut self, _id: &str, file: &Path) -> Option<Vec<u8>> {
        self.file = Some(file.to_owned());
        self.changed = false;
        Some(self.text.clone().into_bytes())
    }

    fn closed(&mut self, _input: &mut VirtualInput) {
        self.server = Language::Unasked;
    }

    fn save(&self) -> serde_json::Value {
        // the text of a file unchanged is read from it again
        let text = (self.changed || self.file.is_none()).then_some(&self.text);
        serde_json::json!({
            "text": text.filter(|text| text.len() <= KEPT),
            "file": self.file,
            "flavour": self.flavour,
            "address": self.address,
            "reset": self.reset,
            "symbols": self.symbols,
            "languageServer": self.program,
        })
    }

    fn load(&mut self, saved: &serde_json::Value) {
        self.file = saved["file"].as_str().map(PathBuf::from);
        if let Some(text) = saved["text"].as_str() {
            self.text = text.to_owned();
            self.changed = self.file.is_some();
        } else if let Some(file) = self.file.clone() {
            match std::fs::read(&file) {
                Ok(bytes) => self.text = String::from_utf8_lossy(&bytes).into_owned(),
                Err(e) => {
                    self.trouble = Some(format!("{}: {e}", file.display()));
                    self.file = None;
                }
            }
        }
        if let Some(flavour) = saved["flavour"].as_str().filter(|f| flavours().iter().any(|known| known == f)) {
            self.flavour = flavour.to_owned();
        }
        self.program = saved["languageServer"].as_str().map(PathBuf::from);
        self.server = Language::Unasked;
        self.address = saved["address"].as_str().unwrap_or_default().to_owned();
        self.reset = saved["reset"].as_bool().unwrap_or(self.reset);
        self.symbols = saved["symbols"].as_bool().unwrap_or(self.symbols);
    }
}

#[cfg(test)]
mod test {
    use super::*;

    /// The window's source drawn as it is typed, `turns` times at random.
    fn typed(program: Option<&Path>, turns: u32) -> AssemblerWindow {
        let ctx = egui::Context::default();
        let mut window = AssemblerWindow::default();
        match program {
            Some(program) => window.set_server(program),
            None => window.server = Language::Unasked,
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
            ctx.run_ui(input, |ui| window.editor(ui)).textures_delta.clear();
            std::thread::sleep(std::time::Duration::from_millis(next(12) as u64));
        }
        window
    }

    #[test]
    fn what_is_not_a_server_leaves_a_plain_source() {
        let window = typed(Some(Path::new("/no/such/cpclib-lsp")), 20);
        assert!(matches!(&window.server, Language::None(why) if why.contains("no/such")));
        assert_eq!(window.save()["languageServer"], "/no/such/cpclib-lsp");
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
        assert!(matches!(window.server, Language::Running(_)));
    }
}
