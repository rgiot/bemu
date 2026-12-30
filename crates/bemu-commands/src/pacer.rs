//! The pacing of the emulation loop of the web page: which frames to run at each refresh of the
//! display and each report of the sound, which pictures to make, how much sound to keep queued. It
//! was the heart of `bemu-web/js/engine.js`; here it is plain Rust with no browser in it (the machine,
//! the clock and the sound sit behind [`Env`]), so `cargo test` plays it with a fake clock and its
//! constants are the library's (`FRAME_T_STATES`, `audio_mix::Pacing`).

use bemu_base::audio_mix::Pacing;
use crate::frame::FRAME_T_STATES;

/// The CPC's frame in milliseconds: 312 lines of 64 µs (a Z80 does 4000 T-states a millisecond).
pub const FRAME_MS: f64 = FRAME_T_STATES as f64 / 4000.0;
/// After an underrun the sound's target grows by this factor, up to the maximum: a slow or busy
/// machine trades latency for continuity.
const AUDIO_TARGET_GROWTH: f64 = 1.5;
const AUDIO_TARGET_MAX_S: f64 = 0.2;
/// At more than real time, the emulation takes this share of each animation frame (the rest is the
/// page's: drawing, input), between these many milliseconds: on a computer too slow to keep up,
/// the refreshes get longer and so does the emulation's share.
const BUSY_SHARE: f64 = 0.9;
const BUSY_MIN_MS: f64 = 40.0;
const BUSY_MAX_MS: f64 = 100.0;
/// Limit catch-up work at normal speed so a slow machine can still service input and sound.
const REALTIME_BUDGET_MS: f64 = FRAME_MS;
/// A machine whose frames take more than this share of their time is slow: the sound's reports alone
/// could keep it busy, one frame each, and the display would never have its turn.
const SLOW_SHARE: f64 = 0.5;
/// How much of the last frame's time counts in the mean that says so.
const COST_SMOOTHING: f64 = 0.1;
/// How long a slow machine leaves a picture made to the display before it takes the page for a
/// hidden one (no refresh comes then, and the sound goes on).
const DISPLAY_ASLEEP_MS: f64 = 100.0;
/// Frame skip 'auto': behind, the sound has less than this share of its target queued. A machine
/// too slow for real time then stops making the picture of some frames, so the program keeps its
/// 50 Hz. Graduated: just behind, one frame in a row at most (a picture every other frame); far
/// behind (less than [`FAR_BEHIND_SHARE`] queued), [`MAX_HIDDEN_FRAMES`] in a row, a picture at
/// least every third frame.
const BEHIND_SHARE: f64 = 0.5;
const FAR_BEHIND_SHARE: f64 = 0.2;
const MAX_HIDDEN_FRAMES: u32 = 2;
/// An underrun says that the machine was too slow, for this long: the sound queued again to start
/// over does not say that it is fast enough.
const LATE_MS: f64 = 5000.0;
/// The sound's reports come every ~20 ms while it plays. None for this long and it is suspended (a
/// phone does so when another application comes in front): the pacing goes by the display's clock
/// until they come back.
const REPORTS_STOPPED_MS: f64 = 500.0;

/// What the pacer runs on: the page's clock, the machine and the sound.
pub trait Env {
    /// The clock, in milliseconds (`performance.now()`).
    fn now(&mut self) -> f64;
    /// Run the machine one frame; `unseen`: without making its picture (about a quarter faster).
    fn run_frame(&mut self, unseen: bool) -> Result<(), String>;
    /// The sound of the frames run since the last call (stereo, interleaved).
    fn take_audio(&mut self) -> Vec<f32>;
    /// Show the last frame.
    fn draw(&mut self) -> Result<(), String>;
    /// Whether the machine is at the auto precision: it then has the detail of its picture to
    /// give up before the picture of some frames (see [`crate::precision`]).
    fn at_auto_precision(&self) -> bool {
        false
    }
    /// The machine is told why it gives up the detail of its picture, or that it does not.
    fn set_fallback(&mut self, _fallback: bemu_core::motherboard::Fallback) {}
    /// Whether the machine stopped (a breakpoint, the debugger): no frame is asked of it then,
    /// whatever the refresh or the sound still owes.
    fn stopped(&self) -> bool {
        false
    }
}

/// The sound feed: what the worklet last reported, and what was sent since.
struct Audio {
    /// Sample frames a second.
    rate: f64,
    /// Seconds of sound to keep ahead of the speakers.
    target: f64,
    fill: f64,
    arrived_at: f64,
    playing: bool,
    underruns: f64,
    /// When the last underrun was told.
    underrun_at: Option<f64>,
    /// Sample frames sent / acknowledged by the worklet, so that those in transit count.
    sent: f64,
    received: f64,
}

/// What was done in the last second, for the page's 'stats' event.
#[derive(Default, Clone, Copy)]
struct Counters {
    since: Option<f64>,
    frames: u32,
    frame_ms: f64,
    max_frame_ms: f64,
    draws: u32,
    draw_ms: f64,
    replaced: u32,
    refreshes: u32,
    hidden: u32,
}

/// The 'stats' event: once a second.
#[derive(Debug, Clone, PartialEq)]
pub struct StatsReport {
    pub fps: f64,
    /// Times real time.
    pub speed: f64,
    pub frame_ms: f64,
    pub max_frame_ms: f64,
    pub draw_ms: f64,
    pub draws: u32,
    pub draw_fps: f64,
    pub refresh_fps: f64,
    pub replaced: u32,
    pub hidden: f64,
    /// (underruns, buffered ms, target ms, playing), with a sound feed.
    pub audio: Option<(f64, f64, f64, bool)>,
}

