//! The emulation thread: it owns the machine, the GPU surface and the sound, and runs a frame
//! after the other while the app shows the surface. The UI thread talks to it by
//! [`Command`]s (and the touch input by [`Input`], read once a frame).

use std::path::PathBuf;
use std::sync::mpsc::{Receiver, Sender};
use std::sync::Arc;
use std::time::{Duration, Instant};

use bemu::audio_mix::Pacing;
use ndk::native_window::NativeWindow;

use crate::audio::AudioOut;
use crate::Config;
use crate::film::Film;
use crate::gfx::Renderer;
use crate::governor::{Decision, Governor};
use crate::{Hurry, Input, Machine};
use crate::performance::Performance;

/// A frame of the CPC: 50.08 Hz.
const FRAME: Duration = Duration::from_micros(19_968);

/// Fast forward: one frame drawn in this many, and no faster than this many times a CPC (a game
/// is not followed any more, and the phone heats for nothing).
const FAST_FRAMES: u32 = 4;
const FAST_MOST: u32 = 8;

/// The picture of a machine saved, beside it.
const PICTURE_FILE: &str = "picture.png";

pub enum Command {
    /// The surface to draw in (none: it is gone, drop everything drawn in it); answered once done.
    Surface(Option<NativeWindow>, Sender<()>),
    /// The surface's new size.
    Resize(u32, u32),
    /// The app in the background (or back).
    Pause(bool),
    /// A medium: the machine restarts with it. What is typed for it, or why it was refused.
    Load(String, Vec<u8>, Sender<Result<Option<String>, String>>),
    /// A disc put in drive A while the machine runs on (the next disc of a game): the name of
    /// the disc now in the drive, or why it was refused.
    Insert(String, Vec<u8>, Sender<Result<String, String>>),
    /// One of the discs at hand put in drive A, the same way.
    ChangeDisc(usize, Sender<Result<String, String>>),
    /// The disc of drive A turned over: the side now up.
    TurnDisc(Sender<Result<char, String>>),
    /// The machine that runs (JSON, see `Native.machine`).
    Machine(Sender<String>),
    /// The discs at hand (JSON, see `Native.discs`).
    Discs(Sender<String>),
    Reset,
    /// Fast forward, without sound, or back to the speed of a CPC.
    Fast(bool),
    /// What of the waits is skipped.
    Hurry(Hurry),
    /// How many seconds the machine can go back (see `Machine::past`).
    Past(Sender<f32>),
    /// The machine as it was so many seconds ago, shown, and run from there once not paused any more.
    GoBack(f32, Sender<Result<(), String>>),
    /// The machine is filmed from now on, or not any more.
    Film(Option<Film>),
    /// The picture now shown, without the monitor, as a PNG (none: the CRTC makes none).
    Picture(Sender<Option<Vec<u8>>>),
    Configure(Config, Sender<Result<(), String>>),
    /// The user keeps the CRT, too slow as it is.
    KeepCrt,
    /// The machine saved (the app going to the background); answered once written.
    Save(Sender<Result<(), String>>),
    /// The machine saved in a folder of the library, with its picture ([`PICTURE_FILE`]).
    SaveTo(PathBuf, Sender<Result<(), String>>),
    /// The machine saved in a folder back; `true`: its medium started again instead (see
    /// `Machine::load_state`). The settings of the machine now there, as JSON.
    LoadFrom(PathBuf, bool, Sender<Result<String, String>>),
    /// A CPC as these settings say, with nothing in it.
    Afresh(Config, Sender<Result<(), String>>),
    TypeText(String),
    Quit,
}

