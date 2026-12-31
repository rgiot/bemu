//! The PSG's tone, noise and envelope generators: what they count, step by step of 8 clocks.
//! Their periods are the registers', read at each step. They are the `ym2149` crate's, step for
//! step (a test compares them), with a state that a saved machine keeps.

/// The gates of the tones, the noise's shift register, and where the envelope is.
#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub(crate) struct Generators {
    tones: [Tone; 3],
    noise: Noise,
    envelope: Envelope,
}

#[derive(Clone, Copy, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
struct Tone {
    counter: u16,
    high: bool,
}

#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
struct Noise {
    counter: u8,
    /// 17 bits, never 0.
    shift: u32,
    high: bool,
    /// It counts at half the tones' rate.
    half: bool,
}

#[derive(Clone, Debug, Default, PartialEq, serde::Serialize, serde::Deserialize)]
struct Envelope {
    counter: u16,
    /// The step of its first four ramps of 32; the last two are repeated.
    position: u8,
}

impl Default for Generators {
    /// At power on: the tones at the levels the crate starts them at.
    fn default() -> Self {
        Self {
            tones: [true, true, false].map(|high| Tone { counter: 0, high }),
            noise: Noise { counter: 0, shift: 1, high: false, half: false },
            envelope: Envelope::default(),
        }
    }
}

impl Generators {
    /// R13 is written: the envelope starts again.
    pub fn restart_envelope(&mut self) {
        self.envelope = Envelope::default();
    }

    /// A step, under these registers: the DAC step (0..=31) each channel plays, 0 when its gate is low.
    pub fn step(&mut self, registers: &[u8; 16]) -> [u8; 3] {
        let word = |low: usize| u16::from_le_bytes([registers[low], registers[low + 1]]);
        for (channel, tone) in self.tones.iter_mut().enumerate() {
            tone.counter += 1;
            if tone.counter >= word(2 * channel) {
                *tone = Tone { counter: 0, high: !tone.high };
            }
        }
        self.noise.step(registers[6]);
        let envelope = self.envelope.step(word(11), registers[13]);
        std::array::from_fn(|channel| {
            // (R7's bits cut the tone, or the noise, from the gate)
            let tone = self.tones[channel].high || registers[7] & 1 << channel != 0;
            let noise = self.noise.high || registers[7] & 8 << channel != 0;
            let volume = registers[8 + channel];
            match (tone && noise, volume & 0x10 != 0) {
                (false, _) => 0,
                (true, true) => envelope,
                (true, false) => (volume & 0x0f) << 1,
            }
        })
    }
}

impl Noise {
    fn step(&mut self, period: u8) {
        self.half = !self.half;
        if !self.half {
            return;
        }
        self.counter += 1;
        if self.counter >= period {
            self.counter = 0;
            self.high = self.shift & 1 != 0;
            self.shift >>= 1;
            if self.high {
                self.shift ^= 0x1_2000;
            }
        }
    }
}

impl Envelope {
    /// Its level (0..=31) once it has counted.
    fn step(&mut self, period: u16, shape: u8) -> u8 {
        self.counter = self.counter.saturating_add(1);
        if self.counter >= period {
            self.counter = 0;
            self.position = if self.position == 127 { 64 } else { self.position + 1 };
        }
        let [goes_on, attack, alternate, hold] = [8, 4, 2, 1].map(|bit| shape & bit != 0);
        let (ramp, step) = (self.position / 32, self.position % 32);
        let up = match ramp {
            0 => attack,
            _ if !goes_on => return 0,
            _ if hold => return if attack != alternate { 31 } else { 0 },
            _ => attack != (alternate && ramp % 2 == 1),
        };
        if up { step } else { 31 - step }
    }
}

#[cfg(test)]
mod test {
    use super::*;
    use ym2149::{Ym2149, Ym2149Backend};

    /// The gates and the levels are the crate's, at each step, whatever is written and when.
    #[test]
    fn they_go_as_the_crate_s() {
        // the crate's 32 levels, over the loudest: volume 0 is silence, not its first level
        let mut chip = Ym2149::with_clocks(1_000_000, 125_000);
        let mut registers = [0u8; 16];
        for register in 0..14 {
            chip.write_register(register, 0);
        }
        let mut mine = Generators::default();
        let mut random = 12345u32;
        let mut next = |under: u32| {
            random = random.wrapping_mul(1_103_515_245).wrapping_add(12345);
            (random >> 16) % under
        };
        let mut heard = 0;
        for step in 0..400_000 {
            if next(50) == 0 {
                let register = next(14) as u8;
                let value = match register {
                    // (short periods, for much to happen)
                    1 | 3 | 5 | 12 => 0,
                    0 | 2 | 4 | 11 => next(20) as u8,
                    6 => next(8) as u8,
                    7 => next(64) as u8,
                    8..=10 => next(32) as u8,
                    _ => next(16) as u8,
                };
                registers[usize::from(register)] = value;
                chip.write_register(register, value);
                if register == 13 {
                    mine.restart_envelope();
                }
            }
            let _ = chip.compute_next_sample();
            let (a, b, c) = chip.get_channel_outputs();
            let steps = mine.step(&registers);
            for (channel, output) in [a, b, c].into_iter().enumerate() {
                // (it halves a period of 0 or 1)
                let period = u16::from_le_bytes([registers[2 * channel], registers[2 * channel + 1]]);
                let level = crate::psg::YM2149_LOG_LEVELS[usize::from(steps[channel])];
                let level = if period <= 1 { level >> 1 } else { level };
                let expected = if steps[channel] == 0 { 0.0 } else { level as f32 / 10922.0 };
                assert!((output.max(0.0) - expected).abs() < 1e-6 || (steps[channel] == 0 && output <= 0.0), "step {step}, channel {channel}: {output} {steps:?} {registers:?}");
                heard += usize::from(steps[channel] != 0);
            }
        }
        assert!(heard > 100_000, "{heard}");
    }
}
