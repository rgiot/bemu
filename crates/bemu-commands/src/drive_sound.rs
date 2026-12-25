//! The sounds of a disc drive, beside the CPC's own: its motor and its head, as the disc controller moves
//! them.
//!
//! They are Thomas Bressel's recording of the 3" drive of a CPC 6128, a file of TuxAPE
//! (<https://github.com/thomas-bressel/tux-ape>) under CC BY-NC 4.0
//! (<https://creativecommons.org/licenses/by-nc/4.0/>). bemu does not come with it, but downloads it the
//! first time the sounds are asked for, and keeps it in its folder with a note of whose it is.

use bemu_chips::fdc::{Fdc, HeadMove};
use std::path::Path;

/// The version of the file bemu knows.
const URL: &str = "https://raw.githubusercontent.com/thomas-bressel/tux-ape/392ba6145f292d0d02b50787fa14a7a9177de087/src/app/resources/drive.raw";
const WHOSE: &str = "drive.raw: the sounds of the 3\" disc drive of a CPC 6128, recorded by Thomas Bressel.
Part of TuxAPE, https://github.com/thomas-bressel/tux-ape, licensed under CC BY-NC 4.0:
https://creativecommons.org/licenses/by-nc/4.0/
The file is as TuxAPE has it; bemu plays it louder, and fades one sound into the next.
It may not be used for profit.
";

/// What is said when a video is recorded with them.
pub const CREDIT: &str = "this video has the disc drive's sounds: credit \"Thomas Bressel, TuxAPE, CC BY-NC 4.0\" with it, and do not use it for profit (Audio > Disc drive leaves them out)";

/// The samples a second of the recording.
const RATE: f64 = 44_100.0;
/// The recording is quiet: the loudest click of the head is then a little over half of the scale.
const GAIN: f32 = 4.0;
/// The loop of the motor comes in over the end of its start, and goes out as its stop comes in.
const LOOP_IN: f64 = 0.05;
const LOOP_OUT: f64 = 0.03;
/// A sound cut short goes out in that time.
const CUT: f64 = 0.01;
/// A move this long before the sound asked for is not heard: the machine ran without its sound.
const LATE: f64 = 0.1;
/// The recorded seeks step every 12 ms: at another pace, each step is heard alone.
const RECORDED_STEP_US: u64 = 12_000;

/// The recording, cut in its sounds.
#[derive(Clone, Debug, Default)]
pub struct Recording {
    running: Vec<f32>,
    starting: Vec<f32>,
    stopping: Vec<f32>,
    steps: Vec<Vec<f32>>,
    inwards: Vec<f32>,
    outwards: Vec<f32>,
}

impl Recording {
    /// The file: for each sound a byte for its kind, one for its variant, two bytes 0, how many samples
    /// it has (32 bits), then they, 16 bits, mono, little-endian.
    pub fn parse(mut file: &[u8]) -> Option<Self> {
        let mut recording = Self::default();
        while let Some((&[kind, _, _, _, a, b, c, d], rest)) = file.split_first_chunk::<8>() {
            let bytes = (u32::from_le_bytes([a, b, c, d]) as usize).checked_mul(2)?;
            let (samples, rest) = rest.split_at_checked(bytes)?;
            let samples = samples.chunks_exact(2).map(|s| f32::from(i16::from_le_bytes([s[0], s[1]])) / 32_768.0).collect();
            match kind {
                0 => recording.running = samples,
                1 => recording.starting = samples,
                2 => recording.stopping = samples,
                3 => recording.steps.push(samples),
                4 => recording.inwards = samples,
                5 => recording.outwards = samples,
                _ => {}
            }
            file = rest;
        }
        let Self { running, starting, stopping, steps, inwards, outwards } = &recording;
        let whole = file.is_empty()
            && !steps.is_empty()
            && [running, starting, stopping, inwards, outwards].into_iter().chain(steps).all(|sound| !sound.is_empty());
        whole.then_some(recording)
    }

    /// From `folder`, downloaded there if it is not yet.
    pub fn load(folder: &Path) -> Result<Self, String> {
        let file = crate::downloads::fetch(URL, folder)?;
        let Some(recording) = Self::parse(&file) else {
            // (asked for again the next time)
            let _ = std::fs::remove_file(folder.join("drive.raw"));
            return Err("the disc drive's sounds: not the file expected".to_owned());
        };
        let note = folder.join("drive.raw.txt");
        if !note.exists() {
            std::fs::write(&note, WHOSE).map_err(|e| format!("{}: {e}", note.display()))?;
        }
        Ok(recording)
    }

