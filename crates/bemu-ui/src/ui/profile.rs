//! The Access map and profile window: the addresses the CPU runs, reads and writes, drawn as a map
//! of its 64K; the routines called, with their time and their callers; the instructions that take
//! the most time. The debugger follows the program while the window is drawn
//! ([`bemu_debug_server::activity`]).

use bemu_commands::commands::View;
use bemu_debug_server::activity::{Activity, Routine};

use super::code_views::Link;
use super::widgets::{self, fmt};
use super::window::{Cx, ViewWindow};

/// The map: an address a texel, 256 a row, each drawn this many points wide.
const SIDE: usize = 256;
const SCALE: f32 = 2.0;

/// The instructions listed.
const INSTRUCTIONS: usize = 200;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
enum Tab {
    #[default]
    Map,
    Routines,
    Instructions,
}

/// What the routines are sorted by.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
enum Order {
    Address,
    Calls,
    #[default]
    Own,
    Total,
    Average,
    Longest,
}

#[derive(Default, serde::Serialize, serde::Deserialize)]
#[serde(default)]
pub(super) struct ProfileWindow {
    tab: Tab,
    order: Order,
    filter: String,
    /// The routine whose callers are shown.
    #[serde(skip)]
    chosen: Option<u16>,
    /// The map as it was drawn last, and the NOPs followed then.
    #[serde(skip)]
    map: Option<(u64, egui::TextureHandle)>,
}

/// How strong `count` shows: once is seen already, a thousand times is not a thousand times more.
fn strength(count: u32) -> f32 {
    if count == 0 {
        0.0
    } else {
        (0.45 + (count as f32).log2() / 24.0).min(1.0)
    }
}

/// The colour of an address: what it is most, a write over a run over a read.
fn colour(visuals: &egui::Visuals, (executed, read, written): (u32, u32, u32)) -> egui::Color32 {
    let ground = visuals.extreme_bg_color;
    let (count, ink) = if written > 0 {
        (written, super::theme::ram_written(visuals))
    } else if executed > 0 {
        (executed, super::theme::active(visuals))
    } else {
        (read, super::theme::symbol(visuals))
    };
    ground.lerp_to_gamma(ink, strength(count))
}

fn sorted(activity: &Activity, order: Order) -> Vec<(u16, &Routine)> {
    let mut routines: Vec<_> = activity.routines().iter().map(|(at, r)| (*at, r)).collect();
    let average = |routine: &Routine| routine.total / u64::from(routine.calls.max(1));
    routines.sort_by_key(|(at, routine)| {
        std::cmp::Reverse(match order {
            // (the first address first)
            Order::Address => u64::from(u16::MAX - at),
            Order::Calls => routine.calls.into(),
            Order::Own => routine.own,
            Order::Total => routine.total,
            Order::Average => average(routine),
            Order::Longest => routine.longest,
        })
    });
    routines
}

fn percent(part: u64, whole: u64) -> String {
    format!("{:.1} %", part as f64 * 100.0 / whole.max(1) as f64)
}

