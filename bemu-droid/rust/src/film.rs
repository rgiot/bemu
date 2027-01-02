//! What is filmed of the machine: its pictures and its sound, by the CPC's own clock, for the phone's
//! encoders (`Film.kt`). A phone too slow for them loses pictures, never sound nor time. What runs fast
//! (a wait skipped, the fast forward) is not in the film, nor is a pause.

use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::mpsc::{channel, Receiver, RecvTimeoutError, Sender};
use std::sync::Arc;
use std::time::Duration;

use image::RgbImage;

/// The sound of a film: stereo, at the rate every AAC encoder takes.
pub const RATE: u32 = 48_000;

const T_STATES_PER_SECOND: u64 = 4_000_000;

/// The pictures that wait for the encoder, at most.
const WAITING: usize = 6;

/// How far the sound may be from the time of the CPC before it is put right.
const APART: u64 = RATE as u64 / 10;

/// A frame filmed.
pub struct Shot {
    /// When it is in the film, in microseconds.
    pub time: u64,
    pub picture: Option<RgbImage>,
    /// Stereo, interleaved, at [`RATE`]: what follows the shot before.
    pub sound: Vec<i16>,
}

/// The side of the emulator.
pub struct Film {
    shots: Sender<Shot>,
    /// The pictures not taken yet.
    waiting: Arc<AtomicUsize>,
    /// How long the film is, in T-states.
    time: u64,
    /// The sound given, in samples for each ear.
    heard: u64,
    resampler: Resampler,
    /// The frames, those drawn, and the pictures lost to encoders too slow.
    count: [u32; 3],
}

/// The side of the encoders.
pub struct Shots {
    shots: Receiver<Shot>,
    waiting: Arc<AtomicUsize>,
}

/// A film, and what its shots come from.
pub fn film() -> (Film, Shots) {
    let (shots, taken) = channel();
    let waiting = Arc::new(AtomicUsize::new(0));
    let film = Film { shots, waiting: Arc::clone(&waiting), time: 0, heard: 0, resampler: Resampler::default(), count: [0; 3] };
    (film, Shots { shots: taken, waiting })
}

/// The next shot, or that there is none yet (`Ok(None)`); the film is over (`Err`).
pub fn next(shots: &Shots, wait: Duration) -> Result<Option<Shot>, ()> {
    match shots.shots.recv_timeout(wait) {
        Ok(shot) => {
            if shot.picture.is_some() {
                shots.waiting.fetch_sub(1, Ordering::Relaxed);
            }
            Ok(Some(shot))
        }
        Err(RecvTimeoutError::Timeout) => Ok(None),
        Err(RecvTimeoutError::Disconnected) => Err(()),
    }
}

impl Film {
    /// A frame of `t_states` more: its `picture` (none: not drawn) and the `samples` heard, stereo at
    /// `rate` (none: silence). `false` when nobody takes the film any more.
    pub fn push(&mut self, t_states: u64, picture: Option<&RgbImage>, samples: &[f32], rate: u32) -> bool {
        let time = self.time * 1_000_000 / T_STATES_PER_SECOND;
        self.time += t_states;
        let mut sound = Vec::new();
        self.resampler.run(samples, rate, &mut sound);
        let due = self.time * u64::from(RATE) / T_STATES_PER_SECOND;
        let heard = self.heard + (sound.len() / 2) as u64;
        if samples.is_empty() && heard < due || heard + APART < due {
            sound.resize(sound.len() + 2 * (due - heard) as usize, 0);
        } else if heard > due + APART {
            sound.truncate(sound.len().saturating_sub(2 * (heard - due) as usize));
        }
        self.heard += (sound.len() / 2) as u64;
        // (the sound, small, always waits)
        let drawn = picture.is_some();
        let picture = picture.filter(|_| self.waiting.load(Ordering::Relaxed) < WAITING).cloned();
        if picture.is_some() {
            self.waiting.fetch_add(1, Ordering::Relaxed);
        }
        self.count[0] += 1;
        self.count[1] += u32::from(drawn);
        self.count[2] += u32::from(drawn && picture.is_none());
        self.shots.send(Shot { time, picture, sound }).is_ok()
    }
}

impl Drop for Film {
    fn drop(&mut self) {
        let [frames, drawn, lost] = self.count;
        log::info!("filmed: {frames} frames, {drawn} drawn, {lost} lost");
    }
}

/// Stereo samples brought to [`RATE`]: each is the mean of those it stands for.
#[derive(Default)]
struct Resampler {
    sum: [f32; 2],
    count: u32,
    /// How far the output is, in input samples times [`RATE`].
    phase: u32,
}

impl Resampler {
    fn run(&mut self, samples: &[f32], rate: u32, out: &mut Vec<i16>) {
        if rate == 0 {
            return;
        }
        for ears in samples.chunks_exact(2) {
            self.sum[0] += ears[0];
            self.sum[1] += ears[1];
            self.count += 1;
            self.phase += RATE;
            if self.phase < rate {
                continue;
            }
            let mean = self.sum.map(|sum| (sum / self.count as f32 * 32767.0).clamp(-32768.0, 32767.0) as i16);
            while self.phase >= rate {
                self.phase -= rate;
                out.extend(mean);
            }
            (self.sum, self.count) = ([0.0; 2], 0);
        }
    }
}

/// A plane of an encoder's picture: a byte every `pixel` bytes, a line every `line`.
pub struct Plane {
    pub bytes: *mut u8,
    pub len: usize,
    pub line: usize,
    pub pixel: usize,
}

