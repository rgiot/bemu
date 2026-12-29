//! The CRT model: parameters, profiles and the geometry of the phosphor mask.
//!
//! The approach (per-channel sub-pixel sampling of the beam, 480 triads
//! across the 768 monitor pixels i.e. an output 1.875 times wider, 4 output
//! rows per scanline, brightness-dependent spill of light into the
//! neighbouring slots, alternate triads staggered vertically like the slot
//! mask of a CTM) is inspired by the rendering source code of the ACE-DL
//! emulator (`CTM_Render.c`). This is an independent reimplementation: the
//! mask is analytic (a rounded rectangle's signed distance, shared with the
//! GPU shader) instead of hand-written pixel patterns and data-dependent
//! smoothing, and light is summed in linear space.
//!
//! Light is linear in the beam's current and the picture is stored as
//! `light^(1/2)` (see [`GAMMA`]): squares and square roots are what the SIMD
//! units do natively.
//!
//! One output pixel belongs to one phosphor slot, lit by one gun only:
//! `R G B` repeat every triad. What reaches the eye is
//! `light(x, y) = beam_c(u, v) * coverage(slot geometry, beam_c)`, optionally
//! blurred horizontally by the glass (halation).

use std::str::FromStr;

/// Source (monitor) size the model is built for.
pub const SRC_WIDTH: usize = 768;
pub const SRC_HEIGHT: usize = 272;
/// Triads across the source width: 480, as ACE-DL's 1.875 output ratio.
pub(crate) const TRIADS_ACROSS: usize = 480;

/// Exponent of the phosphors' response to the gun's level, the one of the
/// stored pictures: sRGB's is about 2.2, this is the cheap approximation.
pub const GAMMA: f32 = 2.0;

/// The tubes (and ACE-DL render modes) that can be approximated.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CrtProfile {
    /// Amstrad CTM644: slot mask, staggered triads.
    Ctm644,
    /// One CTM644 in particular, its owner's ("Krusty"): the CTM's tube, with what was measured
    /// on photographs of that monitor (validation/ctm_calibration) in place of what is eyeballed
    /// or taken from other people's CTMs. See [`Self::curvature`].
    CtmKrusty,
    /// One Amstrad CM14 in particular, the colour monitor of the Plus range, of the same owner:
    /// its glass and its beam as photographs of it show them (validation/ctm_calibration/cm14).
    /// What they cannot tell (its white, its glow, its mask) is [`Self::CtmKrusty`]'s.
    Cm14Krusty,
    /// Aperture grille (vertical wires): no gap between the vertical slots.
    Trinitron,
    /// Amstrad GT64 / GT65, the green monitors: one gun on an even layer of green phosphor, no
    /// mask. The colours are shown as their luminance.
    Gt65,
    /// Amstrad MM12, a grey monochrome monitor: as the GT65, in a grey phosphor.
    Mm12,
    /// Atari colour monitor: grille with strong scanlines.
    AtariColor,
}

impl CrtProfile {
    pub const NAMES: &'static str = "ctm|krusty|cm14|trinitron|gt65|mm12|atari";

    pub fn params(self) -> CrtParams {
        CrtParams::from_profile(self)
    }

    /// The bulge of the tube's glass, `(kx, ky)` of [`Warp`] at curvature 1: the 14" monitors
    /// of the CPC curve both ways, the Trinitron's cylinder only across, the TV the most.
    /// Eyeballed, not measured, but for Krusty's two and the GT65's.
    ///
    /// The GT65's is measured on photographs of one (`tests/fixtures/claudestrad/photos`, the
    /// `*_gt65.avif`), put square by the outline of its face: 0.044, 0.047 and 0.047 across from
    /// 38 to 41 vertical bars (HALTTEST, HALTTST2), 0.038 down from the 57 lines of CADRAGE.
    ///
    /// Krusty's is measured on a photograph of the calibration grid (`krusty1/P1000798.JPG`,
    /// taken from a little to the right of the axis): the outer horizontal lines of the 640 x
    /// 200 picture bow outwards by 12 pixels of a half-height of 774 (-13.6 at the top, +10.9 at
    /// the bottom), 1.1 % of the glass's half-height, which is `ky` = 0.022 for lines at 0.70 of
    /// it that end at 0.85 of the half-width; the outer vertical lines are straight (-1.8 and
    /// -1.0 pixels of 656, the same way on both sides: the camera's angle, not a bulge).
    ///
    /// The CM14's is the middle of seven photographs of the 27 colours (`measure_cm14.py`), each
    /// laid on bemu's screen with its own point of view: 0.008 to 0.016 across; down it is poorly
    /// known, 0.007 to 0.065 (0.027 on the sharpest photograph as in the middle).
    pub fn curvature(self) -> (f32, f32) {
        match self {
            CrtProfile::CtmKrusty => (0.0, 0.022),
            CrtProfile::Cm14Krusty => (0.010, 0.027),
            CrtProfile::Gt65 => (0.045, 0.038),
            CrtProfile::Ctm644 | CrtProfile::Mm12 => (0.025, 0.035),
            CrtProfile::Trinitron => (0.0, 0.025),
            CrtProfile::AtariColor => (0.035, 0.045),
        }
    }

