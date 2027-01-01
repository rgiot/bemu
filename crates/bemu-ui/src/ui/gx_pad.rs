//! The simulated joystick of a CPC+ or a GX4000: the pad sold with them, a cross and two red buttons,
//! and the console's pause button, a half moon which is the P key.

use bemu_input::joystick::JoystickState;
use egui::{pos2, vec2, Align2, Color32, CornerRadius, FontId, Painter, Pos2, Rect, Stroke, Vec2};

use super::arcade_stick::{shade, Controller, DARK};

pub(super) const PAD: Controller = Controller {
    size: vec2(360.0, 190.0),
    stick: pos2(63.0, 88.0),
    reach: 46.0,
    fires: [pos2(246.0, 122.0), pos2(306.0, 122.0)],
    button: 20.0,
    paint,
};

const RED: Color32 = Color32::from_rgb(196, 24, 62);
/// The plastic of the pad and of the console, and of the cross and the pause button.
const CONSOLE: Color32 = Color32::from_rgb(208, 208, 203);
const MOON: Color32 = Color32::from_rgb(140, 141, 143);

fn paint(painter: &Painter, rect: Rect, state: JoystickState, push: Vec2, hovered: Option<usize>) {
    let at = |x: f32, y: f32| rect.min + vec2(x, y);
    // the cable, out of the block in the middle
    painter.rect_filled(Rect::from_min_max(at(172.0, 0.0), at(188.0, 16.0)), 2.0, shade(CONSOLE, -0.18));
    for y in [3.0, 7.0, 11.0] {
        painter.hline(at(172.0, 0.0).x..=at(188.0, 0.0).x, at(0.0, y).y, Stroke::new(1.5_f32, shade(CONSOLE, -0.45)));
    }
    let top = Rect::from_min_max(at(2.0, 22.0), at(358.0, 178.0));
    let round = CornerRadius { nw: 14, ne: 14, sw: 30, se: 30 };
    painter.rect_filled(top.translate(vec2(0.0, 9.0)), round, shade(CONSOLE, -0.5));
    painter.rect_filled(top.translate(vec2(0.0, 4.0)), round, shade(CONSOLE, -0.22));
    painter.rect_filled(top, round, shade(CONSOLE, 0.55));
    painter.rect_filled(top.shrink(1.5), round, CONSOLE);
    // the block, higher than the rest
    let block = |grow: f32, down: f32| {
        [(116.0, 12.0), (244.0, 12.0), (244.0, 66.0), (224.0, 86.0), (136.0, 86.0), (116.0, 66.0)]
            .map(|(x, y): (f32, f32)| at(x + grow * (x - 180.0).signum(), y + grow * (y - 50.0).signum() + down))
            .to_vec()
    };
    painter.add(egui::Shape::convex_polygon(block(1.5, 3.0), shade(CONSOLE, -0.3), Stroke::NONE));
    painter.add(egui::Shape::convex_polygon(block(0.0, 0.0), shade(CONSOLE, 0.2), Stroke::new(1.0_f32, shade(CONSOLE, 0.6))));
    painter.line_segment([at(137.0, 76.0), at(223.0, 76.0)], Stroke::new(1.0_f32, shade(CONSOLE, -0.06)));
    // the badge
    let badge = Rect::from_min_max(at(132.0, 108.0), at(204.0, 144.0));
    painter.rect_filled(badge, 1.0, Color32::from_rgb(112, 117, 122));
    let slash = [(50.0, 0.0), (62.0, 0.0), (42.0, 36.0), (30.0, 36.0)].map(|(x, y)| badge.min + vec2(x, y));
    painter.add(egui::Shape::convex_polygon(slash.to_vec(), RED, Stroke::NONE));
    painter.text(badge.center() + vec2(0.0, 7.0), Align2::CENTER_CENTER, "AMSTRAD", FontId::proportional(15.0), Color32::WHITE);

    paint_cross(painter, rect.min + PAD.stick.to_vec2(), state, push);
    for (index, place) in PAD.fires.iter().enumerate() {
        paint_button(painter, rect.min + place.to_vec2(), index, state.fire[index], hovered == Some(index));
    }
}