/// The emulation thread, its machine built there (a machine stays on its thread); why it could
/// not be.
pub fn spawn(config: Config, sd: PathBuf, state: PathBuf, input: Arc<Input>) -> Result<Sender<Command>, String> {
    let (sender, receiver) = std::sync::mpsc::channel();
    let (built, outcome) = std::sync::mpsc::channel();
    std::thread::Builder::new()
        .name("bemu".to_owned())
        // the FDC and cubecl like a big stack
        .stack_size(16 << 20)
        .spawn(move || {
            raise_priority();
            // the machine as the app left it, if Android ended the app meanwhile
            let restored = Machine::restore(config.clone(), sd.clone(), &state);
            if restored.is_some() {
                log::info!("the machine saved is back");
            }
            Machine::forget_state(&state);
            match restored.map(Ok).unwrap_or_else(|| Machine::new(config, sd)) {
            Ok(mut machine) => {
                let _ = built.send(Ok(()));
                machine.keep_past(true);
                Runner::new(machine, input, state).run(receiver)
            }
            Err(e) => {
                let _ = built.send(Err(e));
            }
        }})
        .map_err(|e| e.to_string())?;
    outcome.recv().map_err(|e| e.to_string())??;
    Ok(sender)
}

/// The emulation must run in real time: ask the scheduler for the priority of a game thread
/// (best effort; refused, the thread keeps the default).
fn raise_priority() {
    #[cfg(target_os = "android")]
    // SAFETY: setpriority on the calling thread (tid 0), no memory involved
    unsafe {
        for nice in [-19, -16, -10, -8] {
            if libc::setpriority(libc::PRIO_PROCESS, 0, nice) == 0 {
                log::info!("emulation thread priority: nice {nice}");
                return;
            }
        }
        log::info!("emulation thread priority: unchanged");
    }
}

struct Runner {
    machine: Machine,
    /// Reports published, to log one in a few.
    reports: u32,
    /// What a phone too slow gives up.
    governor: Governor,
    /// The monitor given up, to take back if the user keeps it.
    dropped: Option<String>,
    /// Frames run, for the skipping (one in two drawn).
    frames: u64,
    /// Where the machine is saved.
    state: PathBuf,
    input: Arc<Input>,
    // the surface's drawing before the window it draws in
    gfx: Renderer,
    window: Option<NativeWindow>,
    size: (u32, u32),
    paused: bool,
    fast: bool,
    hurry: Hurry,
    /// A wait is being skipped.
    hurries: bool,
    /// Since when the speed of the fast forward is measured, and the frames run since.
    fast_measure: (Instant, u32),
    audio: Option<AudioOut>,
    film: Option<Film>,
    next_frame: Instant,
    performance: Performance,
    last_frame_end: Option<Instant>,
    /// The system told how long a frame takes, to get a fast core at a high clock.
    #[cfg(target_os = "android")]
    hint: Option<crate::hint::HintSession>,
}

impl Runner {
    fn new(machine: Machine, input: Arc<Input>, state: PathBuf) -> Self {
        let mut runner = Self {
            machine,
            reports: 0,
            governor: Governor::default(),
            dropped: None,
            frames: 0,
            state,
            input,
            gfx: Renderer::default(),
            window: None,
            size: (1, 1),
            paused: false,
            fast: false,
            hurry: Hurry::default(),
            hurries: false,
            fast_measure: (Instant::now(), 0),
            audio: None,
            film: None,
            next_frame: Instant::now(),
            performance: Performance::default(),
            last_frame_end: None,
            #[cfg(target_os = "android")]
            hint: crate::hint::HintSession::new(FRAME),
        };
        #[cfg(target_os = "android")]
        log::info!("performance hint: {}", if runner.hint.is_some() { "on" } else { "unavailable" });
        runner.update_audio();
        runner
    }

    // Whether the machine is shown: the window is drawn in, the app not in the background. The
    // surface's state, read without the GPU's mutex (its draw runs on its own thread): the loop
    // must not wait on a slow GPU to run the emulation, or to feed the governor its busy time.
    fn running(&self) -> bool {
        self.window.is_some() && !self.paused
    }

