//! A CRT monitor, fed one 16MHz tick at a time with what the gate array
//! outputs (RGB levels and C-SYNC), and drawing what its beam would show.
//!
//! Like a real monitor it knows nothing about the CRTC: it only reacts to
//! the synchronisation pulses it receives.
//!  - a pulse has to last a little to be a synchronisation (ACCC 9.3.1: the
//!    2-3 pixel C-HSYNC of R3l=2 or an R3.JIT cut is "much too short to be
//!    detected by the monitor");
//!  - the end of an HSYNC pulse brings the beam back to the left of the next
//!    line; with no pulse, the line oscillator free-runs at its own period;
//!  - a VSYNC pulse brings the beam back to the top; without it the frame
//!    oscillator free-runs too;
//!  - the beam is blanked while it flies back, and the tube shows a limited
//!    number of pixels per line and lines per frame.
mod cm14;
mod gt65;
mod trinitron;

use bemu_base::shortcut::Shortcuts;
use bemu_chips::ga::{RgbLevels, Sync};
use image::*;

/// Ticks (1/16 usec) of a line the line oscillator runs when no HSYNC
/// comes: 64 usec.
const RASTER_LINE_LENGTH: usize = 64 * 16;
/// What a CTM 644 shows (ACCC 23.2, 23.3, 24): 48 usec of a line, starting
/// 8 usec (the 15th character after C0=R2, with a 4 usec C-HSYNC) after the
/// end of the C-HSYNC; 272 lines, from the 34th after the start of the VSYNC (the 32nd after the frame
/// oscillator restarted: the C-VSYNC begins at the end of the 2nd HSYNC of the VSYNC).
/// Three pixels earlier than that: where AMSpiriT puts the 640 pixels of a
/// standard screen (x=64..703 of its 768 wide picture). The Gate Array's output comes out
/// [`bemu_chips::ga::PALETTE_LOOKUP_LAG_TICKS`] after its pixels are resolved, so the picture starts that
/// much later.
const MONITOR_FIRST_PIXEL: usize = 8 * 16 - 2 + bemu_chips::ga::PALETTE_LOOKUP_LAG_TICKS;
const MONITOR_ACTIVE_PIXELS: usize = 48 * 16;
const MONITOR_HEIGHT: usize = 272;
const MONITOR_FIRST_LINE: usize = 31;
/// A frame of the standard: 312 lines of 64 usec, in ticks.
const LCD_STANDARD_FRAME_TICKS: u64 = 312 * RASTER_LINE_LENGTH as u64;
/// The row a line is drawn on is the time since the frame oscillator restarted, in lines, plus this
/// (ticks): Shaker B0 (vertical sub-pixel scroll) and DT on AMSpiriT put the rows within 1536..2048.
const MONITOR_ROW_PHASE_TICKS: u64 = 1792;
/// Lines the frame oscillator runs when no VSYNC comes (a little more than
/// a 50Hz frame, so a VSYNC always arrives first when there is one).
const MONITOR_FREE_RUN_LINES: usize = 350;

/// Once locked, the line oscillator (AFC) only follows an HSYNC that ends
/// in the last quarter of its period: a pulse half a line away (a second,
/// cut-short HSYNC of the R3.JIT tests) is ignored.
const MONITOR_HSYNC_WINDOW_MARGIN: usize = 48;
/// Lines without an accepted HSYNC after which the line oscillator unlocks.
const MONITOR_HSYNC_LOST_LINES: usize = 4;

/// Shortest C-HSYNC pulse (in ticks of 1/16 usec) the monitor reacts to: more than 1.5 usec. A CTM 644
/// ignores a 1 usec C-HSYNC (R3=3 on a CRTC 1): its picture holds where it was, where AMSpiriT Lite moves
/// it 24 ticks right (HSYNCPOS: CLAUDESTRAD, which agrees with the real CTM 644's photo, holds it).
const MONITOR_MIN_HSYNC_TICKS: usize = 24;
/// But with nothing longer for this many lines the oscillator ends up locking on those short pulses:
/// Shaker D3 D has 1 usec syncs on every line, and the real CPC's picture stands still, 24 ticks
/// right. (HSYNCPOS holds through its 16 lines of them.)
const MONITOR_SHORT_SYNC_AFTER_LINES: usize = 64;
const MONITOR_SHORT_SYNC_TICKS: usize = 12;
/// Lines after the beam started a frame from which the frame oscillator accepts a VSYNC
/// (Shaker DT: pulses 156 lines apart are not followed, 312 are).
const MONITOR_VSYNC_WINDOW_START_LINES: usize = 200;
/// The hold knobs of the monitor: -100 to 100, 0 the set position (what the tests and the pictures
/// of the validation suite use). H-hold changes the free-running period of the line oscillator by up
/// to this many ticks (1/16 usec) either way: the sync pulses pull it by 12 ticks a line at most, so
/// near the ends of the scale the picture loses its lock and tears.
const MONITOR_HHOLD_TICKS: i64 = 16;
/// V-hold: the free-running period of the frame oscillator changes by up to this many lines
/// (350 at 0). Below 312 the oscillator restarts before the VSYNC comes and the picture rolls.
const MONITOR_VHOLD_LINES: i64 = 60;
/// V-hold: and the line from which it listens to a VSYNC moves by this many lines (200 at 0).
const MONITOR_VHOLD_WINDOW_LINES: i64 = 180;
/// Shortest sync pulse the frame oscillator reacts to: it integrates the signal, and a CTM needs more
/// than 11-12 usec (ACCC 16.2.4; Shaker DT J: an 8 usec C-VSYNC makes the picture roll). The
/// integrator discharges while the sync is inactive, as fast as it charges: the line sync pulses cut
/// into a C-VSYNC do not reset it. With R0=15 they come every 16 usec (S&KOH's rasters: 12 usec of
/// sync, 4 without, all through the C-VSYNC), and AMSpiriT Lite locks the picture on it.
const MONITOR_MIN_VSYNC_TICKS: usize = 12 * 16;

/// Pulses (in ticks) too short or too long to be taken for a line sync.
/// The phase detector of the line oscillator (see `follow_sync`)
const MONITOR_PLL_MAX_PULL: i64 = 12;
/// Line-lock error (ticks) up to which the oscillator follows a fifth of it.
const MONITOR_PLL_KNEE: i64 = 9;
const MONITOR_PLL_CAPTURE_EARLY: i64 = 48;
const MONITOR_PLL_CAPTURE_LATE: i64 = 36;
/// Up to how late, after the oscillator went round, a sync out of the capture window still pulls it
/// as hard as it can instead of restarting the line.
const MONITOR_PLL_SLIP_LATE: i64 = 64;

const MONITOR_HPULSE_MIN: usize = 4;
const MONITOR_HPULSE_MAX: usize = 128;

/// FITTED on the photos of a real CTM 644, Shaker D8 ("no HSYNC during n lines": R2 = 255 for 8, 16,
/// 24, 32, 48 or 64 lines, on a CRTC 0, 1 and 2, 18 photos): with no sync pulse at all the picture
/// slides to the left, each line starting later than the one before by a rate (1/256 tick a line)
/// that goes towards this one from the [`MONITOR_SILENT_FIRST`]th line without a pulse, by
/// [`MONITOR_SILENT_LAG`] sixteenths of the way a line, and that falls as the square of the lines
/// gone to nothing at [`MONITOR_SILENT_LINES`]: 4 ticks after 16 lines, 8 after 32, 12 after 64
/// (its rows of 8 lines within 0.5 tick of the photos', the noise of their measure). When the pulses are back the
/// rate goes back to nothing as it came, and the phase detector brings the picture back (see
/// `follow_sync`: the photos' first row with a sync is where it puts it).
///
/// Past 64 lines nothing was photographed: the picture stays where it is then. And only lines
/// with no pulse of any length count: a pulse the line oscillator does not listen to pulls the
/// picture in its own way (see `discriminate`), measured on other photos.
///
/// A picture with its pulses on a few lines of each frame only slides the same (S&KOH's part 1,
/// 285 lines of 322 without any: its top bends). Not every CTM does it: that part is straight on the
/// one of [`CtmKrusty`]'s owner, who has seen it bent on another machine; and straight on a real GT65
/// (see [`MonitorModel::SLIDES_WITHOUT_SYNC`]).
///
/// (Each monitor has its own: the 6128 Plus's of the same photos slides by 25 ticks in 64 lines
/// and does not slow down, the cost-down CPC's by 3.5.)
const MONITOR_SILENT_RATE: i32 = 82;
const MONITOR_SILENT_FIRST: i32 = 2;
const MONITOR_SILENT_LAG: i32 = 9;
const MONITOR_SILENT_LINES: i32 = 64;

/// The line oscillator left without sync pulses, see [`MONITOR_SILENT_RATE`].
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
struct SilentDrift {
    /// Lines in a row that ended with no sync pulse seen in them.
    lines: i32,
    /// How much later each line starts than the one before, 1/256 tick, and what is left of it
    /// below a tick.
    rate: i32,
    part: i32,
}

impl SilentDrift {
    /// A line has ended, `silent`: with no sync pulse in it. The ticks the next one starts late.
    #[inline(always)]
    fn line_ended(&mut self, silent: bool) -> usize {
        if !silent && self.rate == 0 {
            // (a line of a steady picture)
            *self = Self::default();
            return 0;
        }
        self.lines = if silent { (self.lines + 1).min(MONITOR_SILENT_LINES) } else { 0 };
        let target = if self.lines >= MONITOR_SILENT_FIRST {
            let whole = MONITOR_SILENT_LINES * MONITOR_SILENT_LINES;
            MONITOR_SILENT_RATE * (whole - self.lines * self.lines) / whole
        } else {
            0
        };
        // (rounded down: a rate on its way to nothing gets there)
        self.rate += ((target - self.rate) * MONITOR_SILENT_LAG).div_euclid(16);
        self.part += self.rate;
        let late = self.part >> 8;
        self.part &= 0xff;
        late as usize
    }
}
/// A second sync inside a line pulls the picture (the monitor's AFC
/// discriminator), measured on Shaker D3/AT/AY against AmSpiriT: the pull is
/// the pulse width less 9 ticks times 5/12 when it comes after the line sync
/// (the picture moves left) and 4/7 of that when it comes before (to the
/// right); it is flat over most of the half line and falls to nothing at 31
/// characters after (20 before); a pulse within 6 characters belongs to the
/// same sync complex. The beam follows it by 1 to 3 ticks a line.
const MONITOR_PULL_DEAD_WIDTH: i32 = 9;
const MONITOR_PULL_DEADZONE: i64 = 6 * 16;
/// A train of syncs (this many others or more between two line syncs) is not followed as one second
/// sync: the picture first swings the other way, then creeps there.
const MONITOR_TRAIN_PULSES: usize = 6;
/// Where the picture is on the lines of a train, from its second one, for a pull of 12 ticks, at
/// [`MONITOR_TRAIN_ORIGIN`] ticks into the line; in between it moves all along the line, so each
/// part of the picture has its own shape. Fitted (least squares, 1.2 pixel RMS) on both edges of the
/// black blocks of the real CTM 644's photo of Shaker D4 (8 syncs a line), measured on its green
/// channel: the blue one is not converged with it. The test paints pixels that nearly cancel the
/// movement on the right edges.
const MONITOR_TRAIN_RESPONSE: [i32; 12] = [-5, -8, -6, 1, 5, 5, 5, 7, 10, 12, 12, 12];
const MONITOR_TRAIN_ORIGIN: i32 = 440;
/// Ticks into its first line before which a train has not moved the picture yet: the first of its
/// syncs comes there, and the picture steps. On the left edges of the real CTM 644's photo of
/// Shaker D4 the blocks left of it (2 and 3) have not moved on their first line, the ones right of it
/// (4 and 5) are 5 and 7 pixels further.
const MONITOR_TRAIN_STEP: i32 = 500;
/// How many lines of a train have that step (the second keeps the first's end before it).
const MONITOR_TRAIN_STEP_LINES: usize = 2;
/// How much of the table the picture goes through along a line, in lines: twice a line's time. Both
/// edges of the photo's blocks say so: the further right, the sooner the movement comes, by about a
/// quarter of a line a block (blocks 8 usec apart).
const MONITOR_TRAIN_PACE: i32 = 2;
/// Where a pulse glued behind the line sync starts, from the start of the latter.
const MONITOR_PULL_GLUED: std::ops::RangeInclusive<i64> =
    MONITOR_PULL_DEADZONE - 1..=MONITOR_PULL_DEADZONE;
/// How much of its pull (thousandths) a late second sync keeps, by how far after the line sync it
/// starts. On the real CTM 644's photos, for a 4 usec pulse: 14 ticks of its 23 at 28 usec (Shaker
/// AR B1) and 29 (AT A-E, AY G-H, with 10 and 6 for 3 and 2 usec on AY E-F; D3 A5 shows 18), 7 at
/// 30 usec (D3 A6), none from 31.
const MONITOR_PULL_LATE: [(i64, i64); 6] = [
    (0, 1000),
    (24 * 16, 1000),
    (28 * 16, 610),
    (29 * 16, 610),
    (30 * 16, 320),
    (31 * 16, 0),
];
const MONITOR_PULL_END_LATE: i64 = 31 * 16;
/// A second sync up to this far ahead of the line sync still pulls (see `discriminate`).
const MONITOR_PULL_END_EARLY: i64 = 13 * 16;
/// Its pull (ticks), by its width: the real CTM 644's photos of Shaker D3 A-D 8-11 (1 to 4 usec,
/// 7 to 12 usec ahead). AMSpiriT Lite moves the picture half as much. At 13 usec ahead it is still
/// whole: Shaker D3 A8-D8 on the cost-down CPC and the CPC+, whose programs put the second sync a
/// character sooner (R2=#21 for #22), show the 12 usec pulls of the CRTC 0 photos (22 to 24
/// pixels for 4 usec; that cost-down CPC's monitor gives the CRTC 0 one's pulls everywhere else).
const MONITOR_NEAR_AHEAD_PULL: [(i64, i64); 5] = [(0, 0), (16, 7), (32, 12), (48, 18), (64, 23)];
/// With a late second sync the picture does not stop where its first step takes it: it creeps on,
/// line after line (1/256 tick a line, by the pulse's width), for [`MONITOR_CREEP_LINES`] lines at
/// least: as far as the real CTM 644 was measured (the photos of Shaker D3 A-D 1-4, 0.6 pixel RMS;
/// its 29 usec ones do not creep). AMSpiriT Lite does not creep.
const MONITOR_CREEP_RATE: [(i64, i64); 5] = [(0, 0), (16, 74), (32, 77), (48, 95), (64, 120)];
const MONITOR_CREEP_LINES: i32 = 64;
/// Once the second sync is gone the creeping comes back in two stages, each this many sixteenths of its way
/// left a line: slower than the pull (see [`Pulled`]). FITTED on the last lines of the same photos.
const MONITOR_CREEP_BACK: i32 = 4;
/// From this to that far after the line sync, the creeping fades out.
const MONITOR_CREEP_FADE: [(i64, i64); 3] = [(0, 1000), (20 * 16, 1000), (28 * 16, 0)];
/// A second sync that follows the line sync inside the same sync complex (closer than
/// [`MONITOR_PULL_DEADZONE`], and not glued to it) makes no step, but the picture creeps all the
/// same, up to a limit, and starts again from nothing at each frame. Shaker D1 on the real CTM 644
/// (CRTC 0, 1 and 2: two C-HSYNC of 2 usec, 5 usec apart, on every line of the frame): the picture
/// leans to the left from the top of the display, 2.9 to 3.3 pixels every 8 lines, and stands 48 to
/// 53 pixels further from its line 130 to 145 on.
///
/// The rate is that of [`MONITOR_CREEP_RATE`] times this gain (thousandths), and the limit is in
/// ticks, counted from where the line oscillator has locked again after the VSYNC (some 55 lines
/// before the display): both FITTED on these three photos, for 2 usec syncs 5 usec apart only (the
/// other widths and distances are taken to follow the same law, unmeasured). The photos of
/// a CRTC 3 and 4 lean a quarter as far, on two other monitors; a CM14 does not lean (see [`cm14`]).
const MONITOR_NEAR_CREEP_GAIN: i64 = 1270;
const MONITOR_NEAR_CREEP_LIMIT: i32 = 71;
/// Further ahead, from 13 to 33 characters before the line sync (two HSYNC positions a line, the
/// screen splitting of Onescreen Colonies #1), a second sync pulls the picture right nearly as much:
/// [`MONITOR_NEAR_AHEAD_PULL`] times this (thousandths), by how far ahead it is. Measured on the captures of
/// FARSYNC on a real CTM 644 (`validation/hardware_tests/farsync`; 0.2 pixel from one frame to the
/// next), for 4 usec pulses: 20.8 pixels at 16 usec, 22.5 at 24. AMSpiriT Lite moves it by 13.
/// The narrower ones are taken to follow the same law, unmeasured.
const MONITOR_FAR_AHEAD: [(i64, i64); 4] = [
    (12 * 16, 1000),
    (16 * 16, 904),
    (24 * 16, 978),
    (28 * 16, 978),
];
const MONITOR_FAR_AHEAD_END: i64 = 28 * 16;
/// Its last pull (1/16 ticks, by its width), 33 characters ahead, reached in a straight line from 28: 10, 6, 3
/// and 1 ticks for 4 to 1 usec pulses on the real CTM 644 (Shaker D3 A7-D7), where AMSpiriT Lite's
/// had ended. 31 usec after the line sync, a late pulse pulls nothing.
const MONITOR_LAST_AHEAD: i64 = 33 * 16;
const MONITOR_LAST_AHEAD_PULL: [(i64, i64); 5] = [(0, 0), (16, 16), (32, 48), (48, 96), (64, 160)];

/// The pull (1/16 ticks) of a second sync `width` ticks long, `before` ticks ahead of the line sync.
fn far_ahead_pull(before: i64, width: i64) -> i64 {
    let full = |before| {
        interpolate(&MONITOR_NEAR_AHEAD_PULL, width) * 16 * interpolate(&MONITOR_FAR_AHEAD, before)
            / 1000
    };
    if before <= MONITOR_FAR_AHEAD_END {
        return full(before);
    }
    let (first, last) = (
        full(MONITOR_FAR_AHEAD_END),
        interpolate(&MONITOR_LAST_AHEAD_PULL, width),
    );
    if before > MONITOR_LAST_AHEAD {
        return 0;
    }
    first
        + (last - first) * (before - MONITOR_FAR_AHEAD_END)
            / (MONITOR_LAST_AHEAD - MONITOR_FAR_AHEAD_END)
}

/// How the picture follows the pull of a second sync, and how it comes back once that sync is gone:
/// the loop of the line oscillator.
///
/// MEASURED on the captures of FARSYNC on a real CTM 644 (`validation/hardware_tests/farsync`): half way
/// after three lines and there after eight, as fast to go as to come back; when a single line misses the pulse,
/// the picture still goes 6 pixels back, three lines later. Two stages of the filter, then the
/// oscillator, whose speed they change: the three numbers are fitted on 128 lines of four pictures, 0.7
/// pixel RMS. The lines after the last pulse of 45 photos of Shaker (D3, AT, AY) are drawn as well with it
/// as with what was fitted on them. (AMSpiriT Lite has one stage, half way after 2 lines.)
#[derive(Clone, Copy, Debug, Default, PartialEq)]
struct Pulled {
    /// How far the picture is from its aim, as it comes out of each stage of the filter (ticks).
    filtered: [f32; 2],
    /// The ticks a line it is going at, and where it is.
    speed: f32,
    place: f32,
}

impl Pulled {
    /// What a stage of the filter does of its way in a line.
    const FILTER: f32 = 0.769;
    /// The speed a line gains, by tick left to go, and the part of its speed it loses.
    const GAIN: f32 = 0.234;
    const LOSS: f32 = 0.769;

    /// Where the picture is, in ticks.
    fn shift(self) -> i32 {
        self.place.round() as i32
    }

    /// A line with a pull of `target` sixteenths of a tick (0: no second sync).
    fn line(&mut self, target: i32) {
        let left = target as f32 / 16.0 - self.place;
        let [first, second] = &mut self.filtered;
        *first += (left - *first) * Self::FILTER;
        *second += (*first - *second) * Self::FILTER;
        self.speed += *second * Self::GAIN - self.speed * Self::LOSS;
        self.place += self.speed;
    }

    /// [`Self::line`] for a pulse glued behind the line sync, which pulls at once, in one stage (Shaker DH
    /// B1 on CRTC 1, the photo: 7 pixels on its first line).
    fn at_once(&mut self, target: i32) {
        *self = Self::at(self.place + (target as f32 / 16.0 - self.place) * 0.375);
    }

    /// Something else has the picture at `ticks`.
    fn at(place: f32) -> Self {
        Self {
            place,
            ..Self::default()
        }
    }
}

/// `table` (x ascending) at `x`, linearly interpolated, 0 outside.
fn interpolate(table: &[(i64, i64)], x: i64) -> i64 {
    table
        .windows(2)
        .find(|pair| (pair[0].0..=pair[1].0).contains(&x))
        .map_or(0, |pair| {
            let ((x0, y0), (x1, y1)) = (pair[0], pair[1]);
            y0 + (y1 - y0) * (x - x0) / (x1 - x0)
        })
}

