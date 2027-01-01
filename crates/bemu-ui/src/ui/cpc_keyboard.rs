//! The keyboard of each CPC as it is on the machine, for the virtual keyboard: where its keys are,
//! their shapes and colours (taken from photographs), what is printed on them. The Android app
//! has the same ones, arranged for a phone (`KeyboardBoard.kt`).

use bemu_base::model::CpcModel;
use bemu_input::keyboard::{CpcKey, KeyboardLayout};
use egui::{pos2, vec2, Color32, CornerRadius, FontId, Painter, Pos2, Rect, Stroke, Vec2};

/// The shape of a key.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Shape {
    Plain,
    /// RETURN, two rows high: its lower half starts a quarter of a key further right.
    Big,
    /// A cursor key of the 664, a side of the square around COPY: which way it is from there.
    Side(f32, f32),
}

/// A key where it is, in key units.
#[derive(Clone, Copy, Debug)]
pub(super) struct PlacedKey {
    pub key: CpcKey,
    label: &'static str,
    at: Rect,
    shape: Shape,
}

/// How far into the big key the key beside its lower half goes.
const STEP: f32 = 0.25;

impl PlacedKey {
    fn holds(&self, point: Pos2) -> bool {
        self.at.contains(point)
            && match self.shape {
                Shape::Plain => true,
                Shape::Big => point.y < self.at.center().y || point.x >= self.at.left() + STEP,
                Shape::Side(dx, dy) => {
                    let from = point - self.hub();
                    let (along, across) = (from.x * dx + from.y * dy, from.x * dy + from.y * dx);
                    along > 0.0 && across.abs() < along
                }
            }
    }

    /// The middle of the square a [`Shape::Side`] is a side of.
    fn hub(&self) -> Pos2 {
        match self.shape {
            Shape::Side(dx, dy) => self.at.center() - vec2(dx, dy),
            _ => self.at.center(),
        }
    }
}