    /// The outline of the tube's face: its bulge, as [`Self::curvature`], and the radius of its
    /// corners in half-sizes of the picture. The picture's own but for the CM14 and the GT65, whose tube
    /// is much rounder than the lines drawn on it: fitted on the five photographs that show its
    /// whole face lit (0.097 to 0.112 across, 0.135 to 0.178 down, corners of 0.16 to 0.19, the
    /// outline followed to half a hundredth of its half-size). The CM14's is fitted on the five
    /// that show its whole face lit (0.042 to 0.044 across, 0.062 to 0.091 down, corners of 0.122
    /// to 0.131, followed as closely).
    pub fn outline(self) -> ((f32, f32), f32) {
        match self {
            CrtProfile::Gt65 => ((0.10, 0.17), 0.17),
            CrtProfile::Cm14Krusty => ((0.042, 0.068), 0.125),
            other => (other.curvature(), 0.08),
        }
    }
}

/// The curved glass of the tube, as the viewer sees the flat picture through it: a barrel warp
/// of the whole picture (the CRT model's output), with the glass's rounded corners. The same
/// formula runs in the GPU blit (`blit.wgsl`).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Warp {
    /// Horizontal and vertical bulge: a point at (x, y) of [-1, 1]² shows the flat picture's
    /// `(x (1 + kx y²), y (1 + ky x²))`.
    pub k: (f32, f32),
    /// The bulge of the glass's outline, which cuts the picture (see [`CrtProfile::outline`]).
    pub edge: (f32, f32),
    /// Radius of the glass's corners, in half-sizes of the picture.
    pub corner: f32,
}

impl Warp {
    pub const FLAT: Warp = Warp {
        k: (0.0, 0.0),
        edge: (0.0, 0.0),
        corner: 0.0,
    };

    /// The glass of `profile`, its bulge times `scale` (0: flat).
    pub fn of(profile: CrtProfile, scale: f32) -> Self {
        if scale <= 0.0 {
            return Self::FLAT;
        }
        let (kx, ky) = profile.curvature();
        let ((ex, ey), corner) = profile.outline();
        Warp {
            k: (kx * scale, ky * scale),
            edge: (ex * scale, ey * scale),
            corner,
        }
    }

    pub fn is_flat(&self) -> bool {
        *self == Self::FLAT
    }

    /// For the point `(u, v)` of the output, in [0, 1]²: the point of the flat picture seen there
    /// and how much of it, 1 inside the glass, 0 outside and a ramp across its edge, `pixel`
    /// being an output pixel's size in the same units.
    pub fn source(&self, u: f32, v: f32, pixel: (f32, f32)) -> (f32, f32, f32) {
        let (x, y) = (2.0 * u - 1.0, 2.0 * v - 1.0);
        let wx = x * (1.0 + self.k.0 * y * y);
        let wy = y * (1.0 + self.k.1 * x * x);
        let alpha = if self.is_flat() {
            1.0
        } else {
            // distance to the glass's bulging rounded rectangle (negative inside), in half-sizes
            let r = self.corner;
            let qx = (x * (1.0 + self.edge.0 * y * y)).abs() - (1.0 - r);
            let qy = (y * (1.0 + self.edge.1 * x * x)).abs() - (1.0 - r);
            let outside = qx.max(0.0).hypot(qy.max(0.0));
            let distance = outside + qx.max(qy).min(0.0) - r;
            // a pixel is 2 * pixel half-sizes
            (0.5 - distance / (2.0 * pixel.0.min(pixel.1))).clamp(0.0, 1.0)
        };
        ((wx + 1.0) / 2.0, (wy + 1.0) / 2.0, alpha)
    }
}

impl FromStr for CrtProfile {
    type Err = String;

    fn from_str(s: &str) -> Result<Self, String> {
        match s {
            "ctm" => Ok(Self::Ctm644),
            "krusty" | "ctmkrusty" => Ok(Self::CtmKrusty),
            "cm14" | "cm14krusty" => Ok(Self::Cm14Krusty),
            "trinitron" => Ok(Self::Trinitron),
            "gt65" | "gt64" => Ok(Self::Gt65),
            "mm12" => Ok(Self::Mm12),
            "atari" => Ok(Self::AtariColor),
            other => Err(format!("unknown CRT {other:?} (expected {})", Self::NAMES)),
        }
    }
}

