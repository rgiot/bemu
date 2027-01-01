//! The simulated joystick drawn as an arcade stick: a ball on a steel shaft for the left hand, the
//! two fire buttons for the right one, on a case with the CPC's three colours.

use bemu_input::joystick::JoystickState;
use egui::{pos2, vec2, Align2, Color32, CornerRadius, FontId, Painter, Pos2, Rect, Stroke, StrokeKind, Vec2};

/// A joystick drawn: how big, where its parts are, and how. The mouse works it by them.
pub(super) struct Controller {
    pub size: Vec2,
    /// The middle of the stick, and how far from it the mouse takes it.
    pub stick: Pos2,
    pub reach: f32,
    /// The middle of the buttons of fire 1 and 2, and their radius.
    pub fires: [Pos2; 2],
    pub button: f32,
    /// Drawn at a place, its stick pushed by a vector (as far as the mouse is); which of its buttons
    /// the mouse is on.
    pub paint: fn(&Painter, Rect, JoystickState, Vec2, Option<usize>),
}

pub(super) const ARCADE_STICK: Controller = Controller {
    size: vec2(360.0, 214.0),
    stick: pos2(92.0, 104.0),
    reach: PLATE,
    fires: [pos2(222.0, 122.0), pos2(296.0, 90.0)],
    button: BUTTON,
    paint,
};

/// How far from its middle a stick points nowhere.
pub(super) const DEAD_ZONE: f32 = 14.0;
const PLATE: f32 = 58.0;
const BUTTON: f32 = 29.0;
/// How far the ball goes.
const TRAVEL: f32 = 25.0;
const BALL: f32 = 25.0;

const RED: Color32 = Color32::from_rgb(216, 50, 40);
const GREEN: Color32 = Color32::from_rgb(53, 176, 92);
const BLUE: Color32 = Color32::from_rgb(58, 104, 214);
const CASE: Color32 = Color32::from_rgb(44, 43, 52);
pub(super) const DARK: Color32 = Color32::from_rgb(20, 20, 24);
const STEEL: Color32 = Color32::from_rgb(176, 178, 186);
/// A direction held.
const ACCENT: Color32 = Color32::from_rgb(255, 202, 79);

/// The arcade stick at `rect`, its ball pushed by `push` (as far as the mouse is), `hovered` a
/// button the mouse is on.
fn paint(painter: &Painter, rect: Rect, state: JoystickState, push: Vec2, hovered: Option<usize>) {
    // the case: its front edge, then its top with a bevel
    let top = Rect::from_min_max(rect.min + vec2(2.0, 2.0), rect.max - vec2(2.0, 14.0));
    let round = CornerRadius::same(16);
    painter.rect_filled(top.translate(vec2(0.0, 11.0)), round, shade(CASE, -0.6));
    painter.rect_filled(top, round, shade(CASE, 0.2));
    painter.rect_filled(top.shrink(1.5), round, CASE);
    painter.rect_stroke(top.shrink(7.0), CornerRadius::same(11), Stroke::new(1.0_f32, shade(CASE, -0.3)), StrokeKind::Inside);
    // the three colours, across the case
    for (index, colour) in [RED, GREEN, BLUE].into_iter().enumerate() {
        let y = top.max.y - 28.0 + 5.0 * index as f32;
        painter.hline(top.min.x + 8.0..=top.max.x - 8.0, y, Stroke::new(3.5_f32, shade(colour, -0.12)));
    }
    for corner in [top.left_top(), top.right_top(), top.left_bottom(), top.right_bottom()] {
        let screw = corner + (top.center() - corner) * vec2(0.085, 0.16);
        if screw.y < top.center().y {
            painter.circle_filled(screw, 4.0, shade(STEEL, -0.45));
            painter.line_segment([screw - vec2(2.2, 2.2), screw + vec2(2.2, 2.2)], Stroke::new(1.2_f32, DARK));
        }
    }
    for (index, at) in ARCADE_STICK.fires.iter().enumerate() {
        paint_button(painter, rect.min + at.to_vec2(), index, state.fire[index], hovered == Some(index));
    }
    // (last: the ball leans over what is beside it)
    paint_stick(painter, rect.min + ARCADE_STICK.stick.to_vec2(), state, push);
}