/// A machine's keyboard, `size` key units wide and high.
pub(super) struct Board {
    pub keys: Vec<PlacedKey>,
    pub size: Vec2,
    look: Look,
    /// The name plate above the letters, where the machine has room for it.
    plate: Option<(Rect, &'static str)>,
}

/// A keycap: its plastic, and what is printed on it.
#[derive(Clone, Copy)]
struct Cap {
    plastic: Color32,
    ink: Color32,
}

/// A machine's colours.
struct Look {
    case: Color32,
    letters: Cap,
    /// The caps of the other keys.
    others: fn(CpcKey) -> Option<Cap>,
    /// The numeric pad has digits alone, not the names of the function keys.
    digits: bool,
}

const fn cap(plastic: u32, ink: u32) -> Cap {
    Cap { plastic: rgb(plastic), ink: rgb(ink) }
}

const fn rgb(hex: u32) -> Color32 {
    Color32::from_rgb((hex >> 16) as u8, (hex >> 8) as u8, hex as u8)
}

const INK: u32 = 0x25252b;
const PRINT: u32 = 0xedede6;

impl Look {
    fn of(model: CpcModel) -> Self {
        use CpcKey::*;
        match model {
            // dark keys, the others green, red and blue
            CpcModel::Cpc464 => Self {
                case: rgb(0x26252d),
                letters: cap(0x34333a, PRINT),
                others: |key| match key {
                    Tab | CapsLock | Shift | Control | Del | Copy => Some(cap(0x2f9e58, PRINT)),
                    Esc => Some(cap(0xc3271b, PRINT)),
                    Return | KeypadEnter => Some(cap(0x2f47ae, PRINT)),
                    _ => None,
                },
                digits: true,
            },
            // cream keys, the others sky blue
            CpcModel::Cpc664 => Self {
                case: rgb(0x38393b),
                letters: cap(0xdcd9cf, INK),
                others: |key| match key {
                    Tab | CapsLock | Shift | Control | Del | Esc | Return | KeypadEnter | CursorUp | CursorDown
                    | CursorLeft | CursorRight => Some(cap(0x9ccbea, INK)),
                    _ => None,
                },
                digits: false,
            },
            // every key the same light grey
            CpcModel::Cpc6128 => {
                Self { case: rgb(0x201f25), letters: cap(0xc4c3bb, INK), others: |_| None, digits: false }
            }
            // a light case, the keys that type nothing a darker grey
            _ => Self {
                case: rgb(0xb9b9b7),
                letters: cap(0xd9d7c8, INK),
                others: |key| match key {
                    Tab | CapsLock | Shift | Control | Clr | Del | Copy | Esc | Return | KeypadEnter | CursorUp
                    | CursorDown | CursorLeft | CursorRight => Some(cap(0x96959b, INK)),
                    _ => None,
                },
                digits: false,
            },
        }
    }
}

impl Board {
    /// The keyboard of `model` (a GX4000, which has none, gets its sisters').
    pub fn of(model: CpcModel) -> Self {
        use CpcKey::*;
        let mut keys = Vec::new();
        let mut row = |x: f32, y: f32, row: &[(&'static str, CpcKey, f32)]| {
            let mut x = x;
            for &(label, key, width) in row {
                let at = Rect::from_min_size(pos2(x, y), vec2(width, 1.0));
                keys.push(PlacedKey { key, label, at, shape: Shape::Plain });
                x += width;
            }
        };
        let old = matches!(model, CpcModel::Cpc464 | CpcModel::Cpc664);
        // the cursor keys of the 464 and the 664 are beside their name plate, above the pad
        let top = if old { 2.3 } else { 0.0 };
        let (enter, del, shift) = if old { ("ENTER", 1.25, 2.0) } else { ("RETURN", 1.0, 1.75) };
        row(0.0, top, &[
            ("ESC", Esc, 1.0), ("1", Digit1, 1.0), ("2", Digit2, 1.0), ("3", Digit3, 1.0), ("4", Digit4, 1.0),
            ("5", Digit5, 1.0), ("6", Digit6, 1.0), ("7", Digit7, 1.0), ("8", Digit8, 1.0), ("9", Digit9, 1.0),
            ("0", Digit0, 1.0), ("-", Minus, 1.0), ("^", Caret, 1.0), ("CLR", Clr, 1.0), ("DEL", Del, del),
        ]);
        row(0.0, top + 1.0, &[
            ("TAB", Tab, 1.5), ("Q", Q, 1.0), ("W", W, 1.0), ("E", E, 1.0), ("R", R, 1.0), ("T", T, 1.0),
            ("Y", Y, 1.0), ("U", U, 1.0), ("I", I, 1.0), ("O", O, 1.0), ("P", P, 1.0), ("@", At, 1.0),
            ("[", OpenBracket, 1.0),
        ]);
        row(0.0, top + 2.0, &[
            ("CAPS\nLOCK", CapsLock, 1.75), ("A", A, 1.0), ("S", S, 1.0), ("D", D, 1.0), ("F", F, 1.0),
            ("G", G, 1.0), ("H", H, 1.0), ("J", J, 1.0), ("K", K, 1.0), ("L", L, 1.0), (":", Colon, 1.0),
            (";", Semicolon, 1.0), ("]", CloseBracket, 1.0),
        ]);
        row(0.0, top + 3.0, &[
            ("SHIFT", Shift, 2.25), ("Z", Z, 1.0), ("X", X, 1.0), ("C", C, 1.0), ("V", V, 1.0), ("B", B, 1.0),
            ("N", N, 1.0), ("M", M, 1.0), (",", Comma, 1.0), (".", Dot, 1.0), ("/", Slash, 1.0),
            ("\\", Backslash, 1.0), ("SHIFT", Shift, shift),
        ]);
        let pad = if old { 16.0 } else { 15.2 };
        let pad_top = if old { top + 1.0 } else { 0.0 };
        row(pad, pad_top, &[("f7", Keypad7, 1.0), ("f8", Keypad8, 1.0), ("f9", Keypad9, 1.0)]);
        row(pad, pad_top + 1.0, &[("f4", Keypad4, 1.0), ("f5", Keypad5, 1.0), ("f6", Keypad6, 1.0)]);
        row(pad, pad_top + 2.0, &[("f1", Keypad1, 1.0), ("f2", Keypad2, 1.0), ("f3", Keypad3, 1.0)]);
        if old {
            row(3.25, top + 4.0, &[("", Space, 9.0), ("CTRL", Control, 1.0)]);
            row(pad, pad_top + 3.0, &[("f0", Keypad0, 1.0), (".", KeypadDot, 1.0), ("ENTER", KeypadEnter, 1.0)]);
            row(pad + 1.0, 1.0, &[("COPY", Copy, 1.0)]);
        } else {
            row(0.0, 4.0, &[("CONTROL", Control, 2.25), ("COPY", Copy, 1.75), ("", Space, 8.0), ("ENTER", KeypadEnter, 3.0)]);
            row(pad, 3.0, &[("f0", Keypad0, 1.0), ("↑", CursorUp, 1.0), (".", KeypadDot, 1.0)]);
            row(pad, 4.0, &[("←", CursorLeft, 1.0), ("↓", CursorDown, 1.0), ("→", CursorRight, 1.0)]);
        }
        if old {
            let hub = pos2(pad + 1.5, 1.5);
            for (label, key, x, y) in
                [("↑", CursorUp, 0.0, -1.0), ("↓", CursorDown, 0.0, 1.0), ("←", CursorLeft, -1.0, 0.0), ("→", CursorRight, 1.0, 0.0)]
            {
                let side = model == CpcModel::Cpc664;
                // (a side of the square is three keys long)
                let size = if side { vec2(1.0 + 2.0 * f32::abs(y), 1.0 + 2.0 * f32::abs(x)) } else { Vec2::splat(1.0) };
                keys.push(PlacedKey {
                    key,
                    label,
                    at: Rect::from_center_size(hub + vec2(x, y), size),
                    shape: if side { Shape::Side(x, y) } else { Shape::Plain },
                });
            }
        }
        keys.push(PlacedKey {
            key: Return,
            label: enter,
            at: Rect::from_min_size(pos2(13.5, top + 1.0), vec2(del + 0.5, 2.0)),
            shape: Shape::Big,
        });
        Self {
            keys,
            size: vec2(pad + 3.0, top + 5.0),
            look: Look::of(model),
            plate: old.then(|| {
                let name = if model == CpcModel::Cpc464 { "CPC 464" } else { "CPC 664" };
                (Rect::from_min_size(pos2(0.0, 0.5), vec2(15.25, 1.2)), name)
            }),
        }
    }

    pub fn case(&self) -> Color32 {
        self.look.case
    }

    /// The key at `point`, in key units.
    pub fn at(&self, point: Pos2) -> Option<&PlacedKey> {
        self.keys.iter().find(|placed| placed.holds(point))
    }

    /// The keyboard drawn from `origin`, a key `unit` points wide. `lit`: the keys down.
    pub fn paint(&self, painter: &Painter, origin: Pos2, unit: f32, layout: KeyboardLayout, lit: impl Fn(CpcKey) -> bool, hovered: Option<Pos2>) {
        if let Some((at, name)) = self.plate {
            self.paint_plate(painter, scaled(at, origin, unit), name);
        }
        for placed in &self.keys {
            let cap = (self.look.others)(placed.key).unwrap_or(self.look.letters);
            let down = lit(placed.key);
            let plastic = if down {
                cap.plastic.lerp_to_gamma(LIT, 0.75)
            } else if hovered.is_some_and(|point| placed.holds(point)) {
                cap.plastic.lerp_to_gamma(Color32::WHITE, 0.16)
            } else {
                cap.plastic
            };
            let sunk = if down { unit * 0.04 } else { 0.0 };
            paint_cap(painter, placed, origin, unit, plastic, sunk);
            let ink = if down { Color32::BLACK } else { cap.ink };
            self.paint_legend(painter, placed, origin + vec2(0.0, sunk), unit, ink, layout);
        }
    }

    fn paint_plate(&self, painter: &Painter, at: Rect, name: &str) {
        painter.rect(
            at,
            2.0,
            self.look.case.lerp_to_gamma(Color32::WHITE, 0.07),
            Stroke::new(1.0_f32, self.look.case.lerp_to_gamma(Color32::WHITE, 0.2)),
            egui::StrokeKind::Inside,
        );
        let (middle, high) = (at.center().y, at.height());
        let print = rgb(PRINT);
        let text = |x, align, text: &str, size| painter.text(pos2(x, middle), align, text, FontId::proportional(high * size), print);
        text(at.left() + high * 0.4, egui::Align2::LEFT_CENTER, "64K COLOUR PERSONAL COMPUTER", 0.24);
        // the three colours
        let chip = vec2(high * 0.3, high * 0.24);
        let left = at.right() - high * 0.4 - 3.0 * chip.x;
        for (index, colour) in [0xd23b2e, 0x35a853, 0x3455c4].into_iter().enumerate() {
            let corner = pos2(left + index as f32 * chip.x, middle - chip.y / 2.0);
            painter.rect_filled(Rect::from_min_size(corner, chip).shrink2(vec2(0.5, 0.0)), 1.0, rgb(colour));
        }
        text(left - high * 0.25, egui::Align2::RIGHT_CENTER, name, 0.42);
    }

    /// What is printed on a key: what it types with the ROMs of `layout`, else its name.
    fn paint_legend(&self, painter: &Painter, placed: &PlacedKey, origin: Pos2, unit: f32, ink: Color32, layout: KeyboardLayout) {
        let text = match placed.label {
            label if label.len() == 2 && label.starts_with('f') && self.look.digits => label[1..].to_owned(),
            label if label.len() == 1 && placed.key != CpcKey::KeypadDot => keycap(placed.key, layout).unwrap_or_else(|| label.to_owned()),
            label => label.to_owned(),
        };
        let mut at = placed.at;
        if placed.shape == Shape::Big {
            // (its name is in its lower half, which is narrower)
            at.min += vec2(STEP, 0.7);
        }
        let centre = scaled(at, origin, unit).center() - vec2(0.0, unit * 0.06);
        if let Some(way) = arrow(placed.key) {
            return paint_arrow(painter, centre, way * unit * 0.17, Stroke::new((unit * 0.05).max(1.0), ink), placed.shape == Shape::Plain);
        }
        let function = text.len() == 2 && text.starts_with('f');
        let size = unit
            * match text.chars().count() {
                1 => 0.44,
                _ if function => 0.42,
                _ if placed.label.len() == 1 => 0.3,
                _ => 0.25,
            };
        let lay = |size: f32| {
            let mut job = egui::text::LayoutJob { halign: egui::Align::Center, ..Default::default() };
            let mut format = egui::TextFormat::simple(FontId::proportional(size), ink);
            format.line_height = Some(size * 1.1);
            let rest = text.strip_prefix('f').filter(|_| function);
            if rest.is_some() {
                job.append("f", 0.0, egui::TextFormat { italics: true, ..format.clone() });
            }
            job.append(rest.unwrap_or(&text), 0.0, format);
            painter.layout_job(job)
        };
        let room = (at.width() - 0.3) * unit;
        let mut drawn = lay(size);
        if drawn.size().x > room {
            drawn = lay(size * room / drawn.size().x);
        }
        painter.galley(centre - vec2(0.0, drawn.size().y / 2.0), drawn, ink);
    }
}

const LIT: Color32 = rgb(0xfff27a);

fn scaled(at: Rect, origin: Pos2, unit: f32) -> Rect {
    Rect::from_min_max(origin + at.min.to_vec2() * unit, origin + at.max.to_vec2() * unit)
}

/// The keycap of a key that types something with the ROMs of `layout`: a letter its capital, the
/// other keys the character of Shift above the other.
fn keycap(key: CpcKey, layout: KeyboardLayout) -> Option<String> {
    let (line, bit) = key.matrix_position();
    let (normal, shifted) = layout.legend(usize::from(line) * 8 + usize::from(bit))?;
    Some(if (normal, shifted) == ('^', '^') {
        // (the pound sign is not in the firmware's table of characters as it is on the key)
        "£\n^".to_owned()
    } else if normal.to_uppercase().eq([shifted]) && normal != shifted {
        shifted.to_string()
    } else if normal == shifted {
        normal.to_string()
    } else {
        format!("{shifted}\n{normal}")
    })
}

/// Which way a cursor key points.
fn arrow(key: CpcKey) -> Option<Vec2> {
    Some(match key {
        CpcKey::CursorUp => vec2(0.0, -1.0),
        CpcKey::CursorDown => vec2(0.0, 1.0),
        CpcKey::CursorLeft => vec2(-1.0, 0.0),
        CpcKey::CursorRight => vec2(1.0, 0.0),
        _ => return None,
    })
}

/// An arrow, or its head alone (`shaft` false: the 664's).
fn paint_arrow(painter: &Painter, centre: Pos2, way: Vec2, stroke: Stroke, shaft: bool) {
    let side = way.rot90();
    if shaft {
        let tip = centre + way;
        painter.line_segment([centre - way, tip], stroke);
        painter.line(vec![tip - way * 0.7 + side * 0.6, tip, tip - way * 0.7 - side * 0.6], stroke);
    } else {
        let tip = centre + way * 0.5;
        painter.line(vec![tip - way * 0.9 + side * 1.5, tip, tip - way * 0.9 - side * 1.5], stroke);
    }
}

/// A key: its skirt, then its top, higher and smaller, lit from above.
fn paint_cap(painter: &Painter, placed: &PlacedKey, origin: Pos2, unit: f32, plastic: Color32, sunk: f32) {
    let dark = |by| plastic.lerp_to_gamma(Color32::BLACK, by);
    let rim = Stroke::new((unit * 0.02).max(0.5), plastic.lerp_to_gamma(Color32::WHITE, 0.35));
    let gap = (unit * 0.03).max(0.75);
    let whole = scaled(placed.at, origin, unit).shrink(gap);
    if let Shape::Side(x, y) = placed.shape {
        // a side of a square, cut slanting at both ends; COPY is in the middle of it
        let hub = origin + placed.hub().to_vec2() * unit;
        let (out, along) = (vec2(x, y), vec2(-y, x));
        let quad = |near: f32, far: f32, cut: f32| {
            let at = |d: f32, s: f32| hub + (out * d + along * s * (d - cut)) * unit;
            vec![at(near, -1.0), at(far, -1.0), at(far, 1.0), at(near, 1.0)]
        };
        painter.add(egui::Shape::convex_polygon(quad(0.53, 1.47, 0.03), dark(0.4), Stroke::new(1.0_f32, dark(0.7))));
        let lift = vec2(0.0, sunk - unit * 0.05);
        let top = quad(0.62, 1.33, 0.1).into_iter().map(|point| point + lift).collect();
        painter.add(egui::Shape::convex_polygon(top, plastic, rim));
        return;
    }
    // (the big key is two rectangles one over the other)
    let parts = |all: Rect, shift: f32| -> Vec<Rect> {
        if placed.shape == Shape::Big {
            let upper = Rect::from_min_max(all.min, pos2(all.right(), all.top() + unit - 2.0 * gap - shift));
            vec![upper, Rect::from_min_max(all.min + vec2(STEP * unit, 0.0), all.max)]
        } else {
            vec![all]
        }
    };
    let radius = CornerRadius::same((unit * 0.09).round() as u8);
    let high = whole.height();
    for part in parts(whole, 0.0) {
        painter.rect_filled(part, radius, dark(0.55));
        let lit = Rect::from_min_max(part.min, pos2(part.right(), part.bottom() - (part.height() / high) * unit * 0.1));
        painter.rect_filled(lit, radius, dark(0.3));
    }
    let top = Rect::from_min_max(
        whole.min + vec2(unit * 0.11, unit * 0.05 + sunk),
        whole.max - vec2(unit * 0.11, unit * 0.18 - sunk),
    );
    let tops = parts(top, unit * 0.23);
    for &part in &tops {
        painter.rect_stroke(part, radius, rim, egui::StrokeKind::Outside);
    }
    for part in tops {
        painter.rect_filled(part, radius, plastic);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const MODELS: [CpcModel; 4] = [CpcModel::Cpc464, CpcModel::Cpc664, CpcModel::Cpc6128, CpcModel::Cpc6128Plus];

    #[test]
    fn every_machine_has_every_key_once_and_none_over_another() {
        for model in MODELS {
            let board = Board::of(model);
            let mut numbers: Vec<_> = board.keys.iter().map(|placed| placed.key.matrix_position()).collect();
            numbers.sort();
            // the 73 keys of the matrix, and the second SHIFT
            assert_eq!(numbers.len(), 74, "{model:?}");
            numbers.dedup();
            assert_eq!(numbers.len(), 73, "{model:?}");
            let steps = |to: f32| (0..(to * 20.0) as usize).map(|i| i as f32 / 20.0 + 0.013);
            for (x, y) in steps(board.size.x).flat_map(|x| steps(board.size.y).map(move |y| (x, y))) {
                let under = board.keys.iter().filter(|placed| placed.holds(pos2(x, y))).count();
                assert!(under <= 1, "{model:?}: {under} keys at {x} {y}");
            }
            let all = Rect::from_min_size(Pos2::ZERO, board.size).expand(0.001);
            assert!(board.keys.iter().all(|placed| all.contains_rect(placed.at)), "{model:?}");
        }
    }

    #[test]
    fn a_point_is_on_the_key_it_shows() {
        let key = |model, x, y| Board::of(model).at(pos2(x, y)).map(|placed| placed.key);
        // the 6128's two keys: the small ENTER is the pad's
        assert_eq!(key(CpcModel::Cpc6128, 14.5, 2.5), Some(CpcKey::Return));
        assert_eq!(key(CpcModel::Cpc6128, 13.0, 4.5), Some(CpcKey::KeypadEnter));
        // beside the lower half of RETURN, not on it
        assert_eq!(key(CpcModel::Cpc6128, 13.6, 2.5), Some(CpcKey::CloseBracket));
        assert_eq!(key(CpcModel::Cpc6128, 13.6, 1.5), Some(CpcKey::Return));
        // the corner of the 664's square belongs to the side it is nearer to
        assert_eq!(key(CpcModel::Cpc664, 16.5, 0.3), Some(CpcKey::CursorUp));
        assert_eq!(key(CpcModel::Cpc664, 16.3, 0.5), Some(CpcKey::CursorLeft));
        assert_eq!(key(CpcModel::Cpc664, 17.5, 1.5), Some(CpcKey::Copy));
        assert_eq!(key(CpcModel::Cpc464, 16.5, 0.3), None);
    }

    #[test]
    fn the_keycaps_are_those_of_the_roms() {
        assert_eq!(keycap(CpcKey::Q, KeyboardLayout::Uk).as_deref(), Some("Q"));
        assert_eq!(keycap(CpcKey::Q, KeyboardLayout::French).as_deref(), Some("A"));
        assert_eq!(keycap(CpcKey::Digit2, KeyboardLayout::Uk).as_deref(), Some("\"\n2"));
        assert_eq!(keycap(CpcKey::Caret, KeyboardLayout::Uk).as_deref(), Some("£\n^"));
        assert_eq!(keycap(CpcKey::Return, KeyboardLayout::Uk), None);
    }
}
