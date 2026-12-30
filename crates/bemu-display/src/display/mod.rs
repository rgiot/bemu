//! Post-processing of the monitor's frames for display and recording.
//!
//! The [`bemu_core::monitor::Monitor`] produces an "ideal" picture, one pixel per
//! 16MHz tick; a [`DisplayFilter`] turns it into what is shown (and recorded).
//! [`RawFilter`] is that ideal picture, with its scanlines doubled; other
//! filters approximate a real CRT. Filters only ever see completed frames, so
//! the screenshots of the test suites (which use the monitor's frames
//! directly) are not affected.

// The CRT is written once, in the `bemu-crt` crate: its parameters, and its CubeCL kernels that
// run on the GPU (Vulkan, Metal, DX12 and a page's WebGPU, drawn by `CrtPass`) and, for the filters
// that read the picture back (`KernelCrt`: recordings, screenshots), on CubeCL's CPU backend when
// there is no GPU. The phosphors' persistence (the afterglow) is part of it.
pub use bemu_crt::params as crt;
#[cfg(feature = "crt-gpu")]
mod gpu;
#[cfg(all(test, feature = "crt-gpu", crt_cpu))]
mod gpu_tests;
#[cfg(feature = "crt-gpu")]
mod picture;
pub mod resize;

pub use crt::{CrtParams, CrtProfile, Warp};
#[cfg(all(feature = "crt-gpu", not(target_arch = "wasm32")))]
pub use gpu::wait_for;
#[cfg(all(feature = "crt-gpu", not(target_arch = "wasm32")))]
pub use bemu_crt::{Backend, KernelCrt};
#[cfg(feature = "crt-gpu")]
pub use bemu_crt::{gpu_backends, CrtPass, GpuContext, GpuFrame};
#[cfg(feature = "crt-gpu")]
pub use gpu::{Blit, FrameTexture, Resampler};
#[cfg(feature = "crt-gpu")]
pub use picture::{picture_scale, Picture};

use image::RgbImage;
use std::str::FromStr;

/// Width of the raw output: the monitor's active width (`48 * 8 * 2`).
pub const RAW_WIDTH: usize = 48 * 8 * 2; // 768
/// Height of the raw output: each of the monitor's 272 lines drawn twice,
/// for a roughly correct 4:3 aspect instead of a squashed one.
pub const RAW_HEIGHT: usize = 272 * 2;

/// Width of a flat panel's picture: the 52 usec it digitises of a line, sampled at the rate of
/// the 625-line standard's square pixels (14.75 MHz), where the CPC's own clock gives 832 ticks:
/// twelve samples for thirteen of the finest pixels of mode 2.
pub const LCD_WIDTH: usize = 768;
/// Height of a flat panel's picture: its 288 lines, each drawn twice. 768 by 576 is the standard's
/// 4:3 picture.
pub const LCD_HEIGHT: usize = 288 * 2;

/// How large the picture is shown in its room.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum PictureSize {
    /// A whole factor of the picture (the profile's resolution for a CRT): every CPC pixel the
    /// same size, the largest that fits.
    #[default]
    Whole,
    /// A whole factor too, but a CRT is drawn directly at that resolution (its slots and
    /// scanlines finer) instead of enlarging the picture of the profile.
    Integer,
    /// The largest size that fits, by any factor: a CRT is drawn at the finest resolution that
    /// covers the room, then resized without moiré.
    Maximal,
}

impl PictureSize {
    /// From the settings' two switches (`Maximal` first).
    pub fn of(maximal: bool, integer: bool) -> Self {
        match (maximal, integer) {
            (true, _) => Self::Maximal,
            (false, true) => Self::Integer,
            (false, false) => Self::Whole,
        }
    }
}

/// Whose raw picture is shown: the monitor the machine is plugged into, which says where the lines are
/// (what its line oscillator makes of the sync pulses) and how light a black ink is.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum RawMonitor {
    /// The one sold with the machine: a CTM 644, or the CM14 of a CPC+.
    #[default]
    OfMachine,
    Ctm,
    Cm14,
    Gt65,
    Mm12,
    Trinitron,
    Atari,
}

