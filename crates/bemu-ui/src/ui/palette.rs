//! The command palette (Tools > Command palette, Ctrl+Shift+P), as VS Code's: type a few
//! letters of a command's name, id or description, the arrows choose, Enter runs it. Each row
//! shows the command's name and shortcut, then its id and what it does. A command with a value
//! to choose (CRTC, speed, rendering...) or an argument to give (an address, a number, a text)
//! asks it in a second step, in the palette.

use bemu_commands::commands::palette::{search, search_values, Choice, Entry};
use bemu_commands::commands::{
    state, Arg, ArgKind, ArgPrompt, CommandBus, CommandSpec, CommandState, CommandTarget,
    Kind,
};

/// Where the palette is.
enum Step {
    /// Searching the commands.
    Search,
    /// Choosing the value of a family (CRTC 0 to 4...).
    Value(&'static Choice),
    /// A command ran: whether it asks something.
    Waiting(&'static str),
    /// Giving the argument a command asks.
    Argument(ArgPrompt),
}

pub struct Palette {
    step: Step,
    query: String,
    selected: usize,
    focus: bool,
    /// Frames shown: a click from before it opened does not close it.
    frames: u32,
    /// A beam position asked: the one under the pointer on the picture (line, NOP).
    pub hovered_beam: Option<(usize, usize)>,
}

impl Default for Palette {
    fn default() -> Self {
        Self {
            step: Step::Search,
            query: String::new(),
            selected: 0,
            focus: true,
            hovered_beam: None,
            frames: 0,
        }
    }
}

#[cfg(test)]
impl Palette {
    /// Open, `query` typed.
    pub fn searching(query: &str) -> Self {
        Self { query: query.to_owned(), ..Self::default() }
    }
}

/// How many rows are listed.
const SHOWN: usize = 12;
const WIDTH: f32 = 600.0;

/// The first of the `SHOWN` rows listed, `selected` being among them: the list scrolls when the
/// selection goes past its last row.
fn first_shown(selected: usize) -> usize {
    (selected + 1).saturating_sub(SHOWN)
}

/// One row: the name (and shortcut) above, the id and what it does below.
fn row(
    ui: &mut egui::Ui,
    selected: bool,
    state: CommandState,
    name: &str,
    shortcut: Option<&str>,
    id: &str,
    aim: &str,
) -> egui::Response {
    let visuals = ui.visuals().clone();
    let strong = if state.enabled {
        visuals.strong_text_color()
    } else {
        visuals.weak_text_color()
    };
    let weak = visuals.weak_text_color();
    let mut job = egui::text::LayoutJob::default();
    let body = egui::TextStyle::Body.resolve(ui.style());
    let small = egui::FontId::proportional(body.size * 0.9);
    let mono = egui::FontId::monospace(body.size * 0.85);
    let mark = if state.checked { "• " } else { "" };
    job.append(
        &format!("{mark}{name}"),
        0.0,
        egui::TextFormat::simple(body.clone(), strong),
    );
    if let Some(shortcut) = shortcut {
        job.append(
            shortcut,
            12.0,
            egui::TextFormat::simple(small.clone(), weak),
        );
    }
    job.append("\n", 0.0, egui::TextFormat::simple(small.clone(), weak));
    job.append(
        id,
        0.0,
        egui::TextFormat::simple(mono, visuals.hyperlink_color),
    );
    let mut aim = aim.to_owned();
    if aim.chars().count() > 90 {
        aim = aim.chars().take(88).collect::<String>() + "…";
    }
    job.append(&aim, 10.0, egui::TextFormat::simple(small, weak));
    job.wrap.max_width = WIDTH - 24.0;
    let response = ui.add_enabled(
        state.enabled,
        egui::Button::selectable(selected, job).min_size(egui::vec2(WIDTH - 16.0, 0.0)),
    );
    if selected {
        response.scroll_to_me(None);
    }
    response
}

/// The command a palette entry of `spec` runs: a running recording's stop.
fn run_id(spec: &'static CommandSpec, state: CommandState) -> &'static str {
    match (spec.kind, spec.stop_id) {
        (Kind::StartStop, Some(stop)) if state.checked => stop,
        _ => spec.id,
    }
}

/// The keys of the frame.
struct Keys {
    up: bool,
    down: bool,
    enter: bool,
    escape: bool,
    backspace: bool,
    /// Tab: complete the command chosen.
    tab: bool,
}

/// The query split: the command's id typed whole, then its argument (`debug-set-pc &4000`,
/// `machine-crtc 2`); `None` when the query is not an id and an argument.
fn id_and_argument(query: &str) -> Option<(&str, &str)> {
    let (id, argument) = query.trim_start().split_once(char::is_whitespace)?;
    let argument = argument.trim();
    let known = bemu_commands::commands::spec(id).is_some()
        || bemu_commands::commands::palette::entries()
            .iter()
            .any(|entry| entry.id() == id);
    (known && !argument.is_empty()).then_some((id, argument))
}

/// The value of `choice` an argument names: its id's end (`2` for `machine-crtc-2`), else the
/// best match of its values.
fn choice_value(choice: &Choice, argument: &str) -> Option<&'static CommandSpec> {
    let wanted = format!("{}-{}", choice.id, argument.to_lowercase());
    choice
        .items
        .iter()
        .copied()
        .find(|item| item.id == wanted)
        .or_else(|| search_values(choice, argument).into_iter().next())
}

impl Palette {
    /// The step, for the field's id (a new step, a new field).
    fn step_key(&self) -> u8 {
        match self.step {
            Step::Search => 0,
            Step::Value(_) => 1,
            Step::Waiting(_) => 2,
            Step::Argument(_) => 3,
        }
    }

    /// The command it ran and waits on, to ask its argument here.
    pub fn waiting(&self) -> Option<&'static str> {
        match self.step {
            Step::Waiting(id) => Some(id),
            _ => None,
        }
    }

    /// The command asking a beam position, which a click on the picture gives.
    pub fn asks_beam(&self) -> Option<&'static str> {
        match &self.step {
            Step::Argument(prompt) if prompt.kind == ArgKind::BeamPosition => Some(prompt.id),
            _ => None,
        }
    }

