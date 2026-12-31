//! The Sound window: the waveform of each channel of the sound chip, its note, whether it is heard;
//! the cards' and the tape's; the volume.

use bemu_chips::psg::TRACE_HZ;
use bemu_chips::trace::TRACE_LENGTH;
use bemu_commands::commands::{self, Arg};

use super::widgets;
use super::window::{Cx, ViewWindow};

/// The time across a waveform, in ms.
const SPANS_MS: [f32; 4] = [2.0, 5.0, 10.0, 20.0];

/// What each part of the mix is, and the command that hears it or not.
const PARTS: [(&str, &str); 4] = [
    ("A", name!("audio-channel-a-toggle")),
    ("B", name!("audio-channel-b-toggle")),
    ("C", name!("audio-channel-c-toggle")),
    ("Cards and tape", name!("audio-extra-toggle")),
];

#[derive(serde::Serialize, serde::Deserialize)]
#[serde(default)]
pub(super) struct SoundWindow {
    span_ms: f32,
    /// The drawing starts where the level rises: a steady sound stays in place.
    steady: bool,
}

impl Default for SoundWindow {
    fn default() -> Self {
        Self { span_ms: SPANS_MS[2], steady: true }
    }
}

/// The part heard alone, if there is one.
fn solo(muted: [bool; 4]) -> Option<usize> {
    let mut heard = (0..4).filter(|part| !muted[*part]);
    heard.next().filter(|_| heard.next().is_none())
}

/// The commands that leave `part` alone heard, or all of them again when it already is.
fn solo_commands(muted: [bool; 4], part: usize) -> impl Iterator<Item = &'static str> {
    let all = solo(muted) == Some(part);
    (0..4).filter(move |other| muted[*other] != (!all && *other != part)).map(|other| PARTS[other].1)
}

/// Where the last `shown` levels to draw start: at the end, or before it where the level rises
/// through its middle.
fn start(levels: &[f32], shown: usize, steady: bool) -> usize {
    let last = levels.len().saturating_sub(shown);
    let (low, high) = levels.iter().fold((f32::MAX, f32::MIN), |(low, high), level| (low.min(*level), high.max(*level)));
    if !steady || high - low < 1e-3 {
        return last;
    }
    let middle = (low + high) / 2.0;
    (1..=last).rev().find(|at| levels[at - 1] < middle && levels[*at] >= middle).unwrap_or(last)
}

impl SoundWindow {
    /// The waveform of `levels`, between `range`.
    fn wave(&self, ui: &mut egui::Ui, levels: &[f32], range: (f32, f32), colour: egui::Color32, height: f32) {
        let size = egui::vec2(ui.available_width().max(120.0), height);
        let (rect, _) = ui.allocate_exact_size(size, egui::Sense::hover());
        let painter = ui.painter_at(rect);
        painter.rect_filled(rect, 2.0, ui.visuals().extreme_bg_color);
        if levels.is_empty() {
            return;
        }
        let shown = ((self.span_ms / 1000.0 * TRACE_HZ as f32) as usize).min(TRACE_LENGTH);
        let from = start(levels, shown, self.steady);
        let levels = &levels[from..(from + shown).min(levels.len())];
        let y = |level: f32| {
            let at = ((level - range.0) / (range.1 - range.0)).clamp(0.0, 1.0);
            egui::lerp((rect.bottom() - 3.0)..=(rect.top() + 3.0), at)
        };
        // a column of points holds many levels: its lowest and its highest
        let columns = rect.width() as usize;
        let mut points = Vec::with_capacity(columns * 2);
        for column in 0..columns {
            let (a, b) = (column * levels.len() / columns, (column + 1) * levels.len() / columns);
            let levels = &levels[a..b.max(a + 1).min(levels.len())];
            let (low, high) = levels.iter().fold((f32::MAX, f32::MIN), |(low, high), v| (low.min(*v), high.max(*v)));
            let x = rect.left() + column as f32;
            points.push(egui::pos2(x, y(low)));
            if high > low {
                points.push(egui::pos2(x, y(high)));
            }
        }
        painter.add(egui::Shape::line(points, egui::Stroke::new(1.2, colour)));
    }

    /// The three channels of a card's AY, together.
    #[cfg(feature = "ext-playcity")]
    fn card(&self, ui: &mut egui::Ui, name: &str, psg: &bemu_chips::psg::Psg) {
        ui.label(name);
        for (channel, colour) in super::psg::COLOURS.into_iter().enumerate() {
            let levels: Vec<f32> = psg.trace().channel(channel).collect();
            self.wave(ui, &levels, (0.0, 1.0), colour, 24.0);
        }
    }