/// What `--display` selects.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DisplayMode {
    /// The monitor's ideal picture without its tube, scanlines doubled. (A flat panel has no tube: its
    /// own is [`Self::Lcd`].)
    Raw(RawMonitor),
    /// A flat panel behind a digitiser ([`bemu_core::monitor::Lcd`]): more of the frame than a
    /// tube shows, flat, sampled by the panel's own clock, and black while the frames are not the
    /// standard's.
    Lcd,
    /// An approximation of a CRT, see [`crt`].
    Crt(CrtProfile),
}

impl Default for DisplayMode {
    fn default() -> Self {
        Self::RAW
    }
}

impl DisplayMode {
    pub const NAMES: &'static str =
        "raw|raw-ctm|raw-cm14|raw-gt65|raw-mm12|raw-trinitron|raw-atari|\
                                     lcd|ctm|krusty|cm14|trinitron|gt65|mm12|atari";

    /// The raw picture of the machine's own monitor.
    pub const RAW: Self = Self::Raw(RawMonitor::OfMachine);

    /// The raw picture, whichever monitor it is of.
    pub fn is_raw(self) -> bool {
        matches!(self, Self::Raw(_))
    }

    /// Size of the pictures of this mode.
    pub fn output_size(self) -> (usize, usize) {
        match self {
            Self::Raw(_) => (RAW_WIDTH, RAW_HEIGHT),
            Self::Lcd => (LCD_WIDTH, LCD_HEIGHT),
            Self::Crt(profile) => profile.params().output_size(),
        }
    }

    /// A monitor the picture is of, one model for each tube (see
    /// [`bemu_core::monitor::MonitorModel`]: a GT64/GT65 takes its sync and black on the LUM
    /// output). The raw picture is what the beam of a monitor draws, shown without its tube: the
    /// machine's own, a CTM 644 or a CM14, or the one asked for. The model is chosen here, once: the
    /// monitor made is compiled for it.
    pub fn monitor(self) -> Box<dyn bemu_core::monitor::AnyMonitor> {
        use bemu_core::monitor::{
            AtariColor, Cm14, Cm14Krusty, Ctm644, CtmKrusty, Gt65, Lcd, Mm12, MonitorOf, Raw,
            Trinitron,
        };
        match self {
            Self::Lcd => Box::new(MonitorOf::<Lcd>::default()),
            Self::Raw(RawMonitor::OfMachine) => Box::new(MonitorOf::<Raw>::default()),
            Self::Raw(RawMonitor::Ctm) => Box::new(MonitorOf::<Ctm644>::default()),
            Self::Raw(RawMonitor::Cm14) => Box::new(MonitorOf::<Cm14>::default()),
            Self::Raw(RawMonitor::Gt65) => Box::new(MonitorOf::<Gt65>::default()),
            Self::Raw(RawMonitor::Mm12) => Box::new(MonitorOf::<Mm12>::default()),
            Self::Raw(RawMonitor::Trinitron) => Box::new(MonitorOf::<Trinitron>::default()),
            Self::Raw(RawMonitor::Atari) => Box::new(MonitorOf::<AtariColor>::default()),
            Self::Crt(CrtProfile::Ctm644) => Box::new(MonitorOf::<Ctm644>::default()),
            Self::Crt(CrtProfile::CtmKrusty) => Box::new(MonitorOf::<CtmKrusty>::default()),
            Self::Crt(CrtProfile::Cm14Krusty) => Box::new(MonitorOf::<Cm14Krusty>::default()),
            Self::Crt(CrtProfile::Trinitron) => Box::new(MonitorOf::<Trinitron>::default()),
            Self::Crt(CrtProfile::Gt65) => Box::new(MonitorOf::<Gt65>::default()),
            Self::Crt(CrtProfile::Mm12) => Box::new(MonitorOf::<Mm12>::default()),
            Self::Crt(CrtProfile::AtariColor) => Box::new(MonitorOf::<AtariColor>::default()),
        }
    }