const HSYNC_DEBUG_COLOR: Rgb<u8> = Rgb([0, 128, 255]);
const VSYNC_DEBUG_COLOR: Rgb<u8> = Rgb([0, 64, 255]);

const HSYNC_COLOR: Rgb<u8> = Rgb([0, 0, 0]);
const VSYNC_COLOR: Rgb<u8> = Rgb([0, 0, 0]);

/// The black ink of a GT64/GT65 (0-255, see [`Monitor::with_black_level`]): a lit green, as on the
/// photo of a real GT65 showing Madness (the green of the ink black is about 15-20 % of the light
/// of a full green, read through the CRT's gamma of 2: 255 * sqrt(0.16)).
const GT65_BLACK_LEVEL: u8 = 100;

/// How a monitor's picture moves when a line has another sync pulse than its own, or none.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LineSync {
    /// The other pulses do nothing.
    Alone,
    /// As a CTM 644's (see `discriminate`).
    Ctm644,
    /// As a GT65's (see [`gt65`]).
    Gt65,
    /// As a CM14's (see [`cm14`]).
    Cm14,
    /// As a Trinitron television's (see [`trinitron`]).
    Trinitron,
    /// As that of the monitor sold with the machine it is plugged into: a CM14's on a CPC+, a
    /// CTM 644's on a CPC (see [`MonitorOf::plugged_into`]).
    OfMachine,
}

/// What a black ink is drawn at when nobody turned the knob (0-255, see [`Monitor::with_black_level`]):
/// a dark grey that is told apart from the sync, which is at 0, in the raw picture and through every
/// tube's shader (17 and 4 there for a CTM; at 8, ACE-DL's, 5 and 1: the same black to the eye). The dark
/// parts of the photographs of real CTMs are lighter still, at 3.5 % of the light of a white; this
/// is 0.9 %.
pub const DEFAULT_BLACK_KNOB: u8 = 24;

/// Which monitor the CPC is plugged into: how it takes the sync pulses and how dark its black is.
///
/// All it has of the machine is what its cable carries: the levels of R, G and B, and one sync, the
/// composite one ([`MonitorOf::receive`] makes it of the two it is given, which nothing after it
/// sees). A black ink and the Gate Array's blanking are one voltage, 0. A sync pulse is no light at
/// all, on every tube and wherever it is in the line: the picture shows where it is.
///
/// A type, not a value: [`MonitorOf`] is compiled once for each model, so what a model decides
/// costs nothing at each pixel (its constants fold, the branches of the other model are not even
/// in the code).
pub trait MonitorModel: Copy + Default + std::fmt::Debug + Send + 'static {
    /// Its name, for the interface and to tell two models apart.
    const NAME: &'static str;
    /// What the other sync pulses of a line, or none at all, do to its picture.
    const LINE_SYNC: LineSync;
    /// Its picture slides on the lines without any sync (see [`MONITOR_SILENT_RATE`]). That changes from
    /// one CTM 644 to the next.
    const SLIDES_WITHOUT_SYNC: bool = true;
    /// Syncs alternately early and late (R2 moved from line to line) nearly cancel in the line
    /// oscillator; what is left sets alternate lines this many mode 2 pixels apart. 2 on a real CTM 644
    /// for 1 usec either way (validation/hardware_tests/wobble), as in ACE-DL: Onescreen Colonies #2
    /// smooths its diagonal bars with it. The CTM of Shaker D7's photos moves less, 0.8. Of the other
    /// tubes only the GT65 was measured.
    const WOBBLE: i64 = 2;

    /// The picture it shows of a frame: its first tick after the line's start, how many ticks
    /// across, its first line and how many lines. A tube's is the CTM 644's (see
    /// [`MONITOR_FIRST_PIXEL`]): what its plastic leaves to see.
    const FIRST_PIXEL: usize = MONITOR_FIRST_PIXEL;
    const ACTIVE_PIXELS: usize = MONITOR_ACTIVE_PIXELS;
    const FIRST_LINE: usize = MONITOR_FIRST_LINE;
    const HEIGHT: usize = MONITOR_HEIGHT;
    /// A flat panel behind a digitiser, not a tube: it measures the frames and shows nothing
    /// while they are not the standard's (see [`Lcd`]).
    const FLAT_PANEL: bool = false;

    /// The level a black ink is drawn at, with the black level knob at `knob`.
    fn black_level(knob: u8) -> u8;

    /// What the tube makes of a gun's `level` (percent of the full level's voltage), as the
    /// level to store in the picture, percent too. The picture holds the square root of the
    /// light, so this is the level itself for a tube whose light is the square of its input,
    /// which is the default. Worked out once for each colour (see `pixel`), not for each pixel.
    #[inline]
    fn response(level: f32) -> f32 {
        level
    }
}

/// The CTM 644 colour monitor (and what the validation suites are measured on): RGB with a
/// separate sync, the line oscillator an LA7800 whose discriminator is pulled by the other
/// sync pulses of a line (see `discriminate`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Ctm644;

impl MonitorModel for Ctm644 {
    const NAME: &'static str = "CTM 644";
    const LINE_SYNC: LineSync = LineSync::Ctm644;

    fn black_level(knob: u8) -> u8 {
        knob
    }
}

/// No monitor in particular: the raw picture, what the beam draws, shown without a tube. The colours are
/// the Gate Array's, and the lines are where the monitor sold with the machine puts them, so the
/// deformations are those of the [`Ctm644`] on a CPC and of the [`Cm14Krusty`] on a CPC+.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Raw;

impl MonitorModel for Raw {
    const NAME: &'static str = "raw";
    const LINE_SYNC: LineSync = LineSync::OfMachine;

    fn black_level(knob: u8) -> u8 {
        Ctm644::black_level(knob)
    }
}

/// The GT64/GT65 green monitors: they take the LUM output, the sync mixed in, blacker than black,
/// where a black ink stays a lit green (only the HSYNC and VSYNC show black, on a real GT65's
/// photo of Madness, and FARSYNC's captures: the sync is much darker than the blanking beside it). Their line sync
/// is discrete (a diode-pair phase comparator and an LC oscillator, no LA7800): the other pulses of a line pull the
/// picture by where they are in it, and not at all from its middle (see [`gt65`]).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Gt65;

impl MonitorModel for Gt65 {
    const NAME: &'static str = "GT65";
    const LINE_SYNC: LineSync = LineSync::Gt65;
    /// (S&KOH again, filmed: issue 433.)
    const SLIDES_WITHOUT_SYNC: bool = false;
    /// (Half a pixel on the photo of validation/hardware_tests/wobble: straight to the eye.)
    const WOBBLE: i64 = 0;

    /// Never below its lit green.
    fn black_level(knob: u8) -> u8 {
        knob.max(GT65_BLACK_LEVEL)
    }
}

/// One CTM 644 in particular, its owner's ("Krusty"): the CTM 644's behaviour, but for the
/// lines without a sync, which do not move its picture, and the place
/// for what is measured on that monitor (validation/ctm_calibration). Photographs of it show
/// 47.3 usec of a line (3.85 before the 40 of a standard screen, 3.55 after) and 284 lines (46
/// above the 200 of a standard screen, 38 below), where the picture made here is 48 usec by 272
/// lines, a standard screen in its middle: not applied, the frame's size is one for every model.
///
/// Its half level is darker than the square law gives: bursts filmed of the calibration screens
/// (`krusty2`, read by `measure_ctm.py`) show the grey (colour 13, the three guns at half level,
/// 0.42 of the full one's voltage) at 0.11 of the white's light, with the room lit as in the
/// dark, and the half blue alone on the whole screen at 0.15 of the full blue: an exponent of
/// 2.5 for the grey and 2.2 for the blue, where the square gives 0.18. The camera's tone curve
/// is fitted (see the tool), which leaves the grey between 0.10 and 0.13: 2.35 to 2.65.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct CtmKrusty;

/// The exponent of Krusty's tube, from a gun's level to its light: see [`CtmKrusty`].
pub const KRUSTY_EXPONENT: f32 = 2.5;

impl MonitorModel for CtmKrusty {
    const NAME: &'static str = "CTM 644 (Krusty)";
    const LINE_SYNC: LineSync = Ctm644::LINE_SYNC;
    /// (S&KOH's first part, 285 lines of each frame without a sync, stands straight on it, says its owner.)
    const SLIDES_WITHOUT_SYNC: bool = false;

    fn black_level(knob: u8) -> u8 {
        Ctm644::black_level(knob)
    }

    /// The picture holds the light's square root.
    fn response(level: f32) -> f32 {
        100.0 * (level.max(0.0) / 100.0).powf(KRUSTY_EXPONENT / 2.0)
    }
}

/// The Amstrad CM14, the colour monitor of the Plus range, with the Gate Array's colours as they are:
/// what the raw picture of a CPC+ is, chosen whatever the machine. How it takes the sync pulses is
/// measured on [`Cm14Krusty`].
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Cm14;

impl MonitorModel for Cm14 {
    const NAME: &'static str = "CM14";
    const LINE_SYNC: LineSync = LineSync::Cm14;

    fn black_level(knob: u8) -> u8 {
        knob
    }
}

/// One Amstrad CM14 in particular, the colour monitor of the Plus range, of the same owner as
/// [`CtmKrusty`]. Its photographs (validation/ctm_calibration/cm14) show 47.6 usec of a line and 266
/// lines, their middle 0.3 usec to the right and 2 lines above the standard screen's: as for the
/// CTM not applied. They cannot tell how dark its half level is (the camera's tone curve is not
/// known, and too many of the colours are clipped): it is the measured CTM's until someone finds
/// out. How it takes the sync pulses is measured on it (see [`cm14`]).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Cm14Krusty;

impl MonitorModel for Cm14Krusty {
    const NAME: &'static str = "CM14 (Krusty)";
    const LINE_SYNC: LineSync = LineSync::Cm14;

    fn black_level(knob: u8) -> u8 {
        CtmKrusty::black_level(knob)
    }

    fn response(level: f32) -> f32 {
        CtmKrusty::response(level)
    }
}

/// The Amstrad MM12, the grey monitor of the Plus range. Nobody measured how it takes the sync
/// pulses: until someone does, it is given the CTM 644's (a separate sync, the other pulses of
/// a line pulling the picture) and a black ink at the knob's level. A model of its own, so what
/// is found out about it is written here and nowhere else.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Mm12;

impl MonitorModel for Mm12 {
    const NAME: &'static str = "MM12";
    const LINE_SYNC: LineSync = Ctm644::LINE_SYNC;

    fn black_level(knob: u8) -> u8 {
        knob
    }
}

/// A Sony Trinitron television on the CPC's RGB output. Nobody measured one: how it takes the sync is
/// worked out from the diagram of a set of the CPC's years (see [`trinitron`]).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Trinitron;

impl MonitorModel for Trinitron {
    const NAME: &'static str = "Trinitron";
    const LINE_SYNC: LineSync = LineSync::Trinitron;
    const SLIDES_WITHOUT_SYNC: bool = false;

    fn black_level(knob: u8) -> u8 {
        knob
    }
}

/// An Atari colour monitor on the CPC's RGB output: the CTM 644's behaviour until its own is
/// measured (see [`Mm12`]).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct AtariColor;

impl MonitorModel for AtariColor {
    const NAME: &'static str = "Atari colour";
    const LINE_SYNC: LineSync = Ctm644::LINE_SYNC;

    fn black_level(knob: u8) -> u8 {
        knob
    }
}

/// A flat panel on the CPC's RGB output, through what digitises a 15 kHz picture for it (a
/// television's SCART input, a converter to HDMI, a capture rig). Not a tube:
///
/// - It samples the window of the 625-line standard, 52 usec of each line and 288 lines of each
///   frame, where a tube's plastic leaves 48 usec and 272 lines to see: the whole of what the
///   Gate Array does not blank is in it (50 usec, 287 lines), with a strip of the blanking on the
///   left, on the right and above. Nothing is bent and nothing is hidden.
/// - It has no line oscillator the other sync pulses of a line could pull: an HSYNC in the
///   middle of the screen is the black the Gate Array sends, with a thin dim line where its
///   pulse starts ([`LCD_SYNC_EDGE`]), and the lines around it stay where they are (the capture of Horny
///   Bytes Lovers at Revision 2026).
/// - It measures each frame and shows a black screen while they are not the standard's: see
///   [`LCD_FRAME_TOLERANCE_TICKS`] and [`LCD_RELOCK_FRAMES`].
///
/// The line sync is followed as the tubes follow it (the CTM 644's phase detector), for want of
/// a measure of a digitiser's.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Lcd;

impl MonitorModel for Lcd {
    const NAME: &'static str = "LCD";
    const LINE_SYNC: LineSync = LineSync::Alone;
    // the unblanked picture is 12 ticks left of the CTM's and 6 lines above (800 ticks from tick
    // 135 of the line, 287 lines from line 25 of the frame, on the firmware's screen): the
    // standard's window begins 1.5 usec before it, and here one line above
    const FIRST_PIXEL: usize = MONITOR_FIRST_PIXEL - 36;
    const ACTIVE_PIXELS: usize = 52 * 16;
    const FIRST_LINE: usize = MONITOR_FIRST_LINE - 7;
    const HEIGHT: usize = 288;
    const FLAT_PANEL: bool = true;

    /// Darker than a tube's.
    fn black_level(knob: u8) -> u8 {
        knob / 3
    }
}

/// A flat panel takes a frame for the standard's when it lasts 312 lines of 64 usec within this
/// (ticks): a little more than half a line, which the two fields of an interlaced picture differ
/// by. A frame of 311 or 313 lines is not.
pub const LCD_FRAME_TOLERANCE_TICKS: u64 = 36 * 16;
/// The frames a flat panel stays black once a frame was not the standard's: 2.4 s, then the
/// picture is back at once, whole. Measured on the capture of *Can Robots Take Control?* at
/// Revision 2026, on what the demo does on a CRTC 1: a single frame of 313 lines under a steady
/// grey screen is 120 or 121 black frames in the capture (three times), and the black of the
/// demo's own changes of screen is stretched to that. A frame that is not the standard's while
/// the screen is black starts the count again. Stricter than that rig: four single frames of 311
/// lines of the demo (emulated seconds 6.7, 178.3, 254.8 and 329.5 after `RUN"CRTC"`) leave the
/// capture's picture on, and whether the rig lets them through or the real CRTC 1 makes them 312
/// lines is not known.
pub const LCD_RELOCK_FRAMES: u32 = 120;
/// The frames a flat panel still shows after the one that was not the standard's, before it goes
/// black (the same capture: the picture is cut two or three frames after the odd one).
pub const LCD_MUTE_DELAY_FRAMES: u32 = 2;

/// What a flat panel's digitiser shows of a sync pulse in the screen: a thin dim line, a little
/// after the pulse starts. Measured on the capture of Horny Bytes Lovers at Revision 2026, whose
/// HSYNCs in the screen are 2 usec: each is such a line, 32 ticks after its black begins, about
/// two samples wide and of this colour, in a staircase down the still picture as the demo moves
/// the pulse a microsecond at a time, and one at each end of the box around the "B". The Gate
/// Array sends a spike for them (see its `monitor_sync`), 26 ticks after the black begins with a
/// CRTC 0: the ticks left are what the digitiser takes to find a sync more than to show a
/// colour. An HSYNC shorter than 2 usec gives no pulse, and no line. The line's own HSYNC has
/// its own, left of the picture.
const LCD_SYNC_EDGE: Rgb<u8> = Rgb([38, 44, 28]);
const LCD_SYNC_EDGE_AT: u32 = 6;
const LCD_SYNC_EDGE_TICKS: u32 = 2;

/// What a monitor keeps of a frame besides its visible picture: a type too (see
/// [`MonitorModel`]), so a monitor that keeps nothing more has no test of it at each pixel.
pub trait FullFrame: Default + Send + 'static {
    /// The whole frames are kept.
    const KEPT: bool;

    /// The beam draws `pixel` at tick `x` of line `line`.
    fn put(&mut self, x: u32, line: u32, pixel: Rgb<u8>);
    /// The frame ended: the one drawn becomes the last one.
    fn end(&mut self);
    /// The last whole frame drawn.
    fn done(&self) -> Option<&RgbImage>;
    /// The whole frame being drawn: black where the beam has not been yet.
    fn drawing(&self) -> Option<&RgbImage>;
}

/// Only the visible picture is kept.
#[derive(Clone, Copy, Debug, Default)]
pub struct Cropped;

impl FullFrame for Cropped {
    const KEPT: bool = false;

    #[inline(always)]
    fn put(&mut self, _: u32, _: u32, _: Rgb<u8>) {}
    fn end(&mut self) {}
    fn done(&self) -> Option<&RgbImage> {
        None
    }
    fn drawing(&self) -> Option<&RgbImage> {
        None
    }
}

/// The whole frames as well: every tick of every line, sync and borders included,
/// [`FULL_FRAME_WIDTH`] by [`FULL_FRAME_HEIGHT`] in the beam's own coordinates
/// ([`MonitorOf::beam`]) - AMSpiriT's physical video buffer. For debuggers; costs a second
/// picture drawn.
#[derive(Debug, Clone)]
pub struct Whole {
    drawing: RgbImage,
    done: Option<RgbImage>,
}

impl Default for Whole {
    fn default() -> Self {
        Whole {
            drawing: RgbImage::new(FULL_FRAME_WIDTH, FULL_FRAME_HEIGHT),
            done: None,
        }
    }
}

impl FullFrame for Whole {
    const KEPT: bool = true;

    #[inline(always)]
    fn put(&mut self, x: u32, line: u32, pixel: Rgb<u8>) {
        self.drawing.put_pixel(x, line, pixel);
    }

    fn end(&mut self) {
        // The two buffers swap: the one drawn becomes the last frame,
        // the older one is blanked and drawn next.
        let done = self
            .done
            .get_or_insert_with(|| RgbImage::new(FULL_FRAME_WIDTH, FULL_FRAME_HEIGHT));
        std::mem::swap(&mut self.drawing, done);
        self.drawing.fill(0);
    }

    fn done(&self) -> Option<&RgbImage> {
        self.done.as_ref()
    }

    fn drawing(&self) -> Option<&RgbImage> {
        Some(&self.drawing)
    }
}

/// The raw picture, what a monitor shows of it only: that of the tests and of the validation suites.
pub type Monitor = MonitorOf<Raw>;
/// A GT64/GT65.
pub type GreenMonitor = MonitorOf<Gt65>;
/// The raw picture, its whole frames (the debug server's).
pub type ExactMonitor = MonitorOf<Raw, Whole>;