fn paint_stick(painter: &Painter, middle: Pos2, state: JoystickState, push: Vec2) {
    painter.circle_filled(middle + vec2(0.0, 1.5), PLATE + 1.0, shade(CASE, -0.45));
    painter.circle_filled(middle, PLATE, shade(CASE, 0.1));
    painter.circle_filled(middle, PLATE - 1.5, shade(CASE, -0.22));
    for (way, held) in [
        (vec2(0.0, -1.0), state.y < 0),
        (vec2(1.0, 0.0), state.x > 0),
        (vec2(0.0, 1.0), state.y > 0),
        (vec2(-1.0, 0.0), state.x < 0),
    ] {
        let tip = middle + way * (PLATE - 5.0);
        let (side, back) = (way.rot90() * 5.5, way * 6.0);
        let colour = if held { ACCENT } else { shade(CASE, 0.35) };
        painter.add(egui::Shape::convex_polygon(vec![tip, tip - back + side, tip - back - side], colour, Stroke::NONE));
    }
    let push = if push.length() > TRAVEL { push.normalized() * TRAVEL } else { push };
    // the dust washer slides with the shaft over its hole
    painter.circle_filled(middle, 25.0, shade(DARK, -0.5));
    let washer = middle + push * 0.25;
    painter.circle_filled(washer, 23.0, shade(DARK, 0.2));
    painter.circle_filled(washer + vec2(0.0, 0.8), 22.0, shade(DARK, 0.06));
    let ball = middle + push;
    painter.circle_filled(middle + push * 0.8 + vec2(7.0, 12.0), BALL, Color32::from_black_alpha(90));
    painter.line_segment([washer, ball], Stroke::new(11.0_f32, shade(STEEL, -0.4)));
    painter.line_segment([washer, ball], Stroke::new(6.0_f32, STEEL));
    // the ball, lit from the upper left
    let steps = 26;
    for step in 0..=steps {
        let share = step as f32 / steps as f32;
        let colour = match share {
            dark if dark < 0.45 => shade(RED, -0.55).lerp_to_gamma(RED, dark / 0.45),
            light => RED.lerp_to_gamma(shade(RED, 0.35), (light - 0.45) / 0.55),
        };
        painter.circle_filled(ball - vec2(0.3, 0.38) * BALL * share, BALL * (1.0 - share * 0.93), colour);
    }
    painter.circle_filled(ball - vec2(0.33, 0.42) * BALL, 4.0, Color32::from_white_alpha(130));
    painter.circle_filled(ball - vec2(0.34, 0.43) * BALL, 2.0, Color32::from_white_alpha(200));
}

/// An arcade button: a ring, and a plunger hollow in the middle that goes into it.
fn paint_button(painter: &Painter, middle: Pos2, index: usize, held: bool, hovered: bool) {
    let colour = [RED, GREEN][index];
    painter.circle_filled(middle + vec2(0.0, 3.0), BUTTON, Color32::from_black_alpha(110));
    painter.circle_filled(middle, BUTTON, shade(colour, 0.15));
    painter.circle_filled(middle + vec2(0.0, 1.0), BUTTON - 1.0, shade(colour, -0.25));
    painter.circle_filled(middle, BUTTON - 4.5, shade(colour, -0.75));
    let plunger = if held { shade(colour, 0.35) } else { shade(colour, if hovered { 0.16 } else { 0.0 }) };
    let at = middle - vec2(0.0, if held { 0.0 } else { 3.0 });
    let radius = BUTTON - 6.0;
    if !held {
        painter.circle_filled(middle + vec2(0.0, 0.5), radius, shade(colour, -0.5));
    }
    painter.circle_filled(at, radius, shade(plunger, 0.35));
    let steps = 12;
    for step in 0..steps {
        let share = step as f32 / steps as f32;
        let tint = shade(plunger, -0.2).lerp_to_gamma(shade(plunger, 0.08), share);
        painter.circle_filled(at + vec2(0.0, 0.6 + radius * share * 0.25), (radius - 1.0) * (1.0 - share * 0.28), tint);
    }
    painter.text(at, Align2::CENTER_CENTER, index + 1, FontId::proportional(18.0), if held { DARK } else { Color32::from_gray(245) });
}

/// `colour` nearer to white, or to black when `by` is negative.
pub(super) fn shade(colour: Color32, by: f32) -> Color32 {
    colour.lerp_to_gamma(if by < 0.0 { Color32::BLACK } else { Color32::WHITE }, by.abs())
}