    fn reset_performance(&mut self) {
        self.performance = Performance::default();
        self.last_frame_end = None;
        let status = if self.paused {
            "Emulation paused"
        } else if !self.gfx.attached() {
            "Graphics surface unavailable"
        } else {
            "Collecting measurements..."
        };
        match self.input.diagnostics.lock() {
            Ok(mut diagnostics) => *diagnostics = status.to_owned(),
            Err(error) => log::error!("cannot reset diagnostics: {error}"),
        }
    }

    /// Sound on when the settings and the app want it, the machine producing what the device plays.
    fn update_audio(&mut self) {
        let wanted = self.machine.config.audio && self.running();
        if wanted && self.audio.is_none() {
            match AudioOut::open() {
                Ok(audio) => self.audio = Some(audio),
                Err(e) => log::warn!("no sound: {e}"),
            }
        } else if !wanted {
            self.audio = None;
        }
        let config = self.audio.as_ref().map(AudioOut::config);
        self.machine.set_audio(config);
    }

    fn run(mut self, commands: Receiver<Command>) {
        loop {
            // stopped: wait for a command; running: take those waiting
            let command = if self.running() {
                commands.try_recv().ok()
            } else {
                match commands.recv() {
                    Ok(command) => Some(command),
                    Err(_) => return,
                }
            };
            if let Some(command) = command {
                if !self.handle(command) {
                    return;
                }
                continue;
            }
            let hurries = !self.fast && self.machine.waiting(self.hurry, &self.input);
            if self.hurries && !hurries {
                self.back_to_normal();
            }
            if hurries && !self.hurries {
                self.fast_measure = (Instant::now(), 0);
            }
            self.hurries = hurries;
            if self.fast || hurries {
                self.fast_frames();
            } else {
                self.frame();
            }
        }
    }

    /// The machine was replaced by another.
    fn another_machine(&mut self) {
        self.update_audio();
        self.next_frame = Instant::now();
        self.governor.reset();
        self.reset_performance();
    }

    /// The last picture drawn again: a machine paused draws nothing by itself when its surface or
    /// its monitor changes.
    fn redraw(&mut self) {
        if self.paused && self.window.is_some() {
            let (mode, warp) = self.machine.display();
            self.gfx.show(None, mode, warp);
        }
    }

    /// The pace of a CPC from now on.
    fn back_to_normal(&mut self) {
        self.machine.motherboard.set_fallback(bemu::motherboard::Fallback::None);
        self.next_frame = Instant::now();
        self.governor.reset();
        self.reset_performance();
    }

    /// Some frames as fast as the phone runs them, the last one drawn, the CPC's sound dropped.
    fn fast_frames(&mut self) {
        let start = Instant::now();
        self.machine.motherboard.set_fallback(bemu::motherboard::Fallback::Accelerated);
        for _ in 1..FAST_FRAMES {
            self.machine.run_frame_hidden(&self.input);
        }
        let picture = self.machine.run_frame(&self.input);
        match &self.audio {
            // (a wait skipped: the drive is heard at work, at the host's pace)
            Some(audio) if !self.fast => {
                let missing = Pacing::DESKTOP.target.saturating_sub(audio.buffered()).as_secs_f64();
                let samples = self.machine.take_drive_audio((missing * f64::from(audio.config().sample_rate)) as usize);
                audio.push(&samples, Pacing::DESKTOP.max);
            }
            _ => drop(self.machine.take_drive_audio(0)),
        }
        self.frames += u64::from(FAST_FRAMES);
        let (mode, warp) = self.machine.display();
        self.gfx.show(picture, mode, warp);
        self.input.set_placed(self.gfx.placed());
        if let Some(wait) = (FRAME * FAST_FRAMES / FAST_MOST).checked_sub(start.elapsed()) {
            std::thread::sleep(wait);
        }
        self.fast_measure.1 += FAST_FRAMES;
        let (since, frames) = self.fast_measure;
        if since.elapsed() >= Duration::from_secs(1) {
            let speed = (FRAME * frames).as_secs_f64() / since.elapsed().as_secs_f64();
            if let Ok(mut diagnostics) = self.input.diagnostics.lock() {
                *diagnostics = format!("Fast forward: {speed:.1}");
            }
            self.fast_measure = (Instant::now(), 0);
        }
    }