/// Everything that distinguishes a tube from another. Lengths in `px` are
/// output pixels; `lines` are monitor scanlines.
#[derive(Clone, Debug, PartialEq)]
pub struct CrtParams {
    /// Output pixels per triad: a multiple of 3 (3 = one pixel per slot,
    /// as ACE-DL; 6 or 9 give slots their shape, at 4 times the cost).
    pub triad_px: usize,
    /// Output rows per scanline.
    pub rows_per_line: usize,
    /// Vertical period of the slots, in scanlines.
    pub slot_pitch_lines: f32,
    /// Size of a slot relative to its cell (width, height).
    pub slot_fill: (f32, f32),
    /// Corner radius, relative to the smaller half-size of the slot.
    pub corner_radius: f32,
    /// Vertical shift of odd triads, relative to the slot pitch.
    pub stagger: f32,
    /// Standard deviation of the beam spot across and along a scanline:
    /// horizontally in monitor pixels, vertically in scanlines.
    pub beam_sigma_h: f32,
    pub beam_sigma_v: f32,
    /// Growth in px of a slot at full beam intensity: bright pixels bleed
    /// over the slot's edges.
    pub spill: f32,
    /// Light of a slot reaching its two horizontal neighbours (glass).
    pub halation: f32,
    /// Brightness relative to [`Self::white_norm`]'s calibration, where a
    /// white field has the same mean light as without a mask. Each gun lights
    /// only a third of the surface, so 3 keeps the mean light of a picture
    /// (ACE-DL's 2.6): the brightest slots clip.
    pub gain: f32,
    /// A monochrome tube: the colour of its phosphor, as the light of each of the three primaries
    /// for a full white (the green of a GT65, the grey of an MM12). Every slot is lit by the
    /// luminance of the picture instead of the gun of its colour. `None`: a colour tube.
    pub phosphor: Option<[f32; 3]>,
    /// The light a black reaches, as a share of the light of a white field (as a camera or an eye
    /// takes it, the mask and the scanlines averaged): a tube never is black. The dark areas of the
    /// photographs of real CPCs on a CTM (the Shaker site's, 89 screens of the five CRTC types) are
    /// at 3.5 % of the light of the white of the same picture (half of the screens between 2.8 and
    /// 5.1 %), where bemu's black ink gave 0.1 %: the beam at the level of a black ink and the
    /// glass's glare. See [`Self::veil_light`].
    pub veil: f32,
    /// How much darker the edge of the picture is than its centre, the light falling as
    /// `1 - vignette * r²` with `r` 1 at the middle of an edge. Measured on the photographs: the
    /// white of a CTM's screen is 0.72 of the centre's at the middle of the edge, 0.62 at the
    /// corners' distance (a camera's lens takes its share of it). It is more than the photographs'
    /// 0.30 a unit of r² in light because the white of the model is clipped: the centre is above 1.
    pub vignette: f32,
    /// How strong the glow is, 1 as TuxAPE's. See `kernel.rs` (the glow of the frame).
    pub glow: f32,
    /// The share kept of the glow's **close** part, the halo around the bright (1: TuxAPE's weight
    /// [`GLOW_CLOSE`]). The wide part, which lifts the dark of a picture to what the photographs
    /// show, is `glow` alone: the photographs cannot tell the halo (their dark areas ask for the
    /// wide part), and on a real CTM it is seen much weaker than TuxAPE's.
    pub glow_halo: f32,
    /// How far to the right of the red and green the blue gun lands (convergence), in pixels of the
    /// monitor's frame (the source is 768 across): TuxAPE measured a fifth of a mode 1 pixel on
    /// photographs of a CTM. 0 on the other tubes.
    pub blue_shift: f32,
    /// How much wider the blue gun's spot is than the others' (its Gaussian's sigma times this).
    pub blue_width: f32,
    /// How much finer the beam is at low light: the scanline's Gaussian is this share of its width
    /// at a black and all of it at a white, growing with the level (a beam's spot swells with its
    /// current; TuxAPE: "scan lines show most in the middle tones", 0.27 to 0.37 of a line).
    /// 1: a constant width.
    pub beam_thin: f32,
    /// What the tube's white is: the light of each gun times this (a cold white: TuxAPE's
    /// 0.95, 0.99, 1.05). Ignored by the monochrome tubes.
    pub white: [f32; 3],
    /// The phosphors' persistence: the time constant `tau` (ms) of the exponential fall of the
    /// light of each gun's phosphor (red, green, blue; the same three for a monochrome tube) once
    /// the beam has gone. See [`Self::decay`].
    ///
    /// The P22 phosphors of a colour tube fall to a tenth of their light within a millisecond or
    /// two, nothing a frame later: the afterglow that is seen (a moving sprite leaving a trail,
    /// a flashing raster) is the eye's own persistence as much as the tube's. These are the
    /// perceptual values that give it on a sample-and-hold screen, eyeballed: red longest, then
    /// green, blue shortest, as the phosphors themselves.
    pub persistence: [f32; 3],
}

/// The time between two of the monitor's frames, in ms: the persistence falls by this much a frame,
/// whatever the host's refresh rate.
pub const FRAME_MS: f32 = 20.0;

/// The veil's default share of a white's light: none, a black picture is black (the dark areas
/// of the photographs, 3.5 % of the white, are the glow's wide part: see [`GLOW_WIDE`]). `veil`
/// stays a parameter for a constant floor.
pub(crate) const VEIL: f32 = 0.0;

/// The glow's grid: a cell is 4 pixels of the source.
pub(crate) const GLOW_W: usize = SRC_WIDTH / 4;
pub(crate) const GLOW_H: usize = SRC_HEIGHT / 4;
/// The coarse grid of the wide blur: four fine cells to a coarse one (and a last row).
pub(crate) const GLOW_CW: usize = GLOW_W / 4;
pub(crate) const GLOW_CH: usize = GLOW_H / 4 + 1;