impl Plane {
    /// The row `y` of `width` values, each from `value`; what falls out of the plane is dropped.
    fn row(&mut self, y: usize, width: usize, value: impl Fn(usize) -> u8) {
        for x in 0..width {
            let at = y * self.line + x * self.pixel;
            if at < self.len {
                // SAFETY: inside the plane, `len` bytes that are its caller's to write (see `paint`)
                unsafe { self.bytes.add(at).write(value(x)) };
            }
        }
    }
}

/// `picture`, stretched to `width` by `height`, in the planes of an encoder (YUV 4:2:0, BT.709,
/// 16 to 235).
///
/// # Safety
/// Each plane's `bytes` are valid for writes of `len` bytes. Two planes may interleave.
pub unsafe fn paint(picture: &RgbImage, width: usize, height: usize, [y, u, v]: &mut [Plane; 3]) {
    let (from_width, from_height) = (picture.width() as usize, picture.height() as usize);
    if from_width == 0 || from_height == 0 {
        return;
    }
    let rgb = picture.as_raw();
    let mut shown = (usize::MAX, [Vec::new(), Vec::new(), Vec::new()]);
    for row in 0..height {
        let from = row * from_height / height;
        if shown.0 != from {
            let line = &rgb[from * from_width * 3..][..from_width * 3];
            let of = |weights: [i32; 3], zero: i32| -> Vec<u8> {
                line.chunks_exact(3)
                    .map(|p| {
                        let sum: i32 = weights.iter().zip(p).map(|(weight, &value)| weight * i32::from(value)).sum();
                        (((sum + (1 << 15)) >> 16) + zero).clamp(0, 255) as u8
                    })
                    .collect()
            };
            shown = (from, [of([11966, 40254, 4064], 16), of([-6596, -22189, 28784], 128), of([28784, -26145, -2640], 128)]);
        }
        let [luma, blue, red] = &shown.1;
        y.row(row, width, |x| luma[x * from_width / width]);
        if row % 2 == 0 {
            u.row(row / 2, width / 2, |x| blue[2 * x * from_width / width]);
            v.row(row / 2, width / 2, |x| red[2 * x * from_width / width]);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const FRAME: u64 = 312 * 64 * 4;

    #[test]
    fn the_sound_and_the_pictures_keep_the_time_of_the_cpc() {
        let (mut film, shots) = film();
        let picture = RgbImage::new(4, 2);
        let samples = vec![0.5; 2 * 192_000 * FRAME as usize / 4_000_000];
        let (mut pictures, mut heard, mut last) = (0, 0, 0);
        for frame in 0..500 {
            // (no sound for two seconds: the device was lost)
            let silent = (100..200).contains(&frame);
            assert!(film.push(FRAME, Some(&picture), if silent { &[] } else { &samples }, 192_000));
            // (an encoder that stops for a while)
            if !(300..330).contains(&frame) {
                while let Ok(Some(shot)) = next(&shots, Duration::ZERO) {
                    assert!(shot.time >= last && shot.time % 19_968 == 0, "{}", shot.time);
                    last = shot.time;
                    pictures += usize::from(shot.picture.is_some());
                    heard += shot.sound.len() / 2;
                }
            }
        }
        // (the first picture after the stop still finds no room)
        assert_eq!(pictures, 500 - (30 - WAITING) - 1);
        assert_eq!(last, 499 * 19_968);
        let due = (500 * FRAME * 48_000 / 4_000_000) as usize;
        assert!(heard.abs_diff(due) < 100, "{heard} for {due}");
        drop(shots);
        assert!(!film.push(FRAME, None, &[], 0));
    }

    #[test]
    fn a_film_ends_once_its_shots_are_taken() {
        let (mut film, shots) = film();
        film.push(FRAME, None, &[], 0);
        drop(film);
        let shot = next(&shots, Duration::ZERO).unwrap().unwrap();
        assert_eq!(shot.sound.len(), 2 * 958);
        assert!(next(&shots, Duration::ZERO).is_err());
    }

    #[test]
    fn the_sound_is_brought_to_the_rate_of_the_film() {
        for rate in [192_000, 48_000, 44_100] {
            let mut out = Vec::new();
            Resampler::default().run(&[1.0, -2.0].repeat(rate as usize), rate, &mut out);
            assert_eq!(out.len(), 96_000, "{rate}");
            assert_eq!(out[..2], [32767, -32768]);
        }
    }

    #[test]
    fn a_picture_is_painted_as_the_encoder_lays_it_out() {
        // white, red, black and blue, each twice as big
        let picture = RgbImage::from_raw(2, 2, vec![255, 255, 255, 255, 0, 0, 0, 0, 0, 0, 0, 255]).unwrap();
        let (mut luma, mut chroma) = (vec![1u8; 6 * 4], vec![1u8; 2 * 6 - 1]);
        let at = chroma.as_mut_ptr();
        let len = chroma.len() - 1;
        // (U and V interleaved, as most phones have them, lines longer than the picture)
        let mut planes = [
            Plane { bytes: luma.as_mut_ptr(), len: luma.len(), line: 6, pixel: 1 },
            Plane { bytes: at, len, line: 6, pixel: 2 },
            Plane { bytes: unsafe { at.add(1) }, len, line: 6, pixel: 2 },
        ];
        unsafe { paint(&picture, 4, 4, &mut planes) };
        assert_eq!(luma[..12], [235, 235, 63, 63, 1, 1, 235, 235, 63, 63, 1, 1]);
        assert_eq!(luma[18..], [16, 16, 32, 32, 1, 1]);
        assert_eq!(chroma[..4], [128, 128, 102, 240]);
        assert_eq!(chroma[6..10], [128, 128, 240, 118]);
    }
}