pub struct Pacer {
    running: bool,
    /// The frame or its display settings changed since the last draw.
    fresh: bool,
    /// A generated picture is waiting for a draw, independently of display-setting changes.
    frame_pending: bool,
    /// When that picture was made (the first of them, if others replaced it).
    pending_since: f64,
    /// What a frame takes to emulate, and a picture to draw, in milliseconds: means of the last
    /// ones.
    frame_cost: f64,
    draw_cost: f64,
    /// Up to when the time that passes was counted in `owed`, and when the display last
    /// refreshed.
    last_time: Option<f64>,
    last_refresh: Option<f64>,
    owed: f64,
    intervals: Vec<f64>,
    /// 1, 2, 3 or 4 refreshes of a display at 50, 100, 150 or 200 Hz per CPC frame; 0 at another rate.
    refreshes_per_frame: u32,
    refreshes: u32,
    audio: Option<Audio>,
    /// Times real time: 1, more, or infinity (as fast as possible).
    speed: f64,
    counters: Counters,
    hidden_run: u32,
    /// Whether the host keeps up with the detail of the picture (the auto precision).
    auto: crate::precision::AutoPrecision,
    frame_skip: bool,
    /// The sound made since the page last took it, to send to the worklet.
    outgoing: Vec<f32>,
}

impl Default for Pacer {
    fn default() -> Self {
        Self::new()
    }
}

impl Pacer {
    pub fn new() -> Self {
        Self {
            running: false,
            fresh: false,
            frame_pending: false,
            pending_since: 0.0,
            frame_cost: 0.0,
            draw_cost: 0.0,
            last_time: None,
            last_refresh: None,
            owed: 0.0,
            intervals: Vec::new(),
            refreshes_per_frame: 0,
            refreshes: 0,
            audio: None,
            speed: 1.0,
            counters: Counters::default(),
            hidden_run: 0,
            auto: Default::default(),
            frame_skip: true,
            outgoing: Vec::new(),
        }
    }

    pub fn running(&self) -> bool {
        self.running
    }

    pub fn speed(&self) -> f64 {
        self.speed
    }

    pub fn refreshes_per_frame(&self) -> u32 {
        self.refreshes_per_frame
    }

    /// Whether a machine behind may skip the picture of some frames ('auto'; on by default).
    pub fn set_frame_skip(&mut self, on: bool) {
        self.frame_skip = on;
    }

    pub fn start(&mut self) {
        if self.running {
            return;
        }
        self.running = true;
        self.last_time = None;
        self.last_refresh = None;
        self.owed = 0.0;
        self.counters.since = None;
    }

    pub fn pause(&mut self) {
        self.running = false;
    }

    /// The frame or the display settings changed: draw at the next chance (now, while paused).
    pub fn redraw_if_paused<E: Env>(&mut self, env: &mut E) -> Result<(), String> {
        self.fresh = true;
        if !self.running {
            self.draw(env)?;
        }
        Ok(())
    }

    /// While paused: one more frame, shown.
    pub fn step_frame<E: Env>(&mut self, env: &mut E) -> Result<(), String> {
        if self.running {
            return Ok(());
        }
        env.run_frame(false)?;
        env.take_audio();
        self.fresh = true;
        self.frame_pending = true;
        self.draw(env)
    }

    pub fn set_speed<E: Env>(&mut self, env: &mut E, value: f64) {
        if value != 1.0 {
            env.take_audio(); // what is queued is dropped, not played late
        }
        self.speed = value;
        self.owed = 0.0;
    }

    /// The sound goes to a worklet playing at `rate`.
    pub fn attach_audio<E: Env>(&mut self, env: &mut E, rate: f64) {
        self.audio = Some(Audio {
            rate,
            target: Pacing::WEB.target.as_secs_f64(),
            fill: 0.0,
            arrived_at: env.now(),
            playing: false,
            underruns: 0.0,
            underrun_at: None,
            sent: 0.0,
            received: 0.0,
        });
        self.outgoing.clear();
    }

    /// Whether a sound feed is attached.
    pub fn has_audio(&self) -> bool {
        self.audio.is_some()
    }

    pub fn detach_audio(&mut self) {
        self.audio = None;
        self.outgoing.clear();
    }

    /// The sound feed, while its reports keep coming: the clock of the real speed then.
    fn sound_clock(&self, now: f64) -> Option<&Audio> {
        self.audio.as_ref().filter(|a| now - a.arrived_at < REPORTS_STOPPED_MS)
    }

    /// The sound made since the last call, for the worklet.
    pub fn take_outgoing(&mut self) -> Vec<f32> {
        std::mem::take(&mut self.outgoing)
    }

    /// Seconds of sound queued and not yet played, from the worklet's last report.
    pub fn audio_buffered(&self, now: f64) -> f64 {
        let Some(audio) = &self.audio else { return 0.0 };
        let played = if audio.playing { (now - audio.arrived_at).max(0.0) / 1000.0 } else { 0.0 };
        ((audio.fill + audio.sent - audio.received) / audio.rate - played).max(0.0)
    }

    /// The worklet's report of its queue. Returns the new sound target (seconds) when an underrun
    /// made it grow, for the worklet. Frames the speakers will miss are emulated at once.
    pub fn audio_report<E: Env>(
        &mut self,
        env: &mut E,
        fill: f64,
        playing: bool,
        received: f64,
        underruns: f64,
    ) -> Result<Option<f64>, String> {
        if !fill.is_finite() || !received.is_finite() || !underruns.is_finite() {
            return Err("Invalid audio worklet report. Reload the page to update cached emulator files.".into());
        }
        let now = env.now();
        let Some(audio) = &mut self.audio else { return Ok(None) };
        audio.fill = fill;
        audio.arrived_at = now;
        audio.playing = playing;
        audio.received = received;
        let mut new_target = None;
        if underruns > audio.underruns {
            audio.underruns = underruns;
            audio.underrun_at = Some(now);
            audio.target = (audio.target * AUDIO_TARGET_GROWTH).min(AUDIO_TARGET_MAX_S);
            new_target = Some(audio.target);
        }
        self.refill(env)?;
        Ok(new_target)
    }