    fn channels(&self, ui: &mut egui::Ui, cx: &mut Cx) {
        let psg = cx.target.motherboard().psg();
        let state = bemu_core::state::psg_of(psg, bemu_core::state::PSG_HZ);
        let muted = psg.muted();
        for (part, (name, id)) in PARTS.into_iter().enumerate() {
            let heard = !muted[part];
            ui.horizontal(|ui| {
                widgets::command_checkbox(ui, cx.target, cx.bus, id, name);
                let alone = solo(muted) == Some(part);
                if ui
                    .selectable_label(alone, "Solo")
                    .on_hover_text("This one alone; again for all of them")
                    .clicked()
                {
                    for id in solo_commands(muted, part) {
                        cx.bus.push_id(id);
                    }
                }
                if let Some(channel) = state.channels.get(part) {
                    let source = match (channel.tone, channel.noise) {
                        (true, true) => "tone, noise",
                        (true, false) => "tone",
                        (false, true) => "noise",
                        (false, false) => "level only",
                    };
                    let note = channel.note.as_deref().filter(|_| channel.tone).unwrap_or_default();
                    let volume = if channel.envelope { "envelope".to_owned() } else { format!("volume {}", channel.volume) };
                    ui.monospace(note);
                    ui.weak(format!("{source}, {volume}"));
                }
            });
            let mut colour = super::psg::COLOURS.get(part).copied().unwrap_or(ui.visuals().text_color());
            if !heard {
                colour = colour.gamma_multiply(0.35);
            }
            if part < 3 {
                let levels: Vec<f32> = psg.trace().channel(part).collect();
                self.wave(ui, &levels, (0.0, 1.0), colour, 44.0);
            } else {
                let levels: Vec<f32> =
                    psg.trace().channel(3).zip(psg.trace().channel(4)).map(|(left, right)| (left + right) / 2.0).collect();
                self.wave(ui, &levels, (-1.0, 1.0), colour, 44.0);
            }
        }
    }
}

impl ViewWindow for SoundWindow {
    fn ui(&mut self, ui: &mut egui::Ui, cx: &mut Cx) {
        ui.horizontal_wrapped(|ui| {
            widgets::command_checkbox(ui, cx.target, cx.bus, name!("audio-mute-toggle"), "Mute");
            if let Some(settings) = cx.target.settings() {
                let mut volume = settings.volume;
                let slider = egui::Slider::new(&mut volume, 0..=100).suffix(" %");
                let hover = commands::spec(name!("audio-volume-set")).map_or("", |spec| spec.aim);
                if ui.add(slider).on_hover_text(hover).changed() {
                    cx.bus.push_with(id!("audio-volume-set"), Some(Arg::Number(volume.into())));
                }
            }
            widgets::command_radio(ui, cx.target, cx.bus, name!("audio-stereo"), "Stereo");
            widgets::command_radio(ui, cx.target, cx.bus, name!("audio-mono"), "Mono");
        });
        ui.horizontal_wrapped(|ui| {
            ui.label("Across:");
            for span in SPANS_MS {
                ui.selectable_value(&mut self.span_ms, span, format!("{span} ms"));
            }
            ui.checkbox(&mut self.steady, "Steady").on_hover_text("Start where the level rises, so that a note stays in place");
        });
        widgets::rule(ui);
        egui::ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| {
            self.channels(ui, cx);
            #[cfg(feature = "ext-playcity")]
            if let Some(card) =
                cx.target.motherboard().expansion_port().and_then(|port| port.device::<bemu_core::sound_cards::PlayCity>())
            {
                let [right, left] = card.ays();
                self.card(ui, "PlayCity, left", left);
                self.card(ui, "PlayCity, right", right);
            }
        });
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
    fn a_part_alone_then_all_of_them() {
        let after = |mut muted: [bool; 4], part| {
            for id in solo_commands(muted, part) {
                let at = PARTS.iter().position(|(_, command)| *command == id).unwrap();
                muted[at] ^= true;
            }
            muted
        };
        assert_eq!(after([false; 4], 1), [true, false, true, true]);
        assert_eq!(after([true, false, true, true], 1), [false; 4]);
        assert_eq!(after([true, false, true, true], 0), [false, true, true, true]);
        assert_eq!(solo([false; 4]), None);
    }

    #[test]
    fn a_steady_wave_starts_where_it_rises() {
        let square: Vec<f32> = (0..100).map(|at| f32::from(u8::from(at % 10 >= 5))).collect();
        assert_eq!(start(&square, 20, true), 75);
        assert_eq!(start(&square, 20, false), 80);
        assert_eq!(start(&[0.5; 100], 20, true), 80);
        assert_eq!(start(&square, 200, true), 0);
    }
}
