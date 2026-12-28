//! The Saved states window: the states kept under a name, with their pictures.

use std::collections::HashMap;
use std::path::PathBuf;
use std::time::{Duration, SystemTime};

use bemu_commands::commands::Arg;
use bemu_commands::states::{self, State};

use super::widgets;
use super::window::{Cx, ViewWindow};

/// A picture's width, in points.
const WIDTH: f32 = 192.0;

/// The folder is read again that often: a state's picture comes after it.
const READ_EVERY: f64 = 1.0;

#[derive(Default)]
pub(super) struct StatesWindow {
    name: String,
    filter: String,
    states: Vec<State>,
    read_at: Option<f64>,
    pictures: HashMap<PathBuf, (SystemTime, Option<egui::TextureHandle>)>,
    /// The state to delete, once it is said again.
    deleting: Option<String>,
}

/// The picture of `file`, small.
fn picture(ctx: &egui::Context, file: &std::path::Path) -> Option<egui::TextureHandle> {
    let picture = image::open(file).ok()?;
    let small = picture.thumbnail(2 * WIDTH as u32, 2 * WIDTH as u32).to_rgb8();
    let size = [small.width() as usize, small.height() as usize];
    let image = egui::ColorImage::from_rgb(size, small.as_raw());
    Some(ctx.load_texture("state", image, egui::TextureOptions::LINEAR))
}

/// How long ago `then` was.
fn ago(then: SystemTime) -> String {
    let seconds = then.elapsed().unwrap_or(Duration::ZERO).as_secs();
    let (count, unit) = match seconds {
        0..60 => return "just now".into(),
        60..3600 => (seconds / 60, "minute"),
        3600..86_400 => (seconds / 3600, "hour"),
        _ => (seconds / 86_400, "day"),
    };
    format!("{} ago", widgets::fmt::plural(count as usize, unit))
}

impl StatesWindow {
    fn read(&mut self, ctx: &egui::Context) {
        let now = ctx.input(|i| i.time);
        if self.read_at.is_some_and(|at| now - at < READ_EVERY) {
            return;
        }
        self.read_at = Some(now);
        ctx.request_repaint_after_secs(READ_EVERY as f32);
        self.states = states::folder().map(|folder| states::list(&folder)).unwrap_or_default();
        self.pictures.retain(|file, _| self.states.iter().any(|state| state.picture.as_ref() == Some(file)));
        for file in self.states.iter().filter_map(|state| state.picture.as_ref()) {
            let Ok(written) = file.metadata().and_then(|data| data.modified()) else { continue };
            // (one half written does not read: tried again when it is whole)
            if self.pictures.get(file).is_none_or(|(at, _)| *at != written) {
                self.pictures.insert(file.clone(), (written, picture(ctx, file)));
            }
        }
    }
}

impl ViewWindow for StatesWindow {
    fn ui(&mut self, ui: &mut egui::Ui, cx: &mut Cx) {
        self.read(ui.ctx());
        let (target, bus, _) = cx.parts();
        let needle = ui
            .horizontal(|ui| {
                let field = ui.add(
                    egui::TextEdit::singleline(&mut self.name).hint_text("name of the state").desired_width(180.0),
                );
                let enter = widgets::submitted(&field);
                let keep = ui.button("Keep the state").on_hover_text(widgets::command_hover(ui.ctx(), name!("state-keep")));
                if keep.clicked() || enter {
                    bus.push_with(id!("state-keep"), Some(Arg::Text(std::mem::take(&mut self.name))));
                    self.read_at = None;
                }
                widgets::filter_field(ui, &mut self.filter, "a part of a name")
            })
            .inner;
        ui.horizontal(|ui| {
            widgets::command_checkbox(ui, target, bus, name!("input-record-start"), "Record the inputs");
            widgets::command_button(ui, target, bus, name!("input-replay"), "Replay inputs…");
            widgets::command_button(ui, target, bus, name!("input-replay-stop"), "Stop the replay");
        });
        widgets::rule(ui);
        if self.states.is_empty() {
            ui.weak("No state kept yet");
            return;
        }
        let shown: Vec<&State> = self.states.iter().filter(|state| widgets::matches(&needle, &state.name)).collect();
        if shown.is_empty() {
            widgets::nothing_matches(ui);
        }
        let columns = ((ui.available_width() / (WIDTH + 16.0)) as usize).max(1);
        egui::ScrollArea::vertical().id_salt("states").auto_shrink([false, false]).show(ui, |ui| {
            egui::Grid::new("states").striped(false).spacing([12.0, 12.0]).show(ui, |ui| {
                for (index, state) in shown.into_iter().enumerate() {
                    ui.vertical(|ui| {
                        ui.set_width(WIDTH);
                        let size = egui::vec2(WIDTH, WIDTH * 0.71);
                        let texture = state.picture.as_ref().and_then(|file| self.pictures.get(file)?.1.as_ref());
                        let load = match texture {
                            Some(texture) => ui.add(
                                egui::Image::new(texture).fit_to_exact_size(size).sense(egui::Sense::click()),
                            ),
                            None => ui.add_sized(size, egui::Button::new("No picture")),
                        };
                        if load.on_hover_text("Load it").clicked() {
                            bus.push_with(id!("snapshot-load"), Some(Arg::Path(state.snapshot.clone())));
                        }
                        ui.add(egui::Label::new(&state.name).truncate());
                        ui.horizontal(|ui| {
                            ui.weak(ago(state.kept));
                            let asked = self.deleting.as_ref() == Some(&state.name);
                            let label = if asked { "Delete it?" } else { "Delete" };
                            if ui.small_button(label).clicked() {
                                if asked {
                                    bus.push_with(id!("state-delete"), Some(Arg::Text(state.name.clone())));
                                    self.deleting = None;
                                    self.read_at = None;
                                } else {
                                    self.deleting = Some(state.name.clone());
                                }
                            }
                        });
                    });
                    if (index + 1) % columns == 0 {
                        ui.end_row();
                    }
                }
            });
        });
    }

    fn forget_textures(&mut self) {
        self.pictures.clear();
        self.read_at = None;
    }
}