/// The disc, which leans where it is pushed, and the cross raised on it.
fn paint_cross(painter: &Painter, middle: Pos2, state: JoystickState, push: Vec2) {
    painter.circle_filled(middle, PAD.reach + 1.0, shade(CONSOLE, 0.5));
    painter.circle_filled(middle, PAD.reach, shade(MOON, -0.5));
    let lean = if push == Vec2::ZERO { push } else { push.normalized() * 2.0 };
    let at = middle + lean;
    painter.circle_filled(at, PAD.reach - 3.0, shade(MOON, 0.35));
    painter.circle_filled(at + vec2(0.0, 1.0), PAD.reach - 4.0, shade(MOON, 0.08));
    let arms = |at: Pos2, size: f32, colour: Color32| {
        for arm in [vec2(25.0, 76.0), vec2(76.0, 25.0)] {
            painter.rect_filled(Rect::from_center_size(at, arm + Vec2::splat(size)), 4.0, colour);
        }
    };
    arms(at + vec2(0.0, 2.0), 1.0, shade(MOON, -0.35));
    arms(at, 1.0, shade(MOON, 0.6));
    arms(at + vec2(0.0, 0.5), -1.0, shade(MOON, 0.32));
    painter.circle_filled(at, 7.0, shade(MOON, 0.12));
    for (way, held) in [
        (vec2(0.0, -1.0), state.y < 0),
        (vec2(1.0, 0.0), state.x > 0),
        (vec2(0.0, 1.0), state.y > 0),
        (vec2(-1.0, 0.0), state.x < 0),
    ] {
        let tip = at + way * 33.0;
        let (side, back) = (way.rot90() * 6.5, way * 9.0);
        let tri = vec![tip, tip - back + side, tip - back - side];
        let (colour, edge) = if held { (RED, RED) } else { (shade(MOON, 0.45), shade(MOON, -0.25)) };
        painter.add(egui::Shape::convex_polygon(tri, colour, Stroke::new(1.0_f32, edge)));
    }
}

fn paint_button(painter: &Painter, middle: Pos2, index: usize, held: bool, hovered: bool) {
    let plastic = shade(RED, if held { 0.45 } else if hovered { 0.15 } else { 0.0 });
    painter.circle_filled(middle, PAD.button + 4.0, shade(CONSOLE, 0.5));
    painter.circle_filled(middle, PAD.button + 3.0, shade(CONSOLE, -0.45));
    painter.circle_filled(middle + vec2(0.0, 1.0), PAD.button, shade(RED, -0.6));
    let at = middle - vec2(0.0, if held { 0.0 } else { 3.0 });
    painter.circle_filled(at, PAD.button - 0.5, shade(plastic, 0.35));
    painter.circle_filled(at + vec2(0.0, 1.0), PAD.button - 1.5, plastic);
    painter.text(middle + vec2(0.0, PAD.button + 13.0), Align2::CENTER_CENTER, index + 1, FontId::proportional(15.0), DARK);
}

/// The size of the piece of the console with the pause button.
pub(super) const PAUSE: Vec2 = vec2(150.0, 86.0);

/// The pause button of the console, at `rect`.
pub(super) fn paint_pause(painter: &Painter, rect: Rect, held: bool, hovered: bool) {
    painter.rect_filled(rect, CornerRadius::same(10), shade(CONSOLE, -0.3));
    painter.rect_filled(rect.with_max_y(rect.max.y - 4.0), CornerRadius::same(10), CONSOLE);
    painter.hline(rect.x_range(), rect.min.y + 9.0, Stroke::new(1.5_f32, shade(CONSOLE, -0.4)));
    let flat = pos2(rect.center().x, rect.min.y + 16.0);
    let moon = |radius: f32, down: f32, colour: Color32| {
        let edge = (0..=32).map(|step| {
            let way = Vec2::angled(std::f32::consts::PI * step as f32 / 32.0);
            flat + vec2(0.0, down) + way * vec2(radius, radius * 0.98)
        });
        painter.add(egui::Shape::convex_polygon(edge.collect(), colour, Stroke::NONE));
    };
    let plastic = shade(MOON, if held { 0.45 } else if hovered { 0.15 } else { 0.0 });
    moon(56.0, -1.5, shade(DARK, 0.05));
    moon(53.0, 0.5, shade(plastic, 0.3));
    moon(52.0, 1.5, plastic);
    for x in [-7.0, 7.0] {
        let bar = Rect::from_center_size(flat + vec2(x, 22.0), vec2(7.0, 19.0));
        painter.rect_filled(bar, 1.0, shade(plastic, -0.45));
        painter.rect_filled(bar.translate(vec2(0.8, 0.8)).shrink(0.8), 1.0, shade(plastic, 0.12));
    }
}
