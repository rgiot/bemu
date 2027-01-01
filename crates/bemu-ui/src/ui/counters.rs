//! The counters and the variables of the debugger: their window, and the form that defines a
//! counter (the window's, and what Debug > Counters > New counter asks).

use bemu_commands::commands::{Arg, CommandBus, CommandTarget};
use bemu_debug::counters::is_system;

use super::expressions::{self, explain};
use super::widgets;
use super::window::{Cx, ViewWindow};

/// What a counter counts or is reset by, as the form lists it: the word of its definition, what it is.
const TRIGGERS: [(&str, &str); 9] = [
    ("nop", "NOPs (the Z80 advances)"),
    ("line", "Lines (the beam's x goes back)"),
    ("frame", "Frames (the beam's y goes back)"),
    ("vsync", "VSYNCs (the CRTC starts one)"),
    ("hsync", "HSYNCs (the CRTC starts one)"),
    ("sync", "Syncs (the Gate Array starts one)"),
    ("interrupt", "Interrupts (one is asked for)"),
    ("", "A variable is written"),
    ("if", "An expression becomes true"),
];

/// A trigger chosen in the form.
#[derive(Default, Clone, serde::Serialize, serde::Deserialize)]
#[serde(default)]
struct TriggerField {
    /// Its word, empty for a variable.
    word: String,
    variable: String,
    /// The value it is to be written with (empty: any).
    value: String,
    /// Written as a breakpoint's condition.
    expression: String,
}

impl TriggerField {
    /// `none`: what is told when there may be none, whose word is `never`.
    fn ui(&mut self, ui: &mut egui::Ui, target: &dyn CommandTarget, id: &str, none: Option<&str>) {
        let told = |word: &str| match TRIGGERS.iter().find(|(known, _)| *known == word) {
            Some((_, told)) => *told,
            None => none.unwrap_or_default(),
        };
        ui.horizontal(|ui| {
            egui::ComboBox::from_id_salt(id)
                .width(230.0)
                // every choice at once: the last ones are not to be scrolled to
                .height(300.0)
                .selected_text(told(&self.word))
                .show_ui(ui, |ui| {
                    if let Some(none) = none {
                        ui.selectable_value(&mut self.word, "never".to_owned(), none);
                    }
                    for (word, told) in TRIGGERS {
                        // (reset at each NOP, it would always be 0)
                        if none.is_none() || word != "nop" {
                            ui.selectable_value(&mut self.word, word.to_owned(), told);
                        }
                    }
                });
            if self.word.is_empty() {
                let field = |text, hint, width| {
                    egui::TextEdit::singleline(text)
                        .hint_text(hint)
                        .desired_width(width)
                };
                ui.add(field(&mut self.variable, "variable", 110.0));
                ui.label("=");
                ui.add(field(&mut self.value, "any value", 70.0))
                    .on_hover_text("Empty: each time it is written");
            }
            if self.word == "if" {
                let field = expressions::Field {
                    target,
                    hint: "PC = &4000",
                    about: "As a breakpoint's condition: registers, CRTC, beam, peek(address), counters, variables.\n\
                            It is looked at after each instruction, and counts when it becomes true:\n\
                            PC = &4000 counts the calls of the routine at &4000",
                    width: 210.0,
                    access: false,
                };
                field.show(ui, &format!("{id}-if"), &mut self.expression);
            }
        });
    }

    /// `None`: never.
    fn text(&self) -> Option<String> {
        match (self.word.as_str(), self.variable.trim(), self.value.trim()) {
            ("never", ..) => None,
            ("if", ..) => Some(format!("if {}", self.expression.trim())),
            ("", variable, "") => Some(variable.to_owned()),
            ("", variable, value) => Some(format!("{variable}={value}")),
            (word, ..) => Some(word.to_owned()),
        }
    }
}