/// The glow of what is bright on what is around it, as TuxAPE's view of a CTM has it (what it
/// measured on photographs: right beside a large bright area the dark is lit to a few hundredths
/// of it, still to a hundredth a third of the screen away): the picture blurred a little and a
/// great deal, each added with its weight. Sigmas in pixels of the source (3 and 80 mode 1
/// pixels of the 384 of the frame: the wide one is what the photographs ask for, see [`GLOW`]).
pub(crate) const GLOW_CLOSE: (f32, f32) = (6.0, 0.12);
pub(crate) const GLOW_WIDE: (f32, f32) = (160.0, 0.085);
/// How strong it is, for 1 as TuxAPE's weights. Checked on 89 photographs of real CTMs: with
/// these weights and a wide blur of 80 mode 1 pixels the dark areas of the photographs come out
/// at 3.46 % of the white's light, where they measure 3.50 %; fitting the two weights freely
/// gives 0.085 for the wide one, TuxAPE's own value (the data cannot tell the close one, whose
/// light is under a pixel of the edge of the bright).
pub(crate) const GLOW: f32 = 1.0;
/// The share of the close part of the glow kept: 0.3 of TuxAPE's (a real CTM's halo, as the owner
/// of one sees it, is much weaker than that).
pub(crate) const GLOW_HALO: f32 = 0.3;

/// The taps of a Gaussian of `sigma` cells, from -4 sigma to 4 sigma, their sum 1: what the CPU
/// blur and the GPU's (`kernel.rs`) share.
pub(crate) fn gauss_taps(sigma: f32) -> Vec<f32> {
    let sigma = sigma.max(1e-3);
    let radius = (sigma * 4.0).ceil() as isize;
    let mut kernel: Vec<f32> = (-radius..=radius)
        .map(|d| (-((d * d) as f32) / (2.0 * sigma * sigma)).exp())
        .collect();
    let sum: f32 = kernel.iter().sum();
    kernel.iter_mut().for_each(|k| *k /= sum);
    kernel
}

/// What the real CTMs' photographs show of the edges, see [`CrtParams::vignette`].
pub(crate) const VIGNETTE: f32 = 0.55;

/// The height of a CTM's beam, in lines (its Gaussian's sigma at a white): one line runs into the
/// next, so a CTM shows no scan lines, where a GT65 does. On Krusty's photographs of plain colours
/// (`krusty1`, eight pixels to a line) the lines modulate the light by 0.005 to 0.02 for the bright
/// ones and 0.04 for the grey (a Gaussian of 0.44 to 0.55 of a line, the camera's blur included);
/// what is seen there is the stripes of the phosphor. With 0.38, and 0.73 of it at a black, the grey
/// here had 0.32 of them.
pub(crate) const CTM_BEAM: f32 = 0.5;
/// And at a black, of [`CTM_BEAM`]: the darkest colours of the same photographs (red 6, green 9
/// where the phosphor fades) still have 0.09 to 0.13.
pub(crate) const CTM_BEAM_THIN: f32 = 0.85;

/// The height of the CM14's beam, as [`CTM_BEAM`]: finer, its lines show in the dark colours. On
/// its sharpest photograph (three pixels to a line) they modulate the light of the grey by 0.14, of
/// the half blue, red and magenta by 0.16 to 0.18, and of the bright colours by 0.02 to 0.03: a
/// Gaussian of 0.35 to 0.37 of a line at the first, 0.46 at the last. The camera's blur takes a part
/// of the lines away and its sharpening gives some back, neither known.
pub(crate) const CM14_BEAM: f32 = 0.46;
/// And at a black, of [`CM14_BEAM`].
pub(crate) const CM14_BEAM_THIN: f32 = 0.74;

/// Krusty's white: a cold one, 9300 K as light of the sRGB primaries (0.70, 1, 1.17 of the
/// green's, here with the luminance of a white kept). The camera, its white balance at 7300 K,
/// sees that tube's white at 0.71, 1, 1.37, room lit or dark: colder still than 9300 K, which
/// is 0.75, 1, 1.05 at that balance. But the camera makes its colours more vivid by an amount it
/// does not tell, which widens such a gap, so the standard cold white of the tubes of that time
/// is taken: what is measured is at least as cold.
pub(crate) const KRUSTY_WHITE: [f32; 3] = [0.75, 1.07, 1.26];

/// Krusty's fall towards the edges: its white screen is `1 - 0.27 r²` of the centre's light
/// (0.26 with the room lit; 0.78 of the centre at 0.85 of the way to the sides, 0.6 to 0.7 near
/// the corners), where the photographs behind [`VIGNETTE`] have 0.30: the same share of it. The
/// camera's lens, wide open, takes a part of both.
pub(crate) const KRUSTY_VIGNETTE: f32 = VIGNETTE * 0.27 / 0.30;