    /// The picture shown, as a PNG. The machine keeps none: a frame more is run for it (two when
    /// the first ends without a picture), its sound dropped.
    fn picture(&mut self) -> Option<Vec<u8>> {
        let picture = (0..3).find_map(|_| self.machine.run_frame(&self.input))?;
        self.machine.take_audio();
        let mut png = Vec::new();
        image::DynamicImage::ImageRgb8(picture)
            .write_to(&mut png, image::ImageOutputFormat::Png)
            .map_err(|e| log::warn!("no picture: {e}"))
            .ok()?;
        Some(png)
    }

    /// `false` to quit.
    fn handle(&mut self, command: Command) -> bool {
        match command {
            Command::Surface(window, done) => {
                self.gfx.detach();
                self.window = None;
                if let Some(window) = window {
                    self.size = (window.width().max(1) as u32, window.height().max(1) as u32);
                    // the window outlives the drawing: both kept here, the drawing detached first
                    match unsafe { self.gfx.attach(window.ptr().cast(), self.size) } {
                        Ok(()) => {
                            self.input.crt.store(self.gfx.has_crt(), std::sync::atomic::Ordering::Relaxed);
                            self.window = Some(window);
                        }
                        Err(e) => log::error!("cannot draw: {e}"),
                    }
                }
                self.next_frame = Instant::now();
                self.governor.reset();
                self.update_audio();
                self.reset_performance();
                self.redraw();
                let _ = done.send(());
            }
            Command::Resize(width, height) => {
                self.size = (width, height);
                self.gfx.resize(self.size);
                self.reset_performance();
                self.redraw();
            }
            Command::Pause(paused) => {
                self.paused = paused;
                self.governor.reset();
                self.next_frame = Instant::now();
                self.update_audio();
                self.reset_performance();
            }
            Command::Load(name, bytes, reply) => {
                let result = self.machine.load(&name, bytes);
                if let Err(e) = &result {
                    log::warn!("{e}");
                }
                self.reset_performance();
                let _ = reply.send(result);
            }
            Command::Insert(name, bytes, reply) => {
                let result = self.machine.insert(&name, bytes);
                if let Err(e) = &result {
                    log::warn!("{e}");
                }
                let _ = reply.send(result);
            }
            Command::ChangeDisc(index, reply) => {
                let _ = reply.send(self.machine.change_disc(index));
            }
            Command::TurnDisc(reply) => {
                let _ = reply.send(self.machine.turn_disc_over());
            }
            Command::Machine(reply) => {
                let (model, console) = self.machine.running();
                let _ = reply.send(serde_json::json!({ "model": model.name(), "console": console }).to_string());
            }
            Command::Discs(reply) => {
                let _ = reply.send(serde_json::to_string(&self.machine.discs()).unwrap_or_default());
            }
            Command::Reset => {
                if let Err(e) = self.machine.reset() {
                    log::error!("reset: {e}");
                }
                self.reset_performance();
            }
            Command::Fast(fast) => {
                self.fast = fast;
                self.fast_measure = (Instant::now(), 0);
                self.back_to_normal();
            }
            Command::Hurry(hurry) => self.hurry = hurry,
            Command::Past(reply) => {
                let _ = reply.send(self.machine.past());
            }
            Command::GoBack(seconds, reply) => {
                let result = self.machine.go_back(seconds).map(|picture| {
                    let (mode, warp) = self.machine.display();
                    self.gfx.show(picture, mode, warp);
                });
                if let Err(e) = &result {
                    log::warn!("not back: {e}");
                }
                self.next_frame = Instant::now();
                let _ = reply.send(result);
            }
            Command::Film(film) => self.film = film,
            Command::Picture(reply) => {
                let _ = reply.send(self.picture());
            }
            Command::Configure(config, reply) => {
                let result = self.machine.configure(config);
                if result.is_ok() {
                    self.update_audio();
                    self.next_frame = Instant::now();
                    self.governor.reset();
                    self.reset_performance();
                    self.redraw();
                }
                let _ = reply.send(result);
            }
            Command::KeepCrt => {
                self.governor.crt_droppable = false;
                // (the monitor there was: a green one is not the colour one)
                if let Some(display) = self.dropped.take() {
                    self.machine.config.display = display;
                }
                self.governor.reset();
                self.reset_performance();
            }
            Command::Save(reply) => {
                let result = self.machine.save_state(&self.state);
                if let Err(e) = &result {
                    log::warn!("the machine could not be saved: {e}");
                }
                let _ = reply.send(result);
            }
            Command::SaveTo(dir, reply) => {
                // (first: a picture is frames run, and the machine saved is the one shown)
                let picture = self.picture();
                let result = self.machine.save_state(&dir).and_then(|()| {
                    let path = dir.join(PICTURE_FILE);
                    match picture {
                        Some(png) => std::fs::write(&path, png).map_err(|e| format!("{}: {e}", path.display())),
                        None => Ok(drop(std::fs::remove_file(path))),
                    }
                });
                if let Err(e) = &result {
                    log::warn!("the machine could not be saved: {e}");
                }
                let _ = reply.send(result);
            }
            Command::LoadFrom(dir, restart, reply) => {
                let result = self.machine.load_state(&dir, restart);
                if let Err(e) = &result {
                    log::warn!("{}: {e}", dir.display());
                }
                self.another_machine();
                let config = serde_json::to_string(&self.machine.config).unwrap_or_default();
                let _ = reply.send(result.map(|()| config));
            }
            Command::Afresh(config, reply) => {
                let result = self.machine.start_afresh(config);
                self.another_machine();
                let _ = reply.send(result);
            }
            Command::TypeText(text) => self.machine.type_text(&text),
            Command::Quit => return false,
        }
        true
    }