    /// Ask `prompt` here (a text, an address, a number, a choice).
    pub fn ask(&mut self, prompt: ArgPrompt) {
        self.query = match prompt.kind {
            ArgKind::Number { default, .. } => default.to_string(),
            ArgKind::Decimal { default, .. } => default.to_string(),
            _ => String::new(),
        };
        self.step = Step::Argument(prompt);
        self.selected = 0;
        self.focus = true;
    }

    /// Whether the palette asks `kind` itself (files go to the file browser).
    pub fn asks(kind: &ArgKind) -> bool {
        !matches!(
            kind,
            ArgKind::OpenFile(_) | ArgKind::SaveFile(..) | ArgKind::Folder
        )
    }

    fn enter_step(&mut self, step: Step) {
        self.step = step;
        self.query.clear();
        self.selected = 0;
        self.focus = true;
    }

    /// Show the palette: `false` once it is closed.
    pub fn show(
        &mut self,
        ctx: &egui::Context,
        target: &dyn CommandTarget,
        bus: &mut CommandBus,
        recent: &[&str],
    ) -> bool {
        if let Step::Waiting(_) = self.step {
            // the command ran without asking anything: done
            return false;
        }
        let empty = self.query.is_empty();
        let keys = ctx.input_mut(|i| Keys {
            up: i.consume_key(egui::Modifiers::NONE, egui::Key::ArrowUp),
            down: i.consume_key(egui::Modifiers::NONE, egui::Key::ArrowDown),
            enter: i.consume_key(egui::Modifiers::NONE, egui::Key::Enter),
            escape: i.consume_key(egui::Modifiers::NONE, egui::Key::Escape),
            backspace: empty && i.key_pressed(egui::Key::Backspace),
            tab: i.consume_key(egui::Modifiers::NONE, egui::Key::Tab),
        });
        if keys.escape {
            return false;
        }
        // Backspace on an empty field: back to the commands
        if keys.backspace && !matches!(self.step, Step::Search) {
            self.enter_step(Step::Search);
        }
        let mut open = true;
        egui::Window::new("Command palette")
            .id(egui::Id::unique("command-palette"))
            .title_bar(false)
            .anchor(egui::Align2::CENTER_TOP, [0.0, 36.0])
            .default_width(WIDTH)
            .resizable(false)
            .show(ctx, |ui| {
                open = self.contents(ui, &keys, target, bus, recent);
            });
        self.frames += 1;
        // (a click on the picture gives a beam position asked)
        if self.frames > 2
            && self.asks_beam().is_none()
            && ctx.input(|i| i.pointer.any_click())
            && !super::over_window(ctx)
        {
            return false;
        }
        open
    }