/// The addresses of the labels `text` names (a line of a program, an expression).
pub(super) fn labels_in(target: &dyn CommandTarget, text: &str) -> Vec<u16> {
    let Some(debugger) = target.debugger() else {
        return Vec::new();
    };
    let symbols = debugger.symbols();
    let mut found = Vec::new();
    for word in text.split(|c: char| !(c.is_ascii_alphanumeric() || "_.@$".contains(c))) {
        let name = word.trim_end_matches('.');
        let name = name
            .strip_prefix('.')
            .filter(|_| symbols.address_of(name).is_none())
            .unwrap_or(name);
        if name.is_empty() {
            continue;
        }
        // (`ld a,1` does not name the label `A`)
        let exact = |at: &u16| {
            symbols.name_at(*at) == Some(name) || symbols.iter().any(|(label, _)| label == name)
        };
        if let Some(at) = symbols.address_of(name).filter(exact) {
            if !found.contains(&at) {
                found.push(at);
            }
        }
    }
    found
}

/// Whether the symbol at `address` may be in a source of the program.
fn has_source(target: &dyn CommandTarget, address: u16) -> bool {
    cfg!(all(feature = "assembler", not(target_arch = "wasm32")))
        && target.debugger().is_some_and(|debugger| {
            !debugger.source_lines().is_empty() && debugger.symbols().own_name_at(address).is_some()
        })
}

/// `response` shows the symbol at `address` and its click does nothing else: it goes to the line
/// that defines it.
pub(super) fn to_source(
    response: egui::Response,
    target: &dyn CommandTarget,
    bus: &mut CommandBus,
    address: u16,
) -> egui::Response {
    if !has_source(target, address) {
        return response;
    }
    let response = response
        .interact(egui::Sense::click())
        .on_hover_cursor(egui::CursorIcon::PointingHand)
        .on_hover_text("Click: its definition in the source");
    if response.clicked() {
        bus.push_with(id!("symbol-source"), Some(Arg::Number(address.into())));
    }
    response
}

/// The entries of a menu for the symbol at `address`: its definition in the source, then the runs of
/// the instruction there counted, or what was counted.
pub(super) fn label_entries(
    ui: &mut egui::Ui,
    target: &dyn CommandTarget,
    bus: &mut CommandBus,
    address: u16,
) {
    let Some(debugger) = target.debugger() else {
        return;
    };
    if has_source(target, address) && ui.button("Go to its definition in the source").clicked() {
        bus.push_with(id!("symbol-source"), Some(Arg::Number(address.into())));
        ui.close();
    }
    let bank = debugger.counter_bank();
    let counting = bank.counting(address);
    if let Some(id) = counting.counter {
        let runs = widgets::fmt::plural(bank.value(id).unwrap_or(0) as usize, "time");
        ui.weak(format!(
            "{} was run {runs} ({})",
            counting.place,
            bank.name(id)
        ));
        return;
    }
    if ui
        .button(format!("Count the runs of {}", counting.place))
        .on_hover_text(format!(
            "A counter on PC = {}, in Debug > Counters",
            counting.place
        ))
        .clicked()
    {
        bus.push_with(id!("counter-new"), Some(Arg::Text(counting.definition)));
        ui.close();
    }
}

/// `response` shows the labels at `addresses`: its menu (right click) counts their runs.
pub(super) fn countable(
    response: egui::Response,
    target: &dyn CommandTarget,
    bus: &mut CommandBus,
    addresses: impl FnOnce() -> Vec<u16>,
) -> egui::Response {
    let response = response.interact(egui::Sense::click());
    // (those of the click: what is shown there may be something else since)
    let id = response.id.with("countable");
    if response.secondary_clicked() {
        let addresses = addresses();
        response
            .ctx
            .data_mut(|data| data.insert_temp(id, addresses));
    }
    response.context_menu(|ui| {
        let addresses = ui.ctx().data(|data| data.get_temp::<Vec<u16>>(id));
        let addresses = addresses.unwrap_or_default();
        if addresses.is_empty() {
            ui.weak("No label known here");
        }
        for address in addresses {
            label_entries(ui, target, bus, address);
        }
    });
    response
}

/// The definition of a counter, being filled.
#[derive(Clone, serde::Serialize, serde::Deserialize)]
#[serde(default)]
pub(super) struct Form {
    name: String,
    counts: TriggerField,
    reset: TriggerField,
    backup: String,
    #[serde(skip)]
    error: Option<String>,
}

impl Default for Form {
    fn default() -> Self {
        let trigger = |word: &str| TriggerField {
            word: word.to_owned(),
            ..Default::default()
        };
        Self {
            name: String::new(),
            counts: trigger("nop"),
            reset: trigger("never"),
            backup: String::new(),
            error: None,
        }
    }
}