    /// On the sound's clock (its reports come every ~20 ms whatever the display does): emulate the
    /// frames the speakers will miss, including when display refreshes are delayed.
    fn refill<E: Env>(&mut self, env: &mut E) -> Result<(), String> {
        let (target, now) = (self.audio.as_ref().map(|a| a.target), env.now());
        let Some(target) = target else { return Ok(()) };
        if !self.running || self.speed != 1.0 || self.display_first(now) {
            return Ok(());
        }
        let frames = ((target - self.audio_buffered(now)) * 1000.0 / FRAME_MS).ceil().clamp(0.0, 4.0) as u32;
        let start = env.now();
        let mut completed = 0;
        while completed < frames && !env.stopped() && (completed == 0 || env.now() - start < REALTIME_BUDGET_MS) {
            completed += self.run_to_a_picture(env, frames - completed)?;
        }
        Ok(())
    }

    /// Whether a frame takes this machine most of the time it lasts.
    fn slow(&self) -> bool {
        self.frame_cost > SLOW_SHARE * FRAME_MS
    }

    /// Whether this machine has the time to make and draw every picture.
    fn affords_every_picture(&self) -> bool {
        self.frame_cost + self.draw_cost < FRAME_MS
    }

    /// Whether the sound has to wait for the display: a slow machine has a picture to show.
    fn display_first(&self, now: f64) -> bool {
        self.slow() && self.frame_pending && now - self.pending_since < DISPLAY_ASLEEP_MS
    }

    /// Whether the next frame is made without a picture, because the machine cannot keep real time
    /// (frame skip 'auto' only): the sound has less than half its target queued (without sound:
    /// more than a frame owed). A frame is shown at least every `MAX_HIDDEN_FRAMES + 1`.
    fn hide_when_behind<E: Env>(&mut self, env: &mut E) -> bool {
        // (a machine at the auto precision gives up the detail of its picture first)
        let detail_first = env.at_auto_precision() && !self.auto.too_slow();
        let level = if !self.frame_skip || detail_first { 0 } else { self.behind(env) };
        let allowed = if level == 2 { MAX_HIDDEN_FRAMES } else { 1 };
        if level > 0 && self.hidden_run < allowed {
            self.hidden_run += 1;
            return true;
        }
        self.hidden_run = 0;
        false
    }

    /// How far behind real time the machine is, at the real speed: 0 = not, 1 = a little, 2 = a
    /// lot.
    fn behind<E: Env>(&mut self, env: &mut E) -> u8 {
        if self.speed != 1.0 {
            0
        } else {
            let now = env.now();
            match self.sound_clock(now) {
                Some(audio) => {
                    let queued = self.audio_buffered(now);
                    // (a machine with the time for every picture was late for another reason: to
                    // leave some out would not help it)
                    let late = audio.underrun_at.is_some_and(|at| now - at < LATE_MS)
                        && !self.affords_every_picture();
                    if queued < audio.target * FAR_BEHIND_SHARE || (late && !audio.playing) {
                        2
                    } else if queued < audio.target * BEHIND_SHARE || late {
                        1
                    } else {
                        0
                    }
                }
                None if self.owed >= 3.0 * FRAME_MS => 2,
                None if self.owed >= 2.0 * FRAME_MS => 1,
                None => 0,
            }
        }
    }

    /// The next frame that has its picture, after those made without one where the machine is
    /// behind ([`Self::hide_when_behind`]): `due` in all at most, the last with its picture
    /// whatever its turn. Returns the frames run.
    ///
    /// So that the next refresh of the display has one to show: a refresh that shows nothing is
    /// one lost for the pictures, and where the system holds the browser's timers back (seen in
    /// Chromium at macOS's background priority) the one after it comes late, the machine idle
    /// meanwhile.
    fn run_to_a_picture<E: Env>(&mut self, env: &mut E, due: u32) -> Result<u32, String> {
        let mut frames = 0;
        loop {
            frames += 1;
            let unseen = frames < due && self.hide_when_behind(env);
            if !unseen {
                self.hidden_run = 0;
            }
            self.run_frame(env, unseen)?;
            if !unseen || env.stopped() {
                return Ok(frames);
            }
        }
    }

    /// A frame emulated, not drawn; its sound queued at real time, dropped otherwise. `unseen`: no
    /// picture is made.
    fn run_frame<E: Env>(&mut self, env: &mut E, unseen: bool) -> Result<(), String> {
        if env.stopped() {
            return Ok(());
        }
        // the auto precision: faster than a CPC, or behind real time for a while, the machine
        // gives up the detail of its picture
        let behind = self.behind(env) > 0;
        env.set_fallback(self.auto.fallback(self.speed > 1.0));
        let start = env.now();
        env.run_frame(unseen)?;
        let frame_ms = env.now() - start;
        if self.speed == 1.0 {
            self.auto.frame(frame_ms, behind);
        } else {
            self.auto.reset();
        }
        self.frame_cost += (frame_ms - self.frame_cost) * COST_SMOOTHING;
        self.counters.frame_ms += frame_ms;
        self.counters.max_frame_ms = self.counters.max_frame_ms.max(frame_ms);
        if !unseen {
            if self.frame_pending {
                self.counters.replaced += 1;
            } else {
                self.pending_since = start + frame_ms;
            }
            self.frame_pending = true;
            self.fresh = true;
        }
        self.counters.frames += 1;
        if unseen && self.speed == 1.0 {
            self.counters.hidden += 1;
        }
        if self.audio.is_none() {
            return Ok(());
        }
        let samples = env.take_audio();
        if samples.is_empty() || self.speed != 1.0 {
            return Ok(());
        }
        if self.audio_buffered(env.now()) > Pacing::WEB.max.as_secs_f64() {
            return Ok(()); // too far ahead: drop
        }
        if let Some(audio) = &mut self.audio {
            audio.sent += samples.len() as f64 / 2.0;
        }
        self.outgoing.extend_from_slice(&samples);
        Ok(())
    }