    fn field(&mut self, ui: &mut egui::Ui, hint: &str) {
        let id = egui::Id::unique(("command-palette-field", self.step_key()));
        // what is typed before the field has the focus (the frame it opens) is its
        if !ui.memory(|m| m.has_focus(id)) {
            let typed: String = ui.input_mut(|i| {
                let mut typed = String::new();
                i.events.retain(|event| match event {
                    egui::Event::Text(text) => {
                        typed.push_str(text);
                        false
                    }
                    _ => true,
                });
                typed
            });
            if !typed.is_empty() {
                self.query.push_str(&typed);
                self.selected = 0;
            }
        }
        let field = ui.add(
            egui::TextEdit::singleline(&mut self.query)
                .id(id)
                .hint_text(hint)
                .desired_width(f32::INFINITY),
        );
        if self.focus {
            field.request_focus();
            // the cursor after what was already typed
            if let Some(mut state) = egui::TextEdit::load_state(ui.ctx(), id) {
                let end = egui::text::CCursor::new(self.query.chars().count());
                state
                    .cursor
                    .set_char_range(Some(egui::text::CCursorRange::one(end)));
                state.store(ui.ctx(), id);
            }
            self.focus = false;
        }
        if field.changed() {
            self.selected = 0;
        }
    }

    fn select(&mut self, keys: &Keys, count: usize) {
        if keys.down && self.selected + 1 < count {
            self.selected += 1;
        }
        if keys.up {
            self.selected = self.selected.saturating_sub(1);
        }
        self.selected = self.selected.min(count.saturating_sub(1));
    }

