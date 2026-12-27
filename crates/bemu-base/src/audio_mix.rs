//! What the hosts do to the sound the machine produced before it reaches a device: the mono fold,
//! the volume, and how much sound they keep queued ahead of the device. The desktop window
//! (`session.rs`, `host_audio.rs`) and the web page (`bemu-web/src/emulator.rs`) share it, so they treat
//! the sound the same way (the web page's JavaScript keeps the same figures in `engine.js`,
//! `bemu.js` and `audio-worklet.js`: change them together).

use std::time::Duration;

/// Both channels of each stereo frame replaced by their mean (Audio > Mono). `samples` are
/// interleaved frames of `channels`; a mono stream is left as it is.
pub fn fold_to_mono(samples: &mut [f32], channels: usize) {
    if channels < 2 {
        return;
    }
    for frame in samples.chunks_mut(channels) {
        let mono = frame.iter().sum::<f32>() / frame.len() as f32;
        frame.fill(mono);
    }
}

/// Every sample times `gain` (1: untouched).
pub(crate) fn apply_gain(samples: &mut [f32], gain: f32) {
    if gain != 1.0 {
        for sample in samples {
            *sample *= gain;
        }
    }
}

/// The sound settings of a host (Audio menu).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Mix {
    /// Left and right kept apart; else both are the mix of the two.
    pub stereo: bool,
    /// 0 to 100 (percent).
    pub volume: u8,
}

impl Mix {
    /// The gain of the volume: 1 at 100.
    pub fn gain(&self) -> f32 {
        f32::from(self.volume) / 100.0
    }

    /// Whether [`Self::apply`] changes anything for a stream of `channels`.
    pub fn is_neutral(&self, channels: usize) -> bool {
        self.gain() == 1.0 && (self.stereo || channels < 2)
    }

    /// The mono fold and the volume, in place.
    pub fn apply(&self, samples: &mut [f32], channels: usize) {
        if !self.stereo {
            fold_to_mono(samples, channels);
        }
        apply_gain(samples, self.gain());
    }
}

/// How much sound a host keeps queued ahead of its device.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Pacing {
    /// The sound kept queued: the emulation waits while more than this is.
    pub target: Duration,
    /// Beyond this, the oldest sound is dropped so the latency cannot grow.
    pub max: Duration,
}

impl Pacing {
    /// The desktop window: 60 ms ahead of the device, 250 ms at most.
    pub const DESKTOP: Pacing = Pacing {
        target: Duration::from_millis(60),
        max: Duration::from_millis(250),
    };
    /// The web page (the audio worklet starts at the same 60 ms, the engine drops a frame beyond
    /// 400 ms).
    pub const WEB: Pacing = Pacing {
        target: Duration::from_millis(60),
        max: Duration::from_millis(400),
    };

    /// Whether the machine is behind real time: under half of the target is queued.
    pub fn is_behind(&self, buffered: Duration) -> bool {
        buffered < self.target / 2
    }

    /// Whether the emulation should wait for the device to play some of what is queued.
    pub fn should_wait(&self, buffered: Duration) -> bool {
        buffered > self.target
    }

}

/// When the frames of a machine paced by its sound device are shown: every 20 ms, on a grid.
///
/// Waiting for the queue to fall under its target shows a frame when the device's callback
/// happens to have taken sound, several milliseconds off from one frame to the next. A screen at
/// 60 Hz then repeats frames at irregular moments, and a screen with a variable refresh rate,
/// which shows a frame when it is given, cannot run at an even 50 Hz. Here the frames are due
/// 20 ms apart, and the sound queued only trims that step, by 0.5 % at most, so that the grid
/// follows the device's clock: an even 50 Hz, which such a screen follows.
#[derive(Clone, Copy, Debug)]
pub struct FrameGrid {
    pacing: Pacing,
    /// When the next frame is due.
    next: Option<Duration>,
    /// The sound queued when a frame is shown, smoothed, in seconds.
    level: f64,
}

impl FrameGrid {
    /// A frame of the CPC.
    pub const FRAME: Duration = Duration::from_millis(20);
    /// How far the grid's step goes from a frame, either way.
    const MAX_TRIM: f64 = 0.005;
    /// The trim for a queue off its target by the whole target: the queue is back within 3 s.
    const TRIM_GAIN: f64 = 0.02;
    /// The frames the smoothed level looks back on: the device takes its sound by blocks.
    const SMOOTHING: f64 = 16.0;