/// A monitor of model `M` (see [`MonitorModel`]) that keeps `F` of its frames (see
/// [`FullFrame`]). Whoever does not know the model at compile time holds it as a
/// [`AnyMonitor`].
pub struct MonitorOf<M: MonitorModel, F: FullFrame = Cropped> {
    /// What has been drawn since the last vertical synchronisation.
    texture: RgbImage,
    /// The last whole frame, until taken.
    frame: Option<RgbImage>,
    /// The whole frames, sync and borders included, when kept (see [`Whole`]).
    full: F,
    /// What the beam started since it was last asked (see `VideoOut::take_beam_starts`).
    beam_starts: crate::video_out::BeamStarts,
    /// When the last line told there started.
    line_told_at: u64,
    /// Beam position: ticks since the last line start; lines since the last
    /// frame start.
    x: usize,
    line: usize,
    /// Ticks the HSYNC/VSYNC input has been high.
    hsync_run: usize,
    /// The HSYNC pulse running began where the line oscillator listens: it blanks the beam
    hsync_listened: bool,
    /// The frame oscillator's sync separator: an integrator charged while the sync is active and
    /// discharged as fast while it is not (see `MONITOR_MIN_VSYNC_TICKS`).
    vsync_level: usize,
    /// The VSYNC pulse has already restarted the frame.
    vsync_seen: bool,
    /// The line oscillator follows the HSYNC pulses; counts the lines it ran
    /// free since.
    locked: bool,
    free_lines: usize,
    /// A VSYNC has been seen at least once: only then a frame is whole.
    synchronised: bool,
    /// The line oscillator went round (free) since the last accepted sync
    ran_free: bool,
    /// Lines left in which a small phase error is still followed (a correction is going on)
    pll_active: u32,
    pll_rem: i64,
    /// The phase errors of the last line sync and of the one before it (ticks)
    pll_error: i64,
    pll_error_before: i64,
    /// ticks the pulse's end is ahead of the middle-referenced position (see `follow_sync`)
    sync_adj: i64,
    /// The width of the line sync just come goes through the discriminator's loop (see `loop_follows_width`).
    width_in_loop: bool,
    /// Ticks the beam still waits before the next line starts (a sync that came early)
    hold: usize,
    /// A sync pulse ended, or is running, in the line being drawn.
    pulse_in_line: bool,
    silent: SilentDrift,
    /// Ticks since the beginning of time, to date the sync pulses.
    now: u64,
    /// The other sync pulses (start, width) seen since the last line sync.
    pulses: Vec<(u64, i32)>,
    /// Start of the last line sync.
    last_sync_start: Option<u64>,
    /// How far (ticks, + = right) the second-sync discriminator holds the picture.
    shift: i32,
    /// Line syncs in a row preceded by a train of syncs, and its pull (see
    /// [`MONITOR_TRAIN_RESPONSE`]).
    train_lines: usize,
    train_pull: i32,
    /// How far the picture has crept with a late second sync, 1/256 tick (see
    /// [`MONITOR_CREEP_RATE`]).
    creep: i32,
    /// The first stage of its return (see [`MONITOR_CREEP_BACK`]).
    creep_aiming: i32,
    /// The creeping is that of a second sync inside the line sync's complex: the next frame starts
    /// it again (see [`MONITOR_NEAR_CREEP_GAIN`]).
    creep_restarts: bool,
    /// When the last sync of more than [`MONITOR_MIN_HSYNC_TICKS`] ended.
    long_sync_at: u64,
    /// Where a second sync has pulled the picture at the last line sync: the beam follows it
    /// from the next line (the pulses the discriminator looks at come after the flyback).
    pulled: Pulled,
    /// The same on a GT65.
    gt65: gt65::Bend,
    /// The same on a Trinitron.
    trinitron: trinitron::Bend,
    /// Where the picture of a CM14 is, which has a way of its own.
    bend: cm14::Bend,
    /// The machine is a CPC+ (see [`Self::plugged_into`]).
    plus: bool,
    /// The knobs on the back of the monitor (`with_holds`): -100 to 100, 0 the set position.
    hhold: i8,
    vhold: i8,
    /// Free-running period of the line oscillator (ticks) and of the frame oscillator (lines), and
    /// the line from which the frame oscillator listens to a VSYNC: what the knobs make of them.
    line_length: usize,
    frame_lines: usize,
    vsync_window_lines: usize,
    /// What a sync pulse is drawn with (0 but for [`Self::debug`]): one longer than a line's, and another.
    long_sync_color: Rgb<u8>,
    sync_color: Rgb<u8>,
    /// When the frame oscillator last restarted (`now` ticks).
    frame_t0: u64,
    /// How long the last two frames lasted (ticks), the last one second; 0: not known.
    frame_lengths: [u64; 2],
    /// Level (0-255) the beam draws a black ink at: see [`Monitor::with_black_level`].
    black_level: u8,
    /// The monitor plugged in.
    model: std::marker::PhantomData<M>,
    /// Brightness curve of the 256 levels, see [`Monitor::with_brightness`] (`None`: as is).
    brightness: Option<Box<[u8; 256]>>,
    /// The last levels converted (their bits) and their pixel: the levels change far less
    /// often than every tick.
    last_levels: Option<([u32; 3], Rgb<u8>)>,
    /// A frame given back ([`Monitor::recycle`]), drawn next instead of a new one.
    spare: Option<RgbImage>,
    /// Where each line started, for tools that look for beam jumps ([`Monitor::log_beam`]).
    beam_log: Option<Vec<BeamLine>>,
    /// A flat panel's ([`MonitorModel::FLAT_PANEL`]): the frames still shown before it goes
    /// black, and the frames it stays black. It starts black, as when its input is chosen.
    mute_in: u32,
    muted: u32,
    /// A flat panel's: the ticks since the last sync pulse started (see `LCD_SYNC_EDGE`).
    since_pulse: u32,
}

/// One line of the beam log ([`Monitor::log_beam`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct BeamLine {
    /// The monitor's line in its frame.
    pub line: usize,
    /// When the line's first pixel is drawn (ticks since the beginning of time).
    pub start: u64,
    /// The discriminator's offset of the picture on that line (ticks, + = right).
    pub shift: i32,
    /// The line began on a sync pulse's end (else the oscillator ran out).
    pub on_sync: bool,
    /// The phase error of that sync (ticks, - = early) and whether it was followed.
    pub error: i64,
    pub followed: bool,
    /// The width of the pulse that ended the line before (ticks), where the beam was then, and
    /// whether the line oscillator was locked.
    pub pulse: usize,
    pub x_before: usize,
    pub locked: bool,
}

impl<M: MonitorModel, F: FullFrame> Default for MonitorOf<M, F> {
    fn default() -> Self {
        Self::with_colors(VSYNC_COLOR, HSYNC_COLOR)
    }
}

/// The board's picture on the monitor: each tick, or a row of them at the precision of a NOP.
impl<M: MonitorModel, F: FullFrame> crate::video_out::sealed::Sealed for MonitorOf<M, F> {}

impl<M: MonitorModel, F: FullFrame> crate::video_out::VideoOut for MonitorOf<M, F> {
    #[inline(always)]
    fn tick(&mut self, (levels, sync): (RgbLevels, Sync)) {
        self.receive(levels, sync);
    }

    #[inline(always)]
    fn take_beam_starts(&mut self) -> crate::video_out::BeamStarts {
        std::mem::take(&mut self.beam_starts)
    }

    #[inline(always)]
    fn machine(&mut self, plus: bool) {
        self.plugged_into(plus);
    }

    // SHORTCUT: only at the precision of a NOP, never on the ticks.
    #[inline(always)]
    fn shortcut_row(&mut self, permit: Shortcuts, row: &[RgbLevels], sync: Sync) {
        self.shortcut_receive_row(permit, row, sync);
    }

    // SHORTCUT: only at the precision of a NOP, never on the ticks.
    #[inline(always)]
    fn shortcut_run(&mut self, permit: Shortcuts, levels: RgbLevels, ticks: usize, sync: Sync) {
        self.shortcut_receive_run(permit, levels, ticks, sync);
    }

    // SHORTCUT: only at the precision of a NOP, never on the ticks.
    #[inline(always)]
    fn shortcut_frame_may_end(&self, _permit: Shortcuts, ticks: usize, sync: Sync) -> bool {
        // (the frame oscillator's pulse long enough; those of a pulse just over are a row at
        // most)
        let pulse = sync.hsync != sync.vsync || ticks <= 16;
        let on_a_vsync =
            pulse && !self.vsync_seen && self.vsync_level + ticks > MONITOR_MIN_VSYNC_TICKS;
        // (or none came: see where `receive_impl` sets the line)
        let line_starts = self.now + ticks as u64 - self.frame_t0 + MONITOR_ROW_PHASE_TICKS;
        on_a_vsync || line_starts >= (self.frame_lines * RASTER_LINE_LENGTH) as u64
    }
}

impl<M: MonitorModel, F: FullFrame> MonitorOf<M, F> {
    /// The machine whose picture comes is a CPC+, or a CPC: the raw picture has the deformations of its
    /// monitor (see [`LineSync::OfMachine`]). A machine that runs with its picture on this monitor
    /// says it itself; for who hands over the ticks ([`Self::receive`]) to say.
    #[inline(always)]
    pub fn plugged_into(&mut self, plus: bool) {
        if self.plus != plus {
            self.plus = plus;
            if M::LINE_SYNC == LineSync::OfMachine {
                self.bend = cm14::Bend::default();
                self.train_lines = 0;
                self.shift = 0;
            }
        }
    }

    #[inline(always)]
    fn bends_as_cm14(&self) -> bool {
        match M::LINE_SYNC {
            LineSync::Cm14 => true,
            LineSync::OfMachine => self.plus,
            LineSync::Alone | LineSync::Ctm644 | LineSync::Gt65 | LineSync::Trinitron => false,
        }
    }

    /// A line sync that gets narrower or wider moves its middle, which the line oscillator goes by. On
    /// the monitors whose loop was measured, that move goes through the same loop as the pull of the other
    /// pulses: Onescreen Colonies #1 leaves its extra pulse out for two lines and narrows their sync
    /// by 1 usec, the one makes up for the other, and the picture stays nearly straight on a real CTM 644
    /// (validation/hardware_tests/onescreen1).
    ///
    /// Only while such a pulse pulls (`pulling`), and for a sync the monitor takes at once: with nothing but
    /// the line's own syncs the picture follows their width more slowly (HSYNCPOS on a real CTM 644), and the
    /// 1 usec ones of Shaker D3 are placed otherwise (its photos).
    fn loop_follows_width(&self, width: i64, pulling: bool) -> bool {
        if !pulling || width < MONITOR_MIN_HSYNC_TICKS as i64 {
            return false;
        }
        match M::LINE_SYNC {
            LineSync::Ctm644 | LineSync::Gt65 => true,
            LineSync::OfMachine => !self.plus,
            LineSync::Alone | LineSync::Cm14 | LineSync::Trinitron => false,
        }
    }

    fn with_colors(long_sync_color: Rgb<u8>, sync_color: Rgb<u8>) -> Self {
        MonitorOf {
            texture: RgbImage::new(M::ACTIVE_PIXELS as u32, M::HEIGHT as u32),
            frame: None,
            full: F::default(),
            beam_starts: Default::default(),
            line_told_at: 0,
            x: 0,
            line: 0,
            hsync_run: 0,
            hsync_listened: true,
            vsync_level: 0,
            vsync_seen: false,
            locked: false,
            free_lines: 0,
            synchronised: false,
            ran_free: false,
            pll_active: 0,
            pll_rem: 0,
            pll_error: 0,
            pll_error_before: 0,
            sync_adj: 0,
            width_in_loop: false,
            hold: 0,
            pulse_in_line: false,
            silent: SilentDrift::default(),
            now: 0,
            pulses: Vec::new(),
            last_sync_start: None,
            shift: 0,
            train_lines: 0,
            train_pull: 0,
            creep: 0,
            creep_aiming: 0,
            creep_restarts: false,
            long_sync_at: 0,
            pulled: Pulled::default(),
            gt65: gt65::Bend::default(),
            trinitron: trinitron::Bend::default(),
            bend: cm14::Bend::default(),
            plus: false,
            hhold: 0,
            vhold: 0,
            line_length: RASTER_LINE_LENGTH,
            frame_lines: MONITOR_FREE_RUN_LINES,
            vsync_window_lines: MONITOR_VSYNC_WINDOW_START_LINES,
            long_sync_color,
            sync_color,
            frame_t0: 0,
            frame_lengths: [0; 2],
            black_level: 0,
            model: std::marker::PhantomData,
            brightness: None,
            last_levels: None,
            spare: None,
            beam_log: None,
            mute_in: 0,
            muted: if M::FLAT_PANEL { LCD_RELOCK_FRAMES } else { 0 },
            since_pulse: u32::MAX,
        }
    }

    /// The H-hold and V-hold knobs of the monitor, -100 to 100 (0: the position the monitor is set
    /// at, where every CPC picture is steady). H-hold detunes the line oscillator: the picture
    /// shifts sideways as the sync pulls the oscillator, and tears when it cannot (near the ends of
    /// the scale); V-hold detunes the frame oscillator: below about -60 it restarts the picture before
    /// the VSYNC comes and the picture rolls.
    pub fn with_holds(mut self, hhold: i8, vhold: i8) -> Self {
        self.hhold = hhold.clamp(-100, 100);
        self.vhold = vhold.clamp(-100, 100);
        self.line_length = (RASTER_LINE_LENGTH as i64
            + i64::from(self.hhold) * MONITOR_HHOLD_TICKS / 100)
            as usize;
        self.frame_lines = (MONITOR_FREE_RUN_LINES as i64
            + i64::from(self.vhold) * MONITOR_VHOLD_LINES / 100)
            as usize;
        // the frame oscillator listens to a VSYNC late in its period: the later, the higher the knob is
        // (a frame is 312 lines: from about +60 the VSYNC comes too early to be heard and the picture rolls)
        self.vsync_window_lines = (MONITOR_VSYNC_WINDOW_START_LINES as i64
            + i64::from(self.vhold.max(0)) * MONITOR_VHOLD_WINDOW_LINES / 100)
            .clamp(20, 600) as usize;
        self
    }

    /// The H-hold and V-hold knobs.
    pub fn holds(&self) -> (i8, i8) {
        (self.hhold, self.vhold)
    }

    /// A monitor whose black ink is drawn at `level` (0-255, the other
    /// levels scaled between it and white) instead of 0. On a real tube the
    /// black of an ink is a dark grey, while the beam is cut during the
    /// horizontal and vertical blanking and the sync pulses: blacker than
    /// black. Raising the black level keeps them apart in the picture (what
    /// is not drawn, blanking and sync stay 0). The default is 0, which the
    /// tests and the debug API's pictures rely on.
    pub fn with_black_level(mut self, level: u8) -> Self {
        self.black_level = level;
        self.last_levels = None;
        self
    }

    /// A monitor whose picture is brighter (up to 100) or darker (down to -100) than it is, 0
    /// leaving it as is. Brighter: a gamma curve of the levels (down to 1/1.6), so the greys rise
    /// while black and a full level stay where they are (nothing is brighter than full). Darker:
    /// the same curve the other way, and the whole range scaled down to 60 % at -100, a full
    /// yellow included. Neither end goes too far. What is not drawn (blanking, sync) stays 0.
    pub fn with_brightness(mut self, brightness: i8) -> Self {
        self.brightness = (brightness != 0).then(|| {
            let knob = f32::from(brightness.clamp(-100, 100)) / 100.0;
            let gamma = 1.6f32.powf(-knob);
            let gain = 1.0 - 0.4 * (-knob).max(0.0);
            let mut curve = Box::new([0u8; 256]);
            for (level, out) in curve.iter_mut().enumerate() {
                *out = (255.0 * gain * (level as f32 / 255.0).powf(gamma)).round() as u8;
            }
            curve
        });
        self.last_levels = None;
        self
    }

    /// Keep where each line starts from now on (see [`BeamLine`]), for [`Self::take_beam_log`].
    pub fn log_beam(&mut self) {
        self.beam_log.get_or_insert_with(Vec::new);
    }

    /// The lines logged since the last call (see [`Self::log_beam`]).
    pub fn take_beam_log(&mut self) -> Vec<BeamLine> {
        self.beam_log.as_mut().map(std::mem::take).unwrap_or_default()
    }

    /// Give back a frame of [`Self::take_frame`] that is no longer needed: a later frame is drawn
    /// in it rather than in a newly allocated one.
    pub fn recycle(&mut self, frame: RgbImage) {
        if frame.dimensions() == (M::ACTIVE_PIXELS as u32, M::HEIGHT as u32) {
            self.spare = Some(frame);
        }
    }

    /// The pixel of `rgb`, the last one's again when the levels did not change.
    fn pixel(&mut self, rgb: RgbLevels) -> Rgb<u8> {
        let bits = [rgb.r().to_bits(), rgb.g().to_bits(), rgb.b().to_bits()];
        match self.last_levels {
            Some((last, pixel)) if last == bits => pixel,
            _ => {
                let mut pixel = pixel_of::<M>(rgb, self.black_level);
                if let Some(curve) = &self.brightness {
                    for channel in &mut pixel.0 {
                        *channel = curve[usize::from(*channel)];
                    }
                }
                self.last_levels = Some((bits, pixel));
                pixel
            }
        }
    }

    /// Generate a debug monitor that colours the sync: the line's pulses, and a longer one (a frame's)
    pub fn debug() -> Self {
        Self::with_colors(VSYNC_DEBUG_COLOR, HSYNC_DEBUG_COLOR)
    }

    /// Where the beam is: (tick in the line, 16 per usec - so 1024 per 64
    /// usec line; line since the frame started). The picture's pixel
    /// (`x`, `y`) is beam (`x + crop_x`, `y + crop_y`), see
    /// [`Self::crop_origin`].
    pub fn beam(&self) -> (usize, usize) {
        (self.x, self.line)
    }

    /// The picture's pixel (`x`, `y`) of the frame being drawn, if the beam drew it already
    /// (`None`: it is still to come in this frame, or out of the picture).
    pub fn drawn_pixel(&self, x: usize, y: usize) -> Option<image::Rgb<u8>> {
        if x >= M::ACTIVE_PIXELS || y >= M::HEIGHT {
            return None;
        }
        let (crop_x, crop_y) = self.crop_origin();
        // above the picture: the frame starts, nothing drawn yet
        let beam_y = self.line.checked_sub(crop_y)?;
        let beam_x = self.x as isize - crop_x;
        let drawn = y < beam_y || (y == beam_y && (x as isize) < beam_x);
        drawn.then(|| *self.texture.get_pixel(x as u32, y as u32))
    }

    /// The beam position (tick in the line, line since the frame started, as [`Self::beam`]) that
    /// draws the picture's point at (`x`, `y`), fractions of its width and height.
    pub fn beam_at(&self, x: f32, y: f32) -> Option<(usize, usize)> {
        if !(0.0..1.0).contains(&x) || !(0.0..1.0).contains(&y) {
            return None;
        }
        let (crop_x, crop_y) = self.crop_origin();
        let pixel_x = (x * M::ACTIVE_PIXELS as f32) as isize;
        let pixel_y = (y * M::HEIGHT as f32) as usize;
        let tick = (pixel_x + crop_x).clamp(0, RASTER_LINE_LENGTH as isize - 1) as usize;
        Some((tick, pixel_y + crop_y))
    }

    /// Where the picture starts in beam coordinates (the first pixel of the
    /// visible area: the image's (0, 0)).
    pub fn crop_origin(&self) -> (isize, usize) {
        (
            M::FIRST_PIXEL as isize - self.shift as isize,
            M::FIRST_LINE,
        )
    }

    /// The last whole frame drawn, if kept.
    pub fn full_frame(&self) -> Option<&RgbImage> {
        self.full.done()
    }

    /// The whole frame being drawn, if kept: black where the beam has not
    /// been yet.
    pub fn full_frame_in_progress(&self) -> Option<&RgbImage> {
        self.full.drawing()
    }

    /// The visible picture being drawn: black where the beam has not been
    /// yet.
    pub fn image_in_progress(&self) -> &RgbImage {
        &self.texture
    }

    /// What a paused machine shows (the debugger stopped it): from the top left to the beam,
    /// the frame being drawn; after it, `previous` (the last whole frame); and the beam's place:
    /// a vertical line at its column, a horizontal one at its line and a small square where they
    /// cross, in magenta (no CPC ink is that bright), as cpclib's VS Code frame view draws it. A
    /// beam outside the picture (in the borders and syncs the monitor does not show) has its
    /// line dashed on the edge it is beyond.
    pub fn paused_picture(&self, previous: Option<&RgbImage>) -> RgbImage {
        let (x, line) = self.beam();
        let (crop_x, crop_y) = self.crop_origin();
        let column = x as isize - crop_x;
        let row = line as isize - crop_y as isize;
        let drawing = &self.texture;
        let mut out = match previous.filter(|p| p.dimensions() == drawing.dimensions()) {
            Some(previous) => {
                let mut out = previous.clone();
                let width = drawing.width() as usize * 3;
                // the whole rows above the beam, then its row up to it
                let above = row.clamp(0, drawing.height() as isize) as usize;
                out.as_mut()[..above * width].copy_from_slice(&drawing.as_raw()[..above * width]);
                if (0..drawing.height() as isize).contains(&row) {
                    let start = above * width;
                    let end = start + column.clamp(0, drawing.width() as isize) as usize * 3;
                    out.as_mut()[start..end].copy_from_slice(&drawing.as_raw()[start..end]);
                }
                out
            }
            None => drawing.clone(),
        };
        let (width, height) = out.dimensions();
        const MAGENTA: [u8; 3] = [255, 0, 255];
        // 80 % magenta over the picture
        let mark = |pixel: &mut image::Rgb<u8>| {
            for (channel, magenta) in pixel.0.iter_mut().zip(MAGENTA) {
                *channel = ((u16::from(*channel) + 4 * u16::from(magenta)) / 5) as u8;
            }
        };
        // off the picture: the line on the edge it is beyond, dashed
        let shown_column = column.clamp(0, width as isize - 2);
        let shown_row = row.clamp(0, height as isize - 1);
        let column_dashed = shown_column != column;
        let row_dashed = shown_row != row;
        let dash = |i: u32| i % 8 < 4;
        // the column 2 pixels wide: a pixel is a 16th of a microsecond
        let on_column = |x: isize| (shown_column..=shown_column + 1).contains(&x);
        for x in [shown_column, shown_column + 1] {
            for y in 0..height {
                if !column_dashed || dash(y) {
                    mark(out.get_pixel_mut(x as u32, y));
                }
            }
        }
        for x in 0..width {
            if !on_column(x as isize) && (!row_dashed || dash(x)) {
                mark(out.get_pixel_mut(x, shown_row as u32));
            }
        }
        // the square on the beam, solid
        for y in shown_row - 2..=shown_row + 2 {
            for x in shown_column - 2..=shown_column + 3 {
                if (0..width as isize).contains(&x) && (0..height as isize).contains(&y) {
                    *out.get_pixel_mut(x as u32, y as u32) = image::Rgb(MAGENTA);
                }
            }
        }
        out
    }

    /// Whether a whole frame is waiting to be taken.
    #[cfg(test)]
    pub(crate) fn is_frame_complete(&self) -> bool {
        self.frame.is_some()
    }

    /// The picture being drawn (or, once a frame is complete, the one just
    /// drawn until the beam starts the next).
    pub fn image(&self) -> &RgbImage {
        self.frame.as_ref().unwrap_or(&self.texture)
    }

    /// Whether [`Self::take_frame`] has one to give.
    #[inline(always)]
    pub fn has_frame(&self) -> bool {
        self.frame.is_some()
    }