    /// One frame run, drawn, its sound queued; then the wait the sound (or the clock) asks.
    fn frame(&mut self) {
        let start = Instant::now();
        // a phone too slow draws one frame in two. One rule for every display: the former CRT skip
        // (odd frames) and the governor's (even frames) together hid every frame, the picture frozen.
        let skip = self.governor.skipping() && self.frames % 2 == 1;
        let attempted_draw = !skip;
        let clock = self.machine.motherboard.t_state_counter().value();
        let picture = if attempted_draw {
            self.machine.run_frame(&self.input)
        } else {
            self.machine.run_frame_hidden(&self.input);
            None
        };
        let emulation = start.elapsed();
        if self.audio.as_ref().is_some_and(AudioOut::is_lost) {
            // (the device there is now, or none: the CPC keeps its speed)
            self.audio = None;
            self.next_frame = Instant::now();
            self.update_audio();
        }
        let samples = self.machine.take_audio();
        if let Some(audio) = &self.audio {
            audio.push(&samples, Pacing::DESKTOP.max);
        }
        if let Some(film) = &mut self.film {
            let run = self.machine.motherboard.t_state_counter().value().saturating_sub(clock);
            let rate = self.audio.as_ref().map_or(0, |audio| audio.config().sample_rate);
            if !film.push(run as u64, picture.as_ref(), &samples, rate) {
                self.film = None;
            }
        }
        let (mode, warp) = self.machine.display();
        self.frames += 1;
        let draw_start = Instant::now();
        if attempted_draw {
            self.gfx.show(picture, mode, warp);
            // where a finger lands on the picture (Input::touch)
            self.input.set_placed(self.gfx.placed());
        }
        let drawing = if attempted_draw { draw_start.elapsed() } else { Duration::ZERO };
        // The CRT's capability, read from the flag set at attach time: not a lock on the GPU, which
        // the render thread may hold during its draw.
        let crt = !mode.is_raw() && self.input.crt.load(std::sync::atomic::Ordering::Relaxed);
        #[cfg(target_os = "android")]
        if let Some(hint) = &self.hint {
            hint.report(start.elapsed());
        }
        // (the detail of the picture: what a machine at the auto precision gives up first)
        let motherboard = &mut self.machine.motherboard;
        let detail = motherboard.precision() == bemu::motherboard::Precision::Auto
            && motherboard.ticks_forced_by().is_none();
        let decision = self.governor.frame(start.elapsed(), crt, detail);
        motherboard.set_fallback(if self.governor.detail_dropped() {
            bemu::motherboard::Fallback::TooSlow
        } else {
            bemu::motherboard::Fallback::None
        });
        let changed = match decision {
            Decision::Keep => false,
            Decision::Detail(kept) => {
                log::warn!("{:?} a frame: the detail of the picture kept: {kept}", self.governor.decided_at());
                true
            }
            Decision::DropCrt => {
                log::warn!("{:?} a frame with the CRT: the picture raw", self.governor.decided_at());
                self.dropped = Some(std::mem::replace(&mut self.machine.config.display, "raw".to_owned()));
                self.input.crt_dropped.store(true, std::sync::atomic::Ordering::Relaxed);
                true
            }
            Decision::SkipFrames(skip) => {
                log::warn!("one frame drawn in two: {skip}");
                true
            }
        };
        let pacing_start = Instant::now();
        match &self.audio {
            // the device's clock: wait while enough sound is ahead
            Some(audio) => {
                let start = Instant::now();
                while Pacing::DESKTOP.should_wait(audio.buffered()) && start.elapsed() < FRAME * 3 {
                    std::thread::sleep(Duration::from_millis(2));
                }
            }
            // the CPC's 50 Hz
            None => {
                self.next_frame += FRAME;
                let now = Instant::now();
                if self.next_frame > now {
                    std::thread::sleep(self.next_frame - now);
                } else if now - self.next_frame > FRAME * 5 {
                    // too far behind (a slow phone): no catching up
                    self.next_frame = now;
                }
            }
        }
        let pacing = pacing_start.elapsed();
        if changed {
            self.reset_performance();
            return;
        }
        let end = Instant::now();
        let elapsed = end.duration_since(self.last_frame_end.unwrap_or(start));
        self.last_frame_end = Some(end);
        if let Some(performance) = self.performance.record(elapsed, emulation, drawing, pacing, attempted_draw) {
            let sound = match &self.audio {
                Some(audio) => format!("on (buffer {:.1} ms)", audio.buffered().as_secs_f64() * 1000.0),
                None if self.machine.config.audio => "requested, unavailable".to_owned(),
                None => "off".to_owned(),
            };
            let past = self.machine.past_cost().map_or_else(String::new, |(time, memory)| {
                format!("\nRewind: {time:.2} ms/frame, {memory:.1} MB")
            });
            let performance = performance + &past;
            let report = format!(
                "{}\nDisplay requested: {} | frame skipping: {}\nSound: {}\n{}\nDraw submission is CPU time, not GPU execution time.",
                self.gfx.diagnostics(), self.machine.config.display, self.governor.skipping(), sound, performance
            );
            self.reports += 1;
            if self.reports % 5 == 1 {
                log::info!("perf: display={} skipping={} | {}", self.machine.config.display, self.governor.skipping(), performance.replace('\n', " | "));
            }
            match self.input.diagnostics.lock() {
                Ok(mut diagnostics) => *diagnostics = report,
                Err(error) => log::error!("cannot update diagnostics: {error}"),
            }
        }
    }
}