    pub const fn new(pacing: Pacing) -> Self {
        Self {
            pacing,
            next: None,
            level: 0.0,
        }
    }

    /// When the frame whose sound was just queued is to be shown: `now`, or later. `now` is the
    /// time from any fixed origin, `buffered` the sound queued, this frame's included.
    pub fn release(&mut self, now: Duration, buffered: Duration) -> Duration {
        let frame = Self::FRAME.as_secs_f64();
        let target = self.pacing.target.as_secs_f64();
        let queued = buffered.as_secs_f64();
        // too little sound ahead of the device (the start, a host that is behind): no wait
        let grid = self.next.filter(|_| queued >= target * 2.0 / 3.0);
        // (nor a grid kept from before a pause or a run at another speed)
        let Some(next) = grid.filter(|next| now < *next + 4 * Self::FRAME) else {
            self.next = Some(now + Self::FRAME);
            self.level = queued;
            return now;
        };
        let release = next.max(now);
        let at_release = queued - (release - now).as_secs_f64();
        // far too much: the device plays it down to the target, as it did before the grid
        if at_release > target + frame {
            let release = release + Duration::from_secs_f64(at_release - target);
            self.next = Some(release + Self::FRAME);
            self.level = target;
            return release;
        }
        self.level += (at_release - self.level) / Self::SMOOTHING;
        let trim = ((self.level - target) / target * Self::TRIM_GAIN)
            .clamp(-Self::MAX_TRIM, Self::MAX_TRIM);
        self.next = Some(release + Duration::from_secs_f64(frame * (1.0 + trim)));
        release
    }
}

/// The sound of a machine whose frames are timed by the screen's vertical sync.
///
/// The screen's clock and the sound device's are two: a "50 Hz" screen at 49.92 Hz takes
/// 20.03 ms to show a frame that brings 20 ms of sound, and the queue ahead of the device is
/// empty within the minute. Here the frame's sound is played slower or faster, by 0.5 % at most
/// (a twelfth of a semitone), so that the queue stays at its target: no frame has to be shown
/// twice, or not at all, for the sound's sake.
#[derive(Clone, Debug)]
pub struct ScreenSound {
    pacing: Pacing,
    /// The sound queued when a frame's is added, smoothed, in seconds: `None` while the clock
    /// times the frames.
    level: Option<f64>,
    /// The last three sample frames given: a sample is read off the curve through four.
    tail: Vec<f32>,
    /// Where the next sample is read, in sample frames from the first of `tail`.
    at: f64,
    /// The last sample frame made: what the device holds when it is given nothing.
    held: Vec<f32>,
    made: Vec<f32>,
}

impl ScreenSound {
    /// The sample frames kept from one call to the next.
    const KEPT: usize = 3;

    pub const fn new(pacing: Pacing) -> Self {
        Self {
            pacing,
            level: None,
            tail: Vec::new(),
            at: 1.0,
            held: Vec::new(),
            made: Vec::new(),
        }
    }

    /// The frame's `samples` (`channels` to a sample frame) as the device is to get them.
    /// `queued`: the sound ahead of the device, where the screen times the frames; `None` where
    /// the clock does: the samples as they are (two sample frames late in both cases, so that
    /// nothing is heard when the timing changes). `ran_dry`: the device was given nothing since
    /// the last call, a gap that was heard: the queue is filled to its target at once, by the
    /// level the device was left on.
    pub fn follow(
        &mut self,
        samples: &[f32],
        channels: usize,
        queued: Option<Duration>,
        ran_dry: bool,
    ) -> &[f32] {
        debug_assert!(channels > 0 && samples.len().is_multiple_of(channels));
        self.made.clear();
        if self.tail.len() != Self::KEPT * channels {
            self.tail = vec![0.0; Self::KEPT * channels];
            self.held = vec![0.0; channels];
        }
        let target = self.pacing.target.as_secs_f64();
        let mut longer = 0.0;
        match queued.map(|queued| queued.as_secs_f64()) {
            None => {
                self.level = None;
                self.at = self.at.ceil();
            }
            Some(queued) if ran_dry && queued < target => {
                // (the rate of the sound: the frame is 20 ms of it)
                let rate = (samples.len() / channels) as f64 / FrameGrid::FRAME.as_secs_f64();
                for _ in 0..((target - queued) * rate) as usize {
                    self.made.extend_from_slice(&self.held);
                }
                self.level = Some(target);
            }
            Some(queued) => {
                let level = self.level.get_or_insert(queued);
                *level += (queued - *level) / FrameGrid::SMOOTHING;
                longer = ((target - *level) / target * FrameGrid::TRIM_GAIN)
                    .clamp(-FrameGrid::MAX_TRIM, FrameGrid::MAX_TRIM);
            }
        }
        let step = 1.0 / (1.0 + longer);
        let given = samples.len() / channels;
        let tail = &self.tail;
        let sample = |frame: usize, channel: usize| match frame.checked_sub(Self::KEPT) {
            None => tail[frame * channels + channel],
            Some(frame) => samples[frame * channels + channel],
        };
        // between the sample frames 1 and `given + 1`: the curve reads one before, two after
        while self.at < (given + 1) as f64 {
            let frame = self.at as usize;
            let part = (self.at - frame as f64) as f32;
            for channel in 0..channels {
                let around = [-1, 0, 1, 2].map(|i| sample(frame.wrapping_add_signed(i), channel));
                self.made.push(curve(around, part));
            }
            self.at += step;
        }
        self.at -= given as f64;
        self.tail = (given..given + Self::KEPT)
            .flat_map(|frame| (0..channels).map(move |channel| (frame, channel)))
            .map(|(frame, channel)| sample(frame, channel))
            .collect();
        if let Some(last) = self.made.chunks_exact(channels).last() {
            self.held.copy_from_slice(last);
        }
        &self.made
    }
}