    /// The palette's contents: `false` when it is done.
    fn contents(
        &mut self,
        ui: &mut egui::Ui,
        keys: &Keys,
        target: &dyn CommandTarget,
        bus: &mut CommandBus,
        recent: &[&str],
    ) -> bool {
        match &self.step {
            Step::Search => {
                self.field(
                    ui,
                    "A command's name, id or what it does (Tab completes; id then argument runs it)",
                );
                // `id argument`: the command alone listed, run with its argument
                let typed = id_and_argument(&self.query);
                let (query, argument) = match typed {
                    Some((id, argument)) => (id.to_owned(), Some(argument.to_owned())),
                    None => (self.query.clone(), None),
                };
                // the query as typed this frame (Enter may come with the last letters)
                let mut found = search(&query, recent);
                if argument.is_some() {
                    found.retain(|entry| entry.id() == query);
                }
                if let Some(argument) = &argument {
                    ui.weak(format!("argument: {argument}"));
                }
                self.select(keys, found.len().min(SHOWN));
                ui.separator();
                if found.is_empty() {
                    ui.weak("No command matches");
                }
                let mut chosen = None;
                egui::ScrollArea::vertical()
                    .max_height(520.0)
                    .show(ui, |ui| {
                        for (index, entry) in found.iter().take(SHOWN).enumerate() {
                            let (state, name) = match entry {
                                Entry::Command(spec) => {
                                    let mut name = entry.label().to_owned();
                                    if spec.kind == Kind::Input && !name.ends_with('…') {
                                        name.push('…');
                                    }
                                    (state(spec.id, target), name)
                                }
                                Entry::Choice(choice) => {
                                    let states: Vec<_> =
                                        choice.items.iter().map(|i| state(i.id, target)).collect();
                                    let current = choice
                                        .items
                                        .iter()
                                        .zip(&states)
                                        .find(|(_, s)| s.checked)
                                        .map(|(item, _)| item.label());
                                    // with an argument: the value Enter picks, else the current one
                                    let picked = argument
                                        .as_deref()
                                        .and_then(|argument| choice_value(choice, argument));
                                    let name = match (picked, current) {
                                        (Some(picked), _) => {
                                            format!("{}…   → {}", choice.label, picked.label())
                                        }
                                        (None, Some(current)) => {
                                            format!("{}…   = {current}", choice.label)
                                        }
                                        (None, None) => format!("{}…", choice.label),
                                    };
                                    (
                                        CommandState::enabled(states.iter().any(|s| s.enabled)),
                                        name,
                                    )
                                }
                            };
                            let response = row(
                                ui,
                                index == self.selected,
                                state,
                                &name,
                                entry.command().and_then(|id| super::widgets::chord(ui.ctx(), id)).as_deref(),
                                entry.id(),
                                entry.aim(),
                            );
                            // a row that opens a file chooser: where a page lays its file input
                            if let Entry::Command(spec) = entry {
                                if spec.kind == Kind::Input && state.enabled {
                                    if let Some(extensions) = bemu_commands::commands::file_picker(spec.id) {
                                        let rect = response.rect.intersect(ui.clip_rect());
                                        // (a row scrolled out of view has nothing to lay an input on)
                                        if rect.width() > 0.0 && rect.height() > 0.0 {
                                            if response.hovered() {
                                                super::hover_file(ui.ctx(), spec.id, extensions, rect);
                                            }
                                            if index == self.selected {
                                                super::select_file(ui.ctx(), spec.id, extensions, rect);
                                            }
                                        }
                                    }
                                }
                            }
                            if response.clicked()
                                || (keys.enter && index == self.selected && state.enabled)
                            {
                                chosen = Some(*entry);
                            }
                        }
                    });
                // Tab: the query becomes the command chosen's id, ready for its argument
                if keys.tab {
                    if let Some(entry) = found.get(self.selected) {
                        let wants_argument = match entry {
                            Entry::Choice(_) => true,
                            Entry::Command(spec) => spec.kind == Kind::Input,
                        };
                        self.query = if wants_argument {
                            format!("{} ", entry.id())
                        } else {
                            entry.id().to_owned()
                        };
                        self.selected = 0;
                        self.focus = true;
                    }
                }
                match (chosen, argument) {
                    // the value named after the family's id: chosen, no list
                    (Some(Entry::Choice(choice)), Some(argument)) => {
                        match choice_value(choice, &argument) {
                            Some(value) => {
                                bus.push_id(value.id);
                                return false;
                            }
                            None => self.enter_step(Step::Value(choice)),
                        }
                    }
                    (Some(Entry::Choice(choice)), None) => self.enter_step(Step::Value(choice)),
                    // the argument typed: run with it, no question
                    (Some(Entry::Command(spec)), Some(argument)) => {
                        // (a number, an address, a path: the command reads it from the text)
                        bus.push_with(spec.id, Some(Arg::Text(argument)));
                        self.step = Step::Waiting(spec.id);
                    }
                    (Some(Entry::Command(spec)), None) => {
                        let id = run_id(spec, state(spec.id, target));
                        bus.push_id(id);
                        // it may ask an argument: asked here, the next frame
                        self.step = Step::Waiting(spec.id);
                    }
                    (None, _) => {}
                }
                true
            }
            Step::Value(choice) => {
                let choice = *choice;
                ui.horizontal(|ui| {
                    ui.strong(&choice.label);
                    ui.weak(egui::RichText::new(&choice.id).monospace());
                });
                self.field(ui, "Choose a value (Backspace: back to the commands)");
                let values = search_values(choice, &self.query);
                self.select(keys, values.len());
                ui.separator();
                let mut chosen = None;
                for (index, spec) in values.iter().enumerate() {
                    let state = state(spec.id, target);
                    let response = row(
                        ui,
                        index == self.selected,
                        state,
                        spec.label(),
                        super::widgets::chord(ui.ctx(), spec.id).as_deref(),
                        spec.id,
                        spec.aim,
                    );
                    if response.clicked() || (keys.enter && index == self.selected && state.enabled)
                    {
                        chosen = Some(spec.id);
                    }
                }
                match chosen {
                    Some(id) => {
                        bus.push_id(id);
                        false
                    }
                    None => true,
                }
            }
            Step::Argument(prompt) => {
                let prompt = prompt.clone();
                ui.horizontal(|ui| {
                    ui.strong(prompt.title);
                    ui.weak(egui::RichText::new(prompt.id).monospace());
                });
                let choices: Option<Vec<(&str, &str)>> = match &prompt.kind {
                    ArgKind::Choice(choices) => Some(choices.to_vec()),
                    ArgKind::Pick(choices) => Some(choices.iter().map(|(value, label)| (&value[..], &label[..])).collect()),
                    _ => None,
                };
                if let Some(choices) = choices {
                    self.field(ui, "Choose (Backspace: back to the commands)");
                    let values: Vec<_> = choices
                        .iter()
                        .filter(|(value, label)| {
                            let needle = super::widgets::needle(&self.query);
                            super::widgets::matches(&needle, value) || super::widgets::matches(&needle, label)
                        })
                        .collect();
                    self.select(keys, values.len());
                    ui.separator();
                    for (index, (value, label)) in values.iter().enumerate() {
                        let response =
                            ui.add(egui::Button::selectable(index == self.selected, *label));
                        if response.clicked() || (keys.enter && index == self.selected) {
                            bus.push_with(prompt.id, Some(Arg::Text((*value).to_owned())));
                            return false;
                        }
                    }
                    return true;
                }
                if let ArgKind::BasicLine = prompt.kind {
                    self.field(ui, "a line of the program: type its number");
                    let choices = super::basic::line_choices(target.motherboard(), &self.query);
                    self.select(keys, choices.len());
                    ui.separator();
                    if choices.is_empty() {
                        ui.weak("No line of the program starts so");
                    }
                    let mut taken = None;
                    // the rows shown follow the selection: the line Enter takes is in sight
                    let first = first_shown(self.selected);
                    for (index, (number, text)) in choices.iter().enumerate().skip(first).take(SHOWN) {
                        let label = egui::RichText::new(format!("{number:>5}  {text}")).monospace();
                        if ui
                            .add(egui::Button::selectable(index == self.selected, label))
                            .clicked()
                        {
                            taken = Some(*number);
                        }
                    }
                    if keys.enter {
                        let exact = bemu_base::numbers::parse(&self.query)
                            .and_then(|number| u16::try_from(number).ok())
                            .filter(|n| choices.iter().any(|(c, _)| c == n));
                        taken = exact.or_else(|| choices.get(self.selected).map(|(n, _)| *n));
                    }
                    if let Some(line) = taken {
                        bus.push_with(prompt.id, Some(Arg::Number(i64::from(line))));
                        return false;
                    }
                    return true;
                }
                let hint = match prompt.kind {
                    ArgKind::Address => "0xBE00, #38, 1000, or a symbol".to_owned(),
                    ArgKind::Number { min, max, .. } => format!("a number from {min} to {max}"),
                    ArgKind::Decimal { min, max, .. } => format!("a number from {min} to {max}"),
                    ArgKind::BeamPosition => "LINE,NOP: line 0-311, NOP 0-63".to_owned(),
                    ArgKind::Counter => "NAME on line reset vsync backup LENGTH".to_owned(),
                    _ => String::new(),
                };
                self.field(ui, &hint);
                if prompt.kind == ArgKind::BeamPosition {
                    ui.weak(format!(
                        "Or click on the picture. {}",
                        super::prompt::beam_hint(self.hovered_beam)
                    ));
                }
                // a number with limits: a slider too, kept in step with the text
                match prompt.kind {
                    ArgKind::Number { min, max, default } => {
                        let mut value = Arg::Text(self.query.clone())
                            .number()
                            .unwrap_or(default)
                            .clamp(min, max);
                        if ui
                            .add(
                                egui::Slider::new(&mut value, min..=max)
                                    .logarithmic(max - min > 1000)
                                    .show_value(false),
                            )
                            .changed()
                        {
                            self.query = value.to_string();
                        }
                    }
                    ArgKind::Decimal { min, max, default } => {
                        let mut value = self
                            .query
                            .trim()
                            .parse::<f64>()
                            .unwrap_or(default)
                            .clamp(min, max);
                        if ui
                            .add(egui::Slider::new(&mut value, min..=max).show_value(false))
                            .changed()
                        {
                            self.query = format!("{value:.2}");
                        }
                    }
                    _ => {}
                }
                if let (ArgKind::Address, Some(debugger)) = (&prompt.kind, target.debugger()) {
                    if let Some(address) = debugger.symbols().resolve(self.query.trim()) {
                        ui.weak(format!("= 0x{address:04X}"));
                    }
                }
                ui.weak("Enter runs it, Escape cancels");
                if keys.enter {
                    let arg = match prompt.kind {
                        ArgKind::Number { .. } => match Arg::Text(self.query.clone()).number() {
                            Ok(n) => Arg::Number(n),
                            Err(_) => Arg::Text(self.query.clone()),
                        },
                        _ => Arg::Text(self.query.clone()),
                    };
                    bus.push_with(prompt.id, Some(arg));
                    return false;
                }
                true
            }
            Step::Waiting(_) => false,
        }
    }
}

#[cfg(test)]
mod argument_test {
    use super::*;

    #[test]
    fn an_id_then_an_argument_runs_with_it() {
        assert_eq!(
            id_and_argument("debug-set-pc &4000"),
            Some(("debug-set-pc", "&4000"))
        );
        assert_eq!(
            id_and_argument("machine-crtc  2 "),
            Some(("machine-crtc", "2"))
        );
        // words that are not an id: a search
        assert_eq!(id_and_argument("set pc"), None);
        assert_eq!(id_and_argument(name!("debug-set-pc")), None);
        // the rows of a long list follow the selection
        assert_eq!(first_shown(0), 0);
        assert_eq!(first_shown(SHOWN - 1), 0);
        assert_eq!(first_shown(SHOWN), 1);
        assert_eq!(first_shown(40), 41 - SHOWN);
        let crtc = bemu_commands::commands::palette::entries()
            .into_iter()
            .find_map(|entry| match entry {
                Entry::Choice(choice) if choice.id == "machine-crtc" => Some(choice),
                _ => None,
            })
            .unwrap();
        assert_eq!(
            choice_value(crtc, "2").map(|s| s.id),
            Some(name!("machine-crtc-2"))
        );
    }
}