impl Form {
    /// Its definition, once it is right and asked for (Enter on a name, or the button).
    pub(super) fn ui(
        &mut self,
        ui: &mut egui::Ui,
        target: &dyn CommandTarget,
        focus: bool,
    ) -> Option<String> {
        let mut entered = false;
        egui::Grid::new("counter-form")
            .num_columns(2)
            .spacing([10.0, 4.0])
            .show(ui, |ui| {
                ui.label("Name");
                let field = ui.add(egui::TextEdit::singleline(&mut self.name).desired_width(160.0));
                if focus {
                    field.request_focus();
                }
                entered |= widgets::submitted(&field);
                ui.end_row();
                ui.label("Counts");
                self.counts.ui(ui, target, "counter-counts", None);
                ui.end_row();
                ui.label("Reset at");
                self.reset
                    .ui(ui, target, "counter-reset", Some("Never (by hand)"));
                ui.end_row();
                ui.label("Backup in");
                let resets = self.reset.word != "never";
                let field = egui::TextEdit::singleline(&mut self.backup)
                    .hint_text("no variable")
                    .desired_width(160.0);
                let hover =
                    "The variable that keeps what the counter had at each reset (empty: none)";
                entered |= widgets::submitted(&ui.add_enabled(resets, field).on_hover_text(hover));
                ui.end_row();
            });
        let asked = ui.button("Create").on_hover_text(self.text()).clicked()
            || (entered && !self.name.trim().is_empty());
        let mut defined = None;
        if asked {
            let text = self.text();
            // (tried on a copy: what is wrong is told here, and the form stays)
            self.error = target
                .debugger()
                .and_then(|debugger| debugger.counter_bank().clone().define_as(&text).err());
            defined = self.error.is_none().then_some(text);
        }
        if let Some(error) = &self.error {
            ui.colored_label(ui.visuals().error_fg_color, error);
        }
        defined
    }

    /// As the command and the monitor take it: `NAME on line reset vsync backup LENGTH`.
    fn text(&self) -> String {
        let mut text = format!(
            "{} on {}",
            self.name.trim(),
            self.counts.text().unwrap_or_default()
        );
        if let Some(reset) = self.reset.text() {
            text.push_str(&format!(" reset {reset}"));
            if !self.backup.trim().is_empty() {
                text.push_str(&format!(" backup {}", self.backup.trim()));
            }
        }
        text
    }
}

/// The counters, the variables, and the form of a new one.
#[derive(Default)]
pub(super) struct Counters {
    form: Form,
    /// The two places timed.
    from: String,
    to: String,
    /// The counter whose resets are listed.
    shown: Option<String>,
}

