//! The Performance window: how fast the machine runs on this computer, the time each frame takes,
//! the pictures skipped, and what makes it faster.

use bemu_commands::commands::{FrameTime, FrameTimes, Speed};

use super::window::{Cx, ViewWindow};
use super::{theme, widgets};

/// The time of a CPC's frame (312 lines of 64 us).
const FRAME_MS: f32 = 19.968;

#[derive(Default)]
pub(super) struct PerformanceWindow;

/// What the last frames say together.
#[derive(Debug, PartialEq)]
struct Summary {
    /// The frames made a second.
    rate: f32,
    emulation_ms: f32,
    longest_ms: f32,
    skipped: usize,
}

fn summary(times: &[FrameTime]) -> Option<Summary> {
    let count = times.len() as f32;
    let turns: f32 = times.iter().map(|time| time.turn_ms).sum();
    (turns > 0.0).then(|| Summary {
        rate: 1000.0 * count / turns,
        emulation_ms: times.iter().map(|time| time.emulation_ms).sum::<f32>() / count,
        longest_ms: times.iter().map(|time| time.emulation_ms).fold(0.0, f32::max),
        skipped: times.iter().filter(|time| !time.seen).count(),
    })
}

/// A bar a frame, the time its emulation took: under the line, there is time left.
fn chart(ui: &mut egui::Ui, times: &[FrameTime], budget_ms: Option<f32>) {
    let size = egui::vec2(ui.available_width().max(200.0), 120.0);
    let (rect, response) = ui.allocate_exact_size(size, egui::Sense::hover());
    let painter = ui.painter_at(rect);
    painter.rect_filled(rect, 2.0, ui.visuals().extreme_bg_color);
    let longest = times.iter().map(|time| time.emulation_ms).fold(0.0, f32::max);
    let top = (longest * 1.1).max(budget_ms.unwrap_or(0.0) * 1.25).max(1.0);
    let width = rect.width() / FrameTimes::KEPT as f32;
    let left = rect.right() - width * times.len() as f32;
    let (fits, late) = (theme::active(ui.visuals()), ui.visuals().warn_fg_color);
    for (index, time) in times.iter().enumerate() {
        let x = left + width * index as f32;
        let y = rect.bottom() - rect.height() * time.emulation_ms / top;
        let bar = egui::Rect::from_min_max(egui::pos2(x, y), egui::pos2(x + (width - 0.5).max(0.5), rect.bottom()));
        let over = budget_ms.is_some_and(|budget| time.emulation_ms > budget);
        let colour = if over { late } else { fits };
        painter.rect_filled(bar, 0.0, if time.seen { colour } else { colour.gamma_multiply(0.45) });
    }
    if let Some(budget) = budget_ms {
        let y = rect.bottom() - rect.height() * budget / top;
        painter.hline(rect.x_range(), y, egui::Stroke::new(1.0, ui.visuals().text_color()));
        painter.text(
            egui::pos2(rect.left() + 4.0, y - 2.0),
            egui::Align2::LEFT_BOTTOM,
            format!("{budget:.1} ms"),
            egui::TextStyle::Small.resolve(ui.style()),
            ui.visuals().text_color(),
        );
    }
    let under = response.hover_pos().map(|at| ((at.x - left) / width) as isize);
    if let Some(time) = under.and_then(|at| times.get(usize::try_from(at).ok()?)) {
        let seen = if time.seen { "" } else { ", its picture skipped" };
        response.on_hover_text(format!(
            "Emulated in {:.2} ms, {:.1} ms after the frame before{seen}",
            time.emulation_ms, time.turn_ms
        ));
    }
}

impl ViewWindow for PerformanceWindow {
    fn ui(&mut self, ui: &mut egui::Ui, cx: &mut Cx) {
        let Some(settings) = cx.target.settings() else {
            return;
        };
        let mb = cx.target.motherboard();
        let times: Vec<FrameTime> = settings.frame_times.iter().copied().collect();
        let budget_ms = match settings.speed {
            Speed::Factor(factor) => Some(FRAME_MS / factor),
            _ => None,
        };
        match summary(&times) {
            Some(Summary { rate, emulation_ms, longest_ms, skipped }) => {
                chart(ui, &times, budget_ms);
                ui.weak(match budget_ms {
                    Some(_) => "A bar a frame; the line is the time there is for one",
                    None => "A bar a frame, as fast as they come",
                });
                let mut facts = vec![
                    ("Frames a second", format!("{rate:.1}")),
                    ("Speed", format!("{:.0} %", rate * FRAME_MS / 10.0)),
                    ("A frame takes", format!("{emulation_ms:.2} ms, {longest_ms:.2} ms at most")),
                    ("It could run at", format!("{:.0} %", 100.0 * FRAME_MS / emulation_ms.max(0.01))),
                    ("Pictures skipped", format!("{skipped} of the last {}", times.len())),
                    ("Precision", mb.precision_shown().to_owned()),
                ];
                if !settings.crt_renderer.is_empty() {
                    facts.push(("Picture drawn by", settings.crt_renderer.clone()));
                }
                widgets::kv_grid(ui, "performance", facts);
            }
            None => {
                ui.weak("No frame yet: the machine is paused");
            }
        }
        widgets::rule(ui);
        ui.horizontal_wrapped(|ui| {
            ui.label("Precision:");
            for (id, name) in
                [(name!("machine-precision-auto"), "auto"), (name!("machine-precision-ga"), "ga"), (name!("machine-precision-nop"), "nop")]
            {
                widgets::command_radio(ui, cx.target, cx.bus, id, name);
            }
        });
        ui.horizontal_wrapped(|ui| {
            widgets::command_checkbox(ui, cx.target, cx.bus, name!("video-frame-skip-toggle"), "Skip pictures when too slow");
            widgets::command_checkbox(ui, cx.target, cx.bus, name!("video-crt-gpu-toggle"), "GPU acceleration");
        });
        if !cx.target.debugger().is_some_and(|debugger| debugger.paused()) {
            ui.ctx().request_repaint_after(std::time::Duration::from_millis(100));
        }
    }
}

#[cfg(test)]
mod test {
    use super::*;

    #[test]
    fn the_last_frames_say_the_speed() {
        assert_eq!(summary(&[]), None);
        let time = |emulation_ms, seen| FrameTime { emulation_ms, turn_ms: 20.0, seen };
        let said = summary(&[time(4.0, true), time(8.0, false)]).unwrap();
        assert_eq!(said, Summary { rate: 50.0, emulation_ms: 6.0, longest_ms: 8.0, skipped: 1 });
    }
}