    /// The name of [`Self::monitor`]'s model: two displays of the same name share a monitor.
    pub fn monitor_name(self) -> &'static str {
        use bemu_core::monitor::{
            AtariColor, Cm14, Cm14Krusty, Ctm644, CtmKrusty, Gt65, Lcd, Mm12, MonitorModel, Raw,
            Trinitron,
        };
        match self {
            Self::Lcd => Lcd::NAME,
            Self::Raw(RawMonitor::OfMachine) => Raw::NAME,
            Self::Raw(RawMonitor::Ctm) => Ctm644::NAME,
            Self::Raw(RawMonitor::Cm14) => Cm14::NAME,
            Self::Raw(RawMonitor::Gt65) => Gt65::NAME,
            Self::Raw(RawMonitor::Mm12) => Mm12::NAME,
            Self::Raw(RawMonitor::Trinitron) => Trinitron::NAME,
            Self::Raw(RawMonitor::Atari) => AtariColor::NAME,
            Self::Crt(CrtProfile::Ctm644) => Ctm644::NAME,
            Self::Crt(CrtProfile::CtmKrusty) => CtmKrusty::NAME,
            Self::Crt(CrtProfile::Cm14Krusty) => Cm14Krusty::NAME,
            Self::Crt(CrtProfile::Trinitron) => Trinitron::NAME,
            Self::Crt(CrtProfile::Gt65) => Gt65::NAME,
            Self::Crt(CrtProfile::Mm12) => Mm12::NAME,
            Self::Crt(CrtProfile::AtariColor) => AtariColor::NAME,
        }
    }

    /// A short name for it, as the menu's (Video > Monitor > Rendering) and the status bar's.
    pub fn label(self) -> &'static str {
        match self {
            Self::Raw(RawMonitor::OfMachine) => "Raw",
            Self::Raw(RawMonitor::Ctm) => "Raw CTM",
            Self::Raw(RawMonitor::Cm14) => "Raw CM14",
            Self::Raw(RawMonitor::Gt65) => "Raw GT65",
            Self::Raw(RawMonitor::Mm12) => "Raw MM12",
            Self::Raw(RawMonitor::Trinitron) => "Raw Trinitron",
            Self::Raw(RawMonitor::Atari) => "Raw Atari",
            Self::Lcd => "LCD",
            Self::Crt(CrtProfile::Ctm644) => "CTM",
            Self::Crt(CrtProfile::CtmKrusty) => "CTM Krusty",
            Self::Crt(CrtProfile::Cm14Krusty) => "CM14 Krusty",
            Self::Crt(CrtProfile::Trinitron) => "Trinitron",
            Self::Crt(CrtProfile::Gt65) => "GT65",
            Self::Crt(CrtProfile::Mm12) => "MM12",
            Self::Crt(CrtProfile::AtariColor) => "Atari",
        }
    }

    /// The next mode, cycling through all of them (what F9 does), the raw pictures as one.
    pub fn next(self) -> Self {
        match self {
            Self::Raw(_) => Self::Lcd,
            Self::Lcd => Self::Crt(CrtProfile::Ctm644),
            Self::Crt(CrtProfile::Ctm644) => Self::Crt(CrtProfile::CtmKrusty),
            Self::Crt(CrtProfile::CtmKrusty) => Self::Crt(CrtProfile::Cm14Krusty),
            Self::Crt(CrtProfile::Cm14Krusty) => Self::Crt(CrtProfile::Trinitron),
            Self::Crt(CrtProfile::Trinitron) => Self::Crt(CrtProfile::Gt65),
            Self::Crt(CrtProfile::Gt65) => Self::Crt(CrtProfile::Mm12),
            Self::Crt(CrtProfile::Mm12) => Self::Crt(CrtProfile::AtariColor),
            Self::Crt(CrtProfile::AtariColor) => Self::RAW,
        }
    }

    /// The filter implementing this mode, on the CPU (CubeCL's CPU backend: no adapter needed).
    #[cfg(not(target_arch = "wasm32"))]
    pub fn filter(self) -> Box<dyn DisplayFilter> {
        self.filter_on(false, 0.0, 0.0)
    }

    /// The filter implementing this mode: the CRT kernels on the GPU if `gpu` and possible (an
    /// adapter is available), else on the CPU backend (the other way round if `gpu` is false: the
    /// CPU's picture does not depend on the machine). A CRT is seen through its glass, curved
    /// `curvature` times its profile's bulge (0: flat), see [`Warp`], its phosphors' persistence
    /// `afterglow` times the tube's (0: none, see [`crt::CrtParams::decay`]). The raw picture where
    /// no CRT can be rendered (built without `crt-gpu`, no adapter and no software rendering).
    #[cfg(not(target_arch = "wasm32"))]
    pub fn filter_on(self, gpu: bool, curvature: f32, afterglow: f32) -> Box<dyn DisplayFilter> {
        let warp = self.warp(curvature);
        if let Self::Crt(profile) = self {
            #[cfg(feature = "crt-gpu")]
            {
                let order = if gpu {
                    [Backend::Gpu, Backend::Cpu]
                } else {
                    [Backend::Cpu, Backend::Gpu]
                };
                let mut errors = Vec::new();
                for backend in order {
                    match KernelCrt::new(profile.params(), warp, backend) {
                        Ok(filter) => return Box::new(filter.with_afterglow(afterglow)),
                        Err(e) => errors.push(e),
                    }
                }
                eprintln!("no CRT rendering ({}): the raw picture is shown", errors.join("; "));
            }
            #[cfg(not(feature = "crt-gpu"))]
            {
                let _ = (profile, warp, gpu, afterglow);
                eprintln!("built without the crt-gpu feature: the raw picture is shown");
            }
            return Box::new(RawFilter);
        }
        if self == Self::Lcd {
            return Box::new(LcdFilter::default());
        }
        // raw: the doubled picture, never curved (see `warp`)
        Box::new(RawFilter)
    }

    /// The glass of this mode, curved `curvature` times its profile's bulge: flat for raw.
    pub fn warp(self, curvature: f32) -> Warp {
        match self {
            Self::Raw(_) | Self::Lcd => Warp::FLAT,
            Self::Crt(profile) => Warp::of(profile, curvature),
        }
    }
}

