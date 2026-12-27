//! A timing overlay: where on the picture the CPU wrote to the CRTC and the Gate Array, to see
//! where a raster effect's writes land and where one breaks.
//!
//! Each write is marked at the beam's place when the instruction ended (the `OUT` writes in its
//! last cycles): a short bar of its colour, from the beam to the right, on that line.
//! - CRTC: register selected (`&BCxx`) grey, register written (`&BDxx`) white; R12/R13 (the
//!   screen address) orange, R0-R9 (the frame's geometry) cyan;
//! - Gate Array: pen selected dark yellow, ink written yellow, RMR (mode, ROMs) magenta, RAM
//!   banking (MMR) green.
//!
//! And, if asked, where the interrupts fall: a dashed line across the picture where one is taken, with a
//! block where the beam was, and a dotted one where one is asked for and has to wait (the program has
//! them disabled, or runs a long instruction). The Gate Array's are red, the CPC+'s raster interrupts
//! light blue, those of its sound channels light green.

use bemu_core::motherboard::{InterruptSource, InterruptsNow};
use image::RgbImage;

/// What a write was.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MarkKind {
    CrtcSelect,
    /// R0-R9: the frame's timing and geometry.
    CrtcGeometry,
    /// R12-R13: the screen address.
    CrtcAddress,
    /// The other registers.
    CrtcOther,
    PenSelect,
    Ink,
    Rmr,
    Mmr,
}

impl MarkKind {
    pub fn colour(self) -> [u8; 3] {
        match self {
            Self::CrtcSelect => [128, 128, 128],
            Self::CrtcGeometry => [0, 255, 255],
            Self::CrtcAddress => [255, 140, 0],
            Self::CrtcOther => [255, 255, 255],
            Self::PenSelect => [160, 160, 0],
            Self::Ink => [255, 255, 0],
            Self::Rmr => [255, 0, 255],
            Self::Mmr => [0, 255, 0],
        }
    }
}

/// A write, in picture coordinates.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Mark {
    pub x: isize,
    pub y: isize,
    pub kind: MarkKind,
}

/// Length of a mark, in pixels (a CRTC character is 16).
const MARK_WIDTH: isize = 8;

/// An interrupt, in picture coordinates.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct InterruptMark {
    pub x: isize,
    pub y: isize,
    pub source: InterruptSource,
    /// Taken there, not only asked for.
    pub taken: bool,
}

impl InterruptMark {
    pub fn colour(&self) -> [u8; 3] {
        match self.source {
            InterruptSource::GateArray => [255, 64, 64],
            InterruptSource::Raster => [96, 192, 255],
            InterruptSource::Dma => [144, 255, 144],
        }
    }
}

/// The marks of the frame being drawn.
#[derive(Default, Clone, Debug)]
pub struct Overlay {
    /// The writes are drawn, the interrupts are.
    shown: (bool, bool),
    interrupts: Vec<InterruptMark>,
    /// The interrupts after the instruction before.
    before: Option<InterruptsNow>,
    /// The beam's line after the instruction before.
    line: usize,
    /// The marks there were when a frame last began, not drawn since: the writes, the interrupts.
    began: Option<(usize, usize)>,
    marks: Vec<Mark>,
    /// The CRTC register selected, for the writes that follow.
    crtc_register: u8,
}

impl Overlay {
    /// The one that shows what is asked, if anything is.
    pub fn showing(writes: bool, interrupts: bool) -> Option<Self> {
        (writes || interrupts).then(|| Self { shown: (writes, interrupts), ..Self::default() })
    }

    /// Note the interrupts after an instruction, as [`Self::note`] a write.
    pub fn note_interrupts(&mut self, now: InterruptsNow, beam: (usize, usize), origin: (isize, usize)) {
        if beam.1 < std::mem::replace(&mut self.line, beam.1) {
            // a frame begins: what was noted before the last one did is of a picture nobody got (a
            // screenshot looks from the middle of a frame on)
            if let Some((marks, interrupts)) = self.began.take() {
                self.marks.drain(..marks);
                self.interrupts.drain(..interrupts);
            }
            self.began = Some((self.marks.len(), self.interrupts.len()));
        }
        if !self.shown.1 {
            return;
        }
        let Some(before) = self.before.replace(now) else { return };
        let (x, y) = (beam.0 as isize - origin.0, beam.1 as isize - origin.1 as isize);
        // (disabled by nothing the program did: the Z80 took one)
        if before.enabled && !now.enabled && !before.di_next {
            self.interrupts.push(InterruptMark { x, y, source: now.taken, taken: true });
        }
        if let (None, Some(source)) = (before.asked, now.asked) {
            self.interrupts.push(InterruptMark { x, y, source, taken: false });
        }
    }