    /// The last whole frame seen, if any (consumed).
    pub fn take_frame(&mut self) -> Option<RgbImage> {
        self.frame.take()
    }

    /// Handle the information sent from the CPC by the GA, one 16MHz tick.
    pub fn receive(&mut self, rgb: RgbLevels, sync: Sync) {
        self.receive_impl::<true>(rgb, sync);
    }

    /// Whether the next tick, with the composite `sync`, is in the common interval between two pulses, inside
    /// its line: it changes no sync or oscillator state.
    #[inline(always)]
    fn is_between_pulses(&self, sync: bool) -> bool {
        !sync
            && self.hsync_run == 0
            && self.vsync_level == 0
            && self.x < self.line_length
            && self.hold == 0
    }

    /// The time of a tick between two pulses (the beam is moved by what paints it).
    #[inline(always)]
    fn pass_between_pulses(&mut self) {
        self.vsync_seen = false;
        self.now += 1;
    }

    /// Where the beam is in the texture: its line and its pixel in the line, either of which
    /// may be off the picture (the pixel on its left too).
    #[inline(always)]
    fn beam_pixel(&self) -> (usize, isize) {
        let (mut line, mut at) = (self.line, self.x as isize + self.shift as isize);
        // (a CM14's picture, or a Trinitron's, may be locked on another pulse, half a line away: what goes past the end
        // of a line is at the start of the next one. That is during the flyback, never seen)
        if matches!(
            M::LINE_SYNC,
            LineSync::Cm14 | LineSync::OfMachine | LineSync::Trinitron
        ) {
            let length = RASTER_LINE_LENGTH as isize;
            if at >= length {
                (line, at) = (line + 1, at - length);
            } else if at < 0 {
                (line, at) = (line.wrapping_sub(1), at + length);
            }
        }
        (line.wrapping_sub(M::FIRST_LINE), at - M::FIRST_PIXEL as isize)
    }

    /// The colour a tick paints: the picture's, or none where the composite `sync` is active (`edge`:
    /// a flat panel's, see `LCD_SYNC_EDGE`).
    #[inline(always)]
    fn colour_painted(&mut self, rgb: RgbLevels, edge: bool, sync: bool) -> Rgb<u8> {
        if edge {
            LCD_SYNC_EDGE
        } else if sync && self.hsync_run > MONITOR_HPULSE_MAX {
            self.long_sync_color
        } else if sync && (!M::FLAT_PANEL || self.hsync_listened) {
            self.sync_color
        } else {
            self.pixel(rgb)
        }
    }

    /// The next ticks, with `sync`, painted at once where each of them only moves the beam and
    /// the counts of the sync ([`Self::receive`]'s own way otherwise), on a monitor that only
    /// paints them there (no train of syncs, no flat panel, no full frame kept): one tick for
    /// each of `row`, or `ticks` of them (16 at most) that all show `row[0]`. False: nothing
    /// was done, the ticks are to be received one by one.
    ///
    /// Such ticks are inside their line, the oscillator not held, and either:
    ///
    /// - between two pulses, the last one's end seen (what is left of its level for the frame
    ///   oscillator runs down);
    /// - inside a pulse that has started, and that starts no frame in them.
    ///
    /// SHORTCUT: only at the precision of a NOP, never on the ticks.
    #[inline(always)]
    fn shortcut_paint_between_pulses(
        &mut self,
        _permit: Shortcuts,
        row: &[RgbLevels],
        ticks: usize,
        sync: Sync,
    ) -> bool {
        // (the composite sync, see `receive_impl`)
        let pulse = sync.hsync != sync.vsync;
        if ticks > 16
            || self.hold != 0
            || self.x + ticks > self.line_length
            || (self.hsync_run == 0) == pulse
            || !(self.vsync_seen || self.vsync_level + ticks <= MONITOR_MIN_VSYNC_TICKS)
            || self.train_lines != 0
            || M::FLAT_PANEL
            || F::KEPT
        {
            return false;
        }
        if pulse {
            self.hsync_run += ticks;
            self.vsync_level += ticks;
        } else {
            self.vsync_level = self.vsync_level.saturating_sub(ticks);
            if self.vsync_level == 0 {
                self.vsync_seen = false;
            }
        }
        self.now += ticks as u64;
        let (y, first) = self.beam_pixel();
        self.x += ticks;
        let from = first.clamp(0, M::ACTIVE_PIXELS as isize);
        let to = (first + ticks as isize).clamp(0, M::ACTIVE_PIXELS as isize);
        if y >= M::HEIGHT || from >= to {
            return true;
        }
        // (the colours first, then the texture once)
        let (skipped, shown) = ((from - first) as usize, (to - from) as usize);
        let mut colours = [[0u8; 3]; 16];
        if row.len() == 1 {
            colours = [self.colour_painted(row[0], false, pulse).0; 16];
        } else {
            // (a pixel lasts several ticks in most modes)
            let mut last = (
                row[skipped],
                self.colour_painted(row[skipped], false, pulse).0,
            );
            for (colour, &levels) in colours[..shown].iter_mut().zip(&row[skipped..]) {
                if levels != last.0 {
                    last = (levels, self.colour_painted(levels, false, pulse).0);
                }
                *colour = last.1;
            }
        }
        let at = (y * M::ACTIVE_PIXELS + from as usize) * 3;
        let texture: &mut [u8] = &mut self.texture;
        let texture = &mut texture[at..at + shown * 3];
        // (a row is a whole microsecond, or the quarters of one an instruction ended in: each
        // a copy of a known size)
        #[inline(always)]
        fn put<const PIXELS: usize>(texture: &mut [u8], colours: &[[u8; 3]; 16]) {
            let colours: &[[u8; 3]; PIXELS] = colours[..PIXELS].try_into().expect("16 at most");
            texture.copy_from_slice(colours.as_flattened());
        }
        match shown {
            16 => put::<16>(texture, &colours),
            12 => put::<12>(texture, &colours),
            8 => put::<8>(texture, &colours),
            4 => put::<4>(texture, &colours),
            _ => texture.copy_from_slice(colours[..shown].as_flattened()),
        }
        true
    }

    /// Ticks in a row with the same syncs: [`Self::receive`] for each of them.
    ///
    /// SHORTCUT: only at the precision of a NOP, never on the ticks.
    #[inline]
    pub fn shortcut_receive_row(&mut self, permit: Shortcuts, row: &[RgbLevels], sync: Sync) {
        if row.len() < 2 || !self.shortcut_paint_between_pulses(permit, row, row.len(), sync) {
            for &levels in row {
                self.receive(levels, sync);
            }
        }
    }

    /// `ticks` ticks in a row that show the same `levels`, with the same syncs:
    /// [`Self::receive`] for each of them.
    ///
    /// SHORTCUT: only at the precision of a NOP, never on the ticks.
    #[inline]
    pub fn shortcut_receive_run(
        &mut self,
        permit: Shortcuts,
        levels: RgbLevels,
        ticks: usize,
        sync: Sync,
    ) {
        if !self.shortcut_paint_between_pulses(permit, &[levels], ticks, sync) {
            for _ in 0..ticks {
                self.receive(levels, sync);
            }
        }
    }

    #[inline(always)]
    fn receive_impl<const FAST: bool>(&mut self, rgb: RgbLevels, Sync { vsync, hsync }: Sync) {
        // The Gate Array sends one composite signal, C-SYNC = C-HSYNC XNOR C-VSYNC (ACCC 16.2.2): the
        // sync is active when exactly one of them is. The monitor separates it itself: the line
        // oscillator follows the ends of its pulses, the frame oscillator a pulse long enough. When a
        // C-VSYNC begins right where a C-HSYNC ends (R3l <= 6), the two make one pulse.
        // (nothing below sees more than this one signal and the levels)
        let sync = hsync != vsync;
        // The common interval between pulses changes no sync or oscillator state.
        if FAST && self.is_between_pulses(sync) {
            self.pass_between_pulses();
            self.paint(rgb, false);
            return;
        }
        let hsync_pulse = self.hsync_run;
        // (a pulse that is running, or that ends on this tick)
        self.pulse_in_line |= hsync_pulse >= MONITOR_HPULSE_MIN;
        if sync {
            if self.hsync_run == 0 {
                self.hsync_listened =
                    !self.locked || self.x >= self.line_length - MONITOR_HSYNC_WINDOW_MARGIN;
            }
            self.hsync_run += 1;
        } else {
            self.hsync_run = 0;
        }
        if sync {
            self.vsync_level += 1;
        } else {
            self.vsync_level = self.vsync_level.saturating_sub(1);
            if self.vsync_level == 0 {
                self.vsync_seen = false;
            }
        }

        // vertical synchronisation: the beam flies back to the top
        let mut frame_start = false;
        if self.vsync_level > MONITOR_MIN_VSYNC_TICKS && !self.vsync_seen {
            self.vsync_seen = true;
            // like the line oscillator, the frame oscillator only listens to a VSYNC that comes late
            // enough in its period: AMSpiriT shows the first of the two VSYNCs of Shaker DT (156
            // lines apart) as a black band in the middle of a picture that goes on
            frame_start = !self.synchronised || self.line >= self.vsync_window_lines;
        }

        // horizontal synchronisation: end of a pulse long enough, or the
        // oscillator running out
        let x_before = self.x;
        let was_locked = self.locked;
        let was_locked_now = was_locked;
        if hsync_pulse > MONITOR_MIN_HSYNC_TICKS && !sync {
            self.long_sync_at = self.now;
        }
        let min_pulse = if self.now - self.long_sync_at
            > (MONITOR_SHORT_SYNC_AFTER_LINES * RASTER_LINE_LENGTH) as u64
        {
            MONITOR_SHORT_SYNC_TICKS
        } else {
            MONITOR_MIN_HSYNC_TICKS
        };
        let pulse_end = hsync_pulse > min_pulse
            && !sync
            && (!self.locked || self.x >= self.line_length - MONITOR_HSYNC_WINDOW_MARGIN);
        let free_run = self.x >= self.line_length;
        // a sync that comes after the oscillator went round only corrects its phase
        let late_pulse = hsync_pulse > min_pulse
            && !sync
            && !pulse_end
            && was_locked_now
            && self.ran_free
            && (self.x as i64) <= MONITOR_PLL_SLIP_LATE.max(self.capture_late());
        let line_end = pulse_end || free_run;
        // the sync pulses, dated, for the second-sync discriminator
        if hsync_pulse > 0
            && !sync
            && (MONITOR_HPULSE_MIN..=MONITOR_HPULSE_MAX).contains(&hsync_pulse)
        {
            let start = self.now - hsync_pulse as u64;
            // (a sync that comes just after the oscillator went round is the line's own all the same,
            // and a CM14 counts them all: Shaker D7, R2 moved from line to line)
            if pulse_end || (late_pulse && self.bends_as_cm14()) {
                self.discriminate(start, hsync_pulse as i64);
                self.last_sync_start = Some(start);
                self.pulses.clear();
            } else if M::LINE_SYNC != LineSync::Alone && self.pulses.len() < 8 {
                // (a flat panel keeps none: its picture is not pulled by them)
                self.pulses.push((start, hsync_pulse as i32));
            }
        }
        self.now += 1;
        if pulse_end {
            self.locked = true;
            self.free_lines = 0;
        } else if free_run {
            self.free_lines += 1;
            if self.free_lines >= MONITOR_HSYNC_LOST_LINES {
                self.locked = false;
            }
        }
        if frame_start {
            self.start_frame();
        }
        if late_pulse {
            if x_before > 2 {
                self.free_lines = 0;
            }
            if x_before > 2 || self.pll_active > 0 {
                self.follow_sync(x_before, true);
            } else {
                self.ran_free = false;
            }
        }
        if line_end {
            self.x = 0;
            // (the edge of a VSYNC makes one flyback more, in the middle of a line: not another line)
            if self.now - self.line_told_at >= RASTER_LINE_LENGTH as u64 / 2 {
                self.line_told_at = self.now;
                self.beam_starts.line = true;
            }
            let mut follow = (0, false);
            if pulse_end {
                // the line oscillator is referenced to the middle of the sync pulse (ACCC 14.4: the
                // picture moves half a microsecond when R3l drops by one; Shaker D3 on AMSpiriT), down to
                // the shortest pulse it takes (R3=3 on CRTC 1: a 1 usec C-HSYNC, 24 ticks right, as
                // AMSpiriT; validation/fuzz/gen_pull4_probe.py)
                let wider = (hsync_pulse as i64 - 64).clamp(-64, 32);
                // (when the discriminator's loop follows that middle, only the start counts here)
                self.sync_adj = if std::mem::take(&mut self.width_in_loop) {
                    wider
                } else {
                    wider / 2
                };
                self.follow_sync(x_before, was_locked);
                follow = (self.pll_error, self.x != 0 || self.hold != 0);
            } else {
                self.ran_free = true;
            }
            // (a flat panel has no line oscillator of a tube's kind)
            let silent = !std::mem::take(&mut self.pulse_in_line);
            if self.bends_as_cm14() {
                if silent {
                    self.shift = self.bend.line(false, std::iter::empty());
                }
            } else if !M::FLAT_PANEL && M::SLIDES_WITHOUT_SYNC {
                let late = self.silent.line_ended(silent);
                if late != 0 {
                    let waited = late.saturating_sub(self.x);
                    self.x = self.x.saturating_sub(late);
                    self.hold += waited;
                }
            }
            // the frame deflection is a ramp in time: a line is drawn where the beam is when it starts,
            // however many line flybacks the sync pulses of the VSYNC made
            self.line = ((self.now - self.frame_t0 + MONITOR_ROW_PHASE_TICKS)
                / RASTER_LINE_LENGTH as u64) as usize;
            if self.line >= self.frame_lines {
                // no VSYNC: the frame oscillator rolls the picture (a flat panel shows none)
                if M::FLAT_PANEL {
                    self.odd_frame();
                }
                self.end_frame();
                self.synchronised = true;
            }
            if let Some(log) = self.beam_log.as_mut() {
                log.push(BeamLine {
                    line: self.line,
                    start: self.now + self.hold as u64 - self.x as u64,
                    shift: self.shift,
                    on_sync: pulse_end,
                    error: follow.0,
                    followed: follow.1,
                    pulse: hsync_pulse,
                    x_before,
                    locked: was_locked,
                });
            }
        }

        if self.hold > 0 {
            self.hold -= 1;
            return;
        }
        self.paint(rgb, sync);
    }

    #[inline(always)]
    fn paint(&mut self, rgb: RgbLevels, sync: bool) {
        // (a step to the right during the line jumps over pixels of the texture: they are painted too)
        let mut skipped = 0;
        if self.train_lines > 0 && self.x.is_multiple_of(16) {
            let shift = self.train_shift(self.x);
            skipped = (shift - self.shift).max(0) as usize;
            self.shift = shift;
        }
        // a flat panel: the line it shows a little after a pulse starts (see `LCD_SYNC_EDGE`)
        let edge = M::FLAT_PANEL && {
            let starts = sync && self.hsync_run == 1;
            self.since_pulse = if starts { 0 } else { self.since_pulse.saturating_add(1) };
            (LCD_SYNC_EDGE_AT..LCD_SYNC_EDGE_AT + LCD_SYNC_EDGE_TICKS).contains(&self.since_pulse)
        };
        let (y, px) = self.beam_pixel();
        let px = px as usize;
        let visible = px < M::ACTIVE_PIXELS && y < M::HEIGHT;
        let in_full = F::KEPT
            && self.x < FULL_FRAME_WIDTH as usize
            && self.line < FULL_FRAME_HEIGHT as usize;
        if visible || in_full {
            let pixel = self.colour_painted(rgb, edge, sync);
            if visible {
                // `visible`: inside the texture
                let at = (y * M::ACTIVE_PIXELS + px) * 3;
                let texture: &mut [u8] = &mut self.texture;
                texture[at..at + 3].copy_from_slice(&pixel.0);
                for gap in 1..=skipped.min(px) {
                    texture[at - gap * 3..at - gap * 3 + 3].copy_from_slice(&pixel.0);
                }
            }
            if in_full {
                self.full.put(self.x as u32, self.line as u32, pixel);
            }
        }
        self.x += 1;
    }

    /// How late a sync may come and still be followed. Right after an early one it is as far as an
    /// early sync may be: Shaker D7 moves R2 by 2 characters either way from line to line.
    fn capture_late(&self) -> i64 {
        if self.pll_error < -MONITOR_PLL_KNEE {
            MONITOR_PLL_CAPTURE_EARLY
        } else {
            MONITOR_PLL_CAPTURE_LATE
        }
    }

    /// The line oscillator's phase detector: a sync that comes `error` ticks away from where the
    /// oscillator expected it (negative: early) pulls the start of the line by a fifth of it, at most
    /// 12 ticks a line, so a moving HSYNC (the waving screens of What a Cool Weekend) shows a smooth
    /// curve; measured against AMSpiriT with validation/fuzz/gen_wave_probe.py. Far outside
    /// that range the beam simply restarts.
    /// `locked`: the oscillator was following syncs before this one (a sync far out of the capture
    /// window then pulls it as hard as it can, else the beam restarts at the sync).
    fn follow_sync(&mut self, x_before: usize, locked: bool) {
        let adj = std::mem::take(&mut self.sync_adj);
        // after a line the oscillator ran free (a line without a sync: R3=2 on CRTC 1), the sync
        // either comes just after it went round (late), or at the end of the next line as usual
        let error = if self.ran_free && x_before < self.line_length / 2 {
            x_before as i64
        } else {
            x_before as i64 - self.line_length as i64
        };
        let error = error - adj;
        let came_after_free_run = std::mem::take(&mut self.ran_free);
        let capture_late = self.capture_late();
        let previous = std::mem::replace(&mut self.pll_error, error);
        let before = std::mem::replace(&mut self.pll_error_before, previous);
        // (an oscillator that lost its syncs still runs at its own pace: a sync coming back near
        // where it expects one is pulled in as any other, the beam does not jump to it)
        if !(-MONITOR_PLL_CAPTURE_EARLY..=capture_late).contains(&error) {
            if !(locked && came_after_free_run && (0..=MONITOR_PLL_SLIP_LATE).contains(&error)) {
                return;
            }
            // a little too late after the oscillator went round, while it was following moving
            // syncs, the sync still pulls it as hard as it can: the picture slips, the beam does not
            // jump to the sync (What a Cool Weekend's waving
            // surfer: a sync 40 ticks late for 4 lines unlocked the monitor, which then drew a line
            // of 40 ticks, a 57 pixel step AMSpiriT does not show)
            self.pll_active = 12;
            self.pll_rem = 0;
            let start = error - MONITOR_PLL_MAX_PULL * error.signum() + adj;
            if start >= 0 {
                self.x = start as usize;
            } else {
                self.hold = (-start) as usize;
            }
            return;
        }
        // A sync on time drains what is left of the earlier pulls, as the phase of a real oscillator
        // relaxes once its syncs come back where it expects them. Kept, the fifths of rare one-tick
        // errors piled up and moved the line a whole tick every few frames: S&KOH's part 1 (322-line
        // frames, one sync a tick early per frame, 285 lines without any) then took the syncs of the
        // next frame for late ones, lost the lock and its second-sync pull, and the picture jumped
        // half a microsecond every sixth frame, which AMSpiriT Lite does not show.
        if error == 0 {
            self.pll_rem = self.pll_rem * 4 / 5;
        }
        if error.abs() > 2 {
            self.pll_active = 12;
        } else if self.pll_active > 0 {
            self.pll_active -= 1;
        }
        // a fifth of the error each line, the remainder of the division carried to the next line: the
        // picture follows a step as a smooth exponential and gets there (CLAUDESTRAD, which agrees with
        // the real CTM 644's photo: 3, 4, 5, 6, 6, 7, 7, 7, 7, 8 for a step of 8; tests/hsyncpos_probe.rs)
        // Small errors are followed with a fifth of the error. Beyond MONITOR_PLL_KNEE ticks (the
        // demos that wave the picture line by line, e.g. What a Cool Weekend) half of the excess is
        // followed too, else the line lock lags beyond the capture window and the picture jumps.
        // The oscillator's filter is slow: syncs that fall alternately early and late (R2 moved from
        // line to line, Shaker D7) nearly cancel there, and the beam goes by their mean. What is left
        // of them sets one line in two a little to the side: see `MonitorModel::WOBBLE`.
        // (two changes of side: a single one is a step there and back, followed as any step)
        let alternates = previous.signum() == -error.signum()
            && before.signum() == error.signum()
            && previous.abs().min(error.abs()).min(before.abs()) > MONITOR_PLL_KNEE;
        let followed = if alternates {
            (error + previous) / 2
        } else {
            error
        };
        let big = (followed.abs() - MONITOR_PLL_KNEE).max(0);
        let small = followed.abs().min(MONITOR_PLL_KNEE);
        let ripple = if alternates && !M::FLAT_PANEL {
            // (the filter answers a line late: the line of an early sync still has the late one's pull)
            -M::WOBBLE * error.signum()
        } else {
            0
        };
        // in 1/10 of a tick
        let scaled = (small * 2 + big * 5) * followed.signum() + self.pll_rem;
        self.pll_rem = scaled % 10;
        let pull = (scaled / 10).clamp(-MONITOR_PLL_MAX_PULL, MONITOR_PLL_MAX_PULL);
        let start = error - pull - ripple + adj; // ticks since the new line start, at this sync
        if start >= 0 {
            self.x = start as usize;
        } else {
            self.hold = (-start) as usize;
        }
    }