impl FromStr for DisplayMode {
    type Err = String;

    fn from_str(s: &str) -> Result<Self, String> {
        match s {
            "raw" => Ok(Self::RAW),
            "raw-ctm" => Ok(Self::Raw(RawMonitor::Ctm)),
            "raw-cm14" => Ok(Self::Raw(RawMonitor::Cm14)),
            "raw-gt65" | "raw-gt64" => Ok(Self::Raw(RawMonitor::Gt65)),
            "raw-mm12" => Ok(Self::Raw(RawMonitor::Mm12)),
            "raw-trinitron" => Ok(Self::Raw(RawMonitor::Trinitron)),
            "raw-atari" => Ok(Self::Raw(RawMonitor::Atari)),
            "lcd" => Ok(Self::Lcd),
            other => other
                .parse()
                .map(Self::Crt)
                .map_err(|_| format!("unknown display {other:?} (expected {})", Self::NAMES)),
        }
    }
}

/// Turns a monitor frame into the picture to display, in 0RGB pixels.
pub trait DisplayFilter {
    /// `(width, height)` of the picture produced for the monitor's frames.
    /// Fixed over the filter's life, so a window or a recording can be sized
    /// from it.
    fn output_size(&self) -> (usize, usize);

    /// Fill `dst` (`width * height` pixels, see [`Self::output_size`]) from
    /// `src`. A `src` smaller than expected is letterboxed in black.
    fn render(&mut self, src: &RgbImage, dst: &mut [u32]);

    /// [`Self::render`] of the monitor's frame `src` coming `frames` frames after the last one
    /// rendered (0: the same frame again): what a CRT's phosphors keep of the frames before
    /// depends on it. A filter without persistence just renders `src`.
    fn render_frames(&mut self, src: &RgbImage, dst: &mut [u32], frames: u32) {
        let _ = frames;
        self.render(src, dst);
    }

    /// The phosphors' persistence, `afterglow` times the tube's (0: none). Nothing for a filter
    /// without phosphors.
    fn set_afterglow(&mut self, afterglow: f32) {
        let _ = afterglow;
    }

    /// A freshly allocated, filtered `src`.
    fn render_to_image(&mut self, src: &RgbImage) -> RgbImage {
        let (width, height) = self.output_size();
        let mut buffer = vec![0u32; width * height];
        self.render(src, &mut buffer);
        let mut image = RgbImage::new(width as u32, height as u32);
        for (pixel, packed) in image.pixels_mut().zip(&buffer) {
            pixel.0 = [(packed >> 16) as u8, (packed >> 8) as u8, *packed as u8];
        }
        image
    }
}

#[cfg(all(feature = "crt-gpu", not(target_arch = "wasm32")))]
impl DisplayFilter for KernelCrt {
    fn output_size(&self) -> (usize, usize) {
        KernelCrt::output_size(self)
    }

    fn render(&mut self, src: &RgbImage, dst: &mut [u32]) {
        KernelCrt::render(self, src, dst);
    }

    fn render_frames(&mut self, src: &RgbImage, dst: &mut [u32], frames: u32) {
        KernelCrt::render_frames(self, src, dst, frames);
    }

