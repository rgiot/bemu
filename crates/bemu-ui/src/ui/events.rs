//! The Events window: what the program asks of the chips (the I/O accesses) and the interrupts,
//! frame by frame, as a list and as marks on a plan of the frame. A click on one runs the machine
//! to that place. The debugger follows the program while the window is drawn
//! ([`bemu_debug_server::activity`]).

use bemu_commands::commands::{Arg, View};
use bemu_debug_server::activity::{describe, Activity, Event, EventKind};

use super::code_views::Link;
use super::widgets::{self, fmt};
use super::window::{Cx, ViewWindow};

/// The chips an event is of, as [`describe`] names them.
const CHIPS: [&str; 8] = [
    "Gate Array", "CRTC", "PPI", "FDC", "ROM select", "Printer", "Expansion", "Interrupt",
];

/// The plan of the frame: its lines and NOPs, and the points a NOP is wide.
const LINES: f32 = 312.0;
const NOPS: f32 = 64.0;
const NOP_WIDTH: f32 = 5.0;

#[derive(serde::Serialize, serde::Deserialize)]
#[serde(default)]
pub(super) struct EventsWindow {
    /// The chips shown, by their place in [`CHIPS`].
    shown: [bool; CHIPS.len()],
    /// The reads too: a loop on the PPI fills the list.
    reads: bool,
    /// Every frame kept, not the last whole one.
    all: bool,
    filter: String,
    /// The event under the pointer in the plan or the list.
    #[serde(skip)]
    hovered: Option<Event>,
}

impl Default for EventsWindow {
    fn default() -> Self {
        Self {
            shown: [true; CHIPS.len()],
            reads: false,
            all: false,
            filter: String::new(),
            hovered: None,
        }
    }
}

fn chip_index(chip: &str) -> usize {
    CHIPS.iter().position(|name| *name == chip).unwrap_or(CHIPS.len() - 2)
}

/// A colour for each chip, told apart from its neighbours in either theme.
fn chip_colour(visuals: &egui::Visuals, chip: usize) -> egui::Color32 {
    const HUES: [f32; CHIPS.len()] = [0.10, 0.58, 0.33, 0.83, 0.48, 0.0, 0.72, 0.0];
    let saturation = if chip == chip_index("Printer") { 0.0 } else { 0.75 };
    let value = if visuals.dark_mode { 0.95 } else { 0.65 };
    egui::ecolor::Hsva::new(HUES[chip], saturation, value, 1.0).into()
}

fn beam_text(event: &Event) -> String {
    event.beam.map_or_else(|| "—".to_owned(), |(line, nop)| format!("{line:>3},{nop:>2}"))
}

impl EventsWindow {
    fn wanted(&self, activity: &Activity, paused: bool, needle: &str) -> Vec<(Event, usize, String)> {
        // the last whole frame; the one being drawn when the machine is stopped in it, unless
        // nothing happened in it yet (a pause between two frames)
        let now = activity.frame();
        let begun = paused && activity.events().back().is_some_and(|event| event.frame == now);
        let frame = if begun { now } else { now.wrapping_sub(1) };
        activity
            .events()
            .iter()
            .filter(|event| self.all || event.frame == frame)
            .filter(|event| self.reads || event.kind != EventKind::Read)
            .filter_map(|event| {
                let (chip, what) = describe(event);
                let index = chip_index(chip);
                let kept = self.shown[index]
                    && (needle.is_empty()
                        || widgets::matches(needle, &format!("{chip} {what} 0x{:04X} 0x{:04X}", event.port, event.pc)));
                kept.then_some((*event, index, what))
            })
            .collect()
    }

    /// The frame, each event a mark where the beam was. The event clicked.
    fn plan(&mut self, ui: &mut egui::Ui, events: &[(Event, usize, String)]) -> Option<Event> {
        let size = egui::vec2(NOPS * NOP_WIDTH, LINES);
        let (rect, response) = ui.allocate_exact_size(size, egui::Sense::click());
        let painter = ui.painter_at(rect);
        painter.rect_filled(rect, 2.0, ui.visuals().extreme_bg_color);
        let place = |(line, nop): (u16, u8)| {
            rect.min + egui::vec2((f32::from(nop) + 0.5) * NOP_WIDTH, f32::from(line) + 0.5)
        };
        let mut nearest: Option<(f32, usize)> = None;
        let pointer = response.hover_pos();
        for (index, (event, chip, _)) in events.iter().enumerate() {
            let Some(beam) = event.beam else { continue };
            let at = place(beam);
            painter.circle_filled(at, 2.0, chip_colour(ui.visuals(), *chip));
            let distance = pointer.map_or(f32::MAX, |pointer| pointer.distance(at));
            if distance < 8.0 && nearest.is_none_or(|(best, _)| distance < best) {
                nearest = Some((distance, index));
            }
        }
        if let Some(at) = self.hovered.and_then(|event| event.beam).map(place) {
            painter.circle_stroke(at, 4.0, egui::Stroke::new(1.5, ui.visuals().strong_text_color()));
        }
        let (event, chip, what) = &events[nearest?.1];
        self.hovered = Some(*event);
        let clicked = response.clicked();
        response.on_hover_text(format!(
            "{}: {what}\nline {} by the instruction at {}\nClick: run to there",
            CHIPS[*chip],
            beam_text(event),
            fmt::address(event.pc)
        ));
        clicked.then_some(*event)
    }
}

