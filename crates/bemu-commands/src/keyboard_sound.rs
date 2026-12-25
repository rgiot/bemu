//! The sounds of the CPC's keyboard, beside the CPC's own: each key as it goes down and comes up.
//!
//! They were recorded for bemu by Romain Giot (`tools/keyboard_samples.py` cut them).

use crate::recorded::{at, sounds, RATE};
use bemu_input::keyboard::{CpcKey, KeyboardMatrix, NB_LINES};

const RECORDING: &[u8] = include_bytes!("keyboard.raw");

/// The line of the matrix with joystick 1, and its switches: they are not the keyboard's.
const JOYSTICK: (usize, u8) = (9, 0x7f);

/// A key going down, and the same coming up.
#[derive(Clone, Debug)]
struct Stroke([Vec<f32>; 2]);

/// The keyboard heard.
#[derive(Clone, Debug)]
pub struct KeyboardSound {
    keys: Vec<Stroke>,
    /// The space bar and the other wide keys, louder.
    wide: Vec<Stroke>,
    /// The matrix as it was heard last (`None`: not yet).
    lines: Option<[u8; NB_LINES]>,
    /// What is being played: the key's place in the matrix, up or not, where it is, and how fast it goes.
    playing: Vec<(usize, usize, f64, f64)>,
    strokes: usize,
}

impl Default for KeyboardSound {
    fn default() -> Self {
        let mut takes: [Vec<Vec<f32>>; 4] = Default::default();
        for (kind, sound) in sounds(RECORDING).unwrap_or_default() {
            if let Some(kind) = takes.get_mut(usize::from(kind)) {
                kind.push(sound);
            }
        }
        let [down, up, wide_down, wide_up] = takes;
        let strokes = |down: Vec<_>, up: Vec<_>| down.into_iter().zip(up).map(|(down, up)| Stroke([down, up])).collect();
        Self { keys: strokes(down, up), wide: strokes(wide_down, wide_up), lines: None, playing: Vec::new(), strokes: 0 }
    }
}

fn is_wide(place: usize) -> bool {
    use CpcKey::*;
    [Space, Return, KeypadEnter, Shift].iter().any(|key| {
        let (line, bit) = key.matrix_position();
        usize::from(line) * 8 + usize::from(bit) == place
    })
}

impl KeyboardSound {
    /// The keys of `matrix` that changed since the last time, heard over `samples` (`channels` interleaved, at
    /// `rate` a second), with the end of the ones before.
    pub fn mix(&mut self, matrix: &KeyboardMatrix, samples: &mut [f32], channels: usize, rate: u32) {
        if samples.len() < channels.max(1) || rate == 0 {
            return;
        }
        let lines = matrix.lines();
        let before = self.lines.replace(lines).unwrap_or(lines);
        for (line, (now, before)) in lines.into_iter().zip(before).enumerate() {
            let changed = (now ^ before) & if line == JOYSTICK.0 { !JOYSTICK.1 } else { 0xff };
            for bit in (0..8).filter(|bit| changed & (1 << bit) != 0) {
                // (a bit of the matrix is 0 while its key is down; no two strokes are quite the same)
                let up = usize::from(now & (1 << bit) != 0);
                self.strokes += 1;
                let pace = 0.97 + 0.01 * (self.strokes * 5 % 7) as f64;
                self.playing.push((line * 8 + bit, up, 0.0, pace));
            }
        }
        if self.playing.is_empty() {
            return;
        }
        let step = RATE / f64::from(rate);
        for frame in samples.chunks_exact_mut(channels) {
            let mut heard = 0.0;
            self.playing.retain_mut(|(place, up, place_in, pace)| {
                let takes = if is_wide(*place) { &self.wide } else { &self.keys };
                // (a key has always the same sound, its neighbours another)
                let Some(stroke) = takes.get(*place * 7 % takes.len().max(1)) else { return false };
                heard += at(&stroke.0[*up], *place_in);
                *place_in += step * *pace;
                *place_in < stroke.0[*up].len() as f64
            });
            for sample in frame {
                *sample = (*sample + heard).clamp(-1.0, 1.0);
            }
        }
    }
}

#[cfg(test)]
mod test {
    use super::*;

    fn heard(sound: &mut KeyboardSound, matrix: &KeyboardMatrix) -> f32 {
        let mut samples = vec![0.0; 960 * 2];
        sound.mix(matrix, &mut samples, 2, 48_000);
        assert!(samples.chunks(2).all(|frame| frame[0] == frame[1]));
        samples.iter().fold(0.0, |loudest: f32, sample| loudest.max(sample.abs()))
    }

    #[test]
    fn a_key_is_heard_as_it_goes_down_and_comes_up() {
        let mut sound = KeyboardSound::default();
        assert_eq!((sound.keys.len(), sound.wide.len()), (12, 5));
        let mut matrix = KeyboardMatrix::default();
        // (held when the sounds are turned on: it was pressed before)
        matrix.set_pressed(CpcKey::Q, true);
        assert_eq!(heard(&mut sound, &matrix), 0.0);
        for key in [CpcKey::A, CpcKey::Space] {
            for pressed in [true, false] {
                matrix.set_pressed(key, pressed);
                let frames: Vec<f32> = (0..8).map(|_| heard(&mut sound, &matrix)).collect();
                assert!(frames[0].max(frames[1]).max(frames[2]) > 0.05, "{key:?} {pressed}: {frames:?}");
                assert_eq!(frames[7], 0.0, "over in 160 ms: {frames:?}");
            }
        }
        // a joystick is not a key
        matrix.set_pressed(CpcKey::Joy0Up, true);
        assert_eq!(heard(&mut sound, &matrix), 0.0);
        // the whole keyboard at once stays in the scale
        for &key in bemu_input::keyboard::all_keys() {
            matrix.set_pressed(key, true);
        }
        assert!((0..8).map(|_| heard(&mut sound, &matrix)).all(|loudest| loudest <= 1.0));
    }

    #[test]
    fn the_wide_keys() {
        let place = |key: CpcKey| usize::from(key.matrix_position().0) * 8 + usize::from(key.matrix_position().1);
        assert!(is_wide(place(CpcKey::Space)) && is_wide(place(CpcKey::Return)) && !is_wide(place(CpcKey::A)));
    }
}