    fn set_afterglow(&mut self, afterglow: f32) {
        KernelCrt::set_afterglow(self, afterglow);
    }
}

/// The monitor's picture as is, each scanline drawn twice.
pub struct RawFilter;

impl DisplayFilter for RawFilter {
    fn output_size(&self) -> (usize, usize) {
        (RAW_WIDTH, RAW_HEIGHT)
    }

    fn render(&mut self, src: &RgbImage, dst: &mut [u32]) {
        dst.fill(0);
        let width = (src.width() as usize).min(RAW_WIDTH);
        let height = (src.height() as usize).min(RAW_HEIGHT / 2);
        for y in 0..height {
            for x in 0..width {
                let pixel = src.get_pixel(x as u32, y as u32);
                let packed = (pixel[0] as u32) << 16 | (pixel[1] as u32) << 8 | pixel[2] as u32;
                dst[(y * 2) * RAW_WIDTH + x] = packed;
                dst[(y * 2 + 1) * RAW_WIDTH + x] = packed;
            }
        }
    }
}

/// What a flat panel's digitiser makes of the monitor's frame (one pixel a tick of the CPC's 16
/// MHz): [`LCD_WIDTH`] samples a line, each the mean of what the line carries during it. A pixel
/// of mode 2 is a little narrower than a sample, so thin vertical lines come out uneven and a
/// pattern of them beats: what such a screen shows of the CPC's 80 columns.
#[derive(Default)]
pub struct LcdSampler {
    /// For each sample, the first tick under it and the share (of `from`) of that tick and of
    /// the next two, for frames `from` ticks wide.
    taps: Vec<(usize, [u32; 3])>,
    from: usize,
}

impl LcdSampler {
    fn prepare(&mut self, from: usize) {
        if self.from == from && !self.taps.is_empty() {
            return;
        }
        self.from = from;
        // in units of 1 / (from * LCD_WIDTH) of the line: a tick is LCD_WIDTH, a sample `from`
        self.taps = (0..LCD_WIDTH)
            .map(|sample| {
                let (start, end) = (sample * from, (sample + 1) * from);
                let first = start / LCD_WIDTH;
                let mut shares = [0u32; 3];
                for (tap, share) in shares.iter_mut().enumerate() {
                    let (left, right) = ((first + tap) * LCD_WIDTH, (first + tap + 1) * LCD_WIDTH);
                    *share = right.min(end).saturating_sub(left.max(start)) as u32;
                }
                (first, shares)
            })
            .collect();
    }

    /// The line `row` (RGB, any width from [`LCD_WIDTH`] to three times it) as [`LCD_WIDTH`]
    /// samples, given to `put` with their place.
    pub fn line(&mut self, row: &[u8], mut put: impl FnMut(usize, [u8; 3])) {
        let from = row.len() / 3;
        if !(LCD_WIDTH..=3 * LCD_WIDTH).contains(&from) {
            // not a panel's frame (the display is being changed): as it is, cut or padded
            for (x, pixel) in row.chunks_exact(3).take(LCD_WIDTH).enumerate() {
                put(x, [pixel[0], pixel[1], pixel[2]]);
            }
            return;
        }
        self.prepare(from);
        let total = from as u32;
        for (x, (first, shares)) in self.taps.iter().enumerate() {
            let mut sum = [0u32; 3];
            for (tap, share) in shares.iter().enumerate() {
                if *share != 0 {
                    let pixel = &row[(first + tap) * 3..][..3];
                    for (sum, level) in sum.iter_mut().zip(pixel) {
                        *sum += share * u32::from(*level);
                    }
                }
            }
            put(x, sum.map(|sum| ((sum + total / 2) / total) as u8));
        }
    }

    /// `src` as the panel's samples: [`LCD_WIDTH`] across, its lines as they are (RGB).
    pub fn frame(&mut self, src: &RgbImage, out: &mut RgbImage) {
        let (width, height) = (src.width() as usize, src.height());
        if out.dimensions() != (LCD_WIDTH as u32, height) {
            *out = RgbImage::new(LCD_WIDTH as u32, height);
        }
        if width == 0 {
            return;
        }
        let out: &mut [u8] = out;
        for (row, samples) in src.as_raw().chunks_exact(width * 3).zip(out.chunks_exact_mut(LCD_WIDTH * 3)) {
            samples.fill(0);
            self.line(row, |x, pixel| samples[x * 3..x * 3 + 3].copy_from_slice(&pixel));
        }
    }
}