/// Krusty's glow, of [`GLOW`]: in the dark, the black picture inside a white border is at less
/// than 0.1 % of the white a twentieth of its width from the border (0.9 % at a hundredth, 0.6 %
/// at a fiftieth: the camera's blur as much as the tube), and the black between the patches of
/// the palette at 0.2 to 0.7 % of the white patches. The wide glow of [`GLOW_WIDE`] gives several
/// percent there: it matches photographs taken in lit rooms, where the glass sends the room's
/// light back (13 % of the white on Krusty with the lamp on). A tenth of it is kept, and the
/// close part as it was ([`GLOW_HALO`] is divided by this).
pub(crate) const KRUSTY_GLOW: f32 = 0.1;

/// The [`CrtParams::slot_fill`] of a tube with no mask: slots larger than their cells, so that no
/// edge of one ever shows.
pub(crate) const NO_MASK: (f32, f32) = (3.0, 3.0);

/// The luminance of a pixel's light: the green screen of the CPC shows the colours as the
/// luminance they would have on a black and white television.
pub const LUMA: [f32; 3] = [0.299, 0.587, 0.114];

impl CrtParams {
    pub(crate) fn from_profile(profile: CrtProfile) -> Self {
        let base = Self {
            triad_px: 3,
            rows_per_line: 4,
            slot_pitch_lines: 1.0,
            slot_fill: (0.82, 0.72),
            corner_radius: 0.45,
            stagger: 0.5,
            beam_sigma_h: 0.5,
            beam_sigma_v: 0.38,
            spill: 0.5,
            halation: 0.10,
            gain: 3.0,
            phosphor: None,
            veil: VEIL,
            vignette: VIGNETTE,
            glow: GLOW,
            glow_halo: GLOW_HALO,
            blue_shift: 0.0,
            blue_width: 1.0,
            beam_thin: 1.0,
            white: [1.0; 3],
            persistence: [7.0, 6.0, 5.0],
        };
        // A monochrome monitor: a single gun on an even layer of phosphor, so no slot nor triad, only
        // the scan lines (close-ups of the GT65's photographs show nothing else). One gun has no
        // convergence to miss, and its beam is finer than a colour tube's: the scan lines of the
        // photographs are modulated by 0.23 to 0.27 of their light, a Gaussian of 0.27 to 0.29 of a
        // line once the camera's own blur is taken off. TuxAPE, on photographs of another GT65, finds
        // it finer in the middle tones than in the brightest (0.23 to 0.39): between the two. The
        // white of a full screen falls by less than a tenth towards the edges (nothing measurable up
        // to 0.9 of the way).
        let mono = Self {
            slot_fill: NO_MASK,
            stagger: 0.0,
            spill: 0.0,
            gain: 1.0,
            beam_sigma_v: 0.34,
            beam_thin: 0.73,
            ..base.clone()
        };
        match profile {
            // what TuxAPE measured on photographs of a CTM: a blue gun a fifth of a pixel off and
            // wider, a cold white
            CrtProfile::Ctm644 => Self {
                blue_shift: 0.4,
                blue_width: 1.5,
                beam_sigma_v: CTM_BEAM,
                beam_thin: CTM_BEAM_THIN,
                white: [0.95, 0.99, 1.05],
                persistence: [8.0, 7.0, 6.0],
                ..base
            },
            // The CTM's, with what bursts filmed of the calibration screens on Krusty's tell
            // (validation/ctm_calibration: `measure_ctm.py krusty2`, its figures in
            // `krusty2/measures.json`). Its exponent is the monitor's (`KRUSTY_EXPONENT`).
            CrtProfile::CtmKrusty => Self {
                blue_shift: 0.4,
                blue_width: 1.5,
                beam_sigma_v: CTM_BEAM,
                beam_thin: CTM_BEAM_THIN,
                white: KRUSTY_WHITE,
                vignette: KRUSTY_VIGNETTE,
                glow: KRUSTY_GLOW,
                glow_halo: GLOW_HALO / KRUSTY_GLOW,
                persistence: [8.0, 7.0, 6.0],
                ..base
            },
            CrtProfile::Cm14Krusty => Self {
                beam_sigma_v: CM14_BEAM,
                beam_thin: CM14_BEAM_THIN,
                ..Self::from_profile(CrtProfile::CtmKrusty)
            },
            CrtProfile::Trinitron => Self {
                slot_fill: (0.9, 1.2),
                stagger: 0.0,
                spill: 0.4,
                gain: 3.0,
                ..base
            },
            CrtProfile::Gt65 => Self {
                // The green of the 310GNB31 (service manual), out of what a camera or an sRGB screen
                // can hold, so each camera has its own idea of it. Red and blue for a green of 1: 0.21
                // and 0.17, or 0.02 and 0.60, on the photographs here (the same monitor), 0.13 and
                // 0.23, or 0.03 and 0.42, for the two cameras of TuxAPE's. Their geometric mean.
                phosphor: Some([0.06, 1.0, 0.31]),
                vignette: 0.10,
                // a fast phosphor: TuxAPE filmed a square put out, and a twentieth of its light is
                // left at the next frame
                persistence: [6.7; 3],
                ..mono
            },
            CrtProfile::Mm12 => Self {
                phosphor: Some([0.78, 0.80, 0.84]),
                persistence: [8.0; 3],
                ..mono
            },
            CrtProfile::AtariColor => Self {
                slot_fill: (1.0, 1.2),
                stagger: 0.0,
                spill: 0.4,
                beam_sigma_v: 0.30,
                gain: 3.0,
                ..base
            },
        }
    }

