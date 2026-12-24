//! How much of the machine is stepped by the short cuts of `nop`, and how much on the ticks of
//! the Gate Array (`ga`): the figure and the sparkline of the status bar's precision part.
//!
//! Nothing is counted for it: the board has the T-states of the Z80 and, among them, those that
//! were one step ([`Motherboard::quiet_quarters_run`]). Their differences are taken as the bar
//! is drawn. (Not in them: the few ticks of its pixels alone that `auto` runs off the chip where
//! a mode is taken inside the display.)

use bemu_core::motherboard::Motherboard;
use std::collections::VecDeque;

/// The T-states of a frame of a CPC (312 lines of 64 µs).
const FRAME_T_STATES: u64 = 312 * 64 * 4;
/// The frames the sparkline keeps, a pixel each: 2 seconds.
const FRAMES: usize = 100;
/// The height of the sparkline.
const HEIGHT: f32 = 16.0;
/// The figure is that of the last second,
const FIGURE_FRAMES: usize = 50;
/// and it changes twice a second at most.
const FIGURE_S: f64 = 0.5;
/// What the top of the sparkline stands for as long as no frame shown is above it, all the
/// T-states otherwise. (Most programs of a CPC need 1 to 15 % of them on the ticks. Not the
/// highest of the frames: a steady 12 % and a steady 100 % would look alike.)
const LOW_TOP: f32 = 0.25;

/// The shares of the last frames, kept in the context's memory from one drawing to the next.
#[derive(Clone, Default)]
pub(super) struct StepShare {
    /// The T-states when the frame under way started, and those that were one step.
    since: Option<(u64, u64)>,
    /// The share of the T-states on the ticks (0 to 1) in each frame, the newest last.
    on_ticks: VecDeque<f32>,
    /// The share by the short cuts, in percent, and when it was worked out.
    figure: Option<(f64, u32)>,
}

impl StepShare {
    /// The shares as they stand now, the counters of `mb` read.
    pub(super) fn follow(ui: &egui::Ui, mb: &Motherboard) -> Self {
        let id = egui::Id::unique("status-step-share");
        let mut share: Self = ui.data(|d| d.get_temp(id)).unwrap_or_default();
        share.note(mb.t_state_counter().value() as u64, mb.quiet_quarters_run());
        share.work_out_figure(ui.input(|i| i.time));
        ui.data_mut(|d| d.insert_temp(id, share.clone()));
        share
    }

    /// The counters now: a column for each frame that passed since the last one (a machine
    /// faster than the window has several at once, all of their mean). Counters that went back
    /// (another machine, a step back in the past) start another frame.
    fn note(&mut self, t_states: u64, one_step: u64) {
        let differences = self
            .since
            .and_then(|(t, one)| Some((t_states.checked_sub(t)?, one_step.checked_sub(one)?)));
        let Some((ran, short)) = differences else {
            self.since = Some((t_states, one_step));
            return;
        };
        // (to the nearest: the machine stops where an instruction ends)
        let frames = (ran + FRAME_T_STATES / 2) / FRAME_T_STATES;
        if frames == 0 {
            return;
        }
        self.since = Some((t_states, one_step));
        let on_ticks = 1.0 - (short as f32 / ran as f32).min(1.0);
        for _ in 0..frames.min(FRAMES as u64) {
            if self.on_ticks.len() == FRAMES {
                self.on_ticks.pop_front();
            }
            self.on_ticks.push_back(on_ticks);
        }
    }

    fn work_out_figure(&mut self, now: f64) {
        if self.figure.is_some_and(|(at, _)| (0.0..FIGURE_S).contains(&(now - at))) {
            return;
        }
        let taken = self.on_ticks.len().min(FIGURE_FRAMES);
        let sum: f32 = self.on_ticks.iter().rev().take(FIGURE_FRAMES).sum();
        self.figure = (taken > 0).then(|| (now, whole_percent(1.0 - sum / taken as f32)));
    }

    /// The share by the short cuts over the last second, in percent (`None`: nothing ran yet).
    /// 100 only where no T-state at all was on the ticks, 0 only where they all were.
    pub(super) fn short_cuts_percent(&self) -> Option<u32> {
        self.figure.map(|(_, percent)| percent)
    }

    /// What the top of the sparkline stands for (see [`LOW_TOP`]).
    fn top(&self) -> f32 {
        if self.on_ticks.iter().all(|share| *share <= LOW_TOP) { LOW_TOP } else { 1.0 }
    }