    /// A line sync starting at `start` has been accepted: look at the other
    /// pulse that came since the previous one (the discriminator answers to
    /// exactly one) and let the beam follow it.
    fn discriminate(&mut self, start: u64, width: i64) {
        // how far right of its place the middle of the line's own sync puts the picture
        let middle = -(width - 64).clamp(-64, 32) as i32 / 2;
        if self.bends_as_cm14() {
            let previous = self.last_sync_start.unwrap_or(start);
            let others = self.pulses.iter().map(|&(other, width)| cm14::Other {
                after: other.saturating_sub(previous) as i64,
                before: (start - other) as i64,
                width,
            });
            self.shift = self.bend.line(true, others);
            return;
        }
        if M::LINE_SYNC == LineSync::Gt65 {
            let previous = self.last_sync_start.unwrap_or(start);
            let others = self.pulses.iter().map(|&(other, width)| gt65::Other {
                after: other.saturating_sub(previous) as i64,
                width,
            });
            let pulling = !self.pulses.is_empty() || self.gt65.is_away();
            self.width_in_loop = self.loop_follows_width(width, pulling);
            let middle = if self.width_in_loop { middle } else { 0 };
            self.shift = self.gt65.line((start - previous) as i64, middle, others);
            return;
        }
        if M::LINE_SYNC == LineSync::Trinitron {
            let previous = self.last_sync_start.unwrap_or(start);
            let others = self.pulses.iter().map(|&(other, width)| trinitron::Other {
                after: other.saturating_sub(previous) as i64,
                before: (start - other) as i64,
                width,
            });
            self.shift = self.trinitron.line(others);
            return;
        }
        let mut target = 0i32;
        let mut ahead_target = None;
        // (the creeping's rate and limit, 1/256 tick, and whether a frame starts it again)
        let mut creeping = None;
        // with several other pulses in the line (Shaker AT/F: R2 rewritten during the HSYNC makes three
        // pulses a line) AMSpiriT, and the real CPC's photo, go by the last one before the line sync:
        // the picture is pulled right by about 10 pixels, as by that pulse alone
        // pulses closer than `MONITOR_PULL_DEADZONE` make one sync complex, which pulls from where
        // it starts (Shaker DH B2 on the real CPC: a chained pair 30 and 36 usec after the line
        // sync moves the picture left, as a late pulse at 30 usec)
        let mut first = self.pulses.len().saturating_sub(1);
        while first > 0
            && ((self.pulses[first].0 - self.pulses[first - 1].0) as i64) <= MONITOR_PULL_DEADZONE
        {
            first -= 1;
        }
        let last = self.pulses.get(first).copied();
        // a single other pulse glued behind the previous line sync, 2 usec after its end, is the
        // chained HSYNC of a CRTC 1 (ACCC 15.3.4) and pulls like any late one (Shaker DH B1 on
        // AMSpiriT and the real CPC's photo). With two such pairs a line (DH B2) they do not.
        let glued = self.pulses.len() == 1
            && self.last_sync_start.zip(last).is_some_and(|(previous, (other, _))| {
                MONITOR_PULL_GLUED.contains(&((other - previous) as i64))
            });
        if let (Some(previous), Some((other, width))) = (self.last_sync_start, last.as_ref()) {
            // late for the previous sync
            let after = (*other - previous) as i64;
            // (a 1 usec pulse pulls 3: Shaker D3 D1-D4, once the line sync of 1 usec is placed right)
            // (a complex of several pulses pulls as their pulls together: DH B2's pair, 13 ticks on
            // the real CPC's photo where one such pulse pulls 7)
            let late_pull: i32 = self.pulses[first..]
                .iter()
                .map(|&(_, width)| ((width - MONITOR_PULL_DEAD_WIDTH).max(0) * 5 + 6) / 12)
                .sum();
            if (after > MONITOR_PULL_DEADZONE || glued) && after < MONITOR_PULL_END_LATE {
                target = -((i64::from(late_pull) * interpolate(&MONITOR_PULL_LATE, after) + 500)
                    / 1000) as i32;
                let rate = interpolate(&MONITOR_CREEP_RATE, i64::from((*width).clamp(0, 64)))
                    * interpolate(&MONITOR_CREEP_FADE, after)
                    / 1000;
                if !glued && rate > 0 {
                    let rate = -(rate as i32);
                    creeping = Some((rate, rate * MONITOR_CREEP_LINES, false));
                }
            }
            // the only other pulse, behind the line sync and inside its complex: no step, the
            // picture only creeps (see `MONITOR_NEAR_CREEP_GAIN`)
            if self.pulses.len() == 1 && (1..*MONITOR_PULL_GLUED.start()).contains(&after) {
                let rate = interpolate(&MONITOR_CREEP_RATE, i64::from((*width).clamp(0, 64)))
                    * MONITOR_NEAR_CREEP_GAIN
                    / 1000;
                if rate > 0 {
                    creeping = Some((-(rate as i32), -MONITOR_NEAR_CREEP_LIMIT * 256, true));
                }
            }
            // a second sync BEFORE the line sync pulls the picture right: by `MONITOR_NEAR_AHEAD_PULL`
            // when it starts 6 to 12 usec ahead. From 12 to 33 characters ahead
            // the pull is `far_ahead_pull` (gen_pull_probe.py saw none there: its pulses also ran
            // during the frame flyback, after which AMSpiriT does not move the picture)
            let before = start as i64 - *other as i64;
            if target == 0 && before > MONITOR_PULL_DEADZONE && before <= MONITOR_PULL_END_EARLY {
                let width = i64::from((*width).clamp(0, 64));
                target = interpolate(&MONITOR_NEAR_AHEAD_PULL, width) as i32;
            }
            // further ahead (two HSYNC positions a line): see `MONITOR_FAR_AHEAD`
            if target == 0 && before > MONITOR_PULL_END_EARLY && before <= MONITOR_LAST_AHEAD {
                let pull = far_ahead_pull(before, i64::from((*width).clamp(0, 64)));
                // one more before it, late for the previous line sync, pulls the other way, and less as
                // the picture leaves it (FARSYNC's picture 5 and Shaker AT F: 14 to 16 pixels)
                let undone: i64 = first.checked_sub(1).map_or(0, |other| {
                    let (other, width) = self.pulses[other];
                    let after = (other - previous) as i64 + i64::from(self.pulled.shift());
                    let late = i64::from((width - MONITOR_PULL_DEAD_WIDTH).max(0)) * 5 * 16 / 12;
                    late * interpolate(&MONITOR_PULL_LATE, after) / 1000
                });
                let pull = pull - undone;
                ahead_target = Some(pull as i32);
            }
        }
        let train = self.pulses.len() >= MONITOR_TRAIN_PULSES && target != 0;
        // the creeping shows from the next line on, as the pull does
        let crept = (self.creep + 128).div_euclid(256);
        match creeping {
            Some((rate, limit, _)) if !train => {
                self.creep = (self.creep + rate).max(limit);
                self.creep_aiming = self.creep;
            }
            _ => {
                self.creep_aiming -= self.creep_aiming * MONITOR_CREEP_BACK / 16;
                self.creep += (self.creep_aiming - self.creep) * MONITOR_CREEP_BACK / 16;
            }
        }
        self.creep_restarts = matches!(creeping, Some((_, _, true)) if !train);
        self.shift = self.pulled.shift() + crept;
        self.train_lines = if train { self.train_lines + 1 } else { 0 };
        if train {
            // (12 for the 4 usec pulses of Shaker D4, the only train measured)
            let width = last.map_or(0, |(_, width)| width.clamp(0, 64));
            self.train_pull = (width * 12 + 32) / 64 * target.signum();
            self.shift = self.train_shift(0);
            let place = MONITOR_TRAIN_RESPONSE
                [(self.train_lines - 1).min(MONITOR_TRAIN_RESPONSE.len() - 1)]
                * self.train_pull
                / 12;
            self.pulled = Pulled::at(place as f32);
        } else if glued {
            self.pulled.at_once(target * 16);
        } else {
            let pulling = ahead_target.is_some() || self.pulled.place.abs() >= 1.0;
            self.width_in_loop = self.loop_follows_width(width, pulling);
            let middle = if self.width_in_loop { middle } else { 0 };
            // (far ahead of the line sync the pull is finer than a tick)
            self.pulled
                .line(ahead_target.unwrap_or(target * 16) + middle * 16);
        }
    }

    /// Where a line of a train of syncs has the picture, `x` ticks after it began.
    fn train_shift(&self, x: usize) -> i32 {
        self.train_shift_on(self.train_lines, x)
    }

    /// [`Self::train_shift`] on the train's line number `lines` (1 for its first).
    fn train_shift_on(&self, lines: usize, x: usize) -> i32 {
        // (before its first sync of a line, the picture is still where the line before left it)
        if lines <= MONITOR_TRAIN_STEP_LINES && (x as i32) < MONITOR_TRAIN_STEP {
            return if lines == 1 {
                0
            } else {
                self.train_shift_on(lines - 1, MONITOR_TRAIN_STEP as usize)
            };
        }
        let last = MONITOR_TRAIN_RESPONSE.len() - 1;
        let line = RASTER_LINE_LENGTH as i32;
        let along = MONITOR_TRAIN_PACE * (x as i32 - MONITOR_TRAIN_ORIGIN);
        let at = (lines as i32 - 1) * line + along;
        // (the line before the first of the table is where the picture was: 0)
        let value = |i: i32| match usize::try_from(i) {
            Ok(i) => MONITOR_TRAIN_RESPONSE[i.min(last)],
            Err(_) => 0,
        };
        let (index, part) = (at.div_euclid(line), at.rem_euclid(line));
        let fine = value(index) * (line - part) + value(index + 1) * part;
        (fine * self.train_pull / 12 + line / 2).div_euclid(line)
    }

    /// The machine it shows was put at another time (a step back in its past, a state loaded):
    /// the frame oscillator forgets where it was, so that the next VSYNC starts a frame wherever
    /// it comes, as when the monitor is switched on. Without it the oscillator holds the phase of
    /// the time left: a VSYNC outside its window is not listened to and the picture rolls for
    /// several frames.
    pub fn resync(&mut self) {
        self.synchronised = false;
        self.vsync_level = 0;
        self.vsync_seen = false;
    }

    fn start_frame(&mut self) {
        if M::FLAT_PANEL {
            let standard = (LCD_STANDARD_FRAME_TICKS - LCD_FRAME_TOLERANCE_TICKS
                ..=LCD_STANDARD_FRAME_TICKS + LCD_FRAME_TOLERANCE_TICKS)
                .contains(&(self.now - self.frame_t0));
            // (the first VSYNC ever ends no frame: the panel is black already)
            if !standard && self.synchronised {
                self.odd_frame();
            }
        }
        if self.synchronised {
            self.end_frame();
        } else {
            self.texture = RgbImage::new(M::ACTIVE_PIXELS as u32, M::HEIGHT as u32);
            self.line = 0;
            self.beam_starts.frame = true;
            // (what came before ran from no VSYNC to this one)
            self.frame_lengths = [0; 2];
        }
        self.frame_t0 = self.now;
        self.synchronised = true;
        // (Shaker D1 on the real CTM 644: the lean is the same on every frame)
        if std::mem::take(&mut self.creep_restarts) {
            self.creep = 0;
            self.creep_aiming = 0;
        }
    }

    fn end_frame(&mut self) {
        let next = match self.spare.take() {
            Some(mut spare) => {
                spare.fill(0);
                spare
            }
            None => RgbImage::new(M::ACTIVE_PIXELS as u32, M::HEIGHT as u32),
        };
        self.frame = Some(std::mem::replace(&mut self.texture, next));
        if M::FLAT_PANEL {
            self.mute();
        }
        self.full.end();
        self.frame_lengths = [self.frame_lengths[1], self.now - self.frame_t0];
        self.frame_t0 = self.now;
        self.line = 0;
        self.beam_starts.frame = true;
    }

    /// The program's next frame is not shown to the monitor: the ticks it should last, which the
    /// machine has to go on for so that the monitor finds the syncs after it where it left them.
    /// The frame before the last tells (a program whose frames alternate between two lengths);
    /// `None` when it is not known.
    pub fn hide_frame(&mut self) -> Option<u64> {
        /// No program makes frames as long as that: the monitor just saw no VSYNC.
        const LONGEST: u64 = 2 * (MONITOR_FREE_RUN_LINES * RASTER_LINE_LENGTH) as u64;
        let [hidden, last] = self.frame_lengths;
        if hidden == 0 || hidden > LONGEST {
            return None;
        }
        self.frame_lengths = [last, hidden];
        Some(hidden)
    }

    /// A flat panel met a frame that is not the standard's: it goes black, shortly.
    fn odd_frame(&mut self) {
        if self.muted > 0 {
            self.muted = LCD_RELOCK_FRAMES;
        } else if self.mute_in == 0 {
            self.mute_in = LCD_MUTE_DELAY_FRAMES;
        }
    }

    /// A flat panel's frame ended: black if the panel shows nothing.
    fn mute(&mut self) {
        if self.muted > 0 {
            self.muted -= 1;
            if let Some(frame) = self.frame.as_mut() {
                frame.fill(0);
            }
        } else if self.mute_in > 0 {
            self.mute_in -= 1;
            if self.mute_in == 0 {
                self.muted = LCD_RELOCK_FRAMES;
            }
        }
    }

    /// Whether a flat panel shows nothing (its frames are not the standard's, or were not a
    /// moment ago). Never for a tube.
    pub fn is_muted(&self) -> bool {
        self.muted > 0
    }
}

/// A monitor whose model is only known when the program runs (the display chosen in the
/// settings, `--display`): what the frontends, the scripts and the debugger hold and are given.
///
/// The picture is not made through it tick by tick: [`Self::step`] runs a whole instruction of
/// the machine inside the monitor's own code, compiled for its model, so the one indirect call
/// is per instruction and nothing is decided per pixel.
pub trait AnyMonitor: Send {
    /// Execute `motherboard`'s next instruction, its video drawn by this monitor: the frame it
    /// completed, if any (an instruction never completes two). See
    /// [`Motherboard::step_video`](crate::motherboard::Motherboard::step_video).
    fn step(&mut self, motherboard: &mut crate::motherboard::Motherboard) -> Option<RgbImage>;
    /// [`step`](Self::step), then a light sensor on the joystick port sees the picture. See
    /// [`Motherboard::step_instruction`](crate::motherboard::Motherboard::step_instruction).
    fn step_instruction(
        &mut self,
        motherboard: &mut crate::motherboard::Motherboard,
    ) -> Option<RgbImage>;
    /// The board's instructions to the next frame, in the loop compiled for this monitor. See
    /// [`Motherboard::run_to_frame`](crate::motherboard::Motherboard::run_to_frame).
    fn run_to_frame(
        &mut self,
        motherboard: &mut crate::motherboard::Motherboard,
        notes: Option<&mut dyn crate::motherboard::IoWriteNotes>,
        end: usize,
    ) -> crate::motherboard::RunEnd;
    /// The board's instructions to the next that reads the PPI's port B; a frame they complete is
    /// left to [`Self::take_frame`]. See
    /// [`Motherboard::run_to_input`](crate::motherboard::Motherboard::run_to_input).
    fn run_to_input(
        &mut self,
        motherboard: &mut crate::motherboard::Motherboard,
        free: usize,
        end: usize,
    ) -> bool;
    /// See [`MonitorOf::receive`].
    fn receive(&mut self, rgb: RgbLevels, sync: Sync);
    /// See [`MonitorOf::take_frame`].
    fn take_frame(&mut self) -> Option<RgbImage>;
    /// See [`MonitorOf::recycle`].
    fn recycle(&mut self, frame: RgbImage);
    /// See [`MonitorOf::image`].
    fn image(&self) -> &RgbImage;
    /// See [`MonitorOf::image_in_progress`].
    fn image_in_progress(&self) -> &RgbImage;
    /// See [`MonitorOf::full_frame`].
    fn full_frame(&self) -> Option<&RgbImage>;
    /// See [`MonitorOf::full_frame_in_progress`].
    fn full_frame_in_progress(&self) -> Option<&RgbImage>;
    /// See [`MonitorOf::paused_picture`].
    fn paused_picture(&self, previous: Option<&RgbImage>) -> RgbImage;
    /// See [`MonitorOf::beam`].
    fn beam(&self) -> (usize, usize);
    /// See [`MonitorOf::beam_at`].
    fn beam_at(&self, x: f32, y: f32) -> Option<(usize, usize)>;
    /// See [`MonitorOf::crop_origin`].
    fn crop_origin(&self) -> (isize, usize);
    /// See [`MonitorOf::resync`].
    fn resync(&mut self);
    /// See [`MonitorOf::hide_frame`].
    fn hide_frame(&mut self) -> Option<u64>;
    /// See [`MonitorOf::holds`].
    fn holds(&self) -> (i8, i8);
    /// See [`MonitorOf::with_holds`].
    fn set_holds(&mut self, hhold: i8, vhold: i8);
    /// The black level knob at `knob`: the level the model draws a black ink at then (see
    /// [`MonitorModel::black_level`] and [`MonitorOf::with_black_level`]).
    fn set_black_knob(&mut self, knob: u8);
    /// See [`MonitorOf::with_brightness`].
    fn set_brightness(&mut self, brightness: i8);
    /// See [`MonitorOf::log_beam`].
    fn log_beam(&mut self);
    /// See [`MonitorOf::take_beam_log`].
    fn take_beam_log(&mut self) -> Vec<BeamLine>;
    /// The model's name ([`MonitorModel::NAME`]).
    fn model_name(&self) -> &'static str;
    /// The picture as a light sensor on the joystick port sees it.
    fn screen(&self) -> &dyn bemu_input::joystick_port::Screen;
}

impl<M: MonitorModel, F: FullFrame> AnyMonitor for MonitorOf<M, F> {
    fn step(&mut self, motherboard: &mut crate::motherboard::Motherboard) -> Option<RgbImage> {
        motherboard.step_video(self)
    }

    fn step_instruction(
        &mut self,
        motherboard: &mut crate::motherboard::Motherboard,
    ) -> Option<RgbImage> {
        motherboard.step_instruction(self)
    }

    fn run_to_frame(
        &mut self,
        motherboard: &mut crate::motherboard::Motherboard,
        notes: Option<&mut dyn crate::motherboard::IoWriteNotes>,
        end: usize,
    ) -> crate::motherboard::RunEnd {
        motherboard.run_to_frame(self, notes, end)
    }

    fn run_to_input(
        &mut self,
        motherboard: &mut crate::motherboard::Motherboard,
        free: usize,
        end: usize,
    ) -> bool {
        motherboard.run_to_input(self, free, end)
    }

    fn receive(&mut self, rgb: RgbLevels, sync: Sync) {
        MonitorOf::receive(self, rgb, sync);
    }

    fn take_frame(&mut self) -> Option<RgbImage> {
        MonitorOf::take_frame(self)
    }

    fn recycle(&mut self, frame: RgbImage) {
        MonitorOf::recycle(self, frame);
    }

    fn image(&self) -> &RgbImage {
        MonitorOf::image(self)
    }

    fn image_in_progress(&self) -> &RgbImage {
        MonitorOf::image_in_progress(self)
    }

    fn full_frame(&self) -> Option<&RgbImage> {
        MonitorOf::full_frame(self)
    }

    fn full_frame_in_progress(&self) -> Option<&RgbImage> {
        MonitorOf::full_frame_in_progress(self)
    }

    fn paused_picture(&self, previous: Option<&RgbImage>) -> RgbImage {
        MonitorOf::paused_picture(self, previous)
    }

    fn beam(&self) -> (usize, usize) {
        MonitorOf::beam(self)
    }

    fn beam_at(&self, x: f32, y: f32) -> Option<(usize, usize)> {
        MonitorOf::beam_at(self, x, y)
    }

    fn crop_origin(&self) -> (isize, usize) {
        MonitorOf::crop_origin(self)
    }

    fn holds(&self) -> (i8, i8) {
        MonitorOf::holds(self)
    }

    fn resync(&mut self) {
        MonitorOf::resync(self)
    }

    fn hide_frame(&mut self) -> Option<u64> {
        MonitorOf::hide_frame(self)
    }

    fn set_holds(&mut self, hhold: i8, vhold: i8) {
        *self = std::mem::take(self).with_holds(hhold, vhold);
    }

    fn set_black_knob(&mut self, knob: u8) {
        *self = std::mem::take(self).with_black_level(M::black_level(knob));
    }

    fn set_brightness(&mut self, brightness: i8) {
        *self = std::mem::take(self).with_brightness(brightness);
    }

    fn log_beam(&mut self) {
        MonitorOf::log_beam(self);
    }

    fn take_beam_log(&mut self) -> Vec<BeamLine> {
        MonitorOf::take_beam_log(self)
    }

    fn model_name(&self) -> &'static str {
        M::NAME
    }

    fn screen(&self) -> &dyn bemu_input::joystick_port::Screen {
        self
    }
}