    /// What is left of the light of each phosphor (red, green, blue) after `frames` of the monitor's
    /// frames: `exp(-frames * FRAME_MS / (tau * afterglow))`, where `afterglow` scales the
    /// [`Self::persistence`] of the tube (0: none, 1: the tube's). The kernels keep the light of
    /// each source pixel as `max(new light, decay * light kept)`, in linear light: a still picture
    /// is not changed, a pixel that goes dark fades out over the next frames.
    ///
    /// `frames` counts the monitor's frames, not the host's refreshes: 0 (the same frame drawn
    /// again) keeps the light as it is (1), so a frame shown on several refreshes does not fade
    /// twice.
    pub fn decay(&self, afterglow: f32, frames: u32) -> [f32; 3] {
        if frames == 0 {
            return [1.0; 3];
        }
        if !(afterglow > 0.0) {
            return [0.0; 3];
        }
        self.persistence.map(|tau| {
            if tau > 0.0 {
                (-(frames as f32) * FRAME_MS / (tau * afterglow)).exp()
            } else {
                0.0
            }
        })
    }

    /// The same tube drawn `level` times larger in both directions (`level` >= 1): a picture to
    /// shrink to a large window, the slots and the scanlines finer relative to it.
    pub fn scaled(&self, level: usize) -> Self {
        let level = level.max(1);
        Self {
            triad_px: self.triad_px * level,
            rows_per_line: self.rows_per_line * level,
            ..self.clone()
        }
    }

    /// The light, added to every slot whatever its gun, that makes a black the [`Self::veil`] of a
    /// white field's mean light.
    pub(crate) fn veil_light(&self) -> f32 {
        if self.veil <= 0.0 {
            return 0.0;
        }
        self.veil * self.white_light()
    }

    /// The light of the glow where the picture is white (see `kernel.rs`).
    pub(crate) fn glow_light(&self) -> f32 {
        self.glow * self.white_light()
    }

    /// Whether the parameters can be rendered: finite, widths and fills above zero, a triad of whole
    /// slots (the kernels index tables by them: a NaN or a zero would read out of bounds).
    pub(crate) fn validate(&self) -> Result<(), String> {
        let positive = [
            ("beam_sigma_h", self.beam_sigma_h),
            ("beam_sigma_v", self.beam_sigma_v),
            ("blue_width", self.blue_width),
            ("beam_thin", self.beam_thin),
            ("slot_fill.0", self.slot_fill.0),
            ("slot_fill.1", self.slot_fill.1),
            ("gain", self.gain),
        ];
        for (name, value) in positive {
            if !(value.is_finite() && value > 0.0) {
                return Err(format!("CRT parameter {name} must be above 0, not {value}"));
            }
        }
        if self.beam_thin > 1.0 {
            return Err(format!("CRT parameter beam_thin must be at most 1, not {}", self.beam_thin));
        }
        let others = [self.spill, self.halation, self.veil, self.vignette, self.glow, self.glow_halo, self.blue_shift];
        if others.iter().chain(self.white.iter()).any(|v| !v.is_finite()) {
            return Err("a CRT parameter is not finite".into());
        }
        if self.triad_px == 0 || self.triad_px % 3 != 0 || self.rows_per_line == 0 || self.pitch_rows() == 0 {
            return Err(format!(
                "CRT triad_px ({}) must be a multiple of 3 and rows_per_line ({}) above 0",
                self.triad_px, self.rows_per_line
            ));
        }
        Ok(())
    }

    /// The mean light of a white field, worked out as the renderers do: each slot's light, the
    /// halation of its neighbours, the clipping of what is too bright, averaged over a period of
    /// the pattern and over the three guns (the one phosphor of a mono tube).
    pub(crate) fn white_light(&self) -> f32 {
        let scale = self.gain * self.white_norm();
        let (slot, pitch) = (self.slot_px() as isize, self.pitch_rows());
        let period = self.rows_per_line * pitch;
        let width = 2 * self.triad_px;
        let (h, centre) = (self.halation, 1.0 - 2.0 * self.halation);
        let gauss = |d: f32| (-d * d / (2.0 * self.beam_sigma_v * self.beam_sigma_v)).exp();
        let mut total = 0.0;
        let guns: &[usize] = if self.phosphor.is_some() { &[1] } else { &[0, 1, 2] };
        for y in 0..period {
            let f = (y as f32 + 0.5) / self.rows_per_line as f32 - 0.5;
            let line = f.floor();
            let level = gauss(f - line) + gauss(line + 1.0 - f);
            let light: Vec<f32> = (0..width)
                .map(|x| level * coverage(self.slot_distance(x, y), self.spill, level) * scale)
                .collect();
            for &gun in guns {
                // the light of the gun at output column `x`: lit slots only
                let own = |x: isize| {
                    let x = x.rem_euclid(width as isize) as usize;
                    if self.channel(x) == gun {
                        light[x]
                    } else {
                        0.0
                    }
                };
                for x in 0..width as isize {
                    total += (centre * own(x) + h * (own(x - slot) + own(x + slot))).min(1.0);
                }
            }
        }
        total / (period * width * guns.len()) as f32
    }

