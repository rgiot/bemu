//! The Tape window: the cassette deck (its keys, the tape wound by dragging its bar), the
//! recording, and on a 464 the tape heard on the speaker.

use super::*;
use bemu_core::motherboard::CpcModel;
use egui::{pos2, vec2, Pos2, Rect, Sense, Shape, Stroke};

/// The symbol on a key of the deck.
#[derive(Clone, Copy)]
enum Key {
    Rewind,
    Play,
    Stop,
    Eject,
    Record,
}

/// The cassette deck and the recorder.
pub fn tape(ui: &mut egui::Ui, mb: &Motherboard, bus: &mut CommandBus) {
    let motor = mb.ppi().get_data_c_from_pins() & 0x10 != 0;
    let deck = mb.tape_deck();
    match deck {
        Some(deck) => {
            let duration = deck.tape().duration_seconds();
            if let Some(seconds) = position_bar(ui, deck.position_seconds(), duration) {
                seek(bus, seconds);
            }
        }
        None => {
            if crate::ui::widgets::missing(ui, "No tape in the deck", Some("Insert a tape…")) {
                bus.push_id(id!("tape-insert"));
            }
        }
    }
    let playing = deck.is_some_and(|deck| deck.playing());
    let recording = mb.tape_recorder().is_some();
    ui.horizontal(|ui| {
        let has_tape = deck.is_some();
        for (key, id, enabled, down, hover) in [
            (Key::Rewind, name!("tape-rewind"), has_tape, false, "Rewind to the start"),
            (Key::Play, name!("tape-play"), has_tape && !playing, playing, "PLAY"),
            (Key::Stop, name!("tape-stop"), has_tape, false, "STOP: PLAY pops up"),
            (Key::Eject, name!("tape-eject"), has_tape, false, "Eject the tape"),
            (
                Key::Record,
                if recording { name!("tape-record-stop") } else { name!("tape-record") },
                true,
                recording,
                if recording {
                    "Stop recording and save the CDT…"
                } else {
                    "Record what the CPC saves in a new CDT"
                },
            ),
        ] {
            let hover = crate::ui::widgets::with_chord(ui.ctx(), id, hover);
            if deck_key(ui, key, enabled, down).on_hover_text(hover).clicked() {
                bus.push_id(id);
            }
        }
    });
    // what the deck does: PLAY down and the CPC's motor relay closed, the tape runs
    let (play_down, record) = (theme::active(ui.visuals()), theme::record(ui.visuals()));
    let (text, colour) = match deck {
        None => (format!("motor {}", crate::ui::widgets::fmt::on_off(motor)), None),
        Some(deck) if deck.at_end() => ("at the end of the tape".to_owned(), None),
        Some(deck) if deck.running() => ("PLAY down · motor on: the tape runs".to_owned(), Some(play_down)),
        Some(_) if playing && motor => ("PLAY down · motor on: getting up to speed".to_owned(), Some(play_down)),
        Some(_) if playing => ("PLAY down · motor off: waiting for the CPC".to_owned(), Some(play_down)),
        Some(_) => (format!("PLAY up · motor {}", crate::ui::widgets::fmt::on_off(motor)), None),
    };
    ui.horizontal(|ui| {
        match colour {
            Some(colour) => ui.colored_label(colour, text),
            None => ui.label(text),
        };
        if let Some(deck) = deck {
            ui.weak(format!("head {}", u8::from(deck.level())));
        }
    });
    if let Some(recorder) = mb.tape_recorder() {
        ui.colored_label(record, format!("Recording: {:.1} s of tape", recorder.seconds()));
    }
    crate::ui::widgets::rule(ui);
    if let Some(deck) = deck.filter(|deck| !deck.tape().blocks().is_empty()) {
        blocks(ui, deck, bus);
        crate::ui::widgets::rule(ui);
    }
    match mb.model() {
        model if model.has_tape_on_speaker() => {
            let mut on = mb.tape_speaker();
            if ui
                .checkbox(&mut on, "Tape heard on the speaker")
                .on_hover_text(
                    "The deck of the 464 (and 464 Plus) is wired to the speaker through its preamplifier: the tape is \
                     heard under the music while it runs. The real machine has no such switch.",
                )
                .changed()
            {
                bus.push_id(id!("tape-speaker-toggle"));
            }
        }
        CpcModel::Cpc664 | CpcModel::Cpc6128 => {
            ui.weak("The deck is external (|TAPE): it is not heard on the speaker.");
        }
        _ => {}
    }
}

fn seek(bus: &mut CommandBus, seconds: f64) {
    bus.push_with(id!("tape-seek"), Some(Arg::Text(format!("{seconds:.3}"))));
}

/// The blocks of the tape, the one under the head lit; a click on one winds the tape to its start.
fn blocks(ui: &mut egui::Ui, deck: &bemu_media::tape::TapeDeck, bus: &mut CommandBus) {
    use crate::ui::widgets;
    let blocks = deck.tape().blocks();
    let current = deck.block();
    ui.weak(widgets::fmt::plural(blocks.len(), "block"));
    let id = ui.scope_id().with("tape-block");
    let shown: Option<usize> = ui.data(|data| data.get_temp(id)).flatten();
    egui::ScrollArea::vertical().max_height(220.0).show(ui, |ui| {
        widgets::table("tape-blocks").num_columns(3).show(ui, |ui| {
            for (index, block) in blocks.iter().enumerate() {
                let here = current == Some(index);
                ui.monospace((index + 1).to_string());
                ui.monospace(clock(block.start_seconds));
                let row = ui.selectable_label(here, &block.label).on_hover_text("Wind the tape to this block");
                if row.clicked() {
                    seek(bus, block.start_seconds);
                }
                if here && shown != current {
                    row.scroll_to_me(None);
                }
                ui.end_row();
            }
        });
    });
    ui.data_mut(|data| data.insert_temp(id, current));
}