    fn draw<E: Env>(&mut self, env: &mut E) -> Result<(), String> {
        if !self.fresh {
            return Ok(());
        }
        let start = env.now();
        env.draw()?;
        let draw_ms = env.now() - start;
        self.draw_cost += (draw_ms - self.draw_cost) * COST_SMOOTHING;
        self.counters.draw_ms += draw_ms;
        self.counters.draws += 1;
        self.fresh = false;
        self.frame_pending = false;
        Ok(())
    }

    /// One refresh of the display, at `time` (milliseconds). The 'stats' event it makes, if any.
    pub fn tick<E: Env>(&mut self, env: &mut E, time: f64) -> Result<Option<StatsReport>, String> {
        if !self.running {
            return Ok(None);
        }
        let since_refresh = self.last_refresh.map_or(FRAME_MS, |last| time - last);
        self.last_refresh = Some(time);
        self.measure_refresh(since_refresh);
        // (negative when a catch-up counted the time further than the refresh's own)
        let elapsed = self.last_time.map_or(FRAME_MS, |last| time - last);
        self.last_time = Some(time);
        let report = self.stats_report(env, time);
        self.counters.refreshes += 1;
        self.refresh(env, elapsed)?;
        Ok(report)
    }

    /// Whether the frames are made between the refreshes of the display ([`Self::catch_up`]), which
    /// only have to draw: on a slow machine, at the real speed.
    fn frames_between_refreshes(&self) -> bool {
        self.speed == 1.0 && self.refreshes_per_frame == 0 && self.slow()
    }

    /// Between two refreshes of the display, on a slow machine: the next frame, emulated and not
    /// drawn, up to one ahead of its time (it takes most of that time to make).
    ///
    /// A picture that takes just more than a refresh to make and draw (19 ms at 60 Hz) would
    /// otherwise miss it and wait for the one after: a picture every two refreshes, the machine
    /// idle meanwhile and then late, some pictures left out for it to keep its speed. It is the
    /// refresh that draws, always: of two pictures drawn between two refreshes, the browser shows
    /// one.
    pub fn catch_up<E: Env>(&mut self, env: &mut E) -> Result<(), String> {
        if !self.running || !self.frames_between_refreshes() || self.frame_pending {
            return Ok(());
        }
        // (no refresh comes to a page not shown: its pictures are not made)
        let now = env.now();
        if self.last_refresh.is_none_or(|last| now - last > DISPLAY_ASLEEP_MS) {
            return Ok(());
        }
        if self.sound_clock(env.now()).is_none() {
            let elapsed = self.last_time.map_or(0.0, |last| now - last);
            self.last_time = Some(now);
            self.owed = (self.owed + elapsed).min(4.0 * FRAME_MS);
        }
        let due = match self.sound_clock(env.now()) {
            Some(_) => self.frames_due(env),
            None => ((self.owed + FRAME_MS) / FRAME_MS).floor().max(0.0) as u32,
        };
        if due == 0 {
            return Ok(());
        }
        let completed = self.run_to_a_picture(env, due)?;
        if self.sound_clock(env.now()).is_none() {
            self.owed -= completed as f64 * FRAME_MS;
        }
        Ok(())
    }

    /// The frames to run now at the real speed: those the speakers will miss, or without sound
    /// those the clock says.
    fn frames_due<E: Env>(&mut self, env: &mut E) -> u32 {
        let now = env.now();
        let frames = match self.sound_clock(now) {
            // the sound's clock: keep a little of it ahead of the speakers
            Some(audio) => ((audio.target - self.audio_buffered(now)) * 1000.0 / FRAME_MS).ceil(),
            None => (self.owed / FRAME_MS).floor(),
        };
        frames.clamp(0.0, 4.0) as u32
    }

    fn refresh<E: Env>(&mut self, env: &mut E, elapsed: f64) -> Result<(), String> {
        // Audio reports may have produced a picture since the last refresh. Present it before
        // doing more emulation: replacing it here loses a whole display opportunity.
        let between = self.frames_between_refreshes();
        if self.speed == 1.0 && self.frame_pending && (self.sound_clock(env.now()).is_some() || between) {
            if self.sound_clock(env.now()).is_none() {
                self.owed = (self.owed + elapsed).min(4.0 * FRAME_MS);
            }
            // (the picture is on the screen once this refresh is over: a slow machine makes the
            // next one after it, in `catch_up`)
            return self.draw(env);
        }
        let budget = (elapsed * BUSY_SHARE).max(BUSY_MIN_MS).min(BUSY_MAX_MS);
        if self.speed == f64::INFINITY {
            // full speed: frames without picture for most of the refresh, then one shown
            let start = env.now();
            while env.now() - start < budget && !env.stopped() {
                self.run_frame(env, true)?;
            }
            if !env.stopped() {
                self.run_frame(env, false)?;
            }
            return self.draw(env);
        }
        if self.speed != 1.0 {
            // n times real time, by the browser's clock
            self.owed = (self.owed + elapsed * self.speed).min(4.0 * self.speed * FRAME_MS);
            let start = env.now();
            while self.owed >= 2.0 * FRAME_MS && env.now() - start < budget && !env.stopped() {
                self.run_frame(env, true)?;
                self.owed -= FRAME_MS;
            }
            if self.owed >= FRAME_MS && !env.stopped() {
                self.run_frame(env, false)?;
                self.owed -= FRAME_MS;
            }
            return self.draw(env);
        }
        if self.refreshes_per_frame > 0 {
            // one CPC frame every refresh of a 50 Hz display, every other one at 100 Hz...: each
            // frame on the screen as long as the others (the last one stays shown)
            self.refreshes += 1;
            if self.refreshes >= self.refreshes_per_frame {
                self.refreshes = 0;
                let now = env.now();
                let behind_target = match self.sound_clock(now) {
                    None => true,
                    Some(audio) => self.audio_buffered(now) < audio.target,
                };
                if behind_target {
                    self.run_to_a_picture(env, MAX_HIDDEN_FRAMES + 1)?;
                }
                self.draw(env)?;
            }
            return Ok(());
        }
        if self.sound_clock(env.now()).is_none() {
            self.owed = (self.owed + elapsed).min(4.0 * FRAME_MS);
        }
        let frames = self.frames_due(env);
        let start = env.now();
        let mut completed = 0;
        while completed < frames && !env.stopped() && (completed == 0 || env.now() - start < REALTIME_BUDGET_MS) {
            completed += self.run_to_a_picture(env, frames - completed)?;
        }
        if self.sound_clock(env.now()).is_none() {
            self.owed -= completed as f64 * FRAME_MS;
        }
        self.draw(env)
    }