    pub fn interrupts(&self) -> &[InterruptMark] {
        &self.interrupts
    }

    /// Note the I/O write of `value` at `port`, the beam at `beam` (the monitor's coordinates) and
    /// the picture starting at `origin` in them.
    pub fn note(&mut self, port: u16, value: u8, beam: (usize, usize), origin: (isize, usize)) {
        if !self.shown.0 {
            return;
        }
        let kind = if port & 0x4000 == 0 {
            // CRTC: A14 low, A9-A8 the function
            match (port >> 8) & 3 {
                0 => {
                    self.crtc_register = value & 0x1f;
                    MarkKind::CrtcSelect
                }
                1 => match self.crtc_register {
                    0..=9 => MarkKind::CrtcGeometry,
                    12 | 13 => MarkKind::CrtcAddress,
                    _ => MarkKind::CrtcOther,
                },
                _ => return,
            }
        } else if port & 0x8000 == 0 {
            // Gate Array: A15 low, A14 high; the function in the value's top bits
            match value >> 6 {
                0 => MarkKind::PenSelect,
                1 => MarkKind::Ink,
                2 => MarkKind::Rmr,
                _ => MarkKind::Mmr,
            }
        } else {
            return;
        };
        self.marks.push(Mark {
            x: beam.0 as isize - origin.0,
            y: beam.1 as isize - origin.1 as isize,
            kind,
        });
    }

    pub fn marks(&self) -> &[Mark] {
        &self.marks
    }

    /// Draw the marks on `frame` (the monitor's picture), then start a new frame.
    pub fn draw_and_clear(&mut self, frame: &mut RgbImage) {
        let (width, height) = (frame.width() as isize, frame.height() as isize);
        for mark in self.interrupts.drain(..) {
            if !(0..height).contains(&mark.y) {
                continue;
            }
            let (on, period) = if mark.taken { (12, 20) } else { (2, 12) };
            let mut dot = |x: isize, y: isize| {
                if (0..width).contains(&x) && (0..height).contains(&y) {
                    frame.put_pixel(x as u32, y as u32, image::Rgb(mark.colour()));
                }
            };
            (0..width).filter(|x| x % period < on).for_each(|x| dot(x, mark.y));
            if mark.taken {
                (-1..=1).for_each(|y| (0..MARK_WIDTH).for_each(|x| dot(mark.x + x, mark.y + y)));
            }
        }
        for mark in &self.marks {
            if !(0..height).contains(&mark.y) {
                continue;
            }
            for x in mark.x.max(0)..(mark.x + MARK_WIDTH).min(width) {
                frame.put_pixel(x as u32, mark.y as u32, image::Rgb(mark.kind.colour()));
            }
        }
        self.marks.clear();
        self.began = None;
    }
}

/// The board's loop notes each instruction's I/O writes here (see
/// `bemu_core::motherboard::Board::run_to_frame`).
impl bemu_core::motherboard::IoWriteNotes for Overlay {
    fn note_io_write(&mut self, port: u16, value: u8, beam: (usize, usize), origin: (isize, usize)) {
        self.note(port, value, beam, origin);
    }

    fn note_interrupts(&mut self, now: InterruptsNow, beam: (usize, usize), origin: (isize, usize)) {
        Overlay::note_interrupts(self, now, beam, origin);
    }
}

#[cfg(test)]
mod test {
    use super::*;