/// The whole frame: a 64 usec line of 16MHz ticks, and the lines the frame
/// oscillator runs when no VSYNC comes.
pub const FULL_FRAME_WIDTH: u32 = RASTER_LINE_LENGTH as u32;
pub const FULL_FRAME_HEIGHT: u32 = MONITOR_FREE_RUN_LINES as u32;

/// RGB intensities (percent) to 8-bit pixels, 0% being drawn at `black`.
fn pixel_of<M: MonitorModel>(rgb: RgbLevels, black: u8) -> Rgb<u8> {
    let range = 255.0 - black as f32;
    let to_u8 = |v: f32| -> u8 { (black as f32 + M::response(v) * range / 100.0).min(255f32) as u8 };
    Rgb([to_u8(rgb.r()), to_u8(rgb.g()), to_u8(rgb.b())])
}

#[cfg(test)]
mod test {
    use super::*;

    #[test]
    fn krustys_half_level_is_darker_than_the_square_laws() {
        // the grey of its calibration screens: 0.11 of the white's light, where the CTM's is 0.18
        let light = |pixel: Rgb<u8>| (f32::from(pixel.0[0]) / 255.0).powi(2);
        let half = RgbLevels::from((42.0, 42.0, 42.0));
        let (ctm, krusty) = (light(pixel_of::<Ctm644>(half, 0)), light(pixel_of::<CtmKrusty>(half, 0)));
        assert!((ctm - 0.176).abs() < 0.005, "{ctm}");
        assert!((krusty - 0.114).abs() < 0.005, "{krusty}");
        // black and white are where they were, whatever the knob
        for knob in [0, 40] {
            assert_eq!(pixel_of::<CtmKrusty>(RgbLevels::BLACK, knob), pixel_of::<Ctm644>(RgbLevels::BLACK, knob));
            let white = RgbLevels::from((100.0, 100.0, 100.0));
            assert_eq!(pixel_of::<CtmKrusty>(white, knob), pixel_of::<Ctm644>(white, knob));
        }
    }

    #[test]
    fn a_pointers_units_are_the_pictures() {
        use bemu_input::joystick_port::{PICTURE_LINES, PICTURE_MODE1_PIXELS};
        // a mode 1 pixel is 2 of the picture's
        assert_eq!(PICTURE_MODE1_PIXELS as usize * 2, MONITOR_ACTIVE_PIXELS);
        assert_eq!(PICTURE_LINES as usize, MONITOR_HEIGHT);
    }

    #[test]
    fn brightness_moves_the_grey_but_not_black_nor_white() {
        let grey = RgbLevels::from((50.0, 50.0, 50.0));
        let at = |brightness: i8| {
            Monitor::default()
                .with_brightness(brightness)
                .pixel(grey)
                .0[0]
        };
        assert!(at(100) > at(0) && at(0) > at(-100), "{} {} {}", at(100), at(0), at(-100));
        // a moderate range: never washed out, never crushed
        assert!(at(100) < 200 && at(-100) > 40);
        for brightness in [-100, 100] {
            let mut monitor = Monitor::default().with_brightness(brightness);
            assert_eq!(monitor.pixel(RgbLevels::from((0.0, 0.0, 0.0))).0, [0, 0, 0]);
        }
        // nothing is brighter than full, but a full level (BASIC's yellow) darkens, within reason
        let full = RgbLevels::from((100.0, 100.0, 0.0));
        let yellow = |brightness: i8| Monitor::default().with_brightness(brightness).pixel(full).0;
        assert_eq!(yellow(100), [255, 255, 0]);
        assert_eq!(yellow(0), [255, 255, 0]);
        assert!(yellow(-50)[0] < 255 && yellow(-100)[0] < yellow(-50)[0]);
        assert!(yellow(-100)[0] >= 150);
    }

    #[test]
    fn idle_fast_path_matches_full_monitor_for_varied_syncs() {
        let mut fast = ExactMonitor::default().with_black_level(8);
        let mut reference = ExactMonitor::default().with_black_level(8);
        for t in 0..(RASTER_LINE_LENGTH * 750) {
            let line = t / RASTER_LINE_LENGTH;
            let x = t % RASTER_LINE_LENGTH;
            let vsync = line % 312 < 16 || (line.is_multiple_of(83) && (300..317).contains(&x));
            let hsync = (736..800).contains(&x) || (line.is_multiple_of(7) && (170..184).contains(&x));
            let rgb = (
                ((t % 101) as f32),
                ((t / 13 % 101) as f32),
                ((t / 71 % 101) as f32),
            )
                .into();
            let sync = Sync { vsync, hsync };
            fast.receive(rgb, sync);
            reference.receive_impl::<false>(rgb, sync);
            if x == RASTER_LINE_LENGTH - 1 {
                macro_rules! same {
                    ($($field:ident),+ $(,)?) => { $(assert_eq!(fast.$field, reference.$field, "{} at tick {t}", stringify!($field));)+ };
                }
                same!(
                    x,
                    line,
                    hsync_run,
                    hsync_listened,
                    vsync_level,
                    vsync_seen,
                    locked,
                    free_lines,
                    synchronised,
                    ran_free,
                    pll_active,
                    sync_adj,
                    hold,
                    now,
                    pulses,
                    last_sync_start,
                    shift,
                    pulled,
                    frame_t0,
                    last_levels,
                    pulse_in_line,
                    silent
                );
                assert_eq!(fast.texture, reference.texture, "texture at tick {t}");
                assert_eq!(fast.frame, reference.frame, "frame at tick {t}");
                let a = &fast.full;
                let b = &reference.full;
                assert_eq!(a.drawing, b.drawing, "full texture at tick {t}");
                assert_eq!(a.done, b.done, "full frame at tick {t}");
            }
        }
    }

    /// A black ink is above the blanking and the sync pulses, which stay 0.
    #[test]
    fn a_black_level_lifts_ink_black_only() {
        assert_eq!(pixel_of::<Ctm644>((0., 0., 0.).into(), 8), Rgb([8, 8, 8]));
        assert_eq!(pixel_of::<Ctm644>((100., 100., 100.).into(), 8), Rgb([255, 255, 255]));
        let mut mon = Monitor::default().with_black_level(8);
        // lines of black ink, with an HSYNC pulse in each
        for _ in 0..(MONITOR_FIRST_LINE + 3) {
            feed(&mut mon, 736, (0., 0., 0.), false, false);
            feed(&mut mon, 64, (0., 0., 0.), false, true);
            feed(&mut mon, 224, (0., 0., 0.), false, false);
        }
        let picture = mon.image_in_progress();
        let inks = picture.pixels().filter(|p| p.0 == [8, 8, 8]).count();
        let blanked = picture.pixels().filter(|p| p.0 == [0, 0, 0]).count();
        assert!(inks > 0, "no black ink drawn");
        assert!(blanked > 0, "the unvisited part of the frame stays at 0");
    }

    fn feed(mon: &mut Monitor, ticks: usize, rgb: (f32, f32, f32), vsync: bool, hsync: bool) {
        for _ in 0..ticks {
            mon.receive(rgb.into(), Sync { vsync, hsync });
        }
    }

    /// A CRTC-like frame: `lines` lines of 1024 ticks, HSYNC from tick 736
    /// for `hsync_ticks`, VSYNC on the first 16 lines.
    fn frame(mon: &mut Monitor, lines: usize, hsync_ticks: usize) {
        for l in 0..lines {
            let vsync = l < 16;
            for t in 0..RASTER_LINE_LENGTH {
                let hsync = t >= 736 && t < 736 + hsync_ticks;
                let rgb = if hsync || vsync {
                    (0., 0., 0.)
                } else {
                    (100., 0., 0.)
                };
                mon.receive(rgb.into(), Sync { vsync, hsync });
            }
        }
    }

    #[test]
    fn test_color() {
        assert_eq!(pixel_of::<Ctm644>((0., 0., 0.).into(), 0), Rgb([0, 0, 0]));
        assert_eq!(pixel_of::<Ctm644>((100., 100., 100.).into(), 0), Rgb([255, 255, 255]));
    }

    #[test]
    fn a_frame_is_complete_at_the_next_vsync_only() {
        let mut mon = Monitor::default();
        frame(&mut mon, 312, 64);
        assert!(!mon.is_frame_complete());
        frame(&mut mon, 312, 64);
        assert!(mon.is_frame_complete());
        let image = mon.take_frame().unwrap();
        assert_eq!(
            image.dimensions(),
            (MONITOR_ACTIVE_PIXELS as u32, MONITOR_HEIGHT as u32)
        );
        // picture is red, with the first lines after the retrace
        assert_eq!(*image.get_pixel(10, 10), Rgb([255, 0, 0]));
    }

    #[test]
    fn lines_start_after_the_end_of_each_hsync() {
        let mut mon = Monitor::default();
        frame(&mut mon, 312, 64);
        frame(&mut mon, 312, 64);
        let image = mon.take_frame().unwrap();
        // the line restarts at the end of the HSYNC (tick 800 of the CRTC
        // line): the HSYNC itself falls beyond the 832 shown pixels
        assert_eq!(*image.get_pixel(0, 100), Rgb([255, 0, 0]));
        assert_eq!(
            *image.get_pixel(MONITOR_ACTIVE_PIXELS as u32 - 1, 100),
            Rgb([255, 0, 0])
        );
    }

    /// The line oscillator runs on through lines without HSYNC: when the syncs come back, a little
    /// early, the beam is pulled to them a few ticks a line, it does not jump.
    #[test]
    fn syncs_back_after_lines_without_hsync_are_pulled_in() {
        let mut mon = Monitor::default();
        frame(&mut mon, 312, 64);
        frame(&mut mon, 100, 64);
        mon.log_beam();
        for l in 0..40 {
            let at = if l < 8 { usize::MAX } else { 736 - 29 };
            for t in 0..RASTER_LINE_LENGTH {
                let hsync = t >= at && t < at + 32;
                mon.receive((100., 0., 0.).into(), Sync { vsync: false, hsync });
            }
        }
        let log = mon.take_beam_log();
        assert!(log.len() > 30);
        for pair in log.windows(2) {
            let period = (pair[1].start - pair[0].start) as i64;
            assert!(
                (period - RASTER_LINE_LENGTH as i64).abs() <= MONITOR_PLL_MAX_PULL,
                "line {} lasted {period} ticks",
                pair[1].line
            );
        }
    }

    /// Shaker D8 on a real CTM 644: with no HSYNC for 8 to 64 lines the picture slides to the left,
    /// and comes back when the syncs do. The rows of 8 lines of its photos (ticks to the left, the
    /// mean of a CRTC 0, 1 and 2's; the first row is the first without a sync at its end, the last
    /// two have their syncs again), see [`MONITOR_SILENT_RATE`].
    #[test]
    fn lines_without_a_sync_pulse_slide_as_on_the_photos_of_shaker_d8() {
        let photos: [(usize, &[f64]); 6] = [
            (8, &[0.6, 1.5, 0.1]),
            (16, &[0.5, 2.4, 2.8, -0.1]),
            (24, &[0.4, 2.5, 4.9, 3.9, -0.1]),
            (32, &[0.3, 2.5, 5.0, 7.1, 4.9, -0.2]),
            (48, &[0.4, 2.4, 4.9, 6.9, 8.9, 10.5, 5.2, -0.4]),
            (64, &[0.2, 2.5, 4.8, 6.9, 8.8, 10.4, 11.6, 12.2, 5.2, -0.6]),
        ];
        for (silent, rows) in photos {
            let mut mon = Monitor::default();
            frame(&mut mon, 312, 64);
            frame(&mut mon, 100, 64);
            mon.log_beam();
            // (8 lines with their syncs first: the line logged first shows the second of them)
            for l in 0..8 * (rows.len() + 1) {
                for t in 0..RASTER_LINE_LENGTH {
                    let hsync = !(8..8 + silent).contains(&l) && (736..800).contains(&t);
                    mon.receive((100., 0., 0.).into(), Sync { vsync: false, hsync });
                }
            }
            let log = mon.take_beam_log();
            let late = |line: usize| (log[line + 7].start - log[0].start) as f64 - 1024. * (line + 7) as f64;
            for (row, &photo) in rows.iter().enumerate() {
                let mean = (0..8).map(|line| late(8 * row + line)).sum::<f64>() / 8.;
                // (the photos' own noise is half a tick; in the row after the return the phase
                // detector's last tick is slow to go, on the photos it is gone)
                let near = match row.cmp(&(silent / 8)) {
                    std::cmp::Ordering::Less => 0.5,
                    std::cmp::Ordering::Equal => 0.9,
                    std::cmp::Ordering::Greater => 1.7,
                };
                assert!((mean - photo).abs() <= near, "{silent} lines, row {row}: {mean} for {photo}");
            }
        }
    }

    /// A steady picture has no line without a sync pulse: the C-VSYNC, which is one long pulse cut
    /// by the HSYNCs, slides nothing.
    #[test]
    fn a_steady_picture_does_not_slide() {
        let mut mon = Monitor::default();
        frame(&mut mon, 312, 64);
        mon.log_beam();
        for _ in 0..3 {
            frame(&mut mon, 312, 64);
        }
        let log = mon.take_beam_log();
        assert!(log.len() > 900);
        // (the lines of the vertical retrace apart: the beam is brought back there)
        let steady = log.windows(2).filter(|pair| pair[0].line >= 20 && pair[1].line == pair[0].line + 1);
        assert!(steady.clone().count() > 800);
        for pair in steady {
            assert_eq!(pair[1].start - pair[0].start, 1024, "line {}", pair[1].line);
        }
        assert_eq!((mon.silent.lines, mon.silent.rate), (0, 0));
    }

    /// A picture with its syncs on a few lines of each frame only (S&KOH's part 1) slides as any
    /// other from its last sync on, and is brought back by the next frame's: its top bends, the
    /// same on every frame, and the rest stands 12 ticks to the left.
    #[test]
    fn a_picture_with_a_few_syncs_a_frame_bends_at_its_top() {
        let mut mon = Monitor::default();
        let mut frame = |mon: &mut Monitor| {
            for l in 0..312 {
                for t in 0..RASTER_LINE_LENGTH {
                    let hsync = (16..=40).contains(&l) && (736..800).contains(&t);
                    mon.receive((100., 0., 0.).into(), Sync { vsync: l < 16, hsync });
                }
            }
        };
        for _ in 0..4 {
            frame(&mut mon);
        }
        mon.log_beam();
        let mut frames = vec![];
        for _ in 0..3 {
            frame(&mut mon);
            let log = mon.take_beam_log();
            let late = |line: usize| log.iter().find(|l| l.line == line).map(|l| l.start % 1024);
            frames.push([late(45), late(70), late(120), late(200), late(300)]);
        }
        assert!(frames.windows(2).all(|pair| pair[0] == pair[1]), "{frames:?}");
        let [top, bend, below, middle, bottom] = frames[0].map(|late| late.unwrap() as i64);
        assert!(top < bend && bend < below, "{frames:?}");
        assert_eq!((below, middle, bottom), (top + 12, top + 12, top + 12), "{frames:?}");
    }

    /// S&KOH's part 1: syncs on a few lines of each frame only, one of them a tick early, the others
    /// on time. Its pulls must not pile up from frame to frame: the line keeps its phase (it moved a
    /// tick every five frames, and the next frame's syncs came too late to be followed).
    #[test]
    fn a_rare_sync_a_tick_early_does_not_drift_the_line() {
        let mut mon = Monitor::default();
        frame(&mut mon, 312, 64);
        frame(&mut mon, 312, 64);
        mon.log_beam();
        let mut phases = vec![];
        for _ in 0..30 {
            for l in 0..312 {
                // (syncs on a few lines only, as in S&KOH: the oscillator runs free on the others)
                let vsync = l < 16;
                let at = match l {
                    30 => 735,
                    16..=40 => 736,
                    _ => usize::MAX - 100,
                };
                for t in 0..RASTER_LINE_LENGTH {
                    let hsync = t >= at && t < at + 64;
                    mon.receive((100., 0., 0.).into(), Sync { vsync, hsync });
                }
            }
            let log = mon.take_beam_log();
            phases.push(log.iter().find(|l| l.line == 200).map(|l| l.start % 1024));
        }
        assert!(phases.windows(2).all(|p| p[0] == p[1]), "{phases:?}");
    }

    /// What a Cool Weekend's waving surfer: the HSYNC comes 40 ticks late for a few lines. The oscillator, which runs out before each of these syncs, is
    /// pulled to them as hard as it can: the beam never restarts at a sync (a line of 40 ticks).
    #[test]
    fn syncs_late_after_the_oscillator_ran_out_are_pulled_in() {
        let mut mon = Monitor::default();
        frame(&mut mon, 312, 64);
        frame(&mut mon, 100, 64);
        mon.log_beam();
        let lates = [0, 0, 0, 40, 40, 40, 40, 40, 40, 40, 40, 0, 0, 0, 0, 0, 0, 0, 0, 0];
        for late in lates {
            for t in 0..RASTER_LINE_LENGTH {
                let hsync = (736 + late..800 + late).contains(&t);
                mon.receive((100., 0., 0.).into(), Sync { vsync: false, hsync });
            }
        }
        let log = mon.take_beam_log();
        // (a sync after the oscillator went round moves the start of the line it began)
        let mut starts: Vec<(usize, u64)> = Vec::new();
        for entry in &log {
            match starts.last_mut() {
                Some(last) if last.0 == entry.line => last.1 = entry.start,
                _ => starts.push((entry.line, entry.start)),
            }
        }
        assert!(starts.len() > 15);
        for pair in starts.windows(2) {
            let period = (pair[1].1 - pair[0].1) as i64;
            assert!(
                (period - RASTER_LINE_LENGTH as i64).abs() <= MONITOR_PLL_MAX_PULL,
                "line {} lasted {period} ticks",
                pair[1].0
            );
        }
    }

    #[test]
    fn a_too_short_hsync_does_not_synchronise() {
        let mut short = Monitor::default();
        frame(&mut short, 312, 8);
        frame(&mut short, 312, 8);
        // lines free-run on the same period: same line count as the CRTC's
        let image = short.take_frame().unwrap();
        assert_eq!(*image.get_pixel(0, 100), Rgb([255, 0, 0]));
    }

    #[test]
    fn without_vsync_the_frame_oscillator_rolls_the_picture() {
        let mut mon = Monitor::default();
        for _ in 0..(MONITOR_FREE_RUN_LINES + 1) * RASTER_LINE_LENGTH {
            mon.receive(
                (100., 0., 0.).into(),
                Sync {
                    vsync: false,
                    hsync: false,
                },
            );
        }
        assert!(mon.is_frame_complete());
    }

    #[test]
    fn a_vsync_too_short_is_ignored() {
        let mut mon = Monitor::default();
        frame(&mut mon, 312, 64);
        feed(&mut mon, MONITOR_MIN_VSYNC_TICKS, (0., 0., 0.), true, false);
        assert!(!mon.is_frame_complete());
    }

    /// Once the second sync is gone the picture holds on, then comes back: what is left of its way on the
    /// real CTM 644 (hundredths, the middle one of the 17 photos of Shaker D3 with that sync ahead, from the
    /// first line that moves).
    #[test]
    fn the_picture_comes_back_from_a_pull_as_on_the_real_ctm() {
        const PHOTOS: [i32; 9] = [86, 73, 48, 33, 16, 10, 5, 1, 0];
        let mut pulled = Pulled::at(1000.0);
        for (line, photo) in PHOTOS.into_iter().enumerate() {
            pulled.line(0);
            let left = pulled.shift() / 10;
            assert!(
                (left - photo).abs() <= 14,
                "line {line}: {left} for {photo}"
            );
        }
        (0..20).for_each(|_| pulled.line(0));
        assert_eq!(pulled.shift(), 0);
    }

    /// A second sync 7 characters after the line sync (Shaker D3 A1): a step of 23, then the
    /// picture creeps on (30 more in 64 lines, where it stops) and comes back when the sync goes.
    #[test]
    fn a_late_second_sync_creeps() {
        let mut mon = Monitor::default();
        let mut shifts = Vec::new();
        for l in 0..110 {
            for t in 0..RASTER_LINE_LENGTH {
                let main = (736..800).contains(&t);
                let other = (10..90).contains(&l) && (848..912).contains(&t);
                mon.receive(
                    (100., 0., 0.).into(),
                    Sync {
                        vsync: false,
                        hsync: main || other,
                    },
                );
            }
            shifts.push(mon.shift);
        }
        assert!((-29..=-25).contains(&shifts[20]), "{shifts:?}");
        assert!((-55..=-52).contains(&shifts[88]), "{shifts:?}");
        assert!((-1..=0).contains(&shifts[108]), "{shifts:?}");
    }

