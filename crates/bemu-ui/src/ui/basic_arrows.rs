//! The arrows of the BASIC listing, in a gutter at the left of its lines: a jump (`GOTO`, a
//! `THEN` line...) and a `GOSUB` in full lines, from the statement to its line; a `NEXT` back to
//! its `FOR` and a `WEND` back to its `WHILE` dashed. Each arrow has its own lane, the shorter
//! ones nearer the lines.

use bemu_basic::basic_flow::{FlowKind, FlowLink};

/// The lanes of the gutter, at most: more arrows share the outermost.
const MAX_LANES: usize = 14;
/// The distance between two lanes, and between the innermost and the lines.
const LANE_WIDTH: f32 = 5.0;
const MARGIN: f32 = 6.0;

/// The arrows of a program, with their lanes.
#[derive(Default)]
pub(super) struct Arrows {
    pub links: Vec<FlowLink>,
    lanes: Vec<usize>,
    lane_count: usize,
}

impl Arrows {
    pub fn new(links: Vec<FlowLink>) -> Self {
        // shorter spans first, each in the first lane free over its span
        let span = |link: &FlowLink| {
            let (a, b) = (link.from.line, link.to.line);
            (a.min(b), a.max(b))
        };
        let mut order: Vec<usize> = (0..links.len()).collect();
        order.sort_by_key(|&i| {
            let (start, end) = span(&links[i]);
            (end - start, start)
        });
        let mut taken: Vec<Vec<(usize, usize)>> = Vec::new();
        let mut lanes = vec![0; links.len()];
        for i in order {
            let (start, end) = span(&links[i]);
            let free = taken
                .iter()
                .position(|spans| spans.iter().all(|&(s, e)| end < s || start > e));
            let lane = match free {
                Some(lane) if lane < MAX_LANES => lane,
                _ if taken.len() < MAX_LANES => {
                    taken.push(Vec::new());
                    taken.len() - 1
                }
                _ => MAX_LANES - 1,
            };
            taken[lane].push((start, end));
            lanes[i] = lane;
        }
        Self {
            lane_count: taken.len(),
            links,
            lanes,
        }
    }

    /// The width of the gutter.
    pub fn width(&self) -> f32 {
        if self.links.is_empty() {
            0.0
        } else {
            MARGIN + self.lane_count as f32 * LANE_WIDTH
        }
    }

    /// What the arrows from and to line `line` are, for its gutter's tooltip.
    pub fn describe(&self, line: usize, numbers: &dyn Fn(usize) -> u16) -> Vec<String> {
        let mut text = Vec::new();
        for link in &self.links {
            let what = match link.kind {
                FlowKind::Goto => "jump",
                FlowKind::Gosub => "GOSUB",
                FlowKind::ForNext => "NEXT → FOR",
                FlowKind::WhileWend => "WEND → WHILE",
            };
            if link.from.line == line {
                text.push(format!("{what} to line {}", numbers(link.to.line)));
            }
            if link.to.line == line {
                text.push(format!("{what} from line {}", numbers(link.from.line)));
            }
        }
        text
    }

    /// Draw the arrows, `right` being the gutter's right edge and `anchor` the height of a
    /// statement's first row of text; the arrows `highlighted` thicker.
    pub fn paint(
        &self,
        painter: &egui::Painter,
        right: f32,
        anchor: &dyn Fn(usize, usize) -> Option<f32>,
        highlighted: &dyn Fn(&FlowLink) -> bool,
        dark: bool,
    ) {
        for (link, &lane) in self.links.iter().zip(&self.lanes) {
            let (Some(from), Some(to)) = (
                anchor(link.from.line, link.from.statement),
                anchor(link.to.line, link.to.statement),
            ) else {
                continue;
            };
            // the start a little below, the end a little above; within a line, a hook as high as
            // the row
            let gap = if link.from.line == link.to.line { 5.0 } else { 2.0 };
            let (from, to) = (from + gap, to - gap);
            let x = right - MARGIN - lane as f32 * LANE_WIDTH;
            let color = color(link.kind, dark);
            let dashed = matches!(link.kind, FlowKind::ForNext | FlowKind::WhileWend);
            let width = match (highlighted(link), dashed) {
                (true, _) => 2.4,
                (false, true) => 1.6,
                (false, false) => 1.2,
            };
            let stroke = egui::Stroke::new(width, color);
            let points = [
                egui::pos2(right - 1.0, from),
                egui::pos2(x, from),
                egui::pos2(x, to),
                egui::pos2(right - 4.0, to),
            ];
            match link.kind {
                FlowKind::Goto | FlowKind::Gosub => {
                    painter.add(egui::Shape::line(points.to_vec(), stroke));
                }
                FlowKind::ForNext | FlowKind::WhileWend => {
                    painter.extend(egui::Shape::dashed_line(&points, stroke, 3.0, 2.5));
                }
            }
            let tip = egui::pos2(right, to);
            painter.add(egui::Shape::convex_polygon(
                vec![tip, egui::pos2(tip.x - 5.0, to - 3.5), egui::pos2(tip.x - 5.0, to + 3.5)],
                color,
                egui::Stroke::NONE,
            ));
        }
    }
}

/// An arrow's colour, by kind.
pub(super) fn color(kind: FlowKind, dark: bool) -> egui::Color32 {
    match (kind, dark) {
        (FlowKind::Goto, true) => egui::Color32::from_rgb(110, 170, 255),
        (FlowKind::Goto, false) => egui::Color32::from_rgb(30, 90, 200),
        (FlowKind::Gosub, true) => egui::Color32::from_rgb(110, 210, 130),
        (FlowKind::Gosub, false) => egui::Color32::from_rgb(20, 140, 60),
        (FlowKind::ForNext, true) => egui::Color32::from_rgb(240, 170, 70),
        (FlowKind::ForNext, false) => egui::Color32::from_rgb(200, 110, 0),
        (FlowKind::WhileWend, true) => egui::Color32::from_rgb(200, 140, 240),
        (FlowKind::WhileWend, false) => egui::Color32::from_rgb(130, 60, 190),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use bemu_basic::basic_flow::StatementRef;

    fn link(from: usize, to: usize) -> FlowLink {
        FlowLink {
            kind: FlowKind::Goto,
            from: StatementRef { line: from, statement: 0 },
            to: StatementRef { line: to, statement: 0 },
        }
    }

    #[test]
    fn overlapping_arrows_get_their_own_lanes() {
        // 0→1 and 2→3 share the first lane; 0→5 spans them and goes outside
        let arrows = Arrows::new(vec![link(0, 5), link(1, 0), link(2, 3)]);
        assert_eq!(arrows.lanes, vec![1, 0, 0]);
        assert_eq!(arrows.lane_count, 2);
        assert_eq!(Arrows::new(Vec::new()).width(), 0.0);
    }
}