impl ProfileWindow {
    fn map(&mut self, ui: &mut egui::Ui, cx: &mut Cx, activity: &Activity) {
        let visuals = ui.visuals().clone();
        let ran = activity.nops();
        if self.map.as_ref().is_none_or(|(drawn, _)| *drawn != ran) {
            let pixels = (0..=u16::MAX)
                .map(|at| {
                    let counts = (activity.executed(at), activity.read(at), activity.written(at));
                    colour(&visuals, counts)
                })
                .collect();
            let image = egui::ColorImage::new([SIDE, SIDE], pixels);
            match &mut self.map {
                Some((drawn, texture)) => {
                    *drawn = ran;
                    texture.set(image, egui::TextureOptions::NEAREST);
                }
                None => {
                    let options = egui::TextureOptions::NEAREST;
                    self.map = Some((ran, ui.ctx().load_texture("access-map", image, options)));
                }
            }
        }
        let Some((_, texture)) = &self.map else { return };
        ui.horizontal(|ui| {
            for (ink, name) in [
                (super::theme::active(&visuals), "run"),
                (super::theme::symbol(&visuals), "read"),
                (super::theme::ram_written(&visuals), "written"),
            ] {
                widgets::swatch(ui, ink, false);
                ui.label(name);
            }
            ui.weak("a row is 256 bytes, 0x0000 at the top");
        });
        let side = SIDE as f32 * SCALE;
        let response = ui.add(
            egui::Image::new(texture)
                .fit_to_exact_size(egui::vec2(side, side))
                .sense(egui::Sense::click()),
        );
        let at = |pos: egui::Pos2| {
            let place = |distance: f32| (distance / SCALE).clamp(0.0, 255.0) as u16;
            place(pos.y - response.rect.top()) << 8 | place(pos.x - response.rect.left())
        };
        // the 16K banks
        for bank in 1..4 {
            let y = response.rect.top() + side * bank as f32 / 4.0;
            let line = egui::Stroke::new(1.0, visuals.weak_text_color().gamma_multiply(0.5));
            ui.painter().hline(response.rect.x_range(), y, line);
        }
        let symbols = cx.target.debugger().map(|debugger| debugger.symbols());
        if let Some(at) = response.hover_pos().map(at) {
            let mut text = fmt::address(at);
            if let Some(name) = symbols.and_then(|symbols| symbols.describe(at)) {
                text += &format!("  {name}");
            }
            text += &format!(
                "\nrun {} times, read {}, written {}",
                activity.executed(at),
                activity.read(at),
                activity.written(at)
            );
            if let Some(writer) = activity.writer(at) {
                text += &format!("\nlast written by the instruction at {}", fmt::address(writer));
            }
            response.clone().on_hover_text(text);
        }
        let pointed = response.hover_pos().map(at);
        super::counters::countable(response.clone(), cx.target, cx.bus, || pointed.into_iter().collect());
        if let Some(at) = response.interact_pointer_pos().filter(|_| response.clicked()).map(at) {
            let view = if activity.executed(at) > 0 { View::Disassembly } else { View::Memory };
            cx.links.push(Link { view, address: at, new: false });
        }
        ui.weak("Click: the code run there, or the memory");
    }

    fn routines(&mut self, ui: &mut egui::Ui, cx: &mut Cx, activity: &Activity) {
        let symbols = cx.target.debugger().map(|debugger| debugger.symbols());
        let name = |at: u16| symbols.and_then(|symbols| symbols.describe(at)).unwrap_or_default();
        let needle = widgets::filter_field(ui, &mut self.filter, "address or symbol");
        let whole = activity.nops();
        ui.weak(format!(
            "{} called; {} of the time is in code whose call was not seen",
            fmt::plural(activity.routines().len(), "routine"),
            percent(activity.outside(), whole)
        ));
        let order = &mut self.order;
        let chosen = &mut self.chosen;
        let (target, bus, links) = (cx.target, &mut *cx.bus, &mut *cx.links);
        egui::ScrollArea::both().id_salt("routines").auto_shrink([false, false]).show(ui, |ui| {
            widgets::table("profile-routines").show(ui, |ui| {
                for (key, title, help) in [
                    (Order::Address, "Routine", "Its entry"),
                    (Order::Calls, "Calls", "How many times it was called"),
                    (Order::Own, "Own time", "The NOPs of its own instructions"),
                    (Order::Total, "Total", "The NOPs from its calls to their returns, what it called included"),
                    (Order::Average, "Average", "The NOPs of a call"),
                    (Order::Longest, "Longest", "The NOPs of its longest call"),
                ] {
                    if ui.selectable_label(*order == key, title).on_hover_text(help).clicked() {
                        *order = key;
                    }
                }
                ui.end_row();
                let mut any = false;
                for (at, routine) in sorted(activity, *order) {
                    let label = format!("{} {}", fmt::address(at), name(at));
                    if !widgets::matches(&needle, &label) {
                        continue;
                    }
                    any = true;
                    let open = *chosen == Some(at);
                    let entry = ui.selectable_label(open, egui::RichText::new(label.trim()).monospace());
                    let entry = entry.on_hover_text("Its callers");
                    if super::counters::countable(entry, target, bus, || vec![at]).clicked() {
                        *chosen = (!open).then_some(at);
                    }
                    ui.monospace(routine.calls.to_string());
                    ui.monospace(format!("{} ({})", routine.own, percent(routine.own, whole)));
                    ui.monospace(format!("{} ({})", routine.total, percent(routine.total, whole)));
                    ui.monospace((routine.total / u64::from(routine.calls.max(1))).to_string());
                    ui.monospace(routine.longest.to_string());
                    if ui.small_button("Disassemble").clicked() {
                        links.push(Link { view: View::Disassembly, address: at, new: false });
                    }
                    ui.end_row();
                    if !open {
                        continue;
                    }
                    for (caller, times) in &routine.callers {
                        match caller {
                            Some(caller) => {
                                let text = format!("  from {} {}", fmt::address(*caller), name(*caller));
                                let link = ui.link(egui::RichText::new(text).monospace());
                                if super::counters::countable(link, target, bus, || vec![*caller]).clicked() {
                                    links.push(Link { view: View::Disassembly, address: *caller, new: false });
                                }
                            }
                            None => {
                                ui.weak("  an interrupt");
                            }
                        }
                        ui.monospace(times.to_string());
                        ui.end_row();
                    }
                }
                if !any {
                    widgets::nothing_matches(ui);
                }
            });
        });
    }