    /// Two syncs of 2 usec 5 usec apart on every line (Shaker D1): the monitor takes the first for
    /// the line sync, the second makes no step but the picture creeps to the left, from nothing at
    /// each frame. On the real CTM 644 the display (which starts 70 lines after the C-VSYNC) shows
    /// 48 to 53 pixels of it, 20 to 26 after 64 lines, and no more from its line 145 on.
    #[test]
    fn a_second_sync_in_the_sync_complex_creeps_from_each_frame_start() {
        let mut mon = Monitor::default();
        let mut shifts = Vec::new();
        for l in 0..4 * 312 {
            for t in 0..RASTER_LINE_LENGTH {
                let hsync = (736..768).contains(&t) || (816..848).contains(&t);
                // (the Gate Array's C-VSYNC: two lines)
                let vsync = l % 312 < 2;
                mon.receive((100., 0., 0.).into(), Sync { vsync, hsync });
            }
            shifts.push(mon.shift);
        }
        // the creeping starts again where the line oscillator has locked again after the VSYNC
        let start = 312 + shifts[312..].iter().position(|&shift| shift == 0).unwrap();
        assert!(start < 312 + 20, "{shifts:?}");
        let frame = &shifts[start..start + 312];
        // the creeping's end, held to the next frame
        assert_eq!(frame[311], -71, "{frame:?}");
        // the top of the display, and what the photos show from there
        let top = 312 + 70 - start;
        let lean = |line: usize| frame[top + line] - frame[top];
        assert!((-26..=-20).contains(&lean(64)), "{frame:?}");
        assert!((-53..=-48).contains(&lean(145)), "{frame:?}");
        assert_eq!(lean(199), lean(145), "{frame:?}");
        // the same on every frame
        assert_eq!(shifts[start + 312..start + 624], *frame);
    }

    /// One sync of 4 usec a line (Shaker D1's other screen) leaves the picture where it is.
    #[test]
    fn a_single_sync_does_not_creep() {
        let mut mon = Monitor::default();
        for l in 0..2 * 312 {
            for t in 0..RASTER_LINE_LENGTH {
                let hsync = (736..800).contains(&t);
                let vsync = l % 312 < 2;
                mon.receive((100., 0., 0.).into(), Sync { vsync, hsync });
            }
            assert_eq!(mon.shift, 0);
        }
    }

    /// A second sync 29 characters after the line sync (Shaker AY): the beam
    /// follows it a few ticks a line to the left and the picture goes back
    /// the same way when it goes away.
    #[test]
    fn a_second_sync_pulls_the_picture() {
        let mut mon = Monitor::default();
        for l in 0..40 {
            for t in 0..RASTER_LINE_LENGTH {
                let main = (736..800).contains(&t);
                let other = l >= 10 && (176..240).contains(&t);
                let hsync = main || other;
                mon.receive(
                    (100., 0., 0.).into(),
                    Sync {
                        vsync: false,
                        hsync,
                    },
                );
            }
            if l == 30 {
                // real CTM 644: 14 on the photos of Shaker AT and AY (AMSpiriT Lite: 10)
                assert_eq!(mon.shift, -14, "the plateau of the pull");
            }
        }
        // without the second sync the picture comes back (the photo of Shaker AT A: 11, 10, 9, 6, 3, 2, 0)
        let mut shifts = Vec::new();
        for _ in 0..7 {
            for t in 0..RASTER_LINE_LENGTH {
                let hsync = (736..800).contains(&t);
                mon.receive(
                    (100., 0., 0.).into(),
                    Sync {
                        vsync: false,
                        hsync,
                    },
                );
            }
            shifts.push(mon.shift);
        }
        assert_eq!(shifts, [-14, -12, -9, -6, -4, -2, -1]);
    }

    /// Where each line is on a monitor of model `M` plugged into a CPC+ or a CPC, on lines of every kind:
    /// one sync, two of them (near, far, short), eight, none.
    fn bends<M: MonitorModel>(plus: bool) -> Vec<(usize, i32)> {
        let mut monitor = MonitorOf::<M>::default();
        monitor.plugged_into(plus);
        let pulses: [&[(usize, usize)]; 9] = [
            &[(736, 64)],
            &[(736, 32), (816, 32)],
            &[(736, 64), (848, 64)],
            &[(736, 64), (176, 64)],
            &[(736, 64), (192, 64)],
            &[(736, 64), (528, 64)],
            &[(736, 64), (624, 64)],
            &[(736, 64), (96, 64), (224, 64), (352, 64), (480, 64), (608, 64), (864, 64), (992, 32)],
            &[],
        ];
        let mut lines = Vec::new();
        for kind in pulses {
            for line in 0..90 {
                let kind = if line < 50 { kind } else { pulses[0] };
                for tick in 0..RASTER_LINE_LENGTH {
                    let hsync = kind.iter().any(|&(start, width)| (start..start + width).contains(&tick));
                    monitor.receive((100., 0., 0.).into(), Sync { vsync: false, hsync });
                }
                lines.push((monitor.x, monitor.shift));
            }
        }
        lines
    }

    /// The raw picture has the deformations of the monitor sold with the machine.
    #[test]
    fn the_raw_picture_bends_as_the_machines_monitor() {
        let (cpc, plus) = (bends::<Raw>(false), bends::<Raw>(true));
        assert_eq!(cpc, bends::<Ctm644>(false));
        // (that one but for the last kind of lines, those without a sync)
        let (krusty, silent) = (bends::<CtmKrusty>(false), 8 * 90);
        assert_eq!(cpc[..silent], krusty[..silent]);
        assert_ne!(cpc[silent..], krusty[silent..]);
        assert_eq!(plus, bends::<Cm14Krusty>(true));
        assert_ne!(cpc, plus);
        // a monitor in particular is itself on any machine
        assert_eq!(cpc, bends::<Ctm644>(true));
        assert_eq!(plus, bends::<Cm14Krusty>(false));
    }

    #[test]
    fn a_train_moves_the_picture_from_its_first_sync_on_its_first_line() {
        // Shaker D4 on the real CTM 644: the left edges of the blocks before the first sync of the
        // train's first line have not moved, those after it have (and the second line keeps that)
        let mut monitor = Monitor::default();
        monitor.train_lines = 1;
        monitor.train_pull = 12;
        assert_eq!(monitor.train_shift(300), 0);
        assert_eq!(monitor.train_shift(435), 0);
        assert!(monitor.train_shift(563) <= -5);
        assert!(monitor.train_shift(691) <= monitor.train_shift(563));
        monitor.train_lines = 2;
        assert_eq!(monitor.train_shift(300), monitor.train_shift_on(1, 500));
    }

    /// Eight syncs a line (Shaker D4): the picture swings left before it settles to the right.
    #[test]
    fn a_train_of_syncs_swings_before_it_settles() {
        let mut mon = Monitor::default();
        let mut shifts = Vec::new();
        for l in 0..40 {
            for t in 0..RASTER_LINE_LENGTH {
                let hsync = if l < 10 {
                    (736..800).contains(&t)
                } else {
                    (t + 1024 - 736) % 128 < 64
                };
                mon.receive(
                    (100., 0., 0.).into(),
                    Sync {
                        vsync: false,
                        hsync,
                    },
                );
            }
            shifts.push(mon.shift);
        }
        assert_eq!(shifts[9], 0);
        assert!(shifts[10..16].iter().any(|s| *s <= -5), "{shifts:?}");
        assert_eq!(shifts[39], 12);
    }

    /// How far right (ticks) each line is drawn, against a line sync of 64 ticks, when the line
    /// syncs start at tick 736 and last `widths` ticks (0: no sync on that line).
    fn shifts_by_width(widths: &[usize]) -> Vec<i64> {
        let mut mon = Monitor::default();
        let mut out = Vec::new();
        for &width in std::iter::repeat_n(&64, 40).chain(widths) {
            for t in 0..RASTER_LINE_LENGTH {
                let hsync = (736..736 + width).contains(&t);
                mon.receive(
                    (100., 0., 0.).into(),
                    Sync {
                        vsync: false,
                        hsync,
                    },
                );
            }
            out.push(mon.x as i64);
        }
        // against the lines of a 64 ticks sync before
        let base = out[39];
        out.split_off(40).into_iter().map(|x| x - base).collect()
    }

    #[test]
    fn a_picture_moving_during_the_line_leaves_no_pixel_unpainted() {
        let mut monitor = Monitor::default();
        monitor.train_lines = 3;
        monitor.train_pull = 12;
        monitor.shift = monitor.train_shift(0);
        monitor.line = MONITOR_FIRST_LINE;
        monitor.texture.fill(0);
        let white = RgbLevels::from((100.0, 100.0, 100.0));
        for _ in 0..RASTER_LINE_LENGTH {
            monitor.paint(white, false);
        }
        let texture: &[u8] = &monitor.texture;
        let row = &texture[..MONITOR_ACTIVE_PIXELS * 3];
        assert!(monitor.shift > monitor.train_shift(0), "the picture moved right");
        assert!(row.chunks(3).all(|p| p == [255, 255, 255]));
    }

    #[test]
    fn short_syncs_are_followed_once_nothing_longer_comes() {
        let mut widths = vec![64; 10];
        widths.extend([16; 200]);
        let shifts = shifts_by_width(&widths);
        assert_eq!(shifts[40], 0, "{shifts:?}");
        assert_eq!(shifts[209], 24, "{shifts:?}");
    }

    /// Onescreen Colonies #1's logo: a pulse of 2 usec, 29 usec ahead of the line sync, is left out for two
    /// lines whose own sync is 1 usec narrower. Its edges barely move there on a real CTM 644, to the left,
    /// and by a pixel or two to the right on a real GT65
    /// (validation/hardware_tests/onescreen1).
    #[test]
    fn a_narrower_sync_makes_up_for_a_pulse_left_out() {
        fn moves<M: MonitorModel>() -> Vec<i64> {
            let mut mon = MonitorOf::<M>::default();
            let mut out = Vec::new();
            for l in 0..140 {
                let gap = (100..102).contains(&l);
                for t in 0..RASTER_LINE_LENGTH {
                    let own = (736..if gap { 784 } else { 800 }).contains(&t);
                    // (first a line sync alone, to lock on)
                    let hsync = own || (l > 20 && !gap && (272..304).contains(&t));
                    mon.receive(
                        (100., 0., 0.).into(),
                        Sync {
                            vsync: false,
                            hsync,
                        },
                    );
                }
                out.push(mon.x as i64 + i64::from(mon.shift));
            }
            let place = out[98];
            out[98..].iter().map(|x| x - place).collect()
        }
        let ctm = moves::<Ctm644>();
        assert!(ctm.iter().all(|x| (-1..=0).contains(x)), "{ctm:?}");
        let gt65 = moves::<Gt65>();
        assert!(gt65.iter().all(|x| (0..=2).contains(x)), "{gt65:?}");
        assert!(gt65.iter().any(|&x| x > 0), "{gt65:?}");
        assert_eq!(gt65[40], 0, "{gt65:?}");
    }

    /// The line oscillator is referenced to the middle of the sync: 8 ticks a microsecond of R3,
    /// down to a 2 usec C-HSYNC; a 1 usec one is not taken for a sync (see MONITOR_MIN_HSYNC_TICKS).
    #[test]
    fn a_narrower_sync_moves_the_picture_half_as_much() {
        for (width, expected) in [(48, 8), (32, 16), (16, 0)] {
            let shifts = shifts_by_width(&[width; 30]);
            assert_eq!(shifts[29], expected, "C-HSYNC of {width} ticks: {shifts:?}");
            assert!(shifts.windows(2).all(|w| w[0] <= w[1]), "{shifts:?}");
        }
    }

    /// A line without a sync (R3=2 on CRTC 1) in an R3 wave: the oscillator runs free for a line,
    /// the next sync (at the end of the next line) pulls it as usual, the beam does not restart.
    #[test]
    fn a_line_without_a_sync_does_not_restart_the_line() {
        let wave: Vec<usize> = [64, 48, 32, 16, 0, 16, 32, 48].repeat(8);
        let shifts = shifts_by_width(&wave);
        assert!(shifts.iter().all(|&s| (0..=24).contains(&s)), "{shifts:?}");
        assert!(
            shifts.windows(2).all(|w| (w[0] - w[1]).abs() <= 12),
            "{shifts:?}"
        );
    }

    /// Shaker D7: R2 moved 2 characters either way from line to line. The syncs average out in the
    /// line oscillator: what does not move in the CRTC's line does not move on the screen.
    #[test]
    fn syncs_alternately_early_and_late_leave_the_picture_in_place() {
        let mut mon = Monitor::default();
        for _ in 0..3 {
            for l in 0..312 {
                let vsync = l < 16;
                let start = match l {
                    100..=200 if l % 2 == 0 => 736 - 32,
                    100..=200 => 736 + 32,
                    _ => 736,
                };
                for t in 0..RASTER_LINE_LENGTH {
                    let hsync = (start..start + 64).contains(&t);
                    let rgb = if hsync || vsync {
                        (0., 0., 0.)
                    } else if (300..316).contains(&t) {
                        (100., 100., 100.)
                    } else {
                        (0., 0., 100.)
                    };
                    mon.receive(rgb.into(), Sync { vsync, hsync });
                }
            }
        }
        let outside = bar_x(&mon, &[40])[0];
        let rows: Vec<u32> = (90..150).collect();
        let shifted = bar_x(&mon, &rows);
        assert!(
            shifted.iter().all(|&x| (x - outside).abs() <= 6),
            "{outside}: {shifted:?}"
        );
    }

    /// The same syncs leave one line in two aside, by the monitor's own amount: the picture is to the left on the line that
    /// follows the early sync, to the right on the one that follows the late sync (the photos of
    /// validation/hardware_tests/wobble on a real CTM 644 and a real GT65).
    #[test]
    fn syncs_alternately_early_and_late_set_one_line_in_two_aside() {
        wobbles::<Ctm644>(2);
        wobbles::<CtmKrusty>(2);
        wobbles::<Gt65>(0);
    }

    fn wobbles<M: MonitorModel>(step: i32) {
        let mut mon = MonitorOf::<M>::default();
        for _ in 0..3 {
            for l in 0..312 {
                let vsync = l < 16;
                let start = match l {
                    100..=250 if l % 2 == 0 => 736 - 16,
                    100..=250 => 736 + 16,
                    _ => 736,
                };
                for t in 0..RASTER_LINE_LENGTH {
                    let hsync = (start..start + 64).contains(&t);
                    let rgb = if hsync || vsync {
                        (0., 0., 0.)
                    } else if (300..316).contains(&t) {
                        // white after an early sync (the previous line's), red after a late one
                        let white = if l % 2 == 1 { 100. } else { 0. };
                        (100., white, white)
                    } else {
                        (0., 0., 100.)
                    };
                    mon.receive(rgb.into(), Sync { vsync, hsync });
                }
            }
        }
        let rows: Vec<u32> = (130..190).collect();
        let bars = rows
            .iter()
            .map(|&y| {
                (0..M::ACTIVE_PIXELS as u32)
                    .find(|&x| mon.image().get_pixel(x, y).0[0] > 100)
                    .map_or(-1, |x| x as i32)
            })
            .collect::<Vec<_>>();
        let after_early: Vec<bool> = rows
            .iter()
            .zip(&bars)
            .map(|(&y, &x)| mon.image().get_pixel(x as u32 + 4, y).0[1] > 100)
            .collect();
        for (x, early) in bars.windows(2).zip(after_early.windows(2)) {
            assert_ne!(early[0], early[1], "{after_early:?}");
            assert_eq!(x[1] - x[0], if early[1] { -step } else { step }, "{bars:?}");
        }
    }

    /// A CRTC-like frame of 312 lines with a white bar at ticks 300..316 of every line and a white
    /// band on lines 150..154 (the monitor's picture shows where the oscillators put them).
    fn marked_frame(mon: &mut Monitor) {
        for l in 0..312 {
            let vsync = l < 16;
            for t in 0..RASTER_LINE_LENGTH {
                let hsync = (736..800).contains(&t);
                let white = (300..316).contains(&t) || (150..154).contains(&l);
                let rgb = if hsync || vsync {
                    (0., 0., 0.)
                } else if white {
                    (100., 100., 100.)
                } else {
                    (0., 0., 100.)
                };
                mon.receive(rgb.into(), Sync { vsync, hsync });
            }
        }
    }

    /// Where the bar and the band are in the monitor's last picture: `(x, y)`.
    fn marks(mon: &Monitor) -> (i32, i32) {
        let image = mon.image();
        let x = (0..MONITOR_ACTIVE_PIXELS as u32)
            .find(|&x| image.get_pixel(x, 60).0[0] > 100)
            .map_or(-1, |x| x as i32);
        let y = (0..MONITOR_HEIGHT as u32)
            .find(|&y| image.get_pixel(5, y).0[0] > 100)
            .map_or(-1, |y| y as i32);
        (x, y)
    }

    /// The x of the white bar on rows `rows` of the monitor's last picture.
    fn bar_x(mon: &Monitor, rows: &[u32]) -> Vec<i32> {
        let image = mon.image();
        rows.iter()
            .map(|&y| {
                (0..MONITOR_ACTIVE_PIXELS as u32)
                    .find(|&x| image.get_pixel(x, y).0[0] > 100)
                    .map_or(-1, |x| x as i32)
            })
            .collect()
    }

    /// The monitor's last picture after `frames` frames with the knobs at (`h`, `v`): `(x, y)` marks.
    fn marks_after(h: i8, v: i8, frames: usize) -> Vec<(i32, i32)> {
        let mut mon = Monitor::default().with_holds(h, v);
        (0..frames)
            .map(|_| {
                marked_frame(&mut mon);
                marks(&mon)
            })
            .collect()
    }

    /// The knobs at 0 are the position the monitor is set at: nothing changes.
    #[test]
    fn the_holds_at_zero_change_nothing() {
        let mut plain = Monitor::default();
        let mut set = Monitor::default().with_holds(0, 0);
        for _ in 0..3 {
            marked_frame(&mut plain);
            marked_frame(&mut set);
        }
        assert_eq!(plain.image(), set.image());
        assert_eq!(set.holds(), (0, 0));
    }

    /// H-hold detunes the line oscillator: the sync pulls it, so the picture slides sideways, smoothly
    /// and the same on every line, while the knob is within the pull's reach, and tears beyond.
    #[test]
    fn h_hold_slides_the_picture_then_tears_it() {
        let x = |h: i8| marks_after(h, 0, 3)[2].0;
        let slide: Vec<i32> = [-60, -40, -20, 0, 20, 40, 60]
            .iter()
            .map(|&h| x(h))
            .collect();
        assert!(
            slide.windows(2).all(|w| w[0] > w[1]),
            "slides with the knob: {slide:?}"
        );
        assert!(
            (x(0) - x(60)).abs() < 40 && (x(-60) - x(0)).abs() < 40,
            "{slide:?}"
        );
        for h in [100, -100] {
            let mut mon = Monitor::default().with_holds(h, 0);
            for _ in 0..3 {
                marked_frame(&mut mon);
            }
            // (rows that are not a multiple of each other: the tear repeats every few tens of lines)
            let rows = bar_x(&mon, &[30, 61, 95, 180, 214]);
            assert!(
                rows.windows(2).any(|w| w[0] != w[1]),
                "tears at {h}: {rows:?}"
            );
        }
        let mut mon = Monitor::default().with_holds(60, 0);
        for _ in 0..3 {
            marked_frame(&mut mon);
        }
        let rows = bar_x(&mon, &[30, 61, 95, 180, 214]);
        // (within the pull's remainder, a pixel)
        assert!(
            rows.windows(2).all(|w| (w[0] - w[1]).abs() <= 1),
            "steady at 60: {rows:?}"
        );
    }

    /// V-hold detunes the frame oscillator: steady in a wide range around 0, a picture that rolls
    /// when the oscillator restarts before the VSYNC comes (low) or the VSYNC comes before it listens
    /// (high).
    #[test]
    fn v_hold_rolls_the_picture_at_both_ends() {
        let steady = |v: i8| {
            let y: Vec<i32> = marks_after(0, v, 6).iter().map(|m| m.1).collect();
            y.windows(2).all(|w| w[0] == w[1])
        };
        for v in [-50, -20, 0, 20, 50] {
            assert!(steady(v), "steady at {v}");
        }
        for v in [-100, -80, 80, 100] {
            assert!(!steady(v), "rolls at {v}");
        }
    }

    /// Shaker AT/F (R2 rewritten during the HSYNC): two extra pulses a line besides the line sync. AMSpiriT
    /// and the real CPC pull the picture right by the last of them, as that pulse alone (24 usec ahead:
    /// 13 pixels, ramping in and out over a few lines); the monitor used to ignore lines with more than one.
    #[test]
    fn several_extra_pulses_pull_the_picture_by_the_last_one() {
        let mut mon = Monitor::default();
        let mut shift = 0;
        for l in 0..60 {
            for t in 0..RASTER_LINE_LENGTH {
                let main = (736..800).contains(&t);
                // a pulse 11 usec after the previous line sync, and one 24 usec before this one
                let other =
                    (10..40).contains(&l) && ((176..240).contains(&t) || (352..416).contains(&t));
                mon.receive(
                    (100., 0., 0.).into(),
                    Sync {
                        vsync: false,
                        hsync: main || other,
                    },
                );
            }
            if l == 35 {
                shift = mon.shift;
            }
        }
        assert!(
            (12..=14).contains(&shift),
            "the plateau of the pull: {shift}"
        );
        assert_eq!(mon.shift, 0, "and the picture is back after the pulses");
    }

