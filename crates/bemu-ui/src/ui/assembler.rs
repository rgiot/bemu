//! The Assembler window: a Z80 source typed here or read from a file, assembled by any of the
//! assemblers cpclib-bndbuild knows ([`bemu_commands::assembler`]) and put in the machine's
//! memory, started or not, its symbols given to the debugger. A click on a line the assembler
//! printed goes to the line of the source it is about.

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

use bemu_commands::assembler::{flavours, Job, Outcome, Program, Said, Source};
use bemu_commands::commands::{Arg, CommandBus, CommandTarget};

use super::widgets::{self, fmt};
use super::window::{Cx, ViewWindow};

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
        ui.weak(format!("{name}{}", if self.changed { " (changed)" } else { "" }));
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
                                let color = if lit.contains(&number) {
                                    ui.visuals().error_fg_color
                                } else {
                                    ui.visuals().weak_text_color()
                                };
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
    }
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
        self.address = saved["address"].as_str().unwrap_or_default().to_owned();
        self.reset = saved["reset"].as_bool().unwrap_or(self.reset);
        self.symbols = saved["symbols"].as_bool().unwrap_or(self.symbols);
    }
}