    #[test]
    fn writes_are_told_apart_and_drawn_where_the_beam_was() {
        let mut overlay = Overlay::showing(true, false).unwrap();
        let origin = (100, 30);
        overlay.note(0xbc00, 12, (200, 40), origin);
        overlay.note(0xbd00, 0x30, (216, 40), origin);
        overlay.note(0x7f00, 0x10, (300, 50), origin);
        overlay.note(0x7f00, 0x54, (308, 50), origin);
        overlay.note(0x7f00, 0x8d, (316, 50), origin);
        overlay.note(0xf782, 0x82, (316, 50), origin); // the PPI: not marked
        let kinds: Vec<_> = overlay.marks().iter().map(|mark| mark.kind).collect();
        assert_eq!(
            kinds,
            vec![
                MarkKind::CrtcSelect,
                MarkKind::CrtcAddress,
                MarkKind::PenSelect,
                MarkKind::Ink,
                MarkKind::Rmr
            ]
        );
        assert_eq!((overlay.marks()[1].x, overlay.marks()[1].y), (116, 10));

        let mut frame = RgbImage::new(768, 272);
        overlay.draw_and_clear(&mut frame);
        assert_eq!(frame.get_pixel(116, 10).0, MarkKind::CrtcAddress.colour());
        assert_eq!(
            frame.get_pixel(116 + MARK_WIDTH as u32, 10).0,
            [0, 0, 0],
            "a short bar"
        );
        assert!(overlay.marks().is_empty());
    }

    /// What is noted before a frame that is drawn began is not on it.
    #[test]
    fn a_frame_seen_from_its_middle_leaves_nothing() {
        let quiet = InterruptsNow { asked: None, enabled: true, di_next: false, taken: InterruptSource::GateArray };
        let mut overlay = Overlay::showing(true, true).unwrap();
        let mut run = |line: usize, taken: bool| {
            overlay.note_interrupts(InterruptsNow { enabled: !taken, ..quiet }, (300, line), (100, 30));
            overlay.note(0x7f00, 0x10, (300, line), (100, 30));
        };
        // the end of a frame, a whole one, the first instruction of the next
        for (line, taken) in [(200, false), (250, true), (2, false), (100, false), (150, true), (290, false), (0, false)] {
            run(line, taken);
        }
        assert_eq!(overlay.interrupts().iter().map(|mark| mark.y).collect::<Vec<_>>(), [120]);
        assert_eq!(overlay.marks().iter().map(|mark| mark.y).collect::<Vec<_>>(), [-28, 70, 120, 260, -30]);
        let mut frame = RgbImage::new(768, 272);
        overlay.draw_and_clear(&mut frame);
        assert!(overlay.interrupts().is_empty() && overlay.marks().is_empty());
    }

    #[test]
    fn an_interrupt_is_marked_where_it_is_asked_for_and_taken() {
        use InterruptSource::{GateArray, Raster};
        let mut overlay = Overlay::showing(false, true).unwrap();
        let quiet = InterruptsNow { asked: None, enabled: true, di_next: false, taken: GateArray };
        let mut at = |now, line| overlay.note_interrupts(now, (300, line), (100, 30));
        at(quiet, 40);
        // asked for and taken with the same instruction
        at(InterruptsNow { enabled: false, ..quiet }, 41);
        // asked for while they are disabled, taken once they are enabled again
        at(InterruptsNow { enabled: false, asked: Some(Raster), ..quiet }, 60);
        at(InterruptsNow { enabled: false, asked: Some(Raster), ..quiet }, 61);
        at(InterruptsNow { asked: Some(Raster), ..quiet }, 70);
        at(InterruptsNow { enabled: false, taken: Raster, ..quiet }, 71);
        // the program disables them: none taken
        at(InterruptsNow { di_next: true, ..quiet }, 80);
        at(InterruptsNow { enabled: false, ..quiet }, 81);
        let marks: Vec<_> = overlay.interrupts().iter().map(|mark| (mark.y, mark.source, mark.taken)).collect();
        assert_eq!(marks, [(11, GateArray, true), (30, Raster, false), (41, Raster, true)]);
        overlay.note(0x7f00, 0x10, (300, 50), (100, 30));
        assert!(overlay.marks().is_empty(), "the writes were not asked for");
        let mut frame = RgbImage::new(768, 272);
        overlay.draw_and_clear(&mut frame);
        assert_eq!((frame.get_pixel(0, 11).0, frame.get_pixel(12, 11).0), ([255, 64, 64], [0, 0, 0]));
        assert_eq!(frame.get_pixel(202, 12).0, [255, 64, 64], "where the beam was");
        assert!(overlay.interrupts().is_empty() && Overlay::showing(false, false).is_none());
    }
}