impl ViewWindow for Counters {
    fn save(&self) -> serde_json::Value {
        serde_json::json!([self.form, self.from, self.to])
    }
    fn load(&mut self, saved: &serde_json::Value) {
        // (a name alone: as an older bemu kept it)
        let text = |saved: &serde_json::Value| saved.as_str().unwrap_or_default().to_owned();
        let form = if saved.is_string() { saved } else { &saved[0] };
        self.form = match form {
            serde_json::Value::String(name) => Form {
                name: name.clone(),
                ..Default::default()
            },
            form => serde_json::from_value(form.clone()).unwrap_or_default(),
        };
        (self.from, self.to) = (text(&saved[1]), text(&saved[2]));
    }
    fn ui(&mut self, ui: &mut egui::Ui, cx: &mut Cx) {
        let (target, bus, _) = cx.parts();
        let Some(debugger) = target.debugger() else {
            ui.label("No debugger");
            return;
        };
        egui::CollapsingHeader::new("New counter")
            .default_open(true)
            .show(ui, |ui| {
                if let Some(text) = self.form.ui(ui, target, false) {
                    bus.push_with(id!("counter-new"), Some(Arg::Text(text)));
                    self.form.name.clear();
                }
            });
        ui.horizontal(|ui| {
            ui.label("Time from");
            let place = |text| {
                egui::TextEdit::singleline(text)
                    .hint_text("0x4000 or a label")
                    .desired_width(110.0)
            };
            let mut entered = widgets::submitted(&ui.add(place(&mut self.from)));
            ui.label("to");
            entered |= widgets::submitted(&ui.add(place(&mut self.to)));
            let hover = widgets::command_hover(ui.ctx(), name!("counter-between"));
            let add = ui.button("Add").on_hover_text(hover).clicked();
            if (add || entered) && !self.from.trim().is_empty() && !self.to.trim().is_empty() {
                let text = format!("{} {}", self.from.trim(), self.to.trim());
                bus.push_with(id!("counter-between"), Some(Arg::Text(text)));
            }
        });
        widgets::rule(ui);
        let bank = debugger.counter_bank();
        widgets::table("counters").show(ui, |ui| {
            widgets::table_header(ui, &["Counter", "Value", "Counts", "Reset at", "Backup in", "", "", ""]);
            for id in bank.counters() {
                let Some(definition) = bank.definition(id) else { continue };
                let name = bank.name(id).to_owned();
                explain(ui.label(&name), target, &name);
                ui.monospace(bank.value(id).unwrap_or(0).to_string());
                let reset = definition.reset.as_ref().map_or("—".to_owned(), |reset| bank.told(reset));
                let backup = definition.backup.map_or("—", |backup| bank.variable_name(backup));
                for text in [&*bank.told(&definition.counts), &*reset, backup] {
                    let told = explain(ui.weak(text), target, text);
                    countable(told, target, bus, || labels_in(target, text));
                }
                let (label, hover) = match (bank.is_asked(id), bank.is_running(id)) {
                    (true, _) => ("Stop", ""),
                    (false, true) => ("Start", "It runs already, for a breakpoint that reads it: keep it running without one"),
                    (false, false) => ("Start", ""),
                };
                let toggle = ui.button(label);
                let toggle = if hover.is_empty() { toggle } else { toggle.on_hover_text(hover) };
                if toggle.clicked() {
                    bus.push_with(id!("counter-toggle"), Some(Arg::Text(name.clone())));
                }
                if ui.button("Reset").clicked() {
                    bus.push_with(id!("counter-reset"), Some(Arg::Text(name.clone())));
                }
                ui.horizontal(|ui| {
                    let shown = self.shown.as_ref() == Some(&name);
                    if ui.selectable_label(shown, "History").on_hover_text("What it measured, below").clicked() {
                        self.shown = (!shown).then(|| name.clone());
                    }
                    if !is_system(id) && ui.button("Remove").clicked() {
                        bus.push_with(id!("counter-delete"), Some(Arg::Text(name)));
                    }
                });
                ui.end_row();
            }
        });
        // the times between two places
        let timed: Vec<_> = bank
            .counters()
            .into_iter()
            .filter(|id| bank.laps(*id).count > 0)
            .collect();
        if !timed.is_empty() {
            widgets::rule(ui);
            widgets::table("laps").show(ui, |ui| {
                widgets::table_header(
                    ui,
                    &[
                        "From a start to a stop",
                        "times",
                        "last",
                        "least",
                        "most",
                        "mean",
                    ],
                );
                for id in timed {
                    let laps = bank.laps(id);
                    ui.label(bank.name(id));
                    for value in [laps.count, laps.last, laps.least, laps.most] {
                        ui.monospace(value.to_string());
                    }
                    ui.monospace(format!("{:.1}", laps.mean()));
                    ui.end_row();
                }
            });
        }
        if let Some(id) = self.shown.as_deref().and_then(|name| bank.counter(name)) {
            history(ui, bank, id);
        }
        widgets::rule(ui);
        widgets::table("variables").show(ui, |ui| {
            widgets::table_header(ui, &["Variable", "Value"]);
            for id in bank.variables() {
                let name = bank.variable_name(id);
                explain(ui.label(name), target, name);
                ui.monospace(
                    bank.variable_value(id)
                        .map_or("—".to_owned(), |value| value.to_string()),
                );
                ui.end_row();
            }
        });
    }
}

/// What a counter had at its last resets, those alike in a row on one line.
fn history(
    ui: &mut egui::Ui,
    bank: &bemu_debug::counters::CounterBank,
    id: bemu_debug::counters::CounterId,
) {
    const SHOWN: usize = 256;
    widgets::rule(ui);
    ui.weak(format!(
        "{}: what it had at its last resets, the latest first",
        bank.name(id)
    ));
    let runs = bank.runs_of_resets(id, SHOWN);
    if runs.is_empty() {
        ui.weak("none yet");
    }
    egui::ScrollArea::vertical()
        .id_salt("counter-history")
        .max_height(160.0)
        .show(ui, |ui| {
            for (times, value) in runs.into_iter().rev() {
                ui.monospace(format!("{times:>4} x {value}"));
            }
        });
}