    /// The 'stats' event, once a second.
    fn stats_report<E: Env>(&mut self, env: &mut E, time: f64) -> Option<StatsReport> {
        let Some(since) = self.counters.since else {
            self.counters = Counters { since: Some(time), ..Counters::default() };
            return None;
        };
        if time - since < 1000.0 {
            return None;
        }
        let c = self.counters;
        let span = time - since;
        let fps = c.frames as f64 * 1000.0 / span;
        let report = StatsReport {
            fps,
            speed: fps * FRAME_MS / 1000.0,
            frame_ms: if c.frames > 0 { c.frame_ms / c.frames as f64 } else { 0.0 },
            max_frame_ms: c.max_frame_ms,
            draw_ms: if c.draws > 0 { c.draw_ms / c.draws as f64 } else { 0.0 },
            draws: c.draws,
            draw_fps: c.draws as f64 * 1000.0 / span,
            refresh_fps: c.refreshes as f64 * 1000.0 / span,
            replaced: c.replaced,
            hidden: c.hidden as f64 * 1000.0 / span,
            audio: self.audio.as_ref().map(|a| {
                (a.underruns, self.audio_buffered(env.now()) * 1000.0, a.target * 1000.0, a.playing)
            }),
        };
        self.counters = Counters { since: Some(time), ..Counters::default() };
        Some(report)
    }

    /// Whether the display refreshes at about 50 Hz, from the last 60 animation frames.
    fn measure_refresh(&mut self, elapsed: f64) {
        self.intervals.push(elapsed);
        if self.intervals.len() > 60 {
            self.intervals.remove(0);
        }
        if self.intervals.len() < 30 {
            return;
        }
        let mut sorted = self.intervals.clone();
        sorted.sort_by(|a, b| a.total_cmp(b));
        let hertz = 1000.0 / sorted[sorted.len() >> 1];
        self.refreshes_per_frame = (1..=4u32)
            .find(|&k| (hertz - 50.0 * k as f64).abs() < 1.5 * k as f64)
            .unwrap_or(0);
    }
}

#[cfg(test)]
mod test {
    use super::*;

    /// A machine whose frames cost `cost` ms of the fake clock and make `audio` samples.
    struct Fake {
        now: f64,
        cost: f64,
        audio: usize,
        frames: u32,
        unseen: u32,
        draws: u32,
        pending_audio: usize,
        /// What a picture takes to draw (ms).
        draw_cost: f64,
        /// The frame at which the machine stops (a breakpoint).
        stops_at: Option<u32>,
    }

    impl Fake {
        fn new(cost: f64) -> Self {
            Fake { now: 0.0, cost, audio: 0, frames: 0, unseen: 0, draws: 0, pending_audio: 0, draw_cost: 0.0, stops_at: None }
        }
    }

    impl Env for Fake {
        fn now(&mut self) -> f64 {
            self.now
        }
        fn run_frame(&mut self, unseen: bool) -> Result<(), String> {
            self.now += self.cost;
            self.frames += 1;
            self.unseen += unseen as u32;
            self.pending_audio += self.audio;
            Ok(())
        }
        fn take_audio(&mut self) -> Vec<f32> {
            vec![0.0; std::mem::take(&mut self.pending_audio)]
        }
        fn draw(&mut self) -> Result<(), String> {
            self.draws += 1;
            self.now += self.draw_cost;
            Ok(())
        }
        fn stopped(&self) -> bool {
            self.stops_at.is_some_and(|at| self.frames >= at)
        }
    }

    /// A machine the debugger stopped is asked no frame more, at any speed, and the refresh
    /// does not wait its share of time for one.
    #[test]
    fn a_stopped_machine_runs_no_frame_more() {
        for (speed, sound) in [(1.0, false), (1.0, true), (3.0, false), (f64::INFINITY, false)] {
            let (mut p, mut env) = (Pacer::new(), Fake::new(1.0));
            if sound {
                env.audio = 960 * 2;
                p.attach_audio(&mut env, 48_000.0);
            }
            p.set_speed(&mut env, speed);
            p.start();
            env.stops_at = Some(7);
            for refresh in 0..50 {
                let time = f64::from(refresh) * 100.0;
                let before = env.now.max(time);
                tick(&mut p, &mut env, time);
                if sound {
                    p.audio_report(&mut env, 0.0, true, 0.0, 0.0).unwrap();
                }
                if env.frames == 7 && before >= 700.0 {
                    assert!(env.now - before < 1.0, "speed {speed}: a refresh of a stopped machine took {} ms", env.now - before);
                }
            }
            assert_eq!(env.frames, 7, "speed {speed}, sound {sound}");
        }
    }