/// A flat panel's picture ([`DisplayMode::Lcd`]): the frame sampled by the panel
/// ([`LcdSampler`]), each line drawn twice.
#[derive(Default)]
pub struct LcdFilter {
    sampler: LcdSampler,
}

impl DisplayFilter for LcdFilter {
    fn output_size(&self) -> (usize, usize) {
        (LCD_WIDTH, LCD_HEIGHT)
    }

    fn render(&mut self, src: &RgbImage, dst: &mut [u32]) {
        dst.fill(0);
        let width = src.width() as usize;
        if width == 0 {
            return;
        }
        let rows = src.as_raw().chunks_exact(width * 3).take(LCD_HEIGHT / 2);
        for (row, lines) in rows.zip(dst.chunks_exact_mut(2 * LCD_WIDTH)) {
            let (first, second) = lines.split_at_mut(LCD_WIDTH);
            self.sampler.line(row, |x, [r, g, b]| {
                first[x] = u32::from(r) << 16 | u32::from(g) << 8 | u32::from(b);
            });
            second.copy_from_slice(first);
        }
    }
}

#[cfg(test)]
mod test {
    use super::*;

    #[test]
    fn a_flat_panel_samples_thirteen_ticks_in_twelve() {
        // a flat colour stays what it is, to the edges
        let mut filter = LcdFilter::default();
        let flat = RgbImage::from_pixel(832, 288, image::Rgb([10, 200, 77]));
        let picture = filter.render_to_image(&flat);
        assert_eq!(picture.dimensions(), (LCD_WIDTH as u32, LCD_HEIGHT as u32));
        assert!(picture.pixels().all(|pixel| pixel.0 == [10, 200, 77]));
        // every tick weighs the same in the samples: the light of a line is kept
        let mut ramp = RgbImage::new(832, 1);
        for (x, pixel) in ramp.pixels_mut().enumerate() {
            pixel.0 = [(x * 7 % 256) as u8, (x % 2 * 255) as u8, 0];
        }
        let (mut sampler, mut samples) = (LcdSampler::default(), RgbImage::new(1, 1));
        sampler.frame(&ramp, &mut samples);
        assert_eq!(samples.dimensions(), (LCD_WIDTH as u32, 1));
        let light = |image: &RgbImage, channel: usize| -> f64 {
            image.pixels().map(|pixel| f64::from(pixel.0[channel])).sum::<f64>() / f64::from(image.width())
        };
        for channel in 0..2 {
            assert!((light(&ramp, channel) - light(&samples, channel)).abs() < 0.5, "channel {channel}");
        }
        // mode 2's finest stripes (a tick lit, a tick dark) are no longer two levels: they beat,
        // a period of thirteen ticks in twelve samples
        let greens: Vec<u8> = samples.pixels().map(|pixel| pixel.0[1]).collect();
        let distinct: std::collections::BTreeSet<u8> = greens.iter().copied().collect();
        assert!(distinct.len() > 4, "{distinct:?}");
        assert_eq!(greens[..24], greens[24..48], "the beat comes back every 24 samples");
        // each line twice
        let mut lines = RgbImage::new(832, 2);
        for x in 0..832 {
            lines.put_pixel(x, 1, image::Rgb([255, 255, 255]));
        }
        let picture = filter.render_to_image(&lines);
        assert_eq!(picture.get_pixel(5, 1).0, [0, 0, 0]);
        assert_eq!(picture.get_pixel(5, 2).0, [255, 255, 255]);
        assert_eq!(picture.get_pixel(5, 3).0, [255, 255, 255]);
        assert_eq!(picture.get_pixel(5, 4).0, [0, 0, 0]);
        // a frame of another monitor (the display is being changed) is shown as it is
        let other = RgbImage::from_pixel(768, 272, image::Rgb([1, 2, 3]));
        let picture = filter.render_to_image(&other);
        assert_eq!(picture.get_pixel(767, 543).0, [1, 2, 3]);
        assert_eq!(picture.get_pixel(767, 544).0, [0, 0, 0]);
    }

    #[test]
    fn the_size_comes_from_the_two_switches() {
        assert_eq!(PictureSize::of(false, false), PictureSize::Whole);
        assert_eq!(PictureSize::of(false, true), PictureSize::Integer);
        assert_eq!(PictureSize::of(true, true), PictureSize::Maximal);
    }

