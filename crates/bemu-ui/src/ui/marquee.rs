//! Text that does not fit its space: it ends with an ellipsis, and scrolls to its end and back
//! while the pointer is on it (or always), instead of making its container wider or taller.
//!
//! The rule for the interface: a text of unknown length (a file name, a title, a path) goes through
//! [`Marquee`] (one line, with a width to keep) or [`paint_line`] (a line of a custom row).

/// How far a text that overflows its space by `overflow` points is pushed left at `time` seconds:
/// it waits at the start, scrolls to its end, waits, and comes back.
pub fn offset(time: f64, overflow: f32) -> f32 {
    const SPEED: f64 = 45.0; // points per second
    const PAUSE: f64 = 1.0;
    let overflow = f64::from(overflow.max(0.0));
    if overflow == 0.0 {
        return 0.0;
    }
    let travel = overflow / SPEED;
    let cycle = 2.0 * (travel + PAUSE);
    let phase = time.rem_euclid(cycle);
    let offset = if phase < PAUSE {
        0.0
    } else if phase < PAUSE + travel {
        (phase - PAUSE) / travel * overflow
    } else if phase < 2.0 * PAUSE + travel {
        overflow
    } else {
        (1.0 - (phase - 2.0 * PAUSE - travel) / travel) * overflow
    };
    offset as f32
}

/// Draw `text` on one line at the top of `area` (clipped to it): the whole text, scrolling, when
/// `moving` and it does not fit; else cut at the end with an ellipsis. Returns the line's height,
/// and whether it scrolls (the caller then asks for a repaint).
#[cfg_attr(not(feature = "databases"), allow(dead_code))]
pub(crate) fn paint_line(
    painter: &egui::Painter,
    area: egui::Rect,
    text: &str,
    font: egui::FontId,
    color: egui::Color32,
    moving: bool,
    time: f64,
) -> (f32, bool) {
    let job = egui::text::LayoutJob::simple_singleline(text.to_owned(), font, color);
    paint_job(painter, area, job, color, moving, time)
}

/// As [`paint_line`], a line in several colours.
fn paint_job(
    painter: &egui::Painter,
    area: egui::Rect,
    mut job: egui::text::LayoutJob,
    color: egui::Color32,
    moving: bool,
    time: f64,
) -> (f32, bool) {
    let painter = painter.with_clip_rect(area.intersect(painter.clip_rect()));
    let galley = if moving {
        job.wrap.max_width = f32::INFINITY;
        painter.layout_job(job)
    } else {
        job.wrap.max_width = area.width();
        job.wrap.max_rows = 1;
        job.wrap.break_anywhere = true;
        job.wrap.overflow_character = Some('…');
        painter.layout_job(job)
    };
    let overflow = galley.size().x - area.width();
    let scrolling = moving && overflow > 0.0;
    let shift = if scrolling { offset(time, overflow) } else { 0.0 };
    let height = galley.size().y;
    painter.galley(egui::pos2(area.left() - shift, area.top()), galley, color);
    (height, scrolling)
}

/// A one-line text with a width to keep.
#[derive(Clone)]
pub(crate) struct Marquee {
    text: String,
    style: egui::TextStyle,
    strong: bool,
    color: Option<egui::Color32>,
    /// The pieces of it in a colour of their own.
    pieces: super::listing::Pieces,
    max_width: Option<f32>,
    /// Exactly this wide, however short the text (a column).
    width: Option<f32>,
    button: bool,
    selected: bool,
    always: bool,
}

impl Marquee {
    pub fn new(text: impl Into<String>) -> Self {
        Self {
            text: text.into(),
            style: egui::TextStyle::Body,
            strong: false,
            color: None,
            pieces: Vec::new(),
            max_width: None,
            width: None,
            button: false,
            selected: false,
            always: false,
        }
    }

    /// The colour of strong text.
    pub fn strong(mut self) -> Self {
        self.strong = true;
        self
    }

    /// The widest it gets, in points (also bounded by the room there is).
    pub fn max_width(mut self, width: f32) -> Self {
        self.max_width = Some(width);
        self
    }

    /// Exactly `width` points wide, however short the text: a column of a table.
    pub fn width(mut self, width: f32) -> Self {
        self.width = Some(width);
        self
    }

    /// Scrolling all the time, not only under the pointer (a text to be read without moving
    /// the mouse).
    pub fn always(mut self, always: bool) -> Self {
        self.always = always;
        self
    }

    /// In the monospace font.
    pub fn monospace(mut self) -> Self {
        self.style = egui::TextStyle::Monospace;
        self
    }

    /// In `color`.
    pub fn color(mut self, color: egui::Color32) -> Self {
        self.color = Some(color);
        self
    }