    fn instructions(&self, ui: &mut egui::Ui, cx: &mut Cx, activity: &Activity) {
        let mut costs: Vec<(u32, u16)> = (0..=u16::MAX)
            .map(|at| (activity.cost(at), at))
            .filter(|(cost, _)| *cost > 0)
            .collect();
        costs.sort_unstable_by(|a, b| b.cmp(a));
        let mb = cx.target.motherboard();
        let symbols = cx.target.debugger().map(|debugger| debugger.symbols());
        let (target, bus, links) = (cx.target, &mut *cx.bus, &mut *cx.links);
        egui::ScrollArea::both().id_salt("instructions").auto_shrink([false, false]).show(ui, |ui| {
            widgets::table("profile-instructions").show(ui, |ui| {
                widgets::table_header(ui, &["Address", "Instruction now", "NOPs", "Time", "Times run", ""]);
                for (cost, at) in costs.into_iter().take(INSTRUCTIONS) {
                    if ui.link(egui::RichText::new(fmt::address(at)).monospace()).clicked() {
                        links.push(Link { view: View::Disassembly, address: at, new: false });
                    }
                    ui.monospace(mb.disassemble_instruction_at(at).token.to_string().trim());
                    ui.monospace(cost.to_string());
                    ui.monospace(percent(cost.into(), activity.nops()));
                    ui.monospace(activity.executed(at).to_string());
                    let named = ui.weak(symbols.and_then(|symbols| symbols.describe(at)).unwrap_or_default());
                    super::counters::countable(named, target, bus, || vec![at]);
                    ui.end_row();
                }
            });
        });
    }
}

impl ViewWindow for ProfileWindow {
    fn ui(&mut self, ui: &mut egui::Ui, cx: &mut Cx) {
        cx.bus.follow_activity();
        let Some(debugger) = cx.target.debugger() else {
            widgets::missing(ui, "No debugger here", None);
            return;
        };
        ui.horizontal(|ui| {
            widgets::tabs(ui, &mut self.tab, &[
                (Tab::Map, "Access map", "The 64K the CPU sees, by what is done there"),
                (Tab::Routines, "Routines", "Their time and their callers"),
                (Tab::Instructions, "Instructions", "Those that take the most time"),
            ]);
            widgets::command_button(ui, cx.target, cx.bus, name!("profile-reset"), "Start again");
            if let Some(activity) = debugger.activity() {
                ui.weak(format!("{:.2} s followed", activity.nops() as f64 / 1e6));
            }
        });
        widgets::rule(ui);
        let Some(activity) = debugger.activity() else {
            ui.weak("The program is followed from the next frame");
            return;
        };
        match self.tab {
            Tab::Map => self.map(ui, cx, activity),
            Tab::Routines => self.routines(ui, cx, activity),
            Tab::Instructions => self.instructions(ui, cx, activity),
        }
    }

    fn forget_textures(&mut self) {
        self.map = None;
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

#[cfg(test)]
mod test {
    use super::*;

    #[test]
    fn once_is_seen_and_often_is_stronger() {
        assert_eq!(strength(0), 0.0);
        assert!(strength(1) > 0.4 && strength(1000) > strength(1) && strength(u32::MAX) <= 1.0);
    }
}