    #[test]
    fn raw_doubles_each_line_and_letterboxes() {
        let mut src = RgbImage::new(2, 1);
        src.put_pixel(0, 0, image::Rgb([1, 2, 3]));
        src.put_pixel(1, 0, image::Rgb([255, 0, 0]));
        let mut dst = vec![7u32; RAW_WIDTH * RAW_HEIGHT];
        RawFilter.render(&src, &mut dst);
        assert_eq!(dst[0], 0x010203);
        assert_eq!(dst[1], 0xFF0000);
        assert_eq!(dst[RAW_WIDTH], 0x010203);
        assert_eq!(dst[2], 0);
        assert_eq!(dst[2 * RAW_WIDTH], 0);
    }

    #[test]
    fn mode_parses() {
        assert_eq!("raw".parse::<DisplayMode>(), Ok(DisplayMode::RAW));
        assert_eq!(
            "raw-cm14".parse::<DisplayMode>(),
            Ok(DisplayMode::Raw(RawMonitor::Cm14))
        );
        // every name of the help is one
        for name in DisplayMode::NAMES.split('|') {
            assert!(name.parse::<DisplayMode>().is_ok(), "{name}");
        }
        assert_eq!("lcd".parse::<DisplayMode>(), Ok(DisplayMode::Lcd));
        assert_eq!(
            "ctm".parse::<DisplayMode>(),
            Ok(DisplayMode::Crt(CrtProfile::Ctm644))
        );
        // GT64 and GT65 are the same green tube
        assert_eq!(
            "gt64".parse::<DisplayMode>(),
            Ok(DisplayMode::Crt(CrtProfile::Gt65))
        );
        assert_eq!(
            "mm12".parse::<DisplayMode>(),
            Ok(DisplayMode::Crt(CrtProfile::Mm12))
        );
        assert_eq!(
            "krusty".parse::<DisplayMode>(),
            Ok(DisplayMode::Crt(CrtProfile::CtmKrusty))
        );
        assert_eq!(
            "cm14".parse::<DisplayMode>(),
            Ok(DisplayMode::Crt(CrtProfile::Cm14Krusty))
        );
        assert!("nope".parse::<DisplayMode>().is_err());
    }

    #[test]
    fn each_tube_has_its_monitor_and_raw_is_the_machine_s() {
        let mut names = Vec::new();
        let mut mode = DisplayMode::RAW.next();
        while mode != DisplayMode::RAW {
            assert_eq!(mode.monitor().model_name(), mode.monitor_name());
            assert!(!names.contains(&mode.monitor_name()), "{mode:?}");
            names.push(mode.monitor_name());
            mode = mode.next();
        }
        // seven tubes and the flat panel
        assert_eq!(names.len(), 8);
        assert!(names.contains(&"LCD"));
        assert_eq!(DisplayMode::RAW.monitor_name(), "raw");
        assert_eq!(DisplayMode::RAW.monitor().model_name(), "raw");
        // the raw picture of a kind of monitor: that monitor, without its tube
        for (name, monitor) in [
            ("raw-ctm", "CTM 644"),
            ("raw-cm14", "CM14"),
            ("raw-gt65", "GT65"),
            ("raw-mm12", "MM12"),
            ("raw-trinitron", "Trinitron"),
            ("raw-atari", "Atari colour"),
        ] {
            let mode: DisplayMode = name.parse().unwrap();
            assert!(mode.is_raw());
            assert_eq!(mode.monitor_name(), monitor);
            assert_eq!(mode.monitor().model_name(), monitor);
            assert_eq!(mode.output_size(), (RAW_WIDTH, RAW_HEIGHT));
            assert_eq!(mode.next(), DisplayMode::Lcd);
        }
    }

    #[test]
    fn next_cycles_through_every_mode() {
        let start = DisplayMode::RAW;
        let mut mode = start.next();
        let mut seen = vec![start];
        while mode != start {
            assert!(!seen.contains(&mode));
            seen.push(mode);
            mode = mode.next();
        }
        assert_eq!(seen.len(), 9);
    }

    #[test]
    fn render_to_image_has_the_output_size() {
        let image = RawFilter.render_to_image(&RgbImage::new(768, 272));
        assert_eq!(
            (image.width() as usize, image.height() as usize),
            (RAW_WIDTH, RAW_HEIGHT)
        );
    }
}