    /// [`Self::top`], in percent.
    pub(super) fn top_percent(&self) -> u32 {
        whole_percent(self.top())
    }

    /// The sparkline: a column of a pixel for each frame, the newest at the right, as high as
    /// its share on the ticks.
    pub(super) fn sparkline(&self, ui: &mut egui::Ui) -> egui::Response {
        // (whole pixels, in one mesh without the smoothed edges a shape has: they would eat
        // the columns)
        let pixel = 1.0 / ui.ctx().pixels_per_point();
        let size = egui::vec2(FRAMES as f32 * pixel, HEIGHT);
        let (rect, response) = ui.allocate_exact_size(size, egui::Sense::click());
        if !ui.is_rect_visible(rect) {
            return response;
        }
        let rect = egui::emath::GuiRounding::round_to_pixels(rect, 1.0 / pixel);
        let visuals = ui.visuals();
        let mut mesh = egui::Mesh::default();
        mesh.add_colored_rect(rect, visuals.extreme_bg_color);
        let top = self.top();
        for (column, share) in self.on_ticks.iter().rev().enumerate().filter(|(_, share)| **share > 0.0) {
            let right = rect.right() - column as f32 * pixel;
            let height = ((rect.height() * share / top / pixel).round() * pixel).max(pixel);
            let bar = egui::Rect::from_min_max(
                egui::pos2(right - pixel, rect.bottom() - height),
                egui::pos2(right, rect.bottom()),
            );
            mesh.add_colored_rect(bar, visuals.hyperlink_color);
        }
        ui.painter().add(mesh);
        response
    }
}

/// `share` in whole percents: 0 and 100 are kept for none and all.
fn whole_percent(share: f32) -> u32 {
    match (share * 100.0).round() as u32 {
        0 if share > 0.0 => 1,
        100 if share < 1.0 => 99,
        percent => percent,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const FRAME: u64 = FRAME_T_STATES;

    #[test]
    fn a_frame_is_a_column() {
        let mut share = StepShare::default();
        share.note(1_000, 1_000);
        share.note(1_000 + FRAME / 4, 1_000);
        assert!(share.on_ticks.is_empty(), "the frame is not over");
        // (it stops where an instruction ends)
        share.note(1_000 + FRAME - 3, 1_000 + (FRAME - 3) / 2);
        assert_eq!(share.on_ticks.len(), 1);
        assert!((share.on_ticks[0] - 0.5).abs() < 1e-3);
        // a pause adds nothing
        share.note(1_000 + FRAME - 3, 1_000 + (FRAME - 3) / 2);
        assert_eq!(share.on_ticks.len(), 1);
        // three frames between two drawings
        share.note(1_000 + 4 * FRAME, 1_000 + (FRAME - 3) / 2);
        assert_eq!(share.on_ticks.len(), 4);
        assert_eq!((share.on_ticks[3], share.top_percent()), (1.0, 100));
    }

    #[test]
    fn the_figure_is_the_last_seconds_and_does_not_flicker() {
        let mut share = StepShare::default();
        share.work_out_figure(0.0);
        assert_eq!(share.short_cuts_percent(), None, "nothing ran yet");
        for n in 0..=100 {
            share.note(n * FRAME, n * FRAME * 9 / 10);
        }
        share.work_out_figure(1.0);
        assert_eq!(share.short_cuts_percent(), Some(90));
        for n in 101..=150 {
            share.note(n * FRAME, 100 * FRAME * 9 / 10);
        }
        share.work_out_figure(1.2);
        assert_eq!(share.short_cuts_percent(), Some(90));
        share.work_out_figure(1.6);
        assert_eq!(share.short_cuts_percent(), Some(0));
        assert_eq!(share.on_ticks.len(), FRAMES, "the oldest frames go");
    }

    #[test]
    fn another_machine_starts_another_frame() {
        let mut share = StepShare::default();
        share.note(50 * FRAME, 40 * FRAME);
        share.note(100, 50);
        assert!(share.on_ticks.is_empty());
        share.note(100 + FRAME, 50 + FRAME);
        assert_eq!(share.on_ticks, [0.0]);
        assert_eq!(share.top_percent(), 25, "the scale of a machine mostly on the short cuts");
    }

    #[test]
    fn none_and_all_are_not_rounded_to() {
        assert_eq!([0.0, 0.001, 0.5, 0.999, 1.0].map(whole_percent), [0, 1, 50, 99, 100]);
    }
}
