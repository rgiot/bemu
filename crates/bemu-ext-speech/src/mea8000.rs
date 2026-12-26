// license: BSD-3-Clause, copyright Antoine Mine
//! Philips' MEA 8000: a voice made of four formants.
//!
//! A sawtooth (a voiced sound) or noise goes through four resonators, each with a frequency and a
//! bandwidth. A frame of 4 bytes gives them, the amplitude, the pitch's change and its own length (8 to 64
//! ms); everything slides from a frame's values to the next one's. The first byte after a stop is the
//! pitch to start from. A sample is out every 480 clocks.
//!
//! Derived from MAME's `mea8000.cpp`, by Antoine Mine.

use std::f64::consts::PI;

/// The clocks of a sample.
pub const CLOCKS_PER_SAMPLE: u32 = 480;

/// The formants' frequencies (Hz): the first three are chosen, the fourth is fixed.
const FORMANT_1: [u16; 32] = [
    150, 162, 174, 188, 202, 217, 233, 250, 267, 286, 305, 325, 346, 368, 391, 415, 440, 466, 494, 523, 554, 587, 622,
    659, 698, 740, 784, 830, 880, 932, 988, 1047,
];
const FORMANT_2: [u16; 32] = [
    440, 466, 494, 523, 554, 587, 622, 659, 698, 740, 784, 830, 880, 932, 988, 1047, 1100, 1179, 1254, 1337, 1428,
    1528, 1639, 1761, 1897, 2047, 2214, 2400, 2609, 2842, 3105, 3400,
];
const FORMANT_3: [u16; 8] = [1179, 1337, 1528, 1761, 2047, 2400, 2842, 3400];
const FORMANT_4: u16 = 3500;
/// Hz.
const BANDWIDTH: [u16; 4] = [726, 309, 125, 50];
/// Thousandths.
const AMPLITUDE: [u16; 16] = [0, 8, 11, 16, 22, 31, 44, 62, 88, 125, 177, 250, 354, 500, 707, 1000];
/// The pitch's code for noise.
const NOISE: u8 = 16;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
enum State {
    #[default]
    Stopped,
    /// The pitch is given, the first frame is awaited.
    Pitched,
    Speaking,
    /// No frame came: the last one fades out.
    Fading,
}

/// What a frame goes to.
#[derive(Clone, Copy, Debug, Default, serde::Serialize, serde::Deserialize)]
struct Target {
    /// Each formant's frequency and bandwidth.
    formants: [(u16, u16); 4],
    amplitude: u16,
    /// Hz.
    pitch: i32,
}

#[derive(Clone, Debug, serde::Serialize, serde::Deserialize)]
pub struct Mea8000 {
    state: State,
    /// The next frame's bytes, as they come.
    bytes: [u8; 4],
    count: u8,
    /// Without a next frame the last is said again, not faded out.
    repeats: bool,
    from: Target,
    to: Target,
    noisy: bool,
    /// In samples: the frame's length, and what was said of it.
    length: u32,
    said: u32,
    /// The sawtooth's phase, in samples times Hz.
    phase: i32,
    random: u16,
    /// Each resonator's two last samples.
    resonators: [[f64; 2]; 4],
}

impl Default for Mea8000 {
    fn default() -> Self {
        Self {
            state: State::Stopped,
            bytes: [0; 4],
            count: 0,
            repeats: false,
            from: Target::default(),
            to: Target::default(),
            noisy: false,
            length: 64,
            said: 0,
            phase: 0,
            random: 1,
            resonators: [[0.0; 2]; 4],
        }
    }
}

impl Mea8000 {
    /// The status register: bit 7 set when it takes a byte.
    pub fn status(&self) -> u8 {
        u8::from(self.requests()) << 7
    }

    pub fn requests(&self) -> bool {
        match self.state {
            State::Stopped | State::Pitched => true,
            State::Speaking => self.count < 4,
            State::Fading => false,
        }
    }