    fn tick(p: &mut Pacer, env: &mut Fake, time: f64) -> Option<StatsReport> {
        env.now = env.now.max(time);
        p.tick(env, time).unwrap()
    }

    #[test]
    fn the_frame_is_a_fiftieth_of_a_second() {
        assert!((FRAME_MS - 19.968).abs() < 1e-9);
    }

    #[test]
    fn normal_speed_catch_up_yields_after_a_slow_frame_and_retains_the_debt() {
        let (mut p, mut env) = (Pacer::new(), Fake::new(30.0));
        p.start();
        tick(&mut p, &mut env, 0.0);
        assert_eq!(env.frames, 1);
        tick(&mut p, &mut env, 100.0);
        // (two without their picture, and the one after them)
        assert_eq!((env.frames, env.unseen), (4, 2), "a slow refresh must not execute four frames");
        tick(&mut p, &mut env, 101.0);
        assert_eq!(env.frames, 5, "unexecuted frames remain owed");
    }

    /// A refresh that runs frames shows one, however slow the machine (see
    /// `Pacer::run_to_a_picture`).
    #[test]
    fn a_refresh_that_runs_frames_shows_a_picture() {
        for cost in [1.0, 12.0, 22.0, 26.0, 45.0] {
            for (refresh, sound) in [(16.7, false), (16.7, true), (20.0, false), (20.0, true)] {
                let (mut p, mut env) = (Pacer::new(), Fake::new(cost));
                if sound {
                    env.audio = 960 * 2;
                    p.attach_audio(&mut env, 48_000.0);
                }
                p.start();
                for _ in 0..200 {
                    let (frames, unseen, draws) = (env.frames, env.unseen, env.draws);
                    let time = ((env.now / refresh + 1e-6).floor() + 1.0) * refresh;
                    tick(&mut p, &mut env, time);
                    if sound {
                        // (its speakers have nothing left, whatever they were sent)
                        let audio = p.audio.as_mut().unwrap();
                        (audio.received, audio.playing, audio.arrived_at) = (audio.sent, true, env.now);
                    }
                    let (frames, unseen) = (env.frames - frames, env.unseen - unseen);
                    assert!(frames == 0 || env.draws > draws, "{cost} ms a frame: {frames} run, none shown");
                    assert!(unseen <= 3 && frames <= 4, "{cost} ms a frame: {frames} in a refresh");
                }
                assert!(env.frames > 160, "{cost} ms a frame: {} frames", env.frames);
            }
        }
    }

    #[test]
    fn fast_catch_up_runs_several_frames_and_does_not_redraw_an_unchanged_frame() {
        let (mut p, mut env) = (Pacer::new(), Fake::new(1.0));
        p.start();
        tick(&mut p, &mut env, 0.0);
        tick(&mut p, &mut env, 1.0);
        assert_eq!(env.draws, 1);
        tick(&mut p, &mut env, 100.0);
        assert_eq!(env.frames, 5);
        assert_eq!(env.draws, 2);
    }

    /// A worklet that has played nothing yet.
    fn silent_report(p: &mut Pacer, env: &mut Fake, received: f64, fill: f64, playing: bool) -> Option<f64> {
        p.audio_report(env, fill, playing, received, 0.0).unwrap()
    }

    #[test]
    fn a_stale_worklet_report_does_not_generate_frames_already_in_transit_again() {
        let (mut p, mut env) = (Pacer::new(), Fake::new(0.0));
        env.audio = 960 * 2;
        p.attach_audio(&mut env, 48_000.0);
        p.start();
        tick(&mut p, &mut env, 0.0);
        assert_eq!(env.frames, 4);
        silent_report(&mut p, &mut env, 0.0, 0.0, false);
        assert_eq!(env.frames, 4, "audio already sent but not reported must remain accounted for");
        silent_report(&mut p, &mut env, 3840.0, 1000.0, true);
        assert_eq!(env.frames, 6, "a report that acknowledges drained samples triggers a refill");
        assert_eq!(p.take_outgoing().len(), 6 * 960 * 2, "all the sound made goes to the worklet");
    }

    /// A phone that suspends the sound (another application in front) sends no report any more;
    /// the last one may say that nothing plays, so what was sent since is never played.
    #[test]
    fn the_picture_goes_on_when_the_sound_reports_stop() {
        for hertz in [50.0, 60.0, 90.0] {
            let (mut p, mut env) = (Pacer::new(), Fake::new(1.0));
            env.audio = 960 * 2;
            p.attach_audio(&mut env, 48_000.0);
            p.start();
            tick(&mut p, &mut env, 0.0);
            silent_report(&mut p, &mut env, 0.0, 0.0, false);
            let mut before = (0, 0);
            for i in 1..(3.0 * hertz) as u32 {
                // (the last of the three seconds)
                if i == (2.0 * hertz) as u32 {
                    before = (env.frames, env.draws);
                }
                tick(&mut p, &mut env, f64::from(i) * 1000.0 / hertz);
                p.take_outgoing();
            }
            let (frames, draws) = (env.frames - before.0, env.draws - before.1);
            assert!((49..=52).contains(&frames), "{hertz} Hz: {frames} frames in a second");
            assert!(draws >= 45, "{hertz} Hz: {draws} pictures in a second");
        }
    }

    #[test]
    fn audio_reports_refill_even_when_a_50_hz_display_misses_a_refresh() {
        let (mut p, mut env) = (Pacer::new(), Fake::new(0.0));
        env.audio = 960 * 2;
        p.attach_audio(&mut env, 48_000.0);
        p.start();
        for i in 0..35 {
            tick(&mut p, &mut env, i as f64 * 20.0);
        }
        assert_eq!(p.refreshes_per_frame(), 1);
        let before = env.frames;
        let received = env.frames as f64 * 960.0;
        silent_report(&mut p, &mut env, received, 0.0, true);
        assert!(env.frames > before, "audio must refill without waiting for another refresh");
    }