/// A key of the deck, its symbol drawn (the fonts may not have them); `down`, it stays pressed
/// (lit) as a latching key does.
fn deck_key(ui: &mut egui::Ui, key: Key, enabled: bool, down: bool) -> egui::Response {
    let (play_down, record) = (theme::active(ui.visuals()), theme::record(ui.visuals()));
    let size = vec2(44.0, 30.0);
    let mut button = egui::Button::new("").min_size(size).selected(down);
    if down {
        let lit = match key {
            Key::Record => record,
            _ => play_down,
        };
        button = button.fill(lit.gamma_multiply(0.35)).stroke(Stroke::new(2.0, lit));
    }
    // a latched key does nothing more when pressed again, but it is not greyed: it shows it is down
    let response = ui.add_enabled(enabled || down, button);
    let colour = match (key, down) {
        (Key::Record, _) if enabled => record,
        (_, true) => play_down,
        _ => ui.style().interact(&response).fg_stroke.color,
    };
    let colour = if enabled || down { colour } else { colour.gamma_multiply(0.4) };
    let c = response.rect.center();
    let s = 7.0; // half the symbol's height
    let triangle = |tip: Pos2, left: bool| {
        let back = if left { tip.x + 1.6 * s } else { tip.x - 1.6 * s };
        Shape::convex_polygon(
            vec![tip, pos2(back, tip.y - s), pos2(back, tip.y + s)],
            colour,
            Stroke::NONE,
        )
    };
    let painter = ui.painter();
    match key {
        Key::Rewind => {
            painter.add(triangle(pos2(c.x - 1.6 * s, c.y), true));
            painter.add(triangle(pos2(c.x, c.y), true));
        }
        Key::Play => {
            painter.add(triangle(pos2(c.x + 0.9 * s, c.y), false));
        }
        Key::Stop => {
            painter.rect_filled(Rect::from_center_size(c, vec2(1.7 * s, 1.7 * s)), 1.0, colour);
        }
        Key::Eject => {
            painter.add(Shape::convex_polygon(
                vec![pos2(c.x, c.y - s), pos2(c.x + s, c.y + 0.1 * s), pos2(c.x - s, c.y + 0.1 * s)],
                colour,
                Stroke::NONE,
            ));
            painter.rect_filled(
                Rect::from_min_max(pos2(c.x - s, c.y + 0.45 * s), pos2(c.x + s, c.y + s)),
                0.0,
                colour,
            );
        }
        Key::Record => {
            painter.circle_filled(c, 0.85 * s, colour);
        }
    }
    response
}

/// The tape's bar: where the head is, out of the tape's length. Clicked or dragged, it winds the
/// tape there: the position it gives on release (while dragging, the bar follows the pointer).
fn position_bar(ui: &mut egui::Ui, position: f64, duration: f64) -> Option<f64> {
    let width = ui.available_width().clamp(200.0, 480.0);
    let (rect, response) = ui.allocate_exact_size(vec2(width, 22.0), Sense::click_and_drag());
    let id = response.id;
    let at_pointer = |response: &egui::Response| {
        response.interact_pointer_pos().map(|pointer| {
            f64::from(((pointer.x - rect.left()) / rect.width()).clamp(0.0, 1.0)) * duration
        })
    };
    let mut wound = None;
    if response.dragged() || response.is_pointer_button_down_on() {
        if let Some(seconds) = at_pointer(&response) {
            ui.data_mut(|data| data.insert_temp(id, seconds));
        }
    }
    let dragging: Option<f64> = ui.data(|data| data.get_temp(id));
    if response.drag_stopped() || response.clicked() {
        wound = at_pointer(&response).or(dragging);
        ui.data_mut(|data| data.remove::<f64>(id));
    }
    let shown = wound.or(dragging).unwrap_or(position);
    let fraction = (shown / duration.max(1e-6)).clamp(0.0, 1.0) as f32;
    let visuals = ui.style().interact(&response);
    let painter = ui.painter();
    painter.rect_filled(rect, 4.0, ui.visuals().extreme_bg_color);
    let filled = Rect::from_min_max(rect.min, pos2(rect.left() + rect.width() * fraction, rect.bottom()));
    painter.rect_filled(filled, 4.0, ui.visuals().selection.bg_fill);
    painter.rect_stroke(rect, 4.0, visuals.bg_stroke, egui::StrokeKind::Inside);
    let x = rect.left() + rect.width() * fraction;
    painter.line_segment(
        [pos2(x, rect.top()), pos2(x, rect.bottom())],
        Stroke::new(2.0, visuals.fg_stroke.color),
    );
    painter.text(
        rect.center(),
        egui::Align2::CENTER_CENTER,
        format!("{} / {}", clock(shown), clock(duration)),
        egui::TextStyle::Body.resolve(ui.style()),
        ui.visuals().strong_text_color(),
    );
    response
        .on_hover_cursor(egui::CursorIcon::PointingHand)
        .on_hover_text("Click or drag to wind the tape there");
    wound
}

/// `seconds` as m:ss.t.
fn clock(seconds: f64) -> String {
    let tenths = (seconds.max(0.0) * 10.0).round() as u64;
    format!("{}:{:02}.{}", tenths / 600, tenths / 10 % 60, tenths % 10)
}