    /// Width of a slot, in output pixels.
    pub(crate) fn slot_px(&self) -> usize {
        (self.triad_px / 3).max(1)
    }

    /// Vertical period of the slots, in output rows.
    pub(crate) fn pitch_rows(&self) -> usize {
        ((self.rows_per_line as f32 * self.slot_pitch_lines).round() as usize).max(1)
    }

    pub fn output_size(&self) -> (usize, usize) {
        (
            TRIADS_ACROSS * self.triad_px,
            SRC_HEIGHT * self.rows_per_line,
        )
    }

    /// Output pixels per monitor pixel.
    pub(crate) fn x_ratio(&self) -> f32 {
        (TRIADS_ACROSS * self.triad_px) as f32 / SRC_WIDTH as f32
    }

    /// The phosphor (0 = red, 1 = green, 2 = blue) of output column `x`; a monochrome tube has the
    /// one (called green here, its colour is [`Self::phosphor`]).
    pub fn channel(&self, x: usize) -> usize {
        if self.phosphor.is_some() {
            1
        } else {
            (x / self.slot_px()) % 3
        }
    }

    /// Factor making the mean light of a full-white field equal to what the
    /// monitor sends: the mask and the dark gaps between scanlines hide a
    /// part of it. Computed over one period of the pattern.
    pub(crate) fn white_norm(&self) -> f32 {
        let pitch = self.pitch_rows();
        let period = self.rows_per_line * pitch;
        let gauss = |d: f32| (-d * d / (2.0 * self.beam_sigma_v * self.beam_sigma_v)).exp();
        let mut total = 0.0;
        for y in 0..period {
            let f = (y as f32 + 0.5) / self.rows_per_line as f32 - 0.5;
            let line = f.floor();
            let level = gauss(f - line) + gauss(line + 1.0 - f);
            for x in 0..2 * self.triad_px {
                total += level * coverage(self.slot_distance(x, y), self.spill, level);
            }
        }
        (period * 2 * self.triad_px) as f32 / total
    }

    /// Signed distance, in px, from the centre of output pixel (`x`, `y`) to
    /// the edge of its slot: negative inside, 0 on the edge. Periodic in `y`
    /// with [`Self::pitch_rows`], and in `x` with two triads.
    pub(crate) fn slot_distance(&self, x: usize, y: usize) -> f32 {
        let slot_w = self.slot_px() as f32;
        let pitch = self.pitch_rows() as f32;
        let slot = x / self.slot_px();
        let triad = slot / 3;
        let shift = if triad % 2 == 1 {
            self.stagger * pitch
        } else {
            0.0
        };
        // position in the slot's cell, the cell's centre being the origin
        let px = (x as f32 + 0.5) - (slot as f32 * slot_w) - slot_w / 2.0;
        let py = ((y as f32 + 0.5 - shift).rem_euclid(pitch)) - pitch / 2.0;
        let half = (
            self.slot_fill.0 * slot_w / 2.0,
            self.slot_fill.1 * pitch / 2.0,
        );
        let radius = (self.corner_radius * half.0.min(half.1)).max(0.0);
        rounded_box_distance(px, py, half.0, half.1, radius)
    }
}

/// Signed distance to a rounded rectangle of half-sizes (`hx`, `hy`),
/// corners rounded by `r`, centred on the origin.
pub(crate) fn rounded_box_distance(px: f32, py: f32, hx: f32, hy: f32, r: f32) -> f32 {
    let qx = px.abs() - (hx - r);
    let qy = py.abs() - (hy - r);
    let outside = (qx.max(0.0) * qx.max(0.0) + qy.max(0.0) * qy.max(0.0)).sqrt();
    outside + qx.max(qy).min(0.0) - r
}

/// Fraction of output pixel covered by its slot, grown by `spill * level`.
#[inline]
pub fn coverage(distance: f32, spill: f32, level: f32) -> f32 {
    (0.5 - (distance - spill * level)).clamp(0.0, 1.0)
}

#[cfg(test)]
mod test {
    use super::*;

    #[test]
    fn profiles_parse() {
        for name in CrtProfile::NAMES.split('|') {
            assert!(name.parse::<CrtProfile>().is_ok(), "{name}");
        }
        assert!("crt".parse::<CrtProfile>().is_err());
    }

    #[test]
    fn ctm_output_is_ace_dl_s() {
        // 768 * 1.875 wide, 4 rows per scanline
        assert_eq!(CrtProfile::Ctm644.params().output_size(), (1440, 1088));
    }