/// The Catmull-Rom curve through four samples, read `part` of the way from the second to the
/// third: the samples themselves at 0, and the sound's high notes kept in between (half a
/// decibel lost at 10 kHz for 48 kHz, where a straight line loses two).
fn curve([before, from, to, after]: [f32; 4], part: f32) -> f32 {
    let bend = 2.0 * before - 5.0 * from + 4.0 * to - after;
    let twist = 3.0 * (from - to) + after - before;
    from + 0.5 * part * ((to - before) + part * (bend + part * twist))
}

#[cfg(test)]
mod test {
    use super::*;

    /// A machine whose frames are timed by a screen at `hertz`, for `frames` of 960 sample
    /// frames (48 kHz) of a 440 Hz note: the sample frames made, the least and most sound queued
    /// ahead of a device that takes 512 at a time (and started a frame before the machine), once
    /// settled, and how often it ran dry.
    fn on_screen(hertz: f64, frames: usize) -> (Vec<usize>, Duration, Duration, usize) {
        const RATE: f64 = 48_000.0;
        let mut sound = ScreenSound::new(Pacing::DESKTOP);
        let (mut queued, mut played, mut dry) = (0usize, 0usize, 0usize);
        let mut ran_dry = false;
        let mut made = Vec::new();
        let (mut least, mut most) = (Duration::MAX, Duration::ZERO);
        for i in 0..frames {
            // the device, up to this frame's refresh
            let due = (((i + 1) as f64 / hertz * RATE) / 512.0) as usize * 512;
            while played < due {
                ran_dry |= queued < 512;
                dry += usize::from(queued < 512);
                queued = queued.saturating_sub(512);
                played += 512;
            }
            let ahead = Duration::from_secs_f64(queued as f64 / RATE);
            let note: Vec<f32> = (i * 960..(i + 1) * 960)
                .map(|n| (n as f32 * 440.0 / RATE as f32 * std::f32::consts::TAU).sin())
                .collect();
            let count = sound.follow(&note, 1, Some(ahead), ran_dry).len();
            ran_dry = false;
            queued += count;
            made.push(count);
            if i > frames / 2 {
                least = least.min(ahead);
                most = most.max(ahead);
            }
        }
        (made, least, most, dry)
    }

    #[test]
    fn the_sound_follows_a_screen_that_is_not_quite_at_50_hz() {
        for hertz in [49.9, 49.92, 50.0, 50.08, 50.1] {
            let (made, least, most, dry) = on_screen(hertz, 3000);
            assert_eq!(dry, 1, "{hertz}: dry at the start only");
            assert_eq!(made[0], 2880 + 960, "{hertz}: the queue filled to 60 ms");
            // (the queue is read within a block of the device, 10.7 ms, of its level)
            assert!(least > Duration::from_millis(35), "{hertz}: down to {least:?}");
            assert!(most < Duration::from_millis(80), "{hertz}: up to {most:?}");
            let settled = &made[1500..];
            let mean = settled.iter().sum::<usize>() as f64 / settled.len() as f64;
            assert!(
                (mean - 48_000.0 / hertz).abs() < 0.05,
                "{hertz}: {mean} sample frames a frame"
            );
            for count in settled {
                assert!((955..=965).contains(count), "{hertz}: {count} sample frames");
            }
        }
    }