    #[test]
    fn an_underrun_grows_the_target_up_to_its_maximum_and_a_bad_report_is_an_error() {
        let (mut p, mut env) = (Pacer::new(), Fake::new(0.0));
        p.attach_audio(&mut env, 48_000.0);
        let first = p.audio_report(&mut env, 0.0, true, 0.0, 1.0).unwrap().unwrap();
        assert!((first - 0.09).abs() < 1e-9);
        let second = p.audio_report(&mut env, 0.0, true, 0.0, 2.0).unwrap().unwrap();
        assert!((second - 0.135).abs() < 1e-9);
        let third = p.audio_report(&mut env, 0.0, true, 0.0, 3.0).unwrap().unwrap();
        assert!((third - 0.2).abs() < 1e-9, "capped at 0.2 s");
        assert_eq!(p.audio_report(&mut env, 0.0, true, 0.0, 3.0).unwrap(), None, "no new underrun");
        assert!(p.audio_report(&mut env, f64::NAN, true, 0.0, 0.0).is_err());
    }

    #[test]
    fn behind_the_sound_some_frames_are_made_without_a_picture_but_one_is_shown_every_third() {
        let (mut p, mut env) = (Pacer::new(), Fake::new(0.0));
        env.audio = 960 * 2;
        p.set_frame_skip(true);
        p.attach_audio(&mut env, 48_000.0);
        p.start();
        // the worklet reports an empty queue, again and again: always behind
        for i in 0..30 {
            tick(&mut p, &mut env, i as f64 * 20.0);
            silent_report(&mut p, &mut env, 0.0, 0.0, true);
            p.take_outgoing();
        }
        assert!(env.unseen > 0, "some frames without a picture");
        assert!(env.unseen * 3 <= env.frames * 2 + 2, "at most two in a row: {} of {}", env.unseen, env.frames);
    }

    #[test]
    fn every_picture_is_made_when_frame_skip_is_off_however_far_behind_the_sound() {
        let (mut p, mut env) = (Pacer::new(), Fake::new(0.0));
        p.set_frame_skip(false);
        env.audio = 960 * 2;
        p.attach_audio(&mut env, 48_000.0);
        p.start();
        for i in 0..30 {
            tick(&mut p, &mut env, i as f64 * 20.0);
            silent_report(&mut p, &mut env, 0.0, 0.0, true);
        }
        assert_eq!(env.unseen, 0);
    }

    #[test]
    fn a_little_behind_the_sound_a_picture_is_made_every_other_frame_at_most() {
        let (mut p, mut env) = (Pacer::new(), Fake::new(0.0));
        env.audio = 960 * 2;
        p.attach_audio(&mut env, 48_000.0);
        // 35 ms queued of a 60 ms target: behind (< 50%), not far behind (> 20%)
        p.audio.as_mut().unwrap().fill = 48_000.0 * 0.035;
        for _ in 0..10 {
            p.audio.as_mut().unwrap().arrived_at = env.now;
            p.audio.as_mut().unwrap().fill = 48_000.0 * 0.035;
            p.audio.as_mut().unwrap().playing = false;
            p.hide_when_behind(&mut env);
            assert!(p.hidden_run <= 1, "one hidden frame in a row when just behind");
        }
    }

    /// Two seconds of a machine that plays its sound: the worklet's reports every 21 ms and, when
    /// `shown`, the display's refreshes at 60 Hz, which only come when nothing else waits (a report
    /// does as soon as frames take longer than that; only the last one is answered). The pictures
    /// shown and the frames run in the second one.
    fn a_second_with_sound(cost: f64, shown: bool) -> (u32, u32) {
        let (mut p, mut env) = (Pacer::new(), Fake::new(cost));
        env.audio = 960 * 2;
        p.attach_audio(&mut env, 48_000.0);
        p.start();
        tick(&mut p, &mut env, 0.0);
        let (mut next_report, mut next_refresh) = (21.0, 16.0);
        let (mut received, mut played) = (0.0, 0.0);
        let mut first = None;
        while env.now < 2000.0 {
            if env.now >= 1000.0 && first.is_none() {
                first = Some((env.draws, env.frames));
            }
            if env.now >= next_report {
                // (the speakers took their samples since the last report, as far as there were any)
                received += p.take_outgoing().len() as f64 / 2.0;
                let reports = ((env.now - next_report) / 21.0).floor() + 1.0;
                next_report += 21.0 * reports;
                played = (played + 48.0 * 21.0 * reports).min(received);
                silent_report(&mut p, &mut env, received, received - played, true);
            } else if shown && env.now >= next_refresh {
                let now = env.now;
                tick(&mut p, &mut env, now);
                next_refresh = (env.now / 16.0).floor() * 16.0 + 16.0;
            } else {
                env.now += 0.5;
            }
        }
        let (draws, frames) = first.unwrap();
        (env.draws - draws, env.frames - frames)
    }