    /// Where a sync pulse is, no light is drawn, on every tube: told apart from a black ink, also for a
    /// pulse in the middle of the line, which the locked line oscillator does not listen to.
    #[test]
    fn every_sync_is_blacker_than_a_black_ink() {
        fn check<M: MonitorModel>() {
            let mut monitor = MonitorOf::<M>::default();
            monitor.set_black_knob(DEFAULT_BLACK_KNOB);
            for l in 0..120 {
                for t in 0..RASTER_LINE_LENGTH {
                    let main = (736..800).contains(&t);
                    let other = l >= 30 && (400..464).contains(&t);
                    let hsync = main || other;
                    monitor.receive(
                        RgbLevels::BLACK,
                        Sync {
                            vsync: false,
                            hsync,
                        },
                    );
                }
            }
            let row: Vec<_> = (0..M::ACTIVE_PIXELS as u32)
                .map(|x| monitor.texture.get_pixel(x, 60).0)
                .collect();
            let blacks = row.iter().filter(|p| **p == [0, 0, 0]).count();
            assert_eq!(blacks, 64, "{}", M::NAME);
            let ink = [M::black_level(DEFAULT_BLACK_KNOB); 3];
            assert!(ink[0] >= DEFAULT_BLACK_KNOB, "{}", M::NAME);
            assert_eq!(
                row.iter().filter(|p| **p == ink).count(),
                row.len() - 64,
                "{}",
                M::NAME
            );
        }
        check::<Ctm644>();
        check::<Raw>();
        check::<Cm14>();
        check::<Gt65>();
        check::<Mm12>();
        check::<CtmKrusty>();
        check::<Cm14Krusty>();
        check::<Trinitron>();
        check::<AtariColor>();
    }

    /// The picture is made of the levels and of one sync, the composite one: the same picture whether
    /// that sync comes from one counter of the machine or from the other.
    #[test]
    fn the_picture_is_made_of_the_levels_and_the_composite_sync() {
        fn check<M: MonitorModel>() {
            let [mut one, mut other] = [(); 2].map(|()| MonitorOf::<M>::default());
            for monitor in [&mut one, &mut other] {
                monitor.set_black_knob(DEFAULT_BLACK_KNOB);
            }
            for l in 0..3 * 312 {
                for t in 0..RASTER_LINE_LENGTH {
                    let hsync = (736..800).contains(&t)
                        || (200..230).contains(&(l % 312)) && (300..332).contains(&t);
                    let vsync = l % 312 < 4;
                    // (black ink during the frame's sync, not the Gate Array's blanking)
                    let ink = if vsync || hsync {
                        0.0
                    } else {
                        (t / 16 % 3) as f32 * 50.0
                    };
                    let levels = RgbLevels::from((ink, 0.0, ink));
                    one.receive(levels, Sync { vsync, hsync });
                    let sync = hsync != vsync;
                    other.receive(
                        levels,
                        Sync {
                            vsync: !sync,
                            hsync: true,
                        },
                    );
                }
            }
            assert!(
                one.texture == other.texture && one.frame == other.frame,
                "{}",
                M::NAME
            );
        }
        check::<Ctm644>();
        check::<Raw>();
        check::<Cm14>();
        check::<Gt65>();
    }

    /// Where a monitor has the picture on 200 lines that have, besides their own pulse, others so many usec
    /// ahead of it, on the lines `with` says.
    fn far<M: MonitorModel>(others: &[usize], with: impl Fn(usize) -> bool) -> Vec<i32> {
        let mut mon = MonitorOf::<M>::default();
        (0..240)
            .map(|line| {
                for t in 0..RASTER_LINE_LENGTH {
                    let other = line >= 40
                        && with(line - 40)
                        && others.iter().any(|before| {
                            let start = 800 - before * 16;
                            (start..start + 64).contains(&t)
                        });
                    let hsync = other || (800..864).contains(&t);
                    mon.receive(
                        RgbLevels::BLACK,
                        Sync {
                            vsync: false,
                            hsync,
                        },
                    );
                }
                mon.shift
            })
            .skip(40)
            .collect()
    }

    /// FARSYNC's pictures on the real monitors (`validation/hardware_tests/farsync/real.csv`): on so many
    /// lines after the first pulse, to 2 ticks and a half (its lines are known to half of one).
    fn as_photographed(name: &str, bemu: &[i32], real: &[(usize, f32)]) {
        for &(line, real) in real {
            let near =
                [bemu[line - 1], bemu[line], bemu[line + 1]].map(|bemu| (bemu as f32 - real).abs());
            assert!(
                near.into_iter().fold(99.0, f32::min) <= 2.5,
                "{name}, line {line}: {} for {real}",
                bemu[line]
            );
        }
    }

    #[test]
    fn a_sync_far_ahead_pulls_as_on_the_real_ctm() {
        let (block, two) = (
            |line| line < 88,
            [
                (2, 3.9),
                (4, 15.6),
                (8, 21.9),
                (30, 22.0),
                (80, 22.4),
                (90, 14.6),
                (92, 3.9),
                (100, -0.7),
            ],
        );
        as_photographed("24 usec", &far::<Ctm644>(&[24], block), &two);
        as_photographed(
            "16 usec",
            &far::<Ctm644>(&[16], block),
            &[(3, 9.0), (8, 20.8), (30, 20.6), (80, 21.1), (91, 7.7)],
        );
        as_photographed(
            "Shaker AT F",
            &far::<Ctm644>(&[35, 24], block),
            &[(5, 7.2), (10, 12.0), (30, 14.6), (80, 15.5), (91, 5.1)],
        );
        // one line in the middle without its pulse
        let gap = far::<Ctm644>(&[24], |line| line != 24 && line < 48);
        as_photographed("a gap", &gap, &[(23, 22.1), (27, 16.0), (32, 20.7)]);
    }

    /// The pull of a GT65 goes by where the pulse is in the line: nothing in its middle, where a CTM's is whole.
    /// S&KOH's first part: 285 lines of each frame without a sync. It bends on some CTMs, not on all.
    #[test]
    fn lines_without_a_sync_slide_on_some_monitors_only() {
        fn slid<M: MonitorModel>() -> bool {
            let mut mon = MonitorOf::<M>::default();
            mon.log_beam();
            for line in 0..3 * 312 {
                for t in 0..RASTER_LINE_LENGTH {
                    let hsync = line % 312 >= 285 && (736..800).contains(&t);
                    let vsync = line % 312 < 4;
                    mon.receive(RgbLevels::BLACK, Sync { vsync, hsync });
                }
            }
            let log = mon.take_beam_log();
            log.windows(2).any(|pair| {
                (20..250).contains(&pair[0].line)
                    && pair[1].line == pair[0].line + 1
                    && pair[1].start - pair[0].start != RASTER_LINE_LENGTH as u64
            })
        }
        assert!(slid::<Ctm644>() && slid::<Raw>());
        assert!(!slid::<CtmKrusty>() && !slid::<Gt65>() && !slid::<Trinitron>());
    }

    /// Madness on a CRTC 0: 12 and 44 usec ahead on 64 lines. The photo of a real GT65 (issue 433) has the black blocks
    /// 14 and 17 ticks to the right at their end, 9 after 20 lines (to 3 ticks: it is one photo, whose first lines may
    /// be missing).
    #[test]
    fn madness_bends_a_gt65_a_little() {
        let bemu = far::<Gt65>(&[12, 44], |line| line < 64);
        assert!(
            (17..=23).contains(&bemu[63]) && (8..=14).contains(&bemu[20]),
            "{bemu:?}"
        );
    }

    #[test]
    fn a_sync_far_ahead_pulls_as_on_the_real_gt65() {
        let block = |line| line < 88;
        // (picture 2: filmed after the law was fitted on the others)
        as_photographed(
            "24 usec, 88 lines",
            &far::<Gt65>(&[24], block),
            &[
                (6, 7.1),
                (10, 8.1),
                (20, 9.1),
                (60, 9.1),
                (87, 9.0),
                (90, 6.0),
                (96, 1.1),
            ],
        );
        as_photographed(
            "24 usec",
            &far::<Gt65>(&[24], |line| line < 24),
            &[(3, 4.7), (10, 7.9), (20, 9.1), (27, 4.7), (31, 1.1)],
        );
        as_photographed(
            "16 usec",
            &far::<Gt65>(&[16], block),
            &[
                (5, 9.0),
                (10, 13.6),
                (24, 20.2),
                (60, 29.5),
                (87, 33.3),
                (92, 20.0),
                (100, 2.7),
            ],
        );
        as_photographed(
            "Shaker AT F",
            &far::<Gt65>(&[35, 24], block),
            &[(4, 3.0), (30, 1.0), (80, 1.1), (91, -2.5), (100, -0.5)],
        );
        assert!(far::<Gt65>(&[33], block)[10..88]
            .iter()
            .all(|shift| shift.abs() <= 1));
    }

    /// Each extra pulse shows black (4 usec here) in a picture whose black ink is a lit green (Madness).
    #[test]
    fn a_gt65_shows_every_sync_black() {
        let mut mon = GreenMonitor::default().with_black_level(Gt65::black_level(8));
        for l in 0..120 {
            for t in 0..RASTER_LINE_LENGTH {
                let main = (736..800).contains(&t);
                let other = l >= 30 && (176..240).contains(&t);
                mon.receive(
                    (0., 0., 0.).into(),
                    Sync {
                        vsync: false,
                        hsync: main || other,
                    },
                );
            }
        }
        let row: Vec<_> = (0..MONITOR_ACTIVE_PIXELS as u32)
            .map(|x| mon.texture.get_pixel(x, 40).0)
            .collect();
        let blacks = row.iter().filter(|p| **p == [0, 0, 0]).count();
        assert_eq!(blacks, 64, "the extra pulse, blacker than black");
        assert!(row.iter().filter(|p| **p != [0, 0, 0]).all(|p| p[0] == GT65_BLACK_LEVEL));
    }
}


/// What a light sensor (a light gun) sees: the picture as the beam draws it.
impl<M: MonitorModel, F: FullFrame> bemu_input::joystick_port::Screen for MonitorOf<M, F> {
    fn size(&self) -> (usize, usize) {
        (M::ACTIVE_PIXELS, M::HEIGHT)
    }

    fn drawn(&self, x: usize, y: usize) -> Option<[u8; 3]> {
        self.drawn_pixel(x, y).map(|pixel| pixel.0)
    }

    fn beam_line(&self) -> Option<usize> {
        self.line.checked_sub(self.crop_origin().1)
    }
}

#[cfg(test)]
mod paused_picture_test {
    use super::*;

    #[test]
    fn the_paused_picture_is_the_new_frame_before_the_beam_the_old_one_after() {
        let mut monitor = Monitor::default();
        let (w, h) = monitor.texture.dimensions();
        for pixel in monitor.texture.pixels_mut() {
            *pixel = image::Rgb([200, 0, 0]);
        }
        let previous = RgbImage::from_pixel(w, h, image::Rgb([0, 0, 200]));
        let (crop_x, crop_y) = monitor.crop_origin();
        monitor.x = (crop_x + 100) as usize;
        monitor.line = crop_y + 50;
        let picture = monitor.paused_picture(Some(&previous));
        // before the beam: the new frame (above it, and on its line to its left)
        assert_eq!(picture.get_pixel(10, 10).0, [200, 0, 0]);
        assert_eq!(picture.get_pixel(150, 49).0, [200, 0, 0]);
        // after it: the old frame (below, and on its line to its right)
        assert_eq!(picture.get_pixel(150, 60).0, [0, 0, 200]);
        assert_eq!(picture.get_pixel(10, 51).0, [0, 0, 200]);
        // the lines: 80 % magenta over the picture; the square on the beam
        assert_eq!(picture.get_pixel(50, 50).0, [244, 0, 204]);
        assert_eq!(picture.get_pixel(150, 50).0, [204, 0, 244]);
        assert_eq!(picture.get_pixel(100, 120).0, [204, 0, 244]);
        assert_eq!(picture.get_pixel(100, 50).0, [255, 0, 255]);
        // below the picture (in the bottom border): its line dashed on the last row
        monitor.line = crop_y + h as usize + 20;
        let picture = monitor.paused_picture(Some(&previous));
        assert_eq!(picture.get_pixel(10, h - 1).0, [244, 0, 204]);
        assert_eq!(picture.get_pixel(5, h - 1).0, [200, 0, 0]);
    }
}

#[cfg(test)]
mod lcd_test {
    use super::*;

    /// A grey frame of `lines` lines and `extra` ticks, with its VSYNC or not: whether each frame
    /// the monitor completed meanwhile shows something.
    fn frame<M: MonitorModel>(monitor: &mut MonitorOf<M>, lines: usize, extra: usize, vsync: bool) -> Vec<bool> {
        let grey = RgbLevels::from((50.0, 50.0, 50.0));
        let mut shown = Vec::new();
        for t in 0..lines * RASTER_LINE_LENGTH + extra {
            let (line, x) = (t / RASTER_LINE_LENGTH, t % RASTER_LINE_LENGTH);
            let sync = Sync { vsync: vsync && line < 4, hsync: (736..800).contains(&x) };
            monitor.receive(grey, sync);
            if let Some(frame) = monitor.take_frame() {
                shown.push(frame.pixels().any(|pixel| pixel.0 != [0, 0, 0]));
            }
        }
        shown
    }

    /// `count` frames of the standard.
    fn standard<M: MonitorModel>(monitor: &mut MonitorOf<M>, count: usize) -> Vec<bool> {
        (0..count).flat_map(|_| frame(monitor, 312, 0, true)).collect()
    }

    /// A panel that shows its picture: the frame being sent is still to come.
    fn settled() -> MonitorOf<Lcd> {
        let mut monitor = MonitorOf::<Lcd>::default();
        standard(&mut monitor, LCD_RELOCK_FRAMES as usize + 2);
        assert!(!monitor.is_muted());
        monitor
    }

    #[test]
    fn a_flat_panel_shows_more_of_the_frame_than_a_tube() {
        let lcd = MonitorOf::<Lcd>::default();
        let ctm = Monitor::default();
        assert_eq!(lcd.image().dimensions(), (832, 288));
        assert_eq!(ctm.image().dimensions(), (768, 272));
        // the tube's picture is inside the panel's, more of the frame on every side
        let ((lcd_x, lcd_y), (ctm_x, ctm_y)) = (lcd.crop_origin(), ctm.crop_origin());
        assert!(lcd_x < ctm_x && lcd_y < ctm_y);
        assert!(lcd_x + 832 > ctm_x + 768 && lcd_y + 288 > ctm_y + 272);
        // a frame is 312 lines: the panel's last line is in it
        assert!(lcd_y + 288 <= 312);
    }

    #[test]
    fn a_flat_panel_is_black_until_it_has_measured_its_frames() {
        let mut monitor = MonitorOf::<Lcd>::default();
        // (the first VSYNC ends no frame)
        let shown = standard(&mut monitor, LCD_RELOCK_FRAMES as usize + 4);
        let black = LCD_RELOCK_FRAMES as usize;
        assert_eq!(shown.len(), black + 3);
        assert!(shown[..black].iter().all(|shown| !shown), "{shown:?}");
        assert!(shown[black..].iter().all(|shown| *shown), "{shown:?}");
    }

    #[test]
    fn one_frame_a_line_too_long_or_too_short_blacks_the_panel_for_a_while() {
        for lines in [311, 313] {
            let mut monitor = settled();
            // the frame under way is the standard's; then the odd one, then the standard again
            let mut shown = frame(&mut monitor, lines, 0, true);
            shown.extend(standard(&mut monitor, LCD_RELOCK_FRAMES as usize + 6));
            let delay = LCD_MUTE_DELAY_FRAMES as usize;
            let black = LCD_RELOCK_FRAMES as usize;
            // the frame before it, the odd frame and those of the delay are shown
            assert!(shown[..1 + delay].iter().all(|shown| *shown), "{lines}: {shown:?}");
            assert!(shown[1 + delay..1 + delay + black].iter().all(|shown| !shown), "{lines}: {shown:?}");
            assert!(shown[1 + delay + black..].iter().all(|shown| *shown), "{lines}: {shown:?}");
            assert!(shown.len() > 1 + delay + black);
        }
    }

    #[test]
    fn an_odd_frame_under_the_black_starts_the_wait_again() {
        let mut monitor = settled();
        frame(&mut monitor, 313, 0, true);
        standard(&mut monitor, 60);
        assert!(monitor.is_muted());
        frame(&mut monitor, 311, 0, true);
        // the odd frame is measured when the next one starts
        let shown = standard(&mut monitor, LCD_RELOCK_FRAMES as usize + 3);
        let black = LCD_RELOCK_FRAMES as usize;
        assert!(shown[..black].iter().all(|shown| !shown), "{shown:?}");
        assert!(shown[black..].iter().all(|shown| *shown), "{shown:?}");
    }

    #[test]
    fn the_two_fields_of_an_interlaced_picture_are_the_standard() {
        let mut monitor = settled();
        for _ in 0..20 {
            // half a line more, half a line less
            assert_eq!(frame(&mut monitor, 312, 512, true), [true]);
            assert_eq!(frame(&mut monitor, 311, 512, true), [true]);
        }
        assert!(!monitor.is_muted());
    }

    #[test]
    fn frames_that_stay_odd_keep_the_panel_black() {
        let mut monitor = settled();
        // 281 lines: 55 Hz
        let shown: Vec<bool> = (0..300).flat_map(|_| frame(&mut monitor, 281, 0, true)).collect();
        assert!(shown[4..].iter().all(|shown| !shown), "{shown:?}");
        // and without any VSYNC: no picture rolls
        let mut monitor = settled();
        let shown: Vec<bool> = (0..20).flat_map(|_| frame(&mut monitor, 312, 0, false)).collect();
        assert!(shown.len() > 10);
        assert!(shown[4..].iter().all(|shown| !shown), "{shown:?}");
    }

    #[test]
    fn a_sync_pulse_in_the_screen_is_a_thin_line_on_a_flat_panel() {
        /// The row 100 of a grey frame whose lines are black from tick 400 for `black` ticks, with a
        /// sync pulse of `pulse` ticks from tick 426, as the Gate Array sends them.
        fn row<M: MonitorModel>(mut monitor: MonitorOf<M>, black: usize, pulse: usize) -> Vec<[u8; 3]> {
            let grey = RgbLevels::from((50.0, 50.0, 50.0));
            let mut last = None;
            for t in 0..2 * 312 * RASTER_LINE_LENGTH + 8 * RASTER_LINE_LENGTH {
                let (line, x) = (t / RASTER_LINE_LENGTH % 312, t % RASTER_LINE_LENGTH);
                let blank = (400..400 + black).contains(&x) || (704..928).contains(&x);
                let rgb = if blank { RgbLevels::BLACK } else { grey };
                let hsync = (426..426 + pulse).contains(&x) || (736..800).contains(&x);
                monitor.receive(rgb, Sync { vsync: line < 4, hsync });
                last = monitor.take_frame().or(last);
            }
            let frame = last.expect("a frame");
            (0..frame.width()).map(|x| frame.get_pixel(x, 100).0).collect()
        }
        let lit = |row: &[[u8; 3]]| -> Vec<usize> { (0..row.len()).filter(|x| row[*x] == LCD_SYNC_EDGE.0).collect() };
        // the black pixels of `row` from `from` on, as long as they follow each other
        let black = |row: &[[u8; 3]], from: usize| (from..row.len()).take_while(|x| row[*x] == [0, 0, 0]).count();
        // an HSYNC of 2 usec, a spike: its black, then the line on the two ticks after it
        let panel = row(settled(), 32, 1);
        let edge = lit(&panel);
        assert_eq!(edge.len(), 2, "{edge:?}");
        assert_eq!(edge[1], edge[0] + 1);
        assert_eq!(black(&panel, edge[0] - 32), 32);
        assert_ne!(panel[edge[0] - 33], [0, 0, 0]);
        assert_ne!(panel[edge[1] + 1], [0, 0, 0]);
        // 6 usec: the line at the same place, inside the black
        let longer = row(settled(), 96, 64);
        assert_eq!(lit(&longer), edge);
        assert_eq!(black(&longer, edge[0] - 32), 32);
        assert_eq!(black(&longer, edge[1] + 1), 62);
        // black without a pulse, an ink or an HSYNC of 1 usec: no line
        assert!(lit(&row(settled(), 32, 0)).is_empty());
        // a tube has no such line, and nothing on it moves for a spike
        let tube = |pulse| {
            let mut tube = Monitor::default();
            standard(&mut tube, 2);
            row(tube, 32, pulse)
        };
        let (spike, none) = (tube(1), tube(0));
        assert!(lit(&spike).is_empty());
        assert!(none.windows(34).any(|run| run[0] != [0, 0, 0] && run[33] != [0, 0, 0] && run[1..33].iter().all(|pixel| *pixel == [0, 0, 0])));
        assert_eq!(spike, none);
    }

    #[test]
    fn a_tube_shows_whatever_frames_it_is_sent() {
        let mut monitor = Monitor::default();
        let mut shown = standard(&mut monitor, 3);
        for lines in [313, 311, 281, 312] {
            shown.extend(frame(&mut monitor, lines, 0, true));
        }
        assert!(shown.len() >= 6 && shown.iter().all(|shown| *shown), "{shown:?}");
        assert!(!monitor.is_muted());
    }
}