#[cfg(test)]
mod test {
    use super::*;
    use bemu_core::motherboard::BoardEvent;

    /// A right click on what names a label, then a click on the entry of its menu: a counter.
    #[test]
    fn a_label_shown_is_counted_from_its_menu() {
        let mut target = super::super::tests::Target(
            Default::default(),
            bemu_commands::commands::debugger(),
            Default::default(),
        );
        let mut symbols = bemu_base::symbols::SymbolTable::default();
        for (name, address) in [("routine", 0x4000), ("A", 0x5000), ("main.loop", 0x6000)] {
            symbols.insert(name, address);
        }
        target.1.add_symbols(&symbols);
        // the labels a text names: not the register, in small letters, nor a part of a name
        for (text, labels) in [
            ("CALL routine", &[0x4000][..]),
            ("routine+3: ld a,(main.loop) ; .routine", &[0x4000, 0x6000]),
            ("jr routines", &[]),
        ] {
            assert_eq!(labels_in(&target, text), labels, "{text}");
        }

        let ctx = egui::Context::default();
        let mut bus = CommandBus::default();
        let mut time = 0.0;
        let mut frame = |target: &mut super::super::tests::Target, events| {
            time += 0.1;
            let input = egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2(400.0, 300.0),
                )),
                time: Some(time),
                events,
                ..Default::default()
            };
            let mut rect = egui::Rect::NOTHING;
            ctx.run_ui(input, |ui| {
                let shown = ui.label("CALL routine");
                rect = shown.rect;
                countable(shown, target, &mut bus, || {
                    labels_in(target, "CALL routine")
                });
            })
            .textures_delta
            .clear();
            bus.run(target);
            rect
        };
        let shown = frame(&mut target, Vec::new());
        let click = |pos, button| {
            [true, false].map(|pressed| {
                vec![
                    egui::Event::PointerMoved(pos),
                    egui::Event::PointerButton {
                        pos,
                        button,
                        pressed,
                        modifiers: egui::Modifiers::NONE,
                    },
                ]
            })
        };
        for events in click(shown.center(), egui::PointerButton::Secondary) {
            frame(&mut target, events);
        }
        frame(&mut target, Vec::new());
        // (the menu opens under the pointer)
        let entry = shown.center() + egui::vec2(20.0, 14.0);
        for events in click(entry, egui::PointerButton::Primary) {
            frame(&mut target, events);
        }
        let bank = target.1.counter_bank();
        let id = bank.counter("routine_runs").expect("a counter");
        assert_eq!(bank.defined_as(id), "routine_runs on if PC = routine");
    }

    /// Each choice of the form is one the definitions know, and says the event it names.
    #[test]
    fn the_form_writes_what_the_bank_reads() {
        let bank = bemu_debug::counters::CounterBank::default();
        for (word, _) in TRIGGERS {
            let trigger = TriggerField {
                word: word.to_owned(),
                variable: "size".to_owned(),
                value: "3".to_owned(),
                expression: "PC = &4000".to_owned(),
            };
            let mut form = Form {
                name: "mine".to_owned(),
                counts: trigger.clone(),
                ..Default::default()
            };
            bank.clone()
                .define_as(&form.text())
                .unwrap_or_else(|error| panic!("{}: {error}", form.text()));
            if word != "nop" {
                (form.reset, form.backup) = (trigger, "kept".to_owned());
                let mut bank = bank.clone();
                let id = bank
                    .define_as(&form.text())
                    .unwrap_or_else(|error| panic!("{}: {error}", form.text()));
                let word = match word {
                    "" => "size=3",
                    "if" => "if PC = &4000",
                    word => word,
                };
                assert_eq!(
                    bank.defined_as(id),
                    format!("mine on {word} reset {word} backup kept")
                );
            }
        }
        for event in BoardEvent::ALL {
            assert!(
                TRIGGERS.iter().any(|(word, _)| *word == event.name()),
                "{event:?}"
            );
        }
    }
}
