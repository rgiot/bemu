//! The question a command asks for its argument: a text, an address, a value, a choice, a file.

use bemu_chips::fdc::FdcDrive;
use bemu_commands::commands::{Arg, ArgKind, ArgPrompt, CommandBus, CommandTarget, Losing};

use super::files::FileBrowser;

pub enum Answer {
    Waiting,
    Cancelled,
    Given(&'static str, Arg),
    /// A value applied while the window stays open (the monitor's knobs).
    Live(&'static str, Arg),
}

/// The settings that are tried by ear or by eye: their window applies each change at once, and
/// its Reset goes back to the value it opened with.
const LIVE: [&str; 6] = [
    name!("video-hhold-set"),
    name!("video-vhold-set"),
    name!("video-curvature-set"),
    name!("video-afterglow-set"),
    name!("video-brightness-set"),
    name!("audio-volume-set"),
];

/// The question about the changes of the disc that `losing` would lose. The command goes on once
/// they are saved, or given up; what waits still is returned.
pub(crate) fn unsaved_disc(
    ctx: &egui::Context,
    target: &dyn CommandTarget,
    bus: &mut CommandBus,
    mut losing: Losing,
) -> Option<Losing> {
    let index = losing.drive as usize;
    if !target.motherboard().fdc().is_modified(losing.drive) {
        bus.push_losing(losing);
        return None;
    }
    let (letter, save, save_as) = match losing.drive {
        FdcDrive::A => ('A', id!("drive-a-save-disc"), id!("drive-a-save-disc-as")),
        FdcDrive::B => ('B', id!("drive-b-save-disc"), id!("drive-b-save-disc-as")),
    };
    let file = target.settings().and_then(|settings| settings.media.discs[index].clone());
    let (mut given_up, mut cancelled) = (false, false);
    egui::Window::new("Disc not saved")
        .id(egui::Id::unique("unsaved disc"))
        .collapsible(false)
        .resizable(false)
        .anchor(egui::Align2::CENTER_CENTER, [0.0, 0.0])
        .show(ctx, |ui| {
            let name = file.as_deref().map_or(String::new(), |file| format!(" ({file})"));
            ui.label(format!("The disc in drive {letter}{name} has changes that are not saved."));
            ui.horizontal(|ui| {
                if file.is_some() && ui.button("Save").clicked() {
                    bus.push_id(save);
                }
                if ui.button("Save as...").clicked() {
                    bus.push_id(save_as);
                }
                given_up = ui.button("Don't save").clicked();
                cancelled = ui.button("Cancel").clicked();
            });
        });
    cancelled |= ctx.input_mut(|i| i.consume_key(egui::Modifiers::NONE, egui::Key::Escape));
    if given_up {
        losing.agreed[index] = true;
        bus.push_losing(losing);
        return None;
    }
    (!cancelled).then_some(losing)
}

/// The end asked while the disc opened in the disc editor has changes: whether to end, once answered.
pub(super) fn unsaved_image(ctx: &egui::Context, bus: &mut CommandBus, desk: Option<&mut super::disc_desk::Desk>) -> Option<bool> {
    // (saved meanwhile)
    let Some(desk) = desk else { return Some(true) };
    let mut answer = None;
    egui::Window::new("Disc not saved")
        .id(egui::Id::unique("unsaved image"))
        .collapsible(false)
        .resizable(false)
        .anchor(egui::Align2::CENTER_CENTER, [0.0, 0.0])
        .show(ctx, |ui| {
            ui.label(format!("The disc opened in the disc editor ({}) has changes that are not saved.", desk.name()));
            if let Some(why) = desk.trouble() {
                super::widgets::warning(ui, why);
            }
            ui.horizontal(|ui| {
                if desk.has_file() && ui.button("Save").clicked() && desk.save() {
                    answer = Some(true);
                }
                if ui.button("Save as...").clicked() {
                    bus.push_id(id!("disc-editor-save"));
                }
                if ui.button("Don't save").clicked() {
                    answer = Some(true);
                }
                if ui.button("Cancel").clicked() {
                    answer = Some(false);
                }
            });
        });
    if ctx.input_mut(|i| i.consume_key(egui::Modifiers::NONE, egui::Key::Escape)) {
        answer = Some(false);
    }
    answer
}

pub(crate) struct Prompt {
    question: ArgPrompt,
    text: String,
    number: i64,
    decimal: f64,
    /// The value the window opened with, for Reset.
    initial: (i64, f64),
    browser: Option<FileBrowser>,
    focused: bool,
    /// The BASIC line chosen in the list.
    selected: usize,
    /// A beam position asked: the one under the pointer on the picture (line, NOP).
    pub hovered_beam: Option<(usize, usize)>,
}

impl Prompt {
    pub fn new(question: ArgPrompt) -> Self {
        let number = match question.kind {
            ArgKind::Number { default, .. } => default,
            _ => 0,
        };
        let decimal = match question.kind {
            ArgKind::Decimal { default, .. } => default,
            _ => 0.0,
        };
        let browser = match question.kind {
            ArgKind::OpenFile(extensions) => Some(FileBrowser::open(extensions)),
            ArgKind::SaveFile(extensions, name) => Some(FileBrowser::save(extensions, name)),
            ArgKind::Folder => Some(FileBrowser::folder()),
            _ => None,
        };
        Self {
            question,
            text: String::new(),
            number,
            decimal,
            initial: (number, decimal),
            browser,
            focused: false,
            selected: 0,
            hovered_beam: None,
        }
    }

    /// The command that asks.
    pub fn id(&self) -> &'static str {
        self.question.id
    }

    /// Whether it asks a beam position, which a click on the picture gives.
    pub fn asks_beam(&self) -> bool {
        self.question.kind == ArgKind::BeamPosition
    }

    pub fn show(&mut self, ctx: &egui::Context, target: &dyn CommandTarget) -> Answer {
        let mut answer = Answer::Waiting;
        let mut open = true;
        let mut close = false;
        let id = self.question.id;
        let escape = ctx.input_mut(|i| i.consume_key(egui::Modifiers::NONE, egui::Key::Escape));
        // a position on the picture is clicked there: the window keeps out of its way
        let (align, offset) = if self.asks_beam() {
            (egui::Align2::RIGHT_BOTTOM, [-12.0, -12.0])
        } else {
            (egui::Align2::CENTER_CENTER, [0.0, 0.0])
        };
        egui::Window::new(self.question.title)
            .id(egui::Id::unique(("prompt", id)))
            .collapsible(false)
            .open(&mut open)
            .anchor(align, offset)
            .default_width(460.0)
            .show(ctx, |ui| {
                if let Some(browser) = &mut self.browser {
                    if let Some(path) = browser.show(ui) {
                        answer = Answer::Given(id, Arg::Path(path));
                    }
                    return;
                }
                match &self.question.kind {
                    ArgKind::BasicLine => {
                        let mut focus = !self.focused;
                        self.focused = true;
                        let taken = super::basic::line_picker(
                            ui,
                            target.motherboard(),
                            &mut self.text,
                            &mut self.selected,
                            &mut focus,
                        );
                        if let Some(line) = taken {
                            answer = Answer::Given(id, Arg::Number(i64::from(line)));
                        }
                    }
                    ArgKind::Choice(choices) => {
                        for (value, label) in *choices {
                            if ui.button(*label).clicked() {
                                answer = Answer::Given(id, Arg::Text((*value).to_owned()));
                            }
                        }
                    }
                    ArgKind::Decimal { min, max, .. } if LIVE.contains(&id) => {
                        ui.horizontal(|ui| {
                            let changed = ui
                                .add(
                                    egui::Slider::new(&mut self.decimal, *min..=*max)
                                        .clamping(egui::SliderClamping::Always),
                                )
                                .changed();
                            let reset = ui
                                .button("Reset")
                                .on_hover_text("Back to the value it had when this window opened")
                                .clicked();
                            if reset {
                                self.decimal = self.initial.1;
                            }
                            if changed || reset {
                                answer = Answer::Live(id, Arg::Text(self.decimal.to_string()));
                            }
                            if ui.button("Close").clicked() {
                                close = true;
                            }
                        });
                    }
                    ArgKind::Number { min, max, .. } if LIVE.contains(&id) => {
                        ui.horizontal(|ui| {
                            let changed = ui
                                .add(
                                    egui::Slider::new(&mut self.number, *min..=*max)
                                        .logarithmic(*max - *min > 1000)
                                        .clamping(egui::SliderClamping::Always),
                                )
                                .changed();
                            let reset = ui
                                .button("Reset")
                                .on_hover_text("Back to the value it had when this window opened")
                                .clicked();
                            if reset {
                                self.number = self.initial.0;
                            }
                            if changed || reset {
                                answer = Answer::Live(id, Arg::Number(self.number));
                            }
                            if ui.button("Close").clicked() {
                                close = true;
                            }
                        });
                    }
                    ArgKind::Decimal { min, max, .. } => {
                        ui.horizontal(|ui| {
                            // the slider and its field (typed in, or dragged)
                            let slider = ui.add(
                                egui::Slider::new(&mut self.decimal, *min..=*max)
                                    .clamping(egui::SliderClamping::Always),
                            );
                            if ui.button("OK").clicked() || entered(ui, &slider, &mut self.focused)
                            {
                                answer = Answer::Given(id, Arg::Text(self.decimal.to_string()));
                            }
                        });
                    }
                    ArgKind::Number { min, max, .. } => {
                        ui.horizontal(|ui| {
                            let slider = ui.add(
                                egui::Slider::new(&mut self.number, *min..=*max)
                                    .logarithmic(*max - *min > 1000)
                                    .clamping(egui::SliderClamping::Always),
                            );
                            if ui.button("OK").clicked() || entered(ui, &slider, &mut self.focused)
                            {
                                answer = Answer::Given(id, Arg::Number(self.number));
                            }
                        });
                    }
                    _ => {
                        if self.asks_beam() {
                            ui.label("Click on the picture where the beam is to be, or type it.");
                            ui.weak(beam_hint(self.hovered_beam));
                        }
                        let field = ui.add(
                            egui::TextEdit::singleline(&mut self.text)
                                .desired_width(f32::INFINITY)
                                .hint_text(match self.question.kind {
                                    ArgKind::Address => "0xBE00, #38, 1000, or a symbol",
                                    ArgKind::BeamPosition => "LINE,NOP: line 0-311, NOP 0-63",
                                    _ => "",
                                }),
                        );
                        if !self.focused {
                            field.request_focus();
                            self.focused = true;
                        }
                        if let (ArgKind::Address, Some(debugger)) =
                            (&self.question.kind, target.debugger())
                        {
                            if let Some(address) = debugger.symbols().resolve(self.text.trim()) {
                                ui.weak(format!("= 0x{address:04X}"));
                            }
                        }
                        let entered =
                            super::widgets::submitted(&field);
                        if ui.button("OK").clicked() || entered {
                            answer = Answer::Given(id, Arg::Text(self.text.clone()));
                        }
                    }
                }
            });
        if !open || escape || close {
            return Answer::Cancelled;
        }
        answer
    }
}

/// Enter typed on the `slider` of a question (or in its field): the keyboard is the slider's
/// when the question opens (`focused`: it was given), and Enter typed elsewhere (another
/// window's field) is not an answer.
fn entered(ui: &egui::Ui, slider: &egui::Response, focused: &mut bool) -> bool {
    if !std::mem::replace(focused, true) {
        slider.request_focus();
    }
    (slider.has_focus() || slider.lost_focus()) && ui.input(|i| i.key_pressed(egui::Key::Enter))
}

/// What the pointer is over, a beam position being asked.
pub(crate) fn beam_hint(hovered: Option<(usize, usize)>) -> String {
    match hovered {
        Some((line, nop)) => format!("Under the pointer: line {line}, NOP {nop}"),
        None => "Point at the picture".to_owned(),
    }
}