    pub fn speaks(&self) -> bool {
        matches!(self.state, State::Speaking | State::Fading)
    }

    /// The command register: bit 4 stops it; bit 3 sets whether it repeats, to bit 2. (Bits 1 and 0 are the
    /// REQ pin's enable: no card here wires it.)
    pub fn command(&mut self, value: u8) {
        if value & 0x08 != 0 {
            self.repeats = value & 0x04 != 0;
        }
        if value & 0x10 != 0 {
            self.state = State::Stopped;
        }
    }

    /// The data register: the pitch when it is stopped, then the frames. A byte it did not ask for is lost.
    pub fn data(&mut self, value: u8) {
        if self.state == State::Stopped {
            self.from = Target { pitch: 2 * i32::from(value), ..Target::default() };
            self.to = self.from;
            self.state = State::Pitched;
            self.count = 0;
        } else if self.count < 4 {
            self.bytes[usize::from(self.count)] = value;
            self.count += 1;
            if self.count == 4 && self.state == State::Pitched {
                // the first frame comes up from silence, with its own formants
                self.begin_frame();
                self.from.formants = self.to.formants;
                self.state = State::Speaking;
            }
        }
    }

    /// The frame of [`Self::bytes`] begins, from where the last one went.
    fn begin_frame(&mut self) {
        let [bandwidths, high, low, last] = self.bytes;
        let bandwidth = |formant: u8| BANDWIDTH[usize::from(bandwidths >> (6 - 2 * formant) & 3)];
        let duration = last >> 5 & 3;
        let code = last & 0x1f;
        let change = match code {
            0..NOISE => i32::from(code),
            NOISE => 0,
            _ => i32::from(code) - 32,
        };
        self.from = self.to;
        self.noisy = code == NOISE;
        self.to = Target {
            formants: [
                (FORMANT_1[usize::from(low >> 3)], bandwidth(0)),
                (FORMANT_2[usize::from(high & 0x1f)], bandwidth(1)),
                (FORMANT_3[usize::from(high >> 5)], bandwidth(2)),
                (FORMANT_4, bandwidth(3)),
            ],
            amplitude: AMPLITUDE[usize::from((low & 7) << 1 | last >> 7)],
            pitch: self.from.pitch + (change << duration),
        };
        self.length = 64 << duration;
        self.said = 0;
        self.count = 0;
    }

    /// The frame is over.
    fn end_frame(&mut self) {
        if self.count == 4 {
            self.begin_frame();
            self.state = State::Speaking;
            return;
        }
        self.from = self.to;
        self.said = 0;
        if !self.repeats {
            match self.state {
                State::Speaking => {
                    self.to.amplitude = 0;
                    self.state = State::Fading;
                }
                _ => self.state = State::Stopped,
            }
        }
    }