    #[test]
    fn a_note_played_slower_is_still_a_note() {
        let mut sound = ScreenSound::new(Pacing::DESKTOP);
        let mut made = Vec::new();
        // an empty queue that did not run dry: the most stretch, 0.5 %
        for i in 0..20 {
            let note: Vec<f32> = (i * 960..(i + 1) * 960)
                .map(|n| (n as f64 * 1000.0 / 48_000.0 * std::f64::consts::TAU).sin() as f32)
                .collect();
            made.extend_from_slice(sound.follow(&note, 1, Some(Duration::ZERO), false));
        }
        assert!((19296..=19297).contains(&made.len()), "{} for 19200", made.len());
        // (the first ones are read off the silence from before the note)
        for (n, sample) in made.iter().enumerate().skip(4) {
            let at = (n as f64 / 1.005 - 2.0) * 1000.0 / 48_000.0 * std::f64::consts::TAU;
            assert!((f64::from(*sample) - at.sin()).abs() < 2e-4, "sample {n}: {sample}");
        }
    }

    #[test]
    fn the_clock_s_sound_is_the_samples_as_they_are() {
        let mut sound = ScreenSound::new(Pacing::DESKTOP);
        let stereo: Vec<f32> = (0..40).map(|n| n as f32 * 0.37 - 5.0).collect();
        let first = sound.follow(&stereo[..20], 2, None, true).to_vec();
        assert_eq!(first[..4], [0.0; 4], "two sample frames late");
        assert_eq!(first[4..], stereo[..16]);
        assert_eq!(sound.follow(&stereo[20..], 2, None, false), &stereo[16..36]);
        // back from a stretch: whole samples again, no step
        sound.follow(&stereo, 2, Some(Duration::ZERO), false);
        let after = sound.follow(&stereo, 2, None, false).to_vec();
        for made in after.chunks(2) {
            assert!(stereo.chunks(2).any(|given| given == made), "{made:?}");
        }
    }

    #[test]
    fn a_queue_that_ran_dry_is_filled_by_what_the_device_holds() {
        let mut sound = ScreenSound::new(Pacing::DESKTOP);
        let frame = [0.25f32; 960];
        sound.follow(&frame, 1, Some(Duration::from_millis(60)), false);
        let made = sound.follow(&frame, 1, Some(Duration::from_millis(10)), true);
        assert_eq!(made.len(), 2400 + 960, "50 ms more, then the frame");
        assert!(made.iter().all(|sample| *sample == 0.25));
        // (not when it has its sound: a refresh missed is not a gap to fill)
        let made = sound.follow(&frame, 1, Some(Duration::from_millis(70)), true);
        assert!(made.len() < 970);
    }

    /// A machine paced by a [`FrameGrid`]: a device whose clock runs `drift` times ours and takes
    /// its sound by blocks of `block`, frames that take `emulation(i)` to make. The moments the
    /// frames were shown, and the least and most sound queued at them, once settled.
    fn paced(
        frames: usize,
        drift: f64,
        block: Duration,
        emulation: impl Fn(usize) -> Duration,
    ) -> (Vec<Duration>, Duration, Duration) {
        let mut grid = FrameGrid::new(Pacing::DESKTOP);
        let (mut now, mut pushed) = (Duration::ZERO, Duration::ZERO);
        let played = |now: Duration| {
            let blocks = (now.as_secs_f64() * drift / block.as_secs_f64()).floor();
            block.mul_f64(blocks)
        };
        let mut shown = Vec::new();
        let (mut least, mut most) = (Duration::MAX, Duration::ZERO);
        for i in 0..frames {
            now += emulation(i);
            pushed += FrameGrid::FRAME;
            now = grid.release(now, pushed.saturating_sub(played(now)));
            shown.push(now);
            if i > frames / 2 {
                let queued = pushed.saturating_sub(played(now));
                least = least.min(queued);
                most = most.max(queued);
            }
        }
        (shown, least, most)
    }

    /// Emulation times from 6 to 12 ms, in no order.
    fn uneven(i: usize) -> Duration {
        Duration::from_micros(6000 + (i as u64 * 7919) % 6000)
    }