    /// Its `pieces` in their colours.
    pub fn pieces(mut self, pieces: super::listing::Pieces) -> Self {
        self.pieces = pieces;
        self
    }

    /// Clickable, as a menu item (a button's padding and hover highlight).
    pub fn button(mut self) -> Self {
        self.button = true;
        self
    }

    /// Drawn as the chosen one of a list (with [`Self::button`]).
    pub fn selected(mut self, selected: bool) -> Self {
        self.selected = selected;
        self
    }

    /// Lay it out in `ui`.
    pub fn show(self, ui: &mut egui::Ui) -> egui::Response {
        let font = self.style.resolve(ui.style());
        let visuals = ui.visuals();
        let color = self.color.unwrap_or(if self.strong {
            visuals.strong_text_color()
        } else {
            visuals.text_color()
        });
        let natural = ui.painter().layout_no_wrap(self.text.clone(), font.clone(), color).size();
        let pad = if self.button { egui::vec2(6.0, 2.0) } else { egui::Vec2::ZERO };
        let room = ui.available_width().max(40.0);
        let width = match self.width {
            Some(width) => width,
            None => (natural.x + 2.0 * pad.x).min(self.max_width.unwrap_or(room).min(room)),
        };
        let sense = if self.button { egui::Sense::click() } else { egui::Sense::hover() };
        let (rect, response) = ui.allocate_exact_size(egui::vec2(width, natural.y + 2.0 * pad.y), sense);
        if ui.is_rect_visible(rect) {
            if self.selected {
                ui.painter().rect_filled(rect, 3.0, ui.visuals().selection.bg_fill);
            } else if self.button && response.hovered() {
                ui.painter().rect_filled(rect, 3.0, ui.visuals().widgets.hovered.weak_bg_fill);
            }
            let time = ui.input(|i| i.time);
            let mut job = super::listing::job(&self.text, font, color, &self.pieces);
            job.break_on_newline = false;
            let (_, scrolling) = paint_job(
                ui.painter(),
                rect.shrink2(pad),
                job,
                color,
                self.always || response.hovered() || self.selected,
                time,
            );
            if scrolling {
                ui.ctx().request_repaint();
            }
        }
        response
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_long_text_scrolls_to_its_end_and_back() {
        // short enough: still
        assert_eq!(offset(5.0, 0.0), 0.0);
        let overflow = 90.0; // 2 s of travel at 45 points a second
        assert_eq!(offset(0.0, overflow), 0.0, "waits at the start");
        assert_eq!(offset(0.99, overflow), 0.0);
        assert!((offset(2.0, overflow) - 45.0).abs() < 0.01, "half way");
        assert_eq!(offset(3.5, overflow), overflow, "waits at the end");
        assert!((offset(5.0, overflow) - 45.0).abs() < 0.01, "and comes back");
        // the same each cycle (6 s)
        assert_eq!(offset(6.0, overflow), offset(0.0, overflow));
        for t in 0..60 {
            let moved = offset(f64::from(t) * 0.37, overflow);
            assert!((0.0..=overflow).contains(&moved));
        }
    }

    /// What `Marquee` lays out for `text` in a space of `room` points, the pointer at `pointer`.
    fn laid_out(text: &str, room: f32, max: Option<f32>, pointer: Option<egui::Pos2>) -> egui::Rect {
        let ctx = egui::Context::default();
        let mut rect = egui::Rect::NOTHING;
        let mut input = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(room, 100.0))),
            ..Default::default()
        };
        if let Some(pos) = pointer {
            input.events.push(egui::Event::PointerMoved(pos));
        }
        for _ in 0..2 {
            ctx.run_ui(input.clone(), |root| {
                egui::CentralPanel::default().frame(egui::Frame::NONE).show(root, |ui| {
                    let mut marquee = Marquee::new(text);
                    if let Some(max) = max {
                        marquee = marquee.max_width(max);
                    }
                    rect = marquee.show(ui).rect;
                });
            })
            .textures_delta
            .clear();
        }
        rect
    }

    #[test]
    fn a_text_keeps_its_space() {
        let long = "a name that is far too long for the room it is given ".repeat(5);
        let short = laid_out("short", 300.0, None, None);
        let wide = laid_out(&long, 300.0, None, None);
        let capped = laid_out(&long, 300.0, Some(120.0), None);
        let hovered = laid_out(&long, 300.0, Some(120.0), Some(egui::pos2(10.0, 8.0)));
        assert!(short.width() < 60.0, "{short:?}");
        assert!(wide.width() <= 300.0, "never wider than the room: {wide:?}");
        assert_eq!(capped.width(), 120.0);
        assert_eq!(hovered.size(), capped.size(), "scrolling does not resize it");
        assert_eq!(wide.height(), short.height(), "one line, whatever the text");
    }
}