    /// The next sample ([`CLOCKS_PER_SAMPLE`]), its clock being `clock` Hz.
    pub fn sample(&mut self, clock: u32) -> i16 {
        if !self.speaks() {
            self.resonators = [[0.0; 2]; 4];
            return 0;
        }
        let rate = f64::from(clock / CLOCKS_PER_SAMPLE);
        let at = f64::from(self.said) / f64::from(self.length);
        let between = |from: f64, to: f64| from + (to - from) * at;
        let source = if self.noisy {
            self.random = self.random >> 1 ^ if self.random & 1 != 0 { 0xb400 } else { 0 };
            f64::from(self.random) / 32768.0 - 1.0
        } else {
            let pitch = between(f64::from(self.from.pitch), f64::from(self.to.pitch));
            self.phase = (self.phase + pitch as i32).rem_euclid(rate as i32);
            f64::from(self.phase) / (rate / 2.0) - 1.0
        };
        let mut sample = source * between(f64::from(self.from.amplitude), f64::from(self.to.amplitude)) * 8.0;
        for (resonator, (from, to)) in
            self.resonators.iter_mut().zip(self.from.formants.into_iter().zip(self.to.formants))
        {
            let frequency = between(f64::from(from.0), f64::from(to.0));
            let bandwidth = between(f64::from(from.1), f64::from(to.1));
            let turn = 2.0 * (2.0 * PI * frequency / rate).cos();
            let decay = (-PI * bandwidth / rate).exp();
            sample += decay * (turn * resonator[0] - decay * resonator[1]);
            *resonator = [sample, resonator[0]];
        }
        self.said += 1;
        if self.said >= self.length {
            self.end_frame();
        }
        sample.clamp(-32767.0, 32767.0) as i16
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const CLOCK: u32 = 3_840_000;

    /// An "a" of 64 ms at `amplitude` (0-15): 698, 1100 and 2400 Hz.
    fn frame(amplitude: u8, pitch: u8) -> [u8; 4] {
        [0b10_10_10_01, 5 << 5 | 16, 24 << 3 | amplitude >> 1, (amplitude & 1) << 7 | 3 << 5 | pitch]
    }

    fn give(chip: &mut Mea8000, bytes: &[u8]) {
        for &byte in bytes {
            assert_eq!(chip.status(), 0x80);
            chip.data(byte);
        }
    }

    fn energy(samples: &[i16]) -> f64 {
        samples.iter().map(|&sample| f64::from(sample).powi(2)).sum::<f64>() / samples.len() as f64
    }

    #[test]
    fn a_frame_comes_up_and_fades_out() {
        let mut chip = Mea8000::default();
        assert_eq!(chip.sample(CLOCK), 0);
        // 120 Hz, then the frame
        give(&mut chip, &[60]);
        assert!(!chip.speaks());
        give(&mut chip, &frame(12, 0));
        assert!(chip.speaks() && chip.requests(), "it takes the next one");
        let said: Vec<i16> = (0..512).map(|_| chip.sample(CLOCK)).collect();
        assert!(energy(&said[384..]) > 4.0 * energy(&said[..128]), "it comes up");
        assert_eq!(chip.status(), 0, "no frame came: it fades");
        let fading: Vec<i16> = (0..512).map(|_| chip.sample(CLOCK)).collect();
        assert!(energy(&fading[..128]) > 4.0 * energy(&fading[384..]));
        assert!(!chip.speaks() && chip.sample(CLOCK) == 0);
    }

    /// The pitch: its period in the sound of a steady frame.
    #[test]
    fn it_speaks_at_its_pitch() {
        let mut chip = Mea8000::default();
        chip.command(0x0c);
        give(&mut chip, &[50]);
        give(&mut chip, &frame(12, 0));
        for _ in 0..1024 {
            chip.sample(CLOCK);
        }
        let said: Vec<f64> = (0..2048).map(|_| f64::from(chip.sample(CLOCK))).collect();
        let alike = |lag: usize| said.iter().zip(&said[lag..]).map(|(a, b)| a * b).sum::<f64>();
        let period = (40..160).max_by(|&a, &b| alike(a).total_cmp(&alike(b))).unwrap();
        assert_eq!(period, 80, "8000 Hz / 100 Hz");
        assert!(chip.speaks(), "it repeats");
        chip.command(0x10);
        assert!(!chip.speaks());
        assert_eq!(chip.status(), 0x80);
    }

    #[test]
    fn a_noisy_frame_has_no_pitch_and_a_fifth_byte_is_lost() {
        let mut chip = Mea8000::default();
        give(&mut chip, &[60]);
        give(&mut chip, &frame(12, NOISE));
        assert!(chip.noisy);
        give(&mut chip, &frame(10, 1));
        assert_eq!(chip.status(), 0);
        chip.data(0xff);
        assert_eq!(chip.bytes, frame(10, 1));
        for _ in 0..512 {
            chip.sample(CLOCK);
        }
        assert!(!chip.noisy);
        assert_eq!(chip.to.pitch, 120 + 8);
    }
}