    /// A second on a display at `hertz`, after two to settle: the pictures drawn, the frames run.
    /// As measured in Chromium: a refresh that comes while the page still answers the one before is
    /// lost, one that comes while it does anything else waits for its end.
    fn a_second_on_a_display(cost: f64, draw: f64, hertz: f64, sound: bool) -> (u32, u32) {
        let (mut p, mut env) = (Pacer::new(), Fake::new(cost));
        env.draw_cost = draw;
        if sound {
            env.audio = 960 * 2;
            p.attach_audio(&mut env, 48_000.0);
        }
        p.start();
        let (beat, mut refreshed) = (1000.0 / hertz, -1.0);
        let (mut next_report, mut received, mut played, mut playing) = (21.0, 0.0, 0.0, false);
        let (mut underruns, mut told) = (0.0, 0.0);
        let (mut again, mut first) = (false, None);
        while env.now < 3000.0 {
            if env.now >= 2000.0 && first.is_none() {
                first = Some((env.draws, env.frames));
            }
            let refresh = (env.now / beat).floor();
            if sound && env.now >= next_report {
                // (the speakers start once the target is queued, and stop when nothing is)
                received += p.take_outgoing().len() as f64 / 2.0;
                playing |= received - played >= 48.0 * 60.0;
                if playing {
                    played += 48.0 * (env.now - told);
                    if played > received {
                        (played, playing, underruns) = (received, false, underruns + 1.0);
                    }
                }
                told = env.now;
                next_report = env.now + 21.0;
                p.audio_report(&mut env, received - played, playing, received, underruns).unwrap();
                again = true;
            } else if refresh > refreshed {
                tick(&mut p, &mut env, refresh * beat);
                refreshed = (env.now / beat).floor();
                again = true;
            } else if again {
                again = false;
                p.catch_up(&mut env).unwrap();
            } else {
                env.now += 0.25;
            }
        }
        let (draws, frames) = first.unwrap();
        (env.draws - draws, env.frames - frames)
    }

    /// 0.99 times real time and 23 pictures a second, on a phone whose frames took 13.4 ms and
    /// its pictures 3.4: just more than a refresh at 60 Hz.
    #[test]
    fn a_machine_with_the_time_for_every_picture_shows_them_all() {
        for (cost, draw) in [(3.0, 1.0), (12.0, 3.0), (13.4, 3.4), (14.0, 5.0)] {
            for hertz in [60.0, 90.0, 120.0] {
                for sound in [false, true] {
                    let (draws, frames) = a_second_on_a_display(cost, draw, hertz, sound);
                    let of = format!("{cost} + {draw} ms at {hertz} Hz, sound {sound}: {draws} of {frames}");
                    assert!((49..=52).contains(&frames), "{of}");
                    assert!(draws >= 48, "{of}");
                }
            }
        }
    }

    #[test]
    fn a_machine_too_slow_for_its_sound_still_shows_its_pictures() {
        // (each report asks for a frame, and is followed by another as soon as it is answered)
        for cost in [12.0, 18.0, 22.0, 30.0, 45.0] {
            let (draws, frames) = a_second_with_sound(cost, true);
            assert!(draws * 4 >= frames, "{cost} ms a frame: {draws} pictures of {frames} frames shown");
            let most = (1000.0 / cost).min(50.0);
            assert!(f64::from(frames) > 0.6 * most, "{cost} ms a frame: {frames} frames of {most}");
        }
    }

    #[test]
    fn the_sound_goes_on_when_the_page_is_not_shown() {
        for cost in [2.0, 18.0, 30.0] {
            let (_, frames) = a_second_with_sound(cost, false);
            let most = (1000.0 / cost).min(50.0);
            assert!(f64::from(frames) > 0.9 * most, "{cost} ms a frame: {frames} frames of {most}");
        }
    }

    #[test]
    fn frames_are_not_hidden_above_real_time() {
        let (mut p, mut env) = (Pacer::new(), Fake::new(1.0));
        p.set_frame_skip(true);
        p.start();
        p.set_speed(&mut env, 2.0);
        tick(&mut p, &mut env, 0.0);
        tick(&mut p, &mut env, 100.0);
        // above real time the frames of a refresh but the last are hidden by design (speed > 1),
        // never counted as skipped frames
        let skipped = p.counters.hidden;
        assert_eq!(skipped, 0, "hidden frames are counted at real time only");
    }

    #[test]
    fn full_speed_makes_frames_without_a_picture_and_shows_the_last() {
        let (mut p, mut env) = (Pacer::new(), Fake::new(1.0));
        p.start();
        p.set_speed(&mut env, f64::INFINITY);
        tick(&mut p, &mut env, 0.0);
        assert!(env.unseen > 10, "a refresh of unseen frames: {}", env.unseen);
        assert_eq!(env.draws, 1);
    }

    #[test]
    fn the_refresh_rate_is_snapped_to_50_100_150_or_200_hz() {
        for (ms, k) in [(20.0, 1), (10.0, 2), (1000.0 / 150.0, 3), (5.0, 4), (16.7, 0)] {
            let (mut p, mut env) = (Pacer::new(), Fake::new(0.0));
            p.start();
            for i in 0..40 {
                tick(&mut p, &mut env, i as f64 * ms);
            }
            assert_eq!(p.refreshes_per_frame(), k, "{ms} ms between refreshes");
        }
    }

    #[test]
    fn the_stats_come_once_a_second() {
        let (mut p, mut env) = (Pacer::new(), Fake::new(1.0));
        p.start();
        let mut reports = Vec::new();
        for i in 0..120 {
            if let Some(r) = tick(&mut p, &mut env, i as f64 * 20.0) {
                reports.push(r);
            }
        }
        assert_eq!(reports.len(), 2, "after 2.4 s of refreshes: one a second");
        let r = &reports[0];
        assert!((r.fps - 50.0).abs() < 2.0, "{}", r.fps);
        assert!((r.speed - 1.0).abs() < 0.05, "{}", r.speed);
        assert!((r.frame_ms - 1.0).abs() < 1e-9);
        assert!(r.audio.is_none());
    }

    #[test]
    fn a_paused_pacer_steps_one_frame_and_shows_it() {
        let (mut p, mut env) = (Pacer::new(), Fake::new(0.0));
        p.step_frame(&mut env).unwrap();
        assert_eq!((env.frames, env.draws), (1, 1));
        p.start();
        p.step_frame(&mut env).unwrap();
        assert_eq!(env.frames, 1, "not while running");
    }
}