impl ViewWindow for EventsWindow {
    fn ui(&mut self, ui: &mut egui::Ui, cx: &mut Cx) {
        cx.bus.follow_activity();
        let Some(debugger) = cx.target.debugger() else {
            widgets::missing(ui, "No debugger here", None);
            return;
        };
        ui.horizontal(|ui| {
            for (index, chip) in CHIPS.iter().enumerate() {
                let colour = super::theme::legible(ui.visuals(), chip_colour(ui.visuals(), index));
                ui.checkbox(&mut self.shown[index], egui::RichText::new(*chip).color(colour));
            }
        });
        let needle = ui
            .horizontal(|ui| {
                ui.checkbox(&mut self.reads, "Reads too");
                ui.checkbox(&mut self.all, "All the frames kept")
                    .on_hover_text("Not only the last one, or the one the machine is stopped in");
                widgets::command_checkbox(ui, cx.target, cx.bus, name!("overlay-toggle"), "On the picture");
                widgets::filter_field(ui, &mut self.filter, "chip, value, port or PC")
            })
            .inner;
        widgets::rule(ui);
        let Some(activity) = debugger.activity() else {
            ui.weak("The program is followed from the next frame");
            return;
        };
        let events = self.wanted(activity, debugger.paused(), &needle);
        let mut run_to = None;
        let mut hovered = None;
        // the plan beside the list, above it in a pane too narrow for both
        let beside = !widgets::in_pane(ui) || ui.available_width() >= 900.0;
        let layout = if beside {
            egui::Layout::left_to_right(egui::Align::Min)
        } else {
            egui::Layout::top_down(egui::Align::Min)
        };
        ui.with_layout(layout, |ui| {
            if !self.all {
                run_to = self.plan(ui, &events);
            }
            ui.vertical(|ui| {
                ui.weak(fmt::plural(events.len(), "event"));
                let height = ui.text_style_height(&egui::TextStyle::Monospace) + 4.0;
                egui::ScrollArea::vertical().id_salt("events").auto_shrink([false, false]).show_rows(
                    ui,
                    height,
                    events.len(),
                    |ui, rows| {
                        for (event, chip, what) in &events[rows] {
                            let row = ui.horizontal(|ui| {
                                ui.set_height(height - ui.spacing().item_spacing.y);
                                if self.all {
                                    ui.monospace(format!("{:>6}", event.frame));
                                }
                                let beam = egui::RichText::new(beam_text(event)).monospace();
                                if ui.link(beam).on_hover_text("Run to this line and NOP").clicked() {
                                    run_to = Some(*event);
                                }
                                let pc = egui::RichText::new(fmt::address(event.pc)).monospace();
                                if ui.link(pc).on_hover_text("Disassemble").clicked() {
                                    cx.links.push(Link { view: View::Disassembly, address: event.pc, new: false });
                                }
                                let access = match event.kind {
                                    EventKind::Read => format!("IN  0x{:04X} 0x{:02X}", event.port, event.value),
                                    EventKind::Write => format!("OUT 0x{:04X} 0x{:02X}", event.port, event.value),
                                    EventKind::Interrupt => format!("{:<13}", "INT"),
                                };
                                ui.monospace(access);
                                let colour = chip_colour(ui.visuals(), *chip);
                                ui.colored_label(super::theme::legible(ui.visuals(), colour), CHIPS[*chip]);
                                ui.label(what);
                            });
                            if row.response.contains_pointer() {
                                hovered = Some(*event);
                            }
                        }
                    },
                );
            });
        });
        self.hovered = hovered;
        if let Some((line, nop)) = run_to.and_then(|event: Event| event.beam) {
            cx.bus.push_with(id!("debug-run-to-beam"), Some(Arg::Text(format!("{line},{nop}"))));
        }
    }

    fn save(&self) -> serde_json::Value {
        serde_json::to_value(self).unwrap_or_default()
    }

    fn load(&mut self, saved: &serde_json::Value) {
        if let Ok(saved) = serde::Deserialize::deserialize(saved) {
            *self = saved;
        }
    }
}