    #[test]
    fn the_frames_are_shown_20_ms_apart_whatever_the_device_s_blocks() {
        for drift in [0.999, 1.0, 1.001] {
            let (shown, least, most) = paced(2000, drift, Duration::from_micros(10_667), uneven);
            let steps: Vec<f64> = shown[1000..]
                .windows(2)
                .map(|pair| (pair[1] - pair[0]).as_secs_f64() * 1e3)
                .collect();
            let mean = steps.iter().sum::<f64>() / steps.len() as f64;
            assert!(
                (mean - 20.0 / drift).abs() < 0.002,
                "{drift}: a frame every {mean} ms"
            );
            for step in &steps {
                assert!(
                    (step - mean).abs() < 0.05,
                    "{drift}: a step of {step} ms for {mean}"
                );
            }
            // (the queue is read within a block of its mean)
            assert!(
                least > Duration::from_millis(40),
                "{drift}: down to {least:?}"
            );
            assert!(most < Duration::from_millis(80), "{drift}: up to {most:?}");
        }
    }

    #[test]
    fn the_queue_is_filled_before_any_wait() {
        let (shown, ..) = paced(4, 1.0, Duration::from_millis(5), |_| {
            Duration::from_millis(8)
        });
        assert_eq!(shown[0], Duration::from_millis(8));
        assert_eq!(
            shown[1],
            Duration::from_millis(16),
            "32 ms queued: no wait yet"
        );
        assert!(
            shown[3] - shown[2] >= Duration::from_millis(19),
            "the grid: {shown:?}"
        );
    }

    #[test]
    fn a_host_that_is_behind_never_waits() {
        let slow = |_| Duration::from_millis(25);
        let (shown, ..) = paced(50, 1.0, Duration::from_millis(5), slow);
        for (i, at) in shown.iter().enumerate() {
            assert_eq!(*at, Duration::from_millis(25) * (i as u32 + 1));
        }
    }

    #[test]
    fn a_grid_from_before_a_pause_is_forgotten() {
        let mut grid = FrameGrid::new(Pacing::DESKTOP);
        let queued = Duration::from_millis(60);
        grid.release(Duration::ZERO, queued);
        let at = grid.release(Duration::from_millis(12), queued);
        assert_eq!(at, Duration::from_millis(20), "on the grid");
        let later = Duration::from_secs(3);
        assert_eq!(grid.release(later, queued), later);
        assert_eq!(
            grid.release(later + Duration::from_millis(5), queued),
            later + FrameGrid::FRAME
        );
    }

    #[test]
    fn far_too_much_sound_is_played_down_to_the_target() {
        let mut grid = FrameGrid::new(Pacing::DESKTOP);
        grid.release(Duration::ZERO, Duration::from_millis(60));
        // 200 ms queued 5 ms before the frame is due: 195 then, 135 over the target
        let at = grid.release(Duration::from_millis(15), Duration::from_millis(200));
        assert_eq!(at, Duration::from_millis(155));
    }

    #[test]
    fn mono_replaces_each_frame_by_its_mean() {
        let mut samples = [1.0, 0.0, 0.5, 0.5, -1.0, 1.0];
        fold_to_mono(&mut samples, 2);
        assert_eq!(samples, [0.5, 0.5, 0.5, 0.5, 0.0, 0.0]);
        let mut mono = [0.25, 0.75];
        fold_to_mono(&mut mono, 1);
        assert_eq!(mono, [0.25, 0.75], "a mono stream is left alone");
    }

    #[test]
    fn the_volume_scales_the_samples() {
        let mix = Mix { stereo: true, volume: 50 };
        let mut samples = [1.0, -0.5];
        mix.apply(&mut samples, 2);
        assert_eq!(samples, [0.5, -0.25]);
        assert!(Mix { stereo: true, volume: 100 }.is_neutral(2));
        assert!(Mix { stereo: false, volume: 100 }.is_neutral(1));
        assert!(!Mix { stereo: false, volume: 100 }.is_neutral(2));
        assert!(!mix.is_neutral(2));
    }

    #[test]
    fn mono_and_volume_together() {
        let mix = Mix { stereo: false, volume: 50 };
        let mut samples = [1.0, 0.0];
        mix.apply(&mut samples, 2);
        assert_eq!(samples, [0.25, 0.25]);
    }

    #[test]
    fn the_pacing_waits_drops_and_notices_it_is_behind() {
        let p = Pacing::DESKTOP;
        assert!(p.is_behind(Duration::from_millis(29)));
        assert!(!p.is_behind(Duration::from_millis(30)));
        assert!(p.should_wait(Duration::from_millis(61)));
        assert!(!p.should_wait(Duration::from_millis(60)));
        assert!(Pacing::WEB.max > Pacing::DESKTOP.max);
    }
}