    #[test]
    fn channels_repeat_red_green_blue() {
        let p = CrtProfile::Ctm644.params();
        assert_eq!(
            (0..7).map(|x| p.channel(x)).collect::<Vec<_>>(),
            [0, 1, 2, 0, 1, 2, 0]
        );
        let wide = CrtParams { triad_px: 6, ..p };
        assert_eq!(
            (0..6).map(|x| wide.channel(x)).collect::<Vec<_>>(),
            [0, 0, 1, 1, 2, 2]
        );
    }

    #[test]
    fn mask_is_periodic_and_staggered() {
        let p = CrtParams {
            triad_px: 9,
            ..CrtProfile::Ctm644.params()
        };
        let pitch = p.pitch_rows();
        for x in 0..30 {
            for y in 0..pitch {
                assert_eq!(p.slot_distance(x, y), p.slot_distance(x, y + 3 * pitch));
                // two triads further, the same
                assert_eq!(
                    p.slot_distance(x, y),
                    p.slot_distance(x + 2 * p.triad_px, y)
                );
            }
        }
        // odd triads are shifted by half a pitch (slot 1 of triad 0 is at x=4,
        // slot 1 of triad 1 at x=4 + triad_px)
        for y in 0..pitch {
            let odd = p.slot_distance(4 + p.triad_px, y);
            let even_shifted = p.slot_distance(4, y + pitch / 2);
            assert!(
                (odd - even_shifted).abs() < 1e-4,
                "row {y}: {odd} vs {even_shifted}"
            );
        }
    }

    #[test]
    fn grille_has_no_vertical_gap() {
        let p = CrtProfile::Trinitron.params();
        for y in 0..p.pitch_rows() {
            assert!(p.slot_distance(1, y) < 0.0);
        }
    }

    /// The monochrome monitors have one gun and no mask: every point of the screen is lit alike.
    #[test]
    fn a_monochrome_tube_has_no_mask() {
        for profile in [CrtProfile::Gt65, CrtProfile::Mm12] {
            for level in [1, 2, 3] {
                let p = profile.params().scaled(level);
                for y in 0..2 * p.pitch_rows() {
                    for x in 0..2 * p.triad_px {
                        assert_eq!(coverage(p.slot_distance(x, y), p.spill, 0.0), 1.0, "{profile:?} ({x}, {y})");
                    }
                }
            }
        }
    }

    /// The scan lines show on a GT65, not on a CTM: how much the light of a plain colour changes from
    /// the middle of a line to between two lines.
    #[test]
    fn a_gt65_shows_its_scan_lines_a_ctm_does_not() {
        let modulation = |profile: CrtProfile, light: f32| {
            let p = profile.params();
            let sigma = p.beam_sigma_v * (p.beam_thin + (1.0 - p.beam_thin) * light);
            2.0 * (-2.0 * (std::f32::consts::PI * sigma).powi(2)).exp()
        };
        for light in [0.1, 0.25, 0.5] {
            assert!(modulation(CrtProfile::Gt65, light) > 0.3);
            assert!(modulation(CrtProfile::Ctm644, light) < 0.06);
            assert!(modulation(CrtProfile::CtmKrusty, light) < 0.06);
        }
        // the CM14 is between the two, as on its photographs: in the dark colours, not the bright
        assert!((0.13..0.19).contains(&modulation(CrtProfile::Cm14Krusty, 0.1)));
        assert!(modulation(CrtProfile::Cm14Krusty, 1.0) < 0.035);
    }

    /// The face of a GT65 is rounder than its picture's lines: the corners are cut, a text screen's
    /// (640 x 200 of the 768 x 272) are not.
    #[test]
    fn the_glass_of_a_gt65_cuts_the_border_not_the_text() {
        let warp = Warp::of(CrtProfile::Gt65, 1.0);
        let alpha = |x: f32, y: f32| warp.source((x + 1.0) / 2.0, (y + 1.0) / 2.0, (1e-3, 1e-3)).2;
        for (sx, sy) in [(1.0, 1.0), (-1.0, 1.0), (1.0, -1.0), (-1.0, -1.0)] {
            assert_eq!(alpha(640.0 / 768.0 * sx, 200.0 / 272.0 * sy), 1.0);
            assert_eq!(alpha(0.93 * sx, 0.93 * sy), 0.0);
        }
        assert_eq!(alpha(0.99, 0.0), 1.0);
        // the CTM's still shows there
        assert_eq!(Warp::of(CrtProfile::Ctm644, 1.0).source(0.965, 0.965, (1e-3, 1e-3)).2, 1.0);
    }

    #[test]
    fn calibrated_gain_makes_up_for_the_mask() {
        // (the masks alone: the same beam)
        let grille = CrtProfile::Trinitron.params();
        let ctm = CrtParams { beam_sigma_v: grille.beam_sigma_v, ..CrtProfile::Ctm644.params() }.white_norm();
        let grille = grille.white_norm();
        assert!(ctm > grille, "{ctm} {grille}");
    }

    #[test]
    fn coverage_grows_with_level() {
        assert!(coverage(0.5, 0.8, 1.0) > coverage(0.5, 0.8, 0.0));
        assert_eq!(coverage(-3.0, 0.0, 0.0), 1.0);
        assert_eq!(coverage(3.0, 0.0, 0.0), 0.0);
    }
}