    /// From bemu's folder.
    pub fn kept() -> Result<Self, String> {
        let folder = crate::session_store::config_dir().ok_or("no folder for the disc drive's sounds")?;
        Self::load(&folder.join("sounds"))
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Sound {
    Starting,
    Stopping,
    Step(usize),
    Inwards,
    Outwards,
}

/// A sound being played once.
#[derive(Clone, Debug)]
struct Voice {
    sound: Sound,
    /// Where it is, in samples of the recording: before 0, it is waited for.
    at: f64,
    /// Where it is cut.
    until: f64,
}

/// A drive heard.
#[derive(Clone, Debug)]
pub struct DriveSound {
    recording: Recording,
    motor: bool,
    /// Where the loop of the motor is, how much of it is heard (0 to 1), and how long until it comes in,
    /// in samples of the recording.
    turning: (f64, f64, f64),
    voices: Vec<Voice>,
    /// The next recorded step.
    turn: usize,
}

impl DriveSound {
    pub fn new(recording: Recording) -> Self {
        Self { recording, motor: false, turning: (0.0, 0.0, 0.0), voices: Vec::new(), turn: 0 }
    }

    fn sound(recording: &Recording, sound: Sound) -> &[f32] {
        match sound {
            Sound::Starting => &recording.starting,
            Sound::Stopping => &recording.stopping,
            Sound::Step(which) => &recording.steps[which % recording.steps.len()],
            Sound::Inwards => &recording.inwards,
            Sound::Outwards => &recording.outwards,
        }
    }

    /// Those that `which` says stop now.
    fn cut(&mut self, which: impl Fn(Sound) -> bool) {
        self.voices.retain(|voice| voice.at >= 0.0 || !which(voice.sound));
        for voice in self.voices.iter_mut().filter(|voice| which(voice.sound)) {
            voice.until = voice.until.min(voice.at.max(0.0) + CUT * RATE);
        }
    }

    fn play(&mut self, sound: Sound, delay: f64, length: f64) {
        let whole = Self::sound(&self.recording, sound).len() as f64;
        self.voices.push(Voice { sound, at: -delay, until: whole.min(length) });
    }

    /// The drives of `fdc` heard over `samples`, `channels` interleaved at `rate` a second: what they did
    /// during that time, which ends now.
    pub fn mix(&mut self, fdc: &mut Fdc, samples: &mut [f32], channels: usize, rate: u32) {
        fdc.watch_head_moves(true);
        let (motor, now) = (fdc.motor_heard(), fdc.time_us());
        self.hear(motor, &fdc.take_head_moves(), now, samples, channels, rate);
    }

    fn hear(&mut self, motor: bool, moves: &[HeadMove], now: u64, samples: &mut [f32], channels: usize, rate: u32) {
        let frames = samples.len() / channels.max(1);
        if frames == 0 || rate == 0 {
            return;
        }
        if motor != self.motor {
            self.motor = motor;
            self.cut(|sound| matches!(sound, Sound::Starting | Sound::Stopping));
            self.play(if motor { Sound::Starting } else { Sound::Stopping }, 0.0, f64::MAX);
            self.turning.2 = self.recording.starting.len() as f64 - LOOP_IN * RATE;
        }
        for moved in moves {
            self.head(moved, now, frames as f64 / f64::from(rate));
        }
        if !motor && self.turning.1 == 0.0 && self.voices.is_empty() {
            return;
        }
        let step = RATE / f64::from(rate);
        for frame in samples.chunks_exact_mut(channels) {
            let heard = GAIN * self.next(step);
            for sample in frame {
                *sample = (*sample + heard).clamp(-1.0, 1.0);
            }
        }
    }

    /// The head moved, during the `length` seconds that end `now`.
    fn head(&mut self, moved: &HeadMove, now: u64, length: f64) {
        let ago = now.saturating_sub(moved.at_us) as f64 / 1e6;
        if ago > length + LATE {
            return;
        }
        let delay = (length - ago).max(0.0) * RATE;
        let of_the_head = |sound| matches!(sound, Sound::Step(_) | Sound::Inwards | Sound::Outwards);
        let pace = moved.step_us as f64 / 1e6 * RATE;
        let lasts = f64::from(moved.steps) * pace;
        let train = if moved.inwards { Sound::Inwards } else { Sound::Outwards };
        let recorded = moved.step_us.abs_diff(RECORDED_STEP_US) <= RECORDED_STEP_US / 10
            && lasts <= Self::sound(&self.recording, train).len() as f64;
        self.cut(of_the_head);
        if moved.steps > 1 && recorded {
            self.play(train, delay, lasts);
            return;
        }
        for step in 0..moved.steps {
            self.play(Sound::Step(self.turn), delay + f64::from(step) * pace, f64::MAX);
            self.turn = self.turn.wrapping_add(1);
        }
    }

    /// The next sample, `step` samples of the recording after the last one.
    fn next(&mut self, step: f64) -> f32 {
        let at = |sound: &[f32], at: f64| {
            let index = at as usize;
            let of = |index: usize| sound.get(index).copied().unwrap_or(0.0);
            of(index) + (of(index + 1) - of(index)) * at.fract() as f32
        };
        let mut heard = 0.0;
        let (place, level, wait) = &mut self.turning;
        if *wait > 0.0 {
            *wait -= step;
        } else if self.motor {
            *level = (*level + step / (LOOP_IN * RATE)).min(1.0);
        }
        if !self.motor {
            *level = (*level - step / (LOOP_OUT * RATE)).max(0.0);
        }
        if *level > 0.0 {
            // (two noises that cross at an equal power are as loud as each)
            heard += at(&self.recording.running, *place) * (*level * std::f64::consts::FRAC_PI_2).sin() as f32;
            *place = (*place + step) % self.recording.running.len() as f64;
        }
        for voice in &mut self.voices {
            if voice.at >= 0.0 {
                let sound = Self::sound(&self.recording, voice.sound);
                let out = if voice.until < sound.len() as f64 { ((voice.until - voice.at) / (CUT * RATE)).clamp(0.0, 1.0) } else { 1.0 };
                heard += at(sound, voice.at) * out as f32;
            }
            voice.at += step;
        }
        self.voices.retain(|voice| voice.at < voice.until);
        heard
    }
}

#[cfg(test)]
mod test {
    use super::*;

    /// Each sound at a level of its own.
    fn recording() -> Recording {
        let mut file = Vec::new();
        for (kind, level, count) in
            [(0u8, 100i16, 4_410u32), (1, 200, 4_410), (2, 50, 2_205), (3, 1_000, 2_205), (3, 1_000, 2_205), (4, 2_000, 22_050), (5, 3_000, 17_640)]
        {
            file.extend([kind, 0, 0, 0]);
            file.extend(count.to_le_bytes());
            (0..count).for_each(|_| file.extend(level.to_le_bytes()));
        }
        assert!(Recording::parse(&file[..file.len() - 1]).is_none(), "cut short");
        assert!(Recording::parse(b"<html>no such file</html>").is_none() && Recording::parse(&[]).is_none());
        Recording::parse(&file).unwrap()
    }

    /// 20 ms at 48 kHz, in stereo: the left samples, in the recording's units.
    fn heard(drive: &mut DriveSound, motor: bool, moves: &[HeadMove], now: u64) -> Vec<i32> {
        let mut samples = vec![0.0; 960 * 2];
        drive.hear(motor, moves, now, &mut samples, 2, 48_000);
        assert!(samples.chunks(2).all(|frame| frame[0] == frame[1]));
        samples.chunks(2).map(|frame| (frame[0] / GAIN * 32_768.0).round() as i32).collect()
    }

    #[test]
    fn the_motor_starts_turns_and_stops() {
        let mut drive = DriveSound::new(recording());
        assert_eq!(heard(&mut drive, false, &[], 0), [0; 960]);
        let frames: Vec<_> = (0..10).map(|_| heard(&mut drive, true, &[], 0)).collect();
        assert_eq!((frames[0][10], frames[1][10]), (200, 200), "its start");
        assert!(frames[4][500] > 250, "its turning comes in over it: {}", frames[4][500]);
        assert_eq!(frames[9], [100; 960], "then alone, looped");
        let stops: Vec<_> = (0..5).map(|_| heard(&mut drive, false, &[], 0)).collect();
        assert!(stops[0][0] > 140 && stops[1][900] == 50, "{} {}", stops[0][0], stops[1][900]);
        assert_eq!(stops[4], [0; 960]);
        // stopped before it is at its speed: no loop comes
        heard(&mut drive, true, &[], 0);
        (0..4).for_each(|_| drop(heard(&mut drive, false, &[], 0)));
        assert_eq!(heard(&mut drive, false, &[], 0), [0; 960]);
    }

    #[test]
    fn the_head_is_heard_when_it_moves() {
        let mut drive = DriveSound::new(recording());
        let moved = |steps, inwards, step_us| HeadMove { at_us: 90_000, steps, inwards, step_us };
        // 10 ms before the end: half of the time heard
        let one = heard(&mut drive, false, &[moved(1, true, 12_000)], 100_000);
        assert_eq!((one[470], one[490]), (0, 1_000));
        drive.voices.clear();
        // 20 steps of 12 ms: the recorded seek, for that long
        let frames: Vec<_> = std::iter::once(heard(&mut drive, false, &[moved(20, true, 12_000)], 100_000))
            .chain((0..13).map(|_| heard(&mut drive, false, &[], 0)))
            .collect();
        assert_eq!((frames[0][490], frames[11][900], frames[13][0]), (2_000, 2_000, 0));
        heard(&mut drive, false, &[moved(20, false, 12_000)], 100_000);
        assert_eq!(drive.voices[0].sound, Sound::Outwards);
        // a faster drive's: each step, the seek under way cut
        heard(&mut drive, false, &[moved(5, true, 6_000)], 100_000);
        assert_eq!(drive.voices.iter().filter(|voice| matches!(voice.sound, Sound::Step(_))).count(), 5);
        (0..2).for_each(|_| drop(heard(&mut drive, false, &[], 0)));
        assert!(drive.voices.iter().all(|voice| voice.sound != Sound::Outwards));
        // one from when nobody listened
        drive.voices.clear();
        heard(&mut drive, false, &[moved(1, true, 12_000)], 900_000);
        assert!(drive.voices.is_empty());
        // the loudest there is stays in the scale
        let mut samples = vec![0.99; 960];
        drive.hear(true, &[moved(20, false, 12_000)], 100_000, &mut samples, 1, 48_000);
        assert!(samples.iter().all(|sample| sample.abs() <= 1.0));
    }
}
