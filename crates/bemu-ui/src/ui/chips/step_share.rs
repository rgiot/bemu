//! How much of the machine is stepped by the short cuts of `nop`, and how much on the ticks of
//! the Gate Array (`ga`): the figure and the sparkline of the status bar's precision part.
//!
//! Nothing is counted for it: the board has the T-states of the Z80 and, among them, those that
//! were one step ([`Motherboard::quiet_quarters_run`]). Their differences are taken a few times
//! a second. (Not in them: the few ticks of its pixels alone that `auto` runs off the chip where
//! a mode is taken inside the display.)

use bemu_core::motherboard::Motherboard;
use std::collections::VecDeque;

/// How long a sample lasts.
const SAMPLE_S: f64 = 0.25;
/// The samples the sparkline keeps: 12 seconds.
const SAMPLES: usize = 48;
/// The size of the sparkline: a point per sample.
const SIZE: egui::Vec2 = egui::vec2(SAMPLES as f32, 12.0);

/// The shares of the last seconds, kept in the context's memory from one frame to the next.
#[derive(Clone, Default)]
pub(super) struct StepShare {
    /// When the sample under way started, the T-states then and those that were one step.
    since: Option<(f64, u64, u64)>,
    /// The share of the T-states on the ticks (0 to 1) in each sample, the newest last.
    on_ticks: VecDeque<f32>,
}

impl StepShare {
    /// The share as it stands now, the counters of `mb` read.
    pub(super) fn follow(ui: &egui::Ui, mb: &Motherboard) -> Self {
        let id = egui::Id::unique("status-step-share");
        let mut share: Self = ui.data(|d| d.get_temp(id)).unwrap_or_default();
        let t_states = mb.t_state_counter().value() as u64;
        share.note(ui.input(|i| i.time), t_states, mb.quiet_quarters_run());
        ui.data_mut(|d| d.insert_temp(id, share.clone()));
        share
    }

    /// The counters at `now`: a sample more once [`SAMPLE_S`] have passed. A machine that did not
    /// run (a pause) adds none; counters that went back (another machine, a step back in the
    /// past) start another sample.
    fn note(&mut self, now: f64, t_states: u64, one_step: u64) {
        let Some((since, t_before, one_before)) = self.since else {
            self.since = Some((now, t_states, one_step));
            return;
        };
        let (Some(ran), Some(short)) = (t_states.checked_sub(t_before), one_step.checked_sub(one_before)) else {
            self.since = Some((now, t_states, one_step));
            return;
        };
        if now - since < SAMPLE_S {
            return;
        }
        self.since = Some((now, t_states, one_step));
        if ran == 0 {
            return;
        }
        if self.on_ticks.len() == SAMPLES {
            self.on_ticks.pop_front();
        }
        self.on_ticks.push_back(1.0 - (short as f32 / ran as f32).min(1.0));
    }

    /// The share by the short cuts over the last second, in percent (`None`: nothing ran yet).
    /// 100 only where no T-state at all was on the ticks, 0 only where they all were.
    pub(super) fn short_cuts_percent(&self) -> Option<u32> {
        const LAST: usize = (1.0 / SAMPLE_S) as usize;
        let taken = self.on_ticks.len().min(LAST);
        let sum: f32 = self.on_ticks.iter().rev().take(LAST).sum();
        (taken > 0).then(|| whole_percent(1.0 - sum / taken as f32))
    }

    /// The highest share on the ticks of the samples kept, in percent.
    pub(super) fn most_ticks_percent(&self) -> Option<u32> {
        self.on_ticks.iter().copied().reduce(f32::max).map(whole_percent)
    }

    /// The sparkline: the share on the ticks, the newest at the right, on a scale from none to
    /// all of them. The height is the square root of the share: the few percent a CPC's
    /// programs need are seen, and the scale never changes.
    pub(super) fn sparkline(&self, ui: &mut egui::Ui) -> egui::Response {
        let (rect, response) = ui.allocate_exact_size(SIZE, egui::Sense::click());
        if !ui.is_rect_visible(rect) {
            return response;
        }
        // (one mesh of whole pixels, without the smoothed edges a shape has: they would eat the
        // columns of a pixel)
        let pixels = ui.ctx().pixels_per_point();
        let rect = egui::emath::GuiRounding::round_to_pixels(rect, pixels);
        let visuals = ui.visuals();
        let mut mesh = egui::Mesh::default();
        mesh.add_colored_rect(rect, visuals.extreme_bg_color);
        for (column, share) in self.on_ticks.iter().rev().enumerate().filter(|(_, share)| **share > 0.0) {
            let right = rect.right() - column as f32;
            let height = egui::emath::GuiRounding::round_to_pixels(rect.height() * share.sqrt(), pixels);
            let top = rect.bottom() - height.max(1.0);
            let bar = egui::Rect::from_min_max(egui::pos2(right - 1.0, top), egui::pos2(right, rect.bottom()));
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

    #[test]
    fn the_share_is_the_difference_of_the_counters() {
        let mut share = StepShare::default();
        share.note(0.0, 1_000, 1_000);
        assert_eq!(share.short_cuts_percent(), None, "nothing ran yet");
        share.note(0.1, 2_000, 1_000);
        assert_eq!(share.short_cuts_percent(), None, "the sample is not over");
        share.note(0.25, 11_000, 10_000);
        assert_eq!(share.short_cuts_percent(), Some(90));
        // a pause adds nothing
        share.note(5.0, 11_000, 10_000);
        assert_eq!(share.on_ticks.len(), 1);
        // all on the ticks: the last second is of both
        share.note(5.25, 21_000, 10_000);
        assert_eq!(share.short_cuts_percent(), Some(45));
        assert_eq!(share.most_ticks_percent(), Some(100));
    }

    #[test]
    fn another_machine_starts_another_sample() {
        let mut share = StepShare::default();
        share.note(0.0, 1_000_000, 900_000);
        share.note(1.0, 100, 50);
        assert!(share.on_ticks.is_empty());
        share.note(1.25, 1_100, 1_050);
        assert_eq!(share.short_cuts_percent(), Some(100));
    }

    #[test]
    fn none_and_all_are_not_rounded_to() {
        assert_eq!([0.0, 0.001, 0.5, 0.999, 1.0].map(whole_percent), [0, 1, 50, 99, 100]);
    }

    #[test]
    fn the_oldest_samples_go() {
        let mut share = StepShare::default();
        for n in 0..=(SAMPLES as u64 + 10) {
            share.note(n as f64 * SAMPLE_S, n * 1_000, n * 500);
        }
        assert_eq!(share.on_ticks.len(), SAMPLES);
    }
}
