//! The LEDs of the drives as the eye sees them, for every front end.

use super::{Fdc, FdcDrive};

/// What the last look at the drives' LEDs showed.
///
/// A LED is lit while the FDC selects its drive, the motor on or off. The FDC goes round the drives
/// every 2 ms and ends on drive B: A only glimmers at rest, and a program can play with it (Big
/// Cheese 2 makes a level meter of it).
#[derive(Clone, Copy, Debug, Default)]
pub struct LedMeter {
    time_us: u64,
    lit_us: [u64; 2],
    brightness: [f32; 2],
}

impl LedMeter {
    /// The LEDs of the drives A and B, 0 to 1, since the last look (the same while the machine's
    /// time does not pass). A drive B with no disc is dark, as if there were none.
    pub fn look(&mut self, fdc: &Fdc) -> [f32; 2] {
        let time_us = fdc.time_us();
        if time_us != self.time_us {
            let elapsed = time_us.saturating_sub(self.time_us);
            let lit_us = [0, 1].map(|drive| fdc.led_us(drive));
            let share = |drive: usize| perceived(lit_us[drive].saturating_sub(self.lit_us[drive]), elapsed);
            *self = Self { time_us, lit_us, brightness: [0, 1].map(share) };
        }
        let [a, b] = self.brightness;
        [a, if fdc.has_disk(FdcDrive::B) { b } else { 0.0 }]
    }
}

/// How bright a light on `lit_us` of `elapsed_us` looks (the eye's response, as a screen's gamma).
fn perceived(lit_us: u64, elapsed_us: u64) -> f32 {
    if elapsed_us == 0 {
        return 0.0;
    }
    (lit_us as f32 / elapsed_us as f32).min(1.0).powf(1.0 / 2.2)
}
