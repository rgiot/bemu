//! The live window (the default, `--console` turns it off), its menus and command palette (with the `gui` feature, on the
//! winit frontend), driven by the commands of `bemu::commands`.
//!
//! [`Core`] is what the commands act on (their receiver): the machine, the debugger (always
//! there, its HTTP server started by `--debug-server` or Debug > Debug server), the settings
//! the window applies between two frames, and the requests only the window can do (a
//! recording, a screenshot, a window of the interface). The menus, the palette and the
//! function keys all queue commands on the [`CommandBus`], run before the next frame.

use bemu::id;
use std::collections::HashSet;
use std::path::PathBuf;

use bemu::commands::{
    self, CommandBus, CommandError, CommandTarget, HostRequest, HostSettings, Recording,
    Speed,
};
use bemu::csl_runner::{CslReport, CslRunner};
use bemu::debug_server::{Beam, CommandArg, DebugServer, RecordKind};
use bemu::display::DisplayMode;
use bemu::frame::ScriptStep;
use bemu::input::{HostInput, HostKey, HostKeyboard, KeyboardMapping};
use bemu::monitor::AnyMonitor;
use bemu::motherboard::{Motherboard, MotherboardBuilder};
use bemu::keys_shown::KeysShown;
#[cfg(feature = "drive-sounds")]
use bemu::drive_sound::{DriveSound, Recording as DriveRecording};
use bemu::overlay::Overlay;

use crate::cli::{Args, FrontendKind};
#[cfg(feature = "gpu-window")]
use crate::frontend;
use crate::frontend::{Frontend, MinifbFrontend};
use crate::{
    exact_monitor, export_samples, finish_printer_export, finish_wav, finish_ym, open_audio,
    play_frame_audio, recording_wav, recording_ym, start_wav, start_ym, stop_requested,
    type_due_keys, viewing_monitor, AudioOut, FrameClock, Reloader, Typist, FRAME_SHOWN_EVERY,
    FRAME_T_STATES, RECORD_AUDIO,
};

/// Frame skip: the most frames in a row made without a picture (a picture at least every third).
const MAX_HIDDEN_FRAMES: usize = 2;

/// How many frames run for one picture shown at `speed`: one up to real time, the factor rounded
/// up beyond (2 at 200 %, 4 at 400 %); full speed has its own way (a picture every 20 ms).
fn frames_per_picture(speed: Speed) -> usize {
    match speed {
        Speed::Factor(factor) if factor > 1.0 => factor.ceil() as usize,
        _ => 1,
    }
}

/// The window's monitor: exact for the debug server, else for a picture to look at with
/// `settings`' knobs.
fn window_monitor(exact: bool, settings: &HostSettings) -> Box<dyn AnyMonitor> {
    if exact {
        exact_monitor()
    } else {
        let mut monitor =
            viewing_monitor(settings.display, settings.black_level, (settings.hhold, settings.vhold));
        monitor.set_brightness(settings.brightness);
        monitor
    }
}

/// The frame whose emulation started at `emulation_starts`, `last_turn` after the one before.
fn frame_time(
    emulation_starts: std::time::Instant,
    last_turn: std::time::Duration,
    seen: bool,
) -> bemu::commands::FrameTime {
    bemu::commands::FrameTime {
        emulation_ms: emulation_starts.elapsed().as_secs_f32() * 1e3,
        turn_ms: last_turn.as_secs_f32() * 1e3,
        seen,
    }
}

/// `BEMU_PACE_DEBUG`: the time between the frames handed to the window, said every 50 of them.
#[derive(Default)]
struct PaceTrace {
    last: Option<std::time::Instant>,
    steps: Vec<f64>,
}

impl PaceTrace {
    /// A frame is about to be shown, with `queued` sound ahead of the device.
    fn frame(&mut self, queued: Option<std::time::Duration>, by_refresh: bool) {
        let now = std::time::Instant::now();
        if let Some(last) = self.last.replace(now) {
            self.steps.push((now - last).as_secs_f64() * 1e3);
        }
        if self.steps.len() < 50 {
            return;
        }
        let mean = self.steps.iter().sum::<f64>() / self.steps.len() as f64;
        let least = self.steps.iter().copied().fold(f64::MAX, f64::min);
        let most = self.steps.iter().copied().fold(0.0, f64::max);
        let uneven = self.steps.iter().filter(|step| (**step - mean).abs() > 0.25).count();
        let queued = queued.map_or(String::new(), |queued| {
            format!(", {:.0} ms of sound queued", queued.as_secs_f64() * 1e3)
        });
        eprintln!(
            "pace: a frame every {mean:.3} ms ({least:.2} to {most:.2}, {uneven} of 50 off by more than 0.25){queued}, timed by the {}",
            if by_refresh { "screen's refresh" } else { "clock" }
        );
        self.steps.clear();
    }
}

/// Whether the next frame is made without a picture: `wanted` (frame skip is on, nothing needs the
/// picture, the machine is behind) and fewer than [`MAX_HIDDEN_FRAMES`] came just before.
fn skip_picture(wanted: bool, hidden_run: usize) -> bool {
    wanted && hidden_run < MAX_HIDDEN_FRAMES
}

/// What the commands act on.
struct Core<'m> {
    motherboard: &'m mut Motherboard,
    debugger: DebugServer,
    settings: HostSettings,
    requests: Vec<HostRequest>,
    recording: HashSet<Recording>,
    /// The window has the interface (menus, windows, clipboard).
    gui: bool,
    /// The machine of the command line, which a CSL script's `reset` rebuilds.
    builder: MotherboardBuilder,
    /// The CSL script playing (File > CSL > Play), on a machine of its own: the window's
    /// machine when it ends.
    csl: Option<CslRunner>,
    /// What the script playing, or the last one, played.
    csl_log: Option<bemu::csl_runner::CslLog>,
}

impl CommandTarget for Core<'_> {
    /// The script's machine while one plays.
    fn motherboard(&self) -> &Motherboard {
        match &self.csl {
            Some(runner) => runner.motherboard(),
            None => self.motherboard,
        }
    }
    fn motherboard_mut(&mut self) -> &mut Motherboard {
        match &mut self.csl {
            Some(runner) => runner.motherboard_mut(),
            None => self.motherboard,
        }
    }
    fn debugger(&self) -> Option<&DebugServer> {
        Some(&self.debugger)
    }
    fn debugger_mut(&mut self) -> Option<&mut DebugServer> {
        Some(&mut self.debugger)
    }
    fn debugger_and_motherboard(&mut self) -> Option<(&mut DebugServer, &mut Motherboard)> {
        let motherboard = match &mut self.csl {
            Some(runner) => runner.motherboard_mut(),
            None => &mut *self.motherboard,
        };
        Some((&mut self.debugger, motherboard))
    }
    fn autorun(&mut self, text: &str) {
        // a script plays on a machine of its own, with its own timing
        if self.csl.is_none() {
            self.debugger.autorun(self.motherboard, text);
        }
    }
    fn when_ready(
        &mut self,
        text: &str,
        inject: Option<bemu::motherboard::PcTrigger>,
    ) -> Result<(), CommandError> {
        match self.csl {
            // a script's machine is its own: the default (at its next wait for a key)
            Some(_) => {
                if let Some(inject) = inject {
                    let mb = self.motherboard_mut();
                    match bemu::typist::km_wait_char(mb) {
                        Some(address) => mb.on_pc(address, inject),
                        None => inject(mb),
                    }
                }
                if text.is_empty() { Ok(()) } else { self.type_text(text) }
            }
            None => {
                self.debugger.when_ready(self.motherboard, text, inject);
                Ok(())
            }
        }
    }
    fn settings(&self) -> Option<&HostSettings> {
        Some(&self.settings)
    }
    fn settings_mut(&mut self) -> Option<&mut HostSettings> {
        Some(&mut self.settings)
    }
    fn request(&mut self, request: HostRequest) -> Result<(), CommandError> {
        if !self.can(&request) {
            return Err(CommandError::Unsupported);
        }
        self.requests.push(request);
        Ok(())
    }
    fn can(&self, request: &HostRequest) -> bool {
        match request {
            HostRequest::Quit
            | HostRequest::Screenshot(_)
            | HostRequest::StopRecording(_)
            | HostRequest::DebugServer(_)
            | HostRequest::SaveFile { .. }
            | HostRequest::SavePrintout => true,
            HostRequest::StartRecording(..) => true,
            HostRequest::Open(_)
            | HostRequest::OpenAnother(_)
            | HostRequest::Arrange(_)
            | HostRequest::OpenAt(..)
            | HostRequest::ShowText { .. }
            | HostRequest::Compare { .. }
            | HostRequest::EditDisc { .. }
            | HostRequest::ImportToDisc(_)
            | HostRequest::OpenSource { .. }
            | HostRequest::ShowDefinition { .. }
            | HostRequest::LanguageServer(_)
            | HostRequest::Build { .. }
            | HostRequest::SaveFrom { .. }
            | HostRequest::OpenUrl(_)
            | HostRequest::CopyScreenshot
            | HostRequest::PasteClipboard => self.gui,
            HostRequest::LinkHost { .. } | HostRequest::LinkJoin(_) => {
                cfg!(feature = "ext-link-net") && self.csl.is_none() && self.settings.link_session.is_none()
            }
            HostRequest::LinkLeave => self.settings.link_session.is_some(),
            // (a script has a machine of its own: the others would wait for this one)
            HostRequest::RunCsl { .. } => self.csl.is_none() && self.settings.link_session.is_none(),
            HostRequest::StopCsl => self.csl.is_some(),
        }
    }
    fn csl_running(&self) -> bool {
        self.csl.is_some()
    }
    /// (The discs of a script are its own.)
    fn asks_before_losing(&self) -> bool {
        self.gui && self.csl.is_none()
    }
    fn csl_log(&self) -> Option<bemu::csl_runner::CslLog> {
        self.csl_log.clone()
    }
    fn is_recording(&self, recording: Recording) -> bool {
        self.recording.contains(&recording)
    }
}

/// Screenshot > series: a PNG every `every` frames in `folder`.
pub(crate) struct Series {
    pub(crate) folder: PathBuf,
    every: u64,
    seen: u64,
    pub(crate) shot: usize,
}

impl Series {
    /// A frame has gone: the file its picture goes to, when it is one to keep.
    pub(crate) fn due(&mut self) -> Option<PathBuf> {
        let due = self.seen.is_multiple_of(self.every).then(|| {
            self.shot += 1;
            self.folder.join(format!("bemu_{:04}.png", self.shot - 1))
        });
        self.seen += 1;
        due
    }

    /// "FOLDER [every N|Nf]": N seconds apart, or N frames.
    pub(crate) fn parse(text: &str) -> Self {
        // (a folder may have spaces)
        let every = |n: &str| match n.strip_suffix('f') {
            Some(frames) => bemu_base::numbers::parse(frames).map(u64::from),
            None => n.parse::<f64>().ok().map(|seconds| (seconds * 50.0) as u64),
        };
        let text = text.trim();
        let asked = text.rsplit_once("every ").and_then(|(folder, n)| Some((folder.trim(), every(n.trim())?)));
        let (folder, every) = asked.unwrap_or((text, 100));
        let folder = PathBuf::from(if folder.is_empty() { "." } else { folder });
        Self {
            folder,
            every: every.max(1),
            seen: 0,
            shot: 0,
        }
    }
}

/// The window's own state, next to the commands' [`Core`].
struct Window {
    window: Box<dyn Frontend>,
    direct: bool,
    gpu: bool,
    filter: Box<dyn bemu::display::DisplayFilter>,
    buffer: Vec<u32>,
    audio: Option<AudioOut>,
    recorder: Option<(crate::recorder::Recorder, PathBuf)>,
    /// Recordings stopped whose final file is being encoded (in the background).
    encodings: Vec<(crate::recorder::Encoding, PathBuf)>,
    /// The percent of the encoding last shown on the terminal (without the interface).
    encoding_shown: Option<u32>,
    series: Option<Series>,
    host_keyboard: HostKeyboard,
    overlay: Option<Overlay>,
    keys_shown: Option<KeysShown>,
    #[cfg(feature = "drive-sounds")]
    drive_sound: Option<DriveSound>,
    /// Whose sounds they are was said for the video being recorded.
    #[cfg(feature = "drive-sounds")]
    drive_credited: bool,
    #[cfg(feature = "keyboard-sounds")]
    keyboard_sound: Option<bemu::keyboard_sound::KeyboardSound>,
    monitor: Box<dyn AnyMonitor>,
    /// The settings applied, to apply what the commands changed.
    applied: HostSettings,
    /// The last whole frame, for the screenshots.
    last_frame: Option<image::RgbImage>,
    /// The monitor makes the debug server's exact pictures.
    exact_monitor: bool,
    /// The files the reloader watches.
    watched: [Option<String>; 4],
    paced_fps: usize,
    /// `--pacer`: the shared pacer times the frames, the window's backend none of them.
    by_pacer: bool,
    /// When the frames paced by the sound device are shown.
    frame_clock: FrameClock,
    /// `BEMU_PACE_DEBUG`: how evenly the frames are shown, said every second.
    pace_trace: Option<PaceTrace>,
    /// Faster than real time, the frames not shown run without a picture, several to one shown
    /// (see `frames_per_picture`): whether the machine allows it now.
    batched: bool,
    /// The CPCs of other bemus this one is linked to, over the network.
    #[cfg(feature = "ext-link-net")]
    session: Option<bemu::link::net::Session>,
    quit: bool,
    #[cfg(feature = "gui")]
    gui: Option<bemu::ui::Gui>,
}

impl Window {
    /// What is said of a recording: shown as any notice, and told by `GET /api/record`.
    fn record_notify(&mut self, text: String, error: bool) {
        crate::record_note(text.clone());
        self.notify(text, error);
    }

    fn notify(&mut self, text: String, error: bool) {
        #[cfg(feature = "gui")]
        if let Some(gui) = &mut self.gui {
            gui.notify(text.clone(), error);
        }
        let _ = error;
        eprintln!("{text}");
    }

    /// The videos being encoded: how far they are (a bar over the picture, or the terminal),
    /// and the end of those that are over.
    fn poll_encodings(&mut self) {
        let mut i = 0;
        while i < self.encodings.len() {
            match self.encodings[i].0.poll() {
                Some(result) => {
                    let (_, path) = self.encodings.remove(i);
                    if self.encoding_shown.take().is_some() {
                        eprintln!();
                    }
                    match result {
                        Ok(frames) => self.record_notify(
                            format!(
                                "{}: {frames} frames ({:.1}s) written",
                                path.display(),
                                frames as f64 * 312.0 / 15625.0
                            ),
                            false,
                        ),
                        Err(e) => self.record_notify(e, true),
                    }
                }
                None => i += 1,
            }
        }
        let progress = self.encodings.first().map(|(encoding, path)| {
            let name = path.file_name().unwrap_or(path.as_os_str()).to_string_lossy();
            let more = match self.encodings.len() {
                1 => String::new(),
                n => format!(" (+{} more)", n - 1),
            };
            (format!("Encoding {name}{more}"), encoding.fraction())
        });
        #[cfg(feature = "gui")]
        if let Some(gui) = &mut self.gui {
            gui.set_progress(progress);
            return;
        }
        if let Some((text, fraction)) = progress {
            let percent = (fraction * 100.0) as u32;
            if self.encoding_shown != Some(percent) {
                self.encoding_shown = Some(percent);
                eprint!("\r{text}: {percent}%");
            }
        }
    }

    /// The window closing with videos still being encoded: it stays, the machine stopped, with
    /// the encoding's bar, until they are written. The interface goes on answering, but its
    /// commands are not run: bemu is ending.
    fn show_encodings(&mut self, core: &Core, bus: &mut CommandBus) {
        if self.encodings.is_empty() || !self.window.shows_after_close() {
            return;
        }
        self.notify("bemu ends once the video is written".into(), false);
        while !self.encodings.is_empty() {
            self.poll_encodings();
            self.window.poll_input();
            self.interface(core, bus);
            self.show_paused(&core.settings);
            std::thread::sleep(std::time::Duration::from_millis(15));
        }
    }

    /// Waits for the videos being encoded (the window is closing), on the terminal.
    fn wait_encodings(&mut self) {
        if self.encoding_shown.take().is_some() {
            eprintln!();
        }
        for (encoding, path) in std::mem::take(&mut self.encodings) {
            match crate::recorder::wait_on_terminal(encoding, &path) {
                Ok(frames) => eprintln!("{}: {frames} frames written", path.display()),
                Err(e) => eprintln!("{e}"),
            }
        }
    }

    /// The shortcuts pressed since the last frame: their commands.
    fn shortcuts(&mut self, core: &Core, bus: &mut CommandBus) {
        for press in self.window.take_presses() {
            #[cfg(feature = "gui")]
            if let Some(gui) = &mut self.gui {
                gui.press(press, core, bus);
                continue;
            }
            bus.press(press, core);
        }
        #[cfg(feature = "gui")]
        let asked = self.gui.as_ref().is_some_and(|gui| gui.asks_chord());
        #[cfg(not(feature = "gui"))]
        let asked = false;
        self.window.set_shortcuts(&core.settings.shortcuts, asked);
    }

    /// Do what only the window can do. (The interface asks about a disc of its own before the end.)
    fn request(&mut self, request: HostRequest, core: &mut Core, bus: &mut CommandBus) {
        #[cfg(feature = "gui")]
        if let Some(gui) = &mut self.gui {
            if gui.handle(&request) {
                return;
            }
        }
        match request {
            HostRequest::Quit => self.quit = true,
            HostRequest::Screenshot(path) => {
                let Some(frame) = &self.last_frame else {
                    return self.notify("no picture yet".into(), true);
                };
                let path = path.unwrap_or_else(|| PathBuf::from("bemu.png"));
                match self.screenshot(&core.settings, frame).save(&path) {
                    Ok(()) => self.notify(format!("{}: screenshot saved", path.display()), false),
                    Err(e) => self.notify(format!("{}: {e}", path.display()), true),
                }
            }
            #[cfg(feature = "gui")]
            HostRequest::CopyScreenshot => {
                if let (Some(gui), Some(frame)) = (&self.gui, &self.last_frame) {
                    let picture = self.screenshot(&core.settings, frame);
                    let size = [picture.width() as usize, picture.height() as usize];
                    gui.context()
                        .copy_image(egui::ColorImage::from_rgb(size, picture.as_raw()));
                    self.notify("screenshot copied".into(), false);
                }
            }
            #[cfg(feature = "gui")]
            HostRequest::OpenUrl(url) => {
                if let Some(gui) = &self.gui {
                    gui.context().open_url(egui::OpenUrl::new_tab(url));
                }
            }
            HostRequest::PasteClipboard => match self.window.clipboard_text() {
                Some(text) => {
                    if let Ok(command) =
                        commands::Command::with_arg(id!("autotype-text"), commands::Arg::Text(text))
                    {
                        bus.push(command);
                    }
                }
                None => self.notify("nothing to paste".into(), true),
            },
            HostRequest::StartRecording(recording, path) => {
                self.start_recording(recording, path, core)
            }
            HostRequest::StopRecording(recording) => self.stop_recording(recording, core),
            HostRequest::DebugServer(on) => {
                if on {
                    let port = core.settings.debug_port;
                    match core.debugger.listen(port) {
                        Ok(()) => self.notify(
                            format!(
                                "debug server: http://{}/api/doc",
                                std::net::SocketAddr::new(core.debugger.access().bind, port)
                            ),
                            false,
                        ),
                        Err(e) => self.notify(e, true),
                    }
                } else {
                    core.debugger.stop_listening();
                    self.notify("debug server stopped".into(), false);
                }
            }
            HostRequest::SaveFile { name, data } => match bemu_base::file::write_whole(&name, data) {
                Ok(()) => self.notify(format!("{name} written"), false),
                Err(e) => self.notify(format!("{name}: {e}"), true),
            },
            HostRequest::SavePrintout => {
                let prefix = core
                    .settings
                    .devices
                    .dmp2000_prefix
                    .clone()
                    .unwrap_or_else(|| "printout".into());
                finish_printer_export(core.motherboard, &prefix);
            }
            HostRequest::RunCsl { text, folder } => self.run_csl(&text, folder, core),
            HostRequest::StopCsl => {
                if let Some(runner) = core.csl.take() {
                    self.adopt(runner, core);
                    self.notify("CSL script stopped".into(), false);
                }
            }
            #[cfg(feature = "ext-link-net")]
            HostRequest::LinkHost { port, internet } => {
                use bemu::link::net::Session;
                let wait = if internet { Session::host_on_the_internet } else { Session::host };
                self.link(wait(core.motherboard, port), core);
            }
            #[cfg(feature = "ext-link-net")]
            HostRequest::LinkJoin(address) => {
                let session = bemu::link::net::Session::join(core.motherboard, &address);
                self.link(session, core);
            }
            #[cfg(feature = "ext-link-net")]
            HostRequest::LinkLeave => {
                if let Some(session) = self.session.take() {
                    session.leave(core.motherboard);
                    core.settings.link_session = None;
                    self.notify("this CPC left the other bemus".into(), false);
                }
            }
            other => self.notify(format!("{other:?}: not available here"), true),
        }
    }

    /// Play a CSL script on a machine of its own: the command line's (the script's
    /// `crtc_select`... applied at its `reset`), its screenshots in the script's folder.
    fn run_csl(&mut self, text: &str, folder: Option<PathBuf>, core: &mut Core) {
        let folder = folder.unwrap_or_else(|| PathBuf::from("."));
        let mut runner = CslRunner::new(&folder);
        runner.set_machine(core.builder);
        bemu::frame::start_script(&mut runner, core.motherboard);
        runner
            .motherboard_mut()
            .watch_io_writes(self.overlay.is_some());
        match runner.start_text(text, &folder) {
            Ok(()) => {
                core.csl_log = Some(runner.log());
                core.csl = Some(runner);
                self.notify("CSL script playing".into(), false);
            }
            Err(e) => {
                // the sound goes back
                core.motherboard
                    .psg_mut()
                    .take_audio_output_from(runner.motherboard_mut().psg_mut());
                self.notify(format!("CSL: {e}"), true);
            }
        }
    }

    /// The machine of a script that ends goes on as the window's.
    fn adopt(&mut self, mut runner: CslRunner, core: &mut Core) {
        // (the machine it takes the place of may have stopped with its drive's motor on)
        core.motherboard.save_modified_discs();
        *core.motherboard = bemu::frame::end_script(&mut runner);
        self.monitor = window_monitor(self.exact_monitor, &core.settings);
    }

    /// The script to its next frame (a frame's time at most): the frame, if one completed.
    fn csl_frame(&mut self, core: &mut Core) -> Option<image::RgbImage> {
        let runner = core.csl.as_mut()?;
        let step = bemu::frame::play_frame(runner);
        for note in runner.take_new_notes() {
            self.notify(format!("CSL: {note}"), true);
        }
        match step {
            ScriptStep::Frame => runner.last_frame().cloned(),
            ScriptStep::Running => None,
            ScriptStep::Done(result) => {
                self.csl_done(result, core);
                None
            }
        }
    }

    fn csl_done(&mut self, result: Result<CslReport, String>, core: &mut Core) {
        if let Some(runner) = core.csl.take() {
            self.adopt(runner, core);
        }
        match result {
            Ok(report) => {
                for note in &report.ignored {
                    eprintln!("CSL: {note}");
                }
                self.notify(
                    format!(
                        "CSL script over: {} screenshot(s), {} note(s)",
                        report.screenshots.len(),
                        report.ignored.len()
                    ),
                    false,
                );
            }
            Err(e) => self.notify(format!("CSL: {e}"), true),
        }
    }

    fn start_recording(&mut self, recording: Recording, path: Option<PathBuf>, core: &mut Core) {
        let path = path.unwrap_or_else(|| PathBuf::from("bemu"));
        let text = path.display().to_string();
        match recording {
            Recording::Wav => start_wav(&text, core.motherboard),
            Recording::Ym => start_ym(&text, core.motherboard),
            Recording::Video => {
                let config = core.motherboard.psg().audio_config().unwrap_or_else(|| {
                    core.motherboard.set_audio_output(Some(RECORD_AUDIO()));
                    RECORD_AUDIO()
                });
                // a recording has one size: the filter of the display now, on the CPU
                self.filter = core
                    .settings
                    .display
                    .filter_on(core.settings.crt_gpu, core.settings.curvature, core.settings.afterglow);
                let (width, height) = self.filter.output_size();
                self.buffer = vec![0; width * height];
                match crate::recorder::Recorder::start(
                    &path,
                    width,
                    height,
                    Some(config),
                    core.motherboard.asic().is_some(),
                    core.settings.record_live,
                ) {
                    Ok(recorder) => self.recorder = Some((recorder, path)),
                    Err(e) => return self.record_notify(e, true),
                }
            }
            Recording::ScreenshotSeries => {
                let series = Series::parse(&text);
                if let Err(e) = std::fs::create_dir_all(&series.folder) {
                    return self.record_notify(format!("{}: {e}", series.folder.display()), true);
                }
                self.series = Some(series);
            }
        }
        core.recording.insert(recording);
        self.record_notify(format!("recording {text}"), false);
    }

    fn stop_recording(&mut self, recording: Recording, core: &mut Core) {
        match recording {
            Recording::Wav => finish_wav(core.motherboard),
            Recording::Ym => finish_ym(core.motherboard),
            Recording::Video => {
                if let Some((recorder, path)) = self.recorder.take() {
                    // the final file is encoded in the background: see `poll_encodings`
                    self.record_notify(format!("{}: encoding the video", path.display()), false);
                    self.encodings.push((recorder.finish(), path));
                }
                // back to the display's own filter (the GPU one when chosen)
                let settings = core.settings.clone();
                self.refilter(&settings);
            }
            Recording::ScreenshotSeries => {
                if let Some(series) = self.series.take() {
                    self.record_notify(
                        format!(
                            "{} screenshot(s) in {}",
                            series.shot,
                            series.folder.display()
                        ),
                        false,
                    );
                }
            }
        }
        core.recording.remove(&recording);
    }

    /// Apply the settings the commands changed.
    fn apply(&mut self, core: &mut Core, reloader: &mut Option<Reloader>, args: &Args) {
        let wanted = core.settings.clone();
        let applied = self.applied.clone();
        let display_changed = wanted.display != applied.display
            || wanted.curvature != applied.curvature
            || wanted.crt_gpu != applied.crt_gpu;
        if display_changed {
            if self.recorder.is_none() {
                self.refilter(&wanted);
            } else {
                // a video has one size: the display stays as it is until the recording ends
                core.settings.display = applied.display;
                core.settings.curvature = applied.curvature;
                core.settings.crt_gpu = applied.crt_gpu;
                self.notify("not while recording a video".into(), true);
            }
        }
        if wanted.afterglow != applied.afterglow {
            // the size of the picture does not change: the filter (a video's too) keeps going
            self.filter.set_afterglow(wanted.afterglow);
            self.window.set_afterglow(wanted.afterglow);
        }
        if wanted.speed != applied.speed || wanted.muted != applied.muted {
            self.window.set_target_fps(self.target_fps(&wanted));
            self.window
                .set_speed_factor(wanted.speed != Speed::Factor(1.0));
        }
        let overlay = |settings: &HostSettings| (settings.overlay, settings.overlay_interrupts);
        if overlay(&wanted) != overlay(&applied) {
            self.overlay = Overlay::showing(wanted.overlay, wanted.overlay_interrupts);
            core.motherboard.watch_io_writes(self.overlay.is_some());
        }
        if wanted.keys_shown != applied.keys_shown {
            self.keys_shown = wanted.keys_shown.then(KeysShown::default);
            self.window.set_keys_shown(None);
        }
        #[cfg(feature = "keyboard-sounds")]
        if wanted.keyboard_sounds != self.keyboard_sound.is_some() {
            self.keyboard_sound = wanted.keyboard_sounds.then(Default::default);
        }
        #[cfg(feature = "drive-sounds")]
        if wanted.drive_sounds != self.drive_sound.is_some() {
            match wanted.drive_sounds.then(DriveRecording::kept).transpose() {
                Ok(recording) => self.drive_sound = recording.map(DriveSound::new),
                Err(e) => {
                    core.settings.drive_sounds = false;
                    self.notify(e, true);
                }
            }
            core.motherboard.fdc_mut().watch_head_moves(self.drive_sound.is_some());
        }
        self.host_keyboard.set_chosen(&wanted.chosen_keys);
        if wanted.keyboard != applied.keyboard {
            self.host_keyboard.set_mapping(wanted.keyboard);
            if wanted.keyboard == KeyboardMapping::Positional && !self.window.knows_key_places() {
                self.notify(
                    "keyboard: this window names the keys after the host's layout: positional on a QWERTY host only".into(),
                    false,
                );
            }
        }
        if wanted.host_layout != applied.host_layout {
            self.window.set_host_layout(wanted.host_layout);
        }
        // the debug server's pictures are exact (no lifted black, whole frames)
        let exact = core.debugger.listening_port().is_some();
        if wanted.black_level != applied.black_level
            || wanted.display.monitor_name() != applied.display.monitor_name()
            || wanted.brightness != applied.brightness
            || (wanted.hhold, wanted.vhold) != (applied.hhold, applied.vhold)
            || exact != self.exact_monitor
        {
            self.exact_monitor = exact;
            self.monitor = window_monitor(exact, &wanted);
        }
        if wanted.fullscreen != applied.fullscreen {
            self.window.set_fullscreen(wanted.fullscreen);
        }
        if (wanted.free_zoom, wanted.native_zoom) != (applied.free_zoom, applied.native_zoom) {
            self.window
                .set_picture_size(bemu::display::PictureSize::of(wanted.free_zoom, wanted.native_zoom));
        }
        // the files of the media in use, inserted from the command line or the menus
        let media = &wanted.media;
        let watched = [
            media.snapshot.as_ref().map(|p| p.display().to_string()),
            media.discs[0].clone(),
            media.discs[1].clone(),
            media.tape.clone(),
        ];
        if !wanted.watch_files {
            *reloader = None;
        } else if reloader.is_none() || watched != self.watched {
            *reloader = Some(Reloader::watching(
                watched.clone(),
                args.text.clone(),
                args.type_at,
            ));
        }
        self.watched = watched;
        self.applied = core.settings.clone();
        // the window's own control switches fullscreen too
        let fullscreen = self.window.fullscreen();
        core.settings.fullscreen = fullscreen;
        self.applied.fullscreen = fullscreen;
    }

    /// The display filter of `settings` (on the CPU for a frontend that does not draw the
    /// CRT itself).
    fn refilter(&mut self, settings: &HostSettings) {
        self.gpu = settings.crt_gpu && !self.direct;
        self.filter = settings.display.filter_on(self.gpu, settings.curvature, settings.afterglow);
        let (width, height) = self.filter.output_size();
        self.buffer = vec![0; width * height];
        self.window.set_curvature(settings.curvature);
        self.window.set_afterglow(settings.afterglow);
        self.window.set_hardware(settings.crt_gpu);
    }

    /// The frames a second the window paces (0: the sound device's clock does it, or full
    /// speed).
    fn target_fps(&self, settings: &HostSettings) -> usize {
        match settings.speed {
            _ if self.by_pacer => 0,
            Speed::Max => 0,
            Speed::Factor(factor) if factor == 1.0 && !settings.muted => self.paced_fps,
            // several frames to a picture: the pictures are paced, 50 a second for a whole factor
            Speed::Factor(factor) if self.batched => {
                (50.0 * factor / frames_per_picture(settings.speed) as f32).round().max(1.0) as usize
            }
            Speed::Factor(factor) => (50.0 * factor).round().max(1.0) as usize,
        }
    }

    /// Whether the machine is behind real time: the sound queued ahead of the device is under half
    /// of its target (the sound paces the window), else the last turn of the loop took more than a
    /// frame and a half. (Where the screen's vertical sync times the frames, the sound queued
    /// tells how the two clocks drift, not whether the host keeps up.)
    fn behind(&self, settings: &HostSettings, last_turn: std::time::Duration) -> bool {
        #[cfg(feature = "audio")]
        if !settings.muted && !self.window.paced_by_refresh() {
            if let Some(audio) = &self.audio {
                return bemu::audio_mix::Pacing::DESKTOP.is_behind(audio.buffered());
            }
        }
        let _ = settings;
        last_turn > std::time::Duration::from_millis(30)
    }

    /// The disc drive, over the frame's sound: at the real speed only.
    #[cfg(feature = "drive-sounds")]
    fn hear_drive(&mut self, core: &mut Core, samples: &mut [f32]) {
        if core.settings.speed != Speed::Factor(1.0) {
            return;
        }
        let motherboard = core.motherboard_mut();
        if let (Some(drive), Some(config)) = (&mut self.drive_sound, motherboard.psg().audio_config()) {
            drive.mix(motherboard.fdc_mut(), samples, if config.stereo { 2 } else { 1 }, config.sample_rate);
            let credited = std::mem::replace(&mut self.drive_credited, self.recorder.is_some());
            if self.drive_credited && !credited {
                self.notify(bemu::drive_sound::CREDIT.into(), false);
            }
        }
    }

    #[cfg(not(feature = "drive-sounds"))]
    fn hear_drive(&mut self, _core: &mut Core, _samples: &mut [f32]) {}

    /// The keyboard, over the frame's sound: at the real speed only.
    #[cfg(feature = "keyboard-sounds")]
    fn hear_keyboard(&mut self, core: &Core, samples: &mut [f32]) {
        let motherboard = CommandTarget::motherboard(core);
        if let (Some(keyboard), Some(config), true) =
            (&mut self.keyboard_sound, motherboard.psg().audio_config(), core.settings.speed == Speed::Factor(1.0))
        {
            keyboard.mix(motherboard.keyboard(), samples, if config.stereo { 2 } else { 1 }, config.sample_rate);
        }
    }

    #[cfg(not(feature = "keyboard-sounds"))]
    fn hear_keyboard(&mut self, _core: &Core, _samples: &mut [f32]) {}

    /// Hand the frame's sound to the device: at the real speed only, at the volume chosen.
    fn play(&mut self, settings: &HostSettings, samples: &[f32]) {
        if settings.muted || settings.speed != Speed::Factor(1.0) {
            return;
        }
        let channels = if self.audio_stereo() { 2 } else { 1 };
        let mix = bemu::audio_mix::Mix {
            stereo: settings.stereo,
            volume: settings.volume,
        };
        let (audio, window) = (self.audio.as_ref(), self.window.as_ref());
        if mix.is_neutral(channels) {
            play_frame_audio(audio, samples, window, &mut self.frame_clock);
            return;
        }
        let mut samples = samples.to_vec();
        mix.apply(&mut samples, channels);
        play_frame_audio(audio, &samples, window, &mut self.frame_clock);
    }

    /// The sound of the frame just run: the board's samples, exported where a file takes them,
    /// with the drive's and the keyboard's.
    fn frame_sound(&mut self, core: &mut Core) -> Vec<f32> {
        let mut samples = core.motherboard_mut().take_audio_samples();
        export_samples(core.motherboard_mut(), &samples);
        self.hear_drive(core, &mut samples);
        self.hear_keyboard(core, &mut samples);
        samples
    }

    /// A session with other bemus starts, or why it does not is said.
    #[cfg(feature = "ext-link-net")]
    fn link(&mut self, session: Result<bemu::link::net::Session, String>, core: &mut Core) {
        match session {
            Ok(session) => {
                let status = session.status();
                self.notify(status.clone(), false);
                core.settings.link_session = Some(status);
                self.session = Some(session);
            }
            Err(e) => self.notify(e, true),
        }
    }

    /// Whether other bemus may have a part in each frame: all are seen, none runs ahead.
    fn is_linked(&self) -> bool {
        #[cfg(feature = "ext-link-net")]
        return self.session.is_some();
        #[cfg(not(feature = "ext-link-net"))]
        false
    }

    /// The machine to its next frame together with those of the other bemus (`Some(None)`: they are
    /// waited for). `None`: it runs alone.
    #[cfg(feature = "ext-link-net")]
    fn run_linked(&mut self, core: &mut Core) -> Option<Option<image::RgbImage>> {
        use bemu::link::net::Ran;
        let session = self.session.as_mut()?;
        let mut alone = false;
        let frame = bemu::frame::run_frame_by(
            &mut core.debugger,
            core.motherboard,
            &mut *self.monitor,
            |motherboard, monitor| match session.run_frame(motherboard, monitor) {
                Ran::Frame(frame) => Some(frame),
                Ran::Waiting => None,
                Ran::Alone => {
                    alone = true;
                    None
                }
            },
        );
        let (notes, over) = (session.take_notes(), session.is_over());
        core.settings.link_session = (!over).then(|| session.status());
        for note in notes {
            self.notify(note, over);
        }
        if over {
            self.session = None;
        }
        (!alone).then_some(frame)
    }

    /// The machine (a script's while one plays) to its next picture, the debugger's stops told:
    /// `None` when it paused before, or the script's frame is not over.
    fn run_seen(&mut self, core: &mut Core) -> Option<image::RgbImage> {
        if core.csl.is_some() {
            return self.csl_frame(core);
        }
        #[cfg(feature = "ext-link-net")]
        if let Some(frame) = self.run_linked(core) {
            return frame;
        }
        let frame = bemu::frame::run_frame(
            core.motherboard,
            &mut *self.monitor,
            Some(&mut core.debugger),
            self.overlay.as_mut(),
            2 * FRAME_T_STATES,
        );
        if let Some(pc) = core.debugger.take_stop() {
            eprintln!("debugger: stopped at {pc:#06x}");
        }
        if let Some(note) = core.debugger.take_stop_note() {
            self.notify(note, false);
        }
        frame
    }

    /// The monitor's `frame` as its display shows it, in the buffer, the keys pressed over it.
    fn render(&mut self, frame: &image::RgbImage) {
        self.filter.render(frame, &mut self.buffer);
        if let Some(keys) = &self.keys_shown {
            keys.draw_packed(&mut self.buffer, self.filter.output_size());
        }
    }

    /// The screenshot of the monitor's `frame`, through a flat glass, the keys pressed over it.
    fn screenshot(&self, settings: &HostSettings, frame: &image::RgbImage) -> image::RgbImage {
        let mut picture = settings
            .display
            .filter_on(settings.crt_gpu, 0.0, 0.0)
            .render_to_image(frame);
        if let Some(keys) = &self.keys_shown {
            keys.draw(&mut picture);
        }
        picture
    }

    /// The picture of a frame as the window has it: what is drawn over it, kept for the
    /// screenshots, filtered, and given with its sound to the video and the series recorded.
    fn dress(&mut self, core: &mut Core, frame: &mut image::RgbImage, samples: &[f32]) {
        if let Some(overlay) = &mut self.overlay {
            overlay.draw_and_clear(frame);
        }
        if let Some(keys) = &mut self.keys_shown {
            let mb = CommandTarget::motherboard(&*core);
            keys.frame(mb.keyboard(), mb.keyboard_layout());
            self.window.set_keys_shown(keys.strip());
        }
        match &mut self.last_frame {
            Some(last) if last.dimensions() == frame.dimensions() => last.copy_from_slice(frame),
            last => *last = Some(frame.clone()),
        }
        if !self.direct || self.recorder.is_some() {
            self.render(frame);
        }
        if let Some((recorder, _)) = &mut self.recorder {
            let recorded = recorder
                .samples(samples)
                .and_then(|()| recorder.frame(&self.buffer));
            if let Err(e) = recorded {
                self.record_notify(format!("recording stopped: {e}"), true);
                self.stop_recording(Recording::Video, core);
            }
        }
        if let Some(path) = self.series.as_mut().and_then(Series::due) {
            if let Err(e) = self.screenshot(&core.settings, frame).save(&path) {
                self.record_notify(format!("{}: {e}", path.display()), true);
            }
        }
    }

    /// The picture on the screen; the monitor draws its next frame in this one.
    fn show(&mut self, core: &mut Core, frame: image::RgbImage) {
        if let Some(trace) = &mut self.pace_trace {
            #[cfg(feature = "audio")]
            let queued = self.audio.as_ref().map(|audio| audio.buffered());
            #[cfg(not(feature = "audio"))]
            let queued = None;
            trace.frame(queued, self.window.paced_by_refresh());
        }
        let shown = if self.direct {
            self.window.present_frame(&frame, core.settings.display)
        } else {
            self.window.present(&self.buffer, self.filter.output_size())
        };
        shown.unwrap_or_else(|e| panic!("{e}"));
        if let Some(renderer) = self.window.renderer() {
            if core.settings.crt_renderer != renderer {
                core.settings.crt_renderer = renderer;
            }
        }
        self.monitor.recycle(frame);
    }

    /// The last picture shown again: a turn of the loop that has no new one still waits for the
    /// screen's refresh, where the screen paces the window.
    fn show_again(&mut self, settings: &HostSettings) {
        let Some(last) = &self.last_frame else { return };
        let shown = if self.direct {
            self.window.present_frame(last, settings.display)
        } else {
            self.window.present(&self.buffer, self.filter.output_size())
        };
        shown.unwrap_or_else(|e| panic!("{e}"));
    }

    /// Whether every frame must have its picture: something records, draws on or looks at each.
    fn needs_every_picture(&self, core: &Core) -> bool {
        core.settings.logs_inputs()
            || self.is_linked()
            || core.csl.is_some()
            || self.recorder.is_some()
            || self.series.is_some()
            || self.overlay.is_some()
            || self.keys_shown.is_some()
            || core.debugger.is_active()
            || !bemu::frame::can_run_unseen(core.motherboard)
    }

    fn audio_stereo(&self) -> bool {
        #[cfg(feature = "audio")]
        return self
            .audio
            .as_ref()
            .is_some_and(|audio| audio.config().stereo);
        #[cfg(not(feature = "audio"))]
        false
    }

    /// The workspace as it is, for the next session (`None`: no interface).
    #[cfg(feature = "gui")]
    fn workspace(&mut self) -> Option<bemu::ui::workspace::Workspace> {
        let mut workspace = self.gui.as_ref()?.workspace();
        workspace.main = self.window.main_geometry();
        workspace.folder = bemu::ui::last_folder();
        Some(workspace)
    }

    /// The interface's frame: what it asks queued on `bus`, what it draws handed to the window.
    /// Whether it keeps the keyboard.
    fn interface(&mut self, core: &Core, bus: &mut CommandBus) -> bool {
        #[cfg(feature = "gui")]
        if let Some(gui) = &mut self.gui {
            let system_menu = self.window.has_system_menu() && core.settings.system_menu;
            gui.set_system_menu(system_menu);
            for action in self.window.take_menu_actions() {
                gui.run_menu(action, bus);
            }
            self.window.set_system_menu(&mut || if system_menu { gui.system_menus(core) } else { Vec::new() });
            if let Some(raw) = self.window.ui_input() {
                let output = gui.run(raw, core, bus);
                self.window
                    .set_ui_output(output, gui.picture_rect(), gui.surround());
            }
            // the other windows, windows of the system
            let views = gui.native_views();
            for key in self.window.sync_view_windows(&views) {
                gui.close_view(key);
            }
            for key in gui.take_focus_requests() {
                self.window.focus_view_window(key);
            }
            for view in &views {
                // where it is, for the workspace
                if let Some(geometry) = self.window.view_geometry(view.key) {
                    gui.note_geometry(view.key, geometry);
                }
                if let Some(raw) = self.window.view_input(view.key) {
                    if let Some((output, wanted)) = gui.run_view(view.key, raw, core, bus) {
                        self.window.set_view_output(view.key, output, wanted);
                    }
                }
            }
            return gui.wants_keyboard();
        }
        let _ = (core, bus);
        false
    }

    /// Paused: the frame being drawn up to the beam, the last one after it, the beam's lines
    /// (`Monitor::paused_picture`).
    fn show_paused(&mut self, settings: &HostSettings) {
        let picture = self.monitor.paused_picture(self.last_frame.as_ref());
        let shown = if self.direct {
            self.window.present_frame(&picture, settings.display)
        } else {
            self.render(&picture);
            self.window.present(&self.buffer, self.filter.output_size())
        };
        shown.unwrap_or_else(|e| panic!("{e}"));
    }
}

/// The window as the shared pacer drives it (`--pacer`): the clock, a frame with or without its
/// picture, its sound, the picture on the screen.
struct Paced<'a, 'm> {
    core: &'a mut Core<'m>,
    window: &'a mut Window,
    origin: std::time::Instant,
    last_turn: std::time::Duration,
    /// The picture made and not shown yet, and the sound of the last frame run.
    picture: Option<image::RgbImage>,
    sound: Vec<f32>,
    /// A picture went to the screen in this turn.
    shown: bool,
}

impl bemu::pacer::Env for Paced<'_, '_> {
    fn now(&mut self) -> f64 {
        self.origin.elapsed().as_secs_f64() * 1e3
    }

    fn stopped(&self) -> bool {
        self.core.debugger.paused()
    }

    fn run_frame(&mut self, unseen: bool) -> Result<(), String> {
        // (a frame run once the debugger stopped would go an instruction past the stop)
        if self.core.debugger.paused() {
            return Ok(());
        }
        // the keys of this frame: one frame of a recording of the inputs each
        self.core.settings.log_inputs(self.core.motherboard);
        let starts = std::time::Instant::now();
        if unseen && !self.window.needs_every_picture(self.core) {
            bemu::frame::run_hidden_with(
                &mut self.core.debugger,
                self.core.motherboard,
                &mut *self.window.monitor,
            );
            if self.core.settings.speed == Speed::Factor(1.0) {
                self.core.settings.pictures_skipped += 1;
            }
            self.core.settings.frame_times.push(frame_time(starts, self.last_turn, false));
            self.sound = self.window.frame_sound(self.core);
            return Ok(());
        }
        // (a frame cut short, by a stop or a script, keeps its sound for when it ends: the video
        // recorded takes the sound with the picture)
        if let Some(mut frame) = self.window.run_seen(self.core) {
            self.sound = self.window.frame_sound(self.core);
            self.core.settings.frame_times.push(frame_time(starts, self.last_turn, true));
            self.window.dress(self.core, &mut frame, &self.sound);
            // (a picture made and never shown: the monitor draws in it again)
            if let Some(replaced) = self.picture.replace(frame) {
                self.window.monitor.recycle(replaced);
            }
        }
        Ok(())
    }

    fn take_audio(&mut self) -> Vec<f32> {
        std::mem::take(&mut self.sound)
    }

    fn draw(&mut self) -> Result<(), String> {
        match self.picture.take() {
            Some(frame) => self.window.show(self.core, frame),
            None => self.window.show_again(&self.core.settings),
        }
        self.shown = true;
        Ok(())
    }

    fn at_auto_precision(&self) -> bool {
        CommandTarget::motherboard(&*self.core).precision() == bemu::motherboard::Precision::Auto
    }

    fn set_fallback(&mut self, fallback: bemu::motherboard::Fallback) {
        // (a recording and the debugger see the picture of the ticks, as they see every frame)
        let watched = self.window.recorder.is_some()
            || self.window.series.is_some()
            || self.core.debugger.is_active();
        let fallback = if watched { bemu::motherboard::Fallback::None } else { fallback };
        CommandTarget::motherboard_mut(self.core).set_fallback(fallback);
    }
}

/// The sound device as the shared pacer is told of it.
#[derive(Default)]
struct PacedSound {
    /// The machine's frames of sound given to the device since the pacer has it.
    sent: f64,
    /// The frames the device had missed that are not the pacer's to answer.
    missed_before: f64,
    /// Nothing was owed to the device in the last turn.
    starved: bool,
}

/// A turn of the window's loop under the shared pacer (`--pacer`): the frames it asks for are
/// run, their sound goes to the device, and the turn lasts a refresh of the screen, or a frame
/// where no screen paces the window.
fn paced_turn(
    pacer: &mut bemu::pacer::Pacer,
    core: &mut Core,
    window: &mut Window,
    origin: std::time::Instant,
    last_turn: std::time::Duration,
    sound: &mut PacedSound,
) {
    use bemu::pacer::Env as _;
    let turn_starts = std::time::Instant::now();
    let speed = match core.settings.speed {
        Speed::Factor(factor) => f64::from(factor),
        _ => f64::INFINITY,
    };
    let muted = core.settings.muted;
    let frame_skip = core.settings.frame_skip;
    let mut env = Paced { core, window, origin, last_turn, picture: None, sound: Vec::new(), shown: false };
    if pacer.speed() != speed {
        pacer.set_speed(&mut env, speed);
    }
    pacer.set_frame_skip(frame_skip);
    pacer.start();
    // the sound device is the pacer's clock at the real speed, as the page's worklet is
    #[cfg(feature = "audio")]
    let device = env.window.audio.as_ref().filter(|_| !muted).map(|audio| {
        let rate = f64::from(audio.config().sample_rate);
        (rate, audio.buffered().as_secs_f64() * rate, audio.missing_frames() as f64)
    });
    #[cfg(not(feature = "audio"))]
    let device: Option<(f64, f64, f64)> = None;
    let _ = muted;
    let mut result = Ok(());
    match device {
        Some((rate, queued, missing)) => {
            if !pacer.has_audio() {
                // the pacer counts from nothing again: so does what it is told
                pacer.attach_audio(&mut env, rate);
                *sound = PacedSound { sent: 0.0, missed_before: missing, starved: true };
            }
            // what the device missed while nothing was owed to it (a stop, another speed) is not
            // sound that came late: the pacer does not keep more of it ahead for that
            if std::mem::replace(&mut sound.starved, speed != 1.0) || speed != 1.0 {
                sound.missed_before = missing;
            }
            result = pacer.audio_report(&mut env, queued, true, sound.sent, missing - sound.missed_before).map(|_| ());
        }
        None => pacer.detach_audio(),
    }
    let now = env.now();
    let result = result.and_then(|()| pacer.tick(&mut env, now).map(|_| ()));
    if let Err(e) = result {
        eprintln!("pacer: {e}");
    }
    let (picture, shown) = (env.picture.take(), env.shown);
    // (a picture the pacer left for the next refresh is not kept: the next turn makes its own)
    if let Some(frame) = picture {
        window.monitor.recycle(frame);
    }
    let outgoing = pacer.take_outgoing();
    #[cfg(feature = "audio")]
    if let (Some(audio), false) = (&window.audio, outgoing.is_empty()) {
        let channels = if audio.config().stereo { 2 } else { 1 };
        let mix = bemu::audio_mix::Mix { stereo: core.settings.stereo, volume: core.settings.volume };
        let mut samples = outgoing;
        // (counted as the pacer counts them: the machine's frames of sound, two samples each,
        // whatever the device makes of them)
        sound.sent += (samples.len() / 2) as f64;
        if !mix.is_neutral(channels) {
            mix.apply(&mut samples, channels);
        }
        audio.push(&samples);
    }
    #[cfg(not(feature = "audio"))]
    let _ = (outgoing, sound);
    // the turn lasts a refresh: the screen's where it paces the window (a picture shown waits
    // for it), else a CPC's frame, but at full speed
    if window.window.paced_by_refresh() {
        if !shown {
            window.show_again(&core.settings);
        }
    } else if speed.is_finite() {
        let frame = std::time::Duration::from_secs_f64(bemu::pacer::FRAME_MS / 1e3);
        std::thread::sleep(frame.saturating_sub(turn_starts.elapsed()));
    }
}

/// How often what changed in the session is written to its file, at most.
const KEPT_EVERY: std::time::Duration = std::time::Duration::from_secs(1);

/// The settings the command line starts the window with.
fn settings_of(args: &Args, sound: bool) -> HostSettings {
    let mut settings = HostSettings {
        speed: if args.turbo {
            Speed::Max
        } else {
            Speed::default()
        },
        display: args.display(),
        // (the one asked for is for the machine asked for)
        display_plus: (!args.given_preferences().contains(&"rendering")).then_some(false),
        curvature: args.curvature(),
        afterglow: args.afterglow(),
        black_level: args.black_level,
        hhold: args.hhold,
        vhold: args.vhold,
        crt_gpu: args.gpu,
        crt_renderer: String::new(),
        overlay: args.overlay,
        overlay_interrupts: args.overlay_interrupts,
        keys_shown: args.show_keys,
        #[cfg(feature = "drive-sounds")]
        drive_sounds: args.drive_sounds,
        #[cfg(feature = "keyboard-sounds")]
        keyboard_sounds: args.keyboard_sounds,
        keyboard: args.keyboard,
        host_layout: args.host_keyboard_layout,
        muted: !sound,
        menu_visible: !args.no_menu,
        save_discs: args.save_discs,
        watch_files: args.watch,
        save_snapshot_on_exit: args.save_sna.as_ref().map(PathBuf::from),
        debug_port: args.debug_port(),
        record_live: args.record_live,
        ..HostSettings::default()
    };
    settings.media.disc_inserted(0, args.dsk_a.clone());
    settings.media.disc_inserted(1, args.dsk_b.clone());
    settings.media.snapshot = args.sna.as_ref().map(PathBuf::from);
    settings.media.tape = args.cdt.as_deref().map(bemu_base::file::full);
    // (main has refused what cannot be read)
    settings.devices = args.device_files().unwrap_or_else(|e| panic!("{e}"));
    settings
}

/// The live window, until it is closed (or Ctrl+C, File > Exit, `POST /api/quit`).
pub fn run_window(
    motherboard: &mut Motherboard,
    builder: MotherboardBuilder,
    args: &Args,
    typist: &mut Option<Typist>,
    reloader: &mut Option<Reloader>,
    // the debug server serving, or (`Err`) the window's own debugger, offline
    server: Result<DebugServer, DebugServer>,
) {
    let sound = !args.mute;
    let record = args.record.as_deref();
    let mode: DisplayMode = args.display();
    let (width, height) = mode.output_size();
    #[cfg(feature = "gui")]
    let gui = (args.frontend == FrontendKind::Winit).then(bemu::ui::Gui::new);
    // the windows of the last session
    #[cfg(feature = "gui")]
    let workspace = gui.as_ref().and_then(|_| bemu::ui::workspace::load());
    let mut window: Box<dyn Frontend> = match args.frontend {
        FrontendKind::Minifb => Box::new(
            MinifbFrontend::open("bemu", width, height, args.host_keyboard_layout)
                .unwrap_or_else(|e| panic!("{e}")),
        ),
        #[cfg(feature = "gpu-window")]
        FrontendKind::Winit => Box::new(
            frontend::WinitGpuFrontend::open(
                (width, height),
                args.curvature(),
                gui.as_ref().map(|gui| gui.context().clone()),
                #[cfg(feature = "gui")]
                workspace.as_ref().and_then(|kept| kept.main),
            )
            .unwrap_or_else(|e| panic!("{e}")),
        ),
        #[cfg(not(feature = "gpu-window"))]
        FrontendKind::Winit => panic!("--frontend winit needs a build with --features gpu-window"),
    };
    let direct = window.direct();
    window.set_hardware(args.gpu);
    window.set_afterglow(args.afterglow());
    let gpu = args.gpu && !direct;
    let audio = open_audio(sound, motherboard);
    let has_server = server.is_ok();
    let mut core = Core {
        motherboard,
        debugger: server.unwrap_or_else(|offline| offline),
        settings: settings_of(args, sound),
        requests: Vec::new(),
        recording: HashSet::new(),
        gui: false,
        builder,
        csl: None,
        csl_log: None,
    };
    #[cfg(feature = "gui")]
    {
        core.gui = gui.is_some();
    }
    // The debug server's pictures stay exact: no lifted black.
    let monitor = if has_server {
        exact_monitor()
    } else {
        viewing_monitor(mode, args.black_level, (args.hhold, args.vhold))
    };
    let filter = mode.filter_on(gpu, args.curvature(), args.afterglow());
    let (fw, fh) = filter.output_size();
    let mut window = Window {
        window,
        direct,
        gpu,
        filter,
        buffer: vec![0; fw * fh],
        // the audio device's clock paces the emulation, if there is one
        paced_fps: if audio.is_some() { 0 } else { 50 },
        by_pacer: args.pacer,
        frame_clock: FrameClock::default(),
        pace_trace: std::env::var_os("BEMU_PACE_DEBUG").map(|_| PaceTrace::default()),
        batched: false,
        #[cfg(feature = "ext-link-net")]
        session: None,
        audio,
        recorder: None,
        encodings: Vec::new(),
        encoding_shown: None,
        series: None,
        host_keyboard: HostKeyboard::new(args.keyboard),
        overlay: Overlay::showing(args.overlay, args.overlay_interrupts),
        keys_shown: args.show_keys.then(KeysShown::default),
        #[cfg(feature = "drive-sounds")]
        drive_sound: None,
        #[cfg(feature = "drive-sounds")]
        drive_credited: false,
        #[cfg(feature = "keyboard-sounds")]
        keyboard_sound: None,
        monitor,
        applied: core.settings.clone(),
        last_frame: None,
        exact_monitor: has_server,
        // what main's reloader (--watch) already watches
        watched: [
            args.sna.clone(),
            args.dsk_a.clone(),
            args.dsk_b.clone(),
            args.cdt.clone(),
        ],
        quit: false,
        #[cfg(feature = "gui")]
        gui,
    };
    core.motherboard.watch_io_writes(args.overlay || args.overlay_interrupts);
    // the window's own precision when none was asked for: what the ticks give, faster (a
    // session restored below has its own)
    if args.precision.is_none() && std::env::var_os("BEMU_PRECISION").is_none() {
        core.motherboard
            .set_precision(bemu::motherboard::Precision::Auto);
    }
    // the preferences of the last run (the display, the sound, the keyboard, the interface...),
    // but what the command line says itself
    let config_dir = bemu::session_store::config_dir();
    let given = args.given_preferences();
    let mut notes = Vec::new();
    if let Some(dir) = &config_dir {
        notes.extend(bemu::session_store::restore_preferences(&mut core, dir, &given));
        // the recent files of the last session, under those of the command line
        bemu::session_store::restore_recent(&mut core, dir);
    }
    // no argument: the last session (File > Start with the last session)
    let no_argument = std::env::args_os().len() == 1;
    if let (true, Some(dir)) = (no_argument, &config_dir) {
        notes.extend(bemu::session_store::restore(&mut core, dir));
    }
    // what could not be brought back is said in the window, not only in the terminal: a few
    // notifications at most, the others counted
    const SHOWN: usize = 3;
    for note in notes.iter().take(SHOWN) {
        window.notify(format!("last session: {note}"), true);
    }
    for note in notes.iter().skip(SHOWN) {
        eprintln!("last session: {note}");
    }
    if notes.len() > SHOWN {
        let more = notes.len() - SHOWN;
        window.notify(format!("last session: {more} more not brought back (see the terminal)"), true);
    }
    // a start with arguments is not the session the next one brings back: its preferences only
    // are kept, but the ones its options set, which are for this run
    let mut keeper = config_dir
        .as_deref()
        .map(|dir| bemu::session_store::Keeper::new(&mut core, dir, no_argument, &given));
    let mut unkept = false;
    let mut kept_at = std::time::Instant::now();
    #[cfg(feature = "gui")]
    let mut workspace_kept = None;
    // the interface's windows are windows of the system where the frontend opens several
    #[cfg(feature = "gui")]
    if let Some(gui) = &mut window.gui {
        gui.set_native_views(window.window.has_view_windows());
        if let Some(saved) = &workspace {
            gui.restore(saved);
            if let Some(folder) = &saved.folder {
                bemu::ui::set_last_folder(folder);
            }
        }
    }
    let fps = window.target_fps(&core.settings);
    window.window.set_target_fps(fps);
    if args.turbo {
        eprintln!("speed: full (right Alt+F4 for real time)");
    }
    if let Some(path) = record {
        window.start_recording(Recording::Video, Some(PathBuf::from(path)), &mut core);
    }
    let link_host = |port| HostRequest::LinkHost { port, internet: args.link_internet };
    core.requests.extend(args.link_host.map(link_host));
    core.requests.extend(args.link_join.clone().map(HostRequest::LinkJoin));
    if recording_wav() {
        core.recording.insert(Recording::Wav);
    }
    if recording_ym() {
        core.recording.insert(Recording::Ym);
    }
    core.debugger.host_records(&RecordKind::ALL);
    // (the window is a whole host: any command the debugger cannot run itself)
    core.debugger.host_takes_commands(|_| true);
    let mut bus = CommandBus::default();
    bus.in_background();
    // (its command downloads them, and turns them on then)
    #[cfg(feature = "drive-sounds")]
    if core.settings.drive_sounds && !DriveRecording::downloaded() {
        core.settings.drive_sounds = false;
        bus.push_id("audio-drive-toggle");
    }
    // at full speed, the frames shown (at most 50 a second)
    let mut last_present = std::time::Instant::now();
    // frame skip: the frames in a row made without a picture, and when the loop last turned
    let mut hidden_run = 0_usize;
    let mut last_turn_at = std::time::Instant::now();
    // the auto precision: whether this host keeps up with the detail of the picture
    let mut auto_precision = bemu::precision::AutoPrecision::default();

    // --pacer: the shared pacer in the place of the window's own timing, its clock's origin
    // and the sample frames handed to the sound device
    let mut pacer = args.pacer.then(bemu::pacer::Pacer::new);
    let pacer_origin = std::time::Instant::now();
    let mut pacer_sound = PacedSound::default();
    // the host's pointer captured for a mouse plugged (a click on the picture captures it)
    let mut pointer_captured = false;

    while !stop_requested() && !window.quit {
        if !window.window.is_open() {
            // closed with a disc that has changes no file has: asked first, as File > Exit does
            let fdc = core.motherboard.fdc();
            let unsaved = [bemu::fdc::FdcDrive::A, bemu::fdc::FdcDrive::B].into_iter().any(|drive| fdc.is_modified(drive));
            #[cfg(feature = "gui")]
            let unsaved = unsaved || window.gui.as_mut().is_some_and(|gui| gui.unsaved_disc());
            if !(core.asks_before_losing() && unsaved && window.window.keep_open()) {
                break;
            }
            bus.push_id(id!("exit"));
        }
        window.poll_encodings();
        #[cfg(feature = "gui")]
        if window.gui.as_mut().is_some_and(|gui| gui.take_quit()) {
            break;
        }
        // not while a beam position is asked: the pointer clicks the picture for the debugger
        #[cfg(feature = "gui")]
        let asks_beam = window.gui.as_ref().is_some_and(|gui| gui.wants_beam_position());
        #[cfg(not(feature = "gui"))]
        let asks_beam = false;
        window
            .window
            .set_pointer_capture(core.motherboard.wants_relative_pointer() && !asks_beam);
        let mut input = window.window.poll_input();
        if window.window.pointer_captured() != pointer_captured {
            pointer_captured = !pointer_captured;
            #[cfg(feature = "gui")]
            if let Some(gui) = &mut window.gui {
                gui.set_pointer_captured(pointer_captured);
            }
            if pointer_captured {
                window.notify("mouse: captured for the CPC's mouse, Ctrl+Alt gives it back".into(), false);
            } else {
                window.notify("mouse: given back; a click on the CPC's screen captures it again".into(), false);
            }
        }
        let keyboard_taken = window.interface(&core, &mut bus);
        if keyboard_taken {
            input = HostInput {
                mouse: input.mouse,
                ..HostInput::default()
            };
        }
        #[cfg(feature = "gui")]
        if let Some(gui) = &window.gui {
            if gui.virtual_keyboard_ctrl_click() {
                input
                    .down
                    .retain(|host| !matches!(host, HostKey::LeftCtrl | HostKey::RightCtrl));
            }
        }
        // each joystick from its source (Machine > Joystick): none, the host's, or the simulated
        // joystick window
        #[cfg(feature = "gui")]
        let simulated = window.gui.as_ref().map(|gui| gui.simulated_joysticks()).unwrap_or_default();
        #[cfg(not(feature = "gui"))]
        let simulated = Default::default();
        input.joysticks = core.settings.joysticks(input.joysticks, simulated);
        let now = core.motherboard.t_state_counter().value();
        input.joysticks = core.settings.autofire(input.joysticks, now);
        window.shortcuts(&core, &mut bus);
        // files dropped on the window: File > Open file (unless a window of the interface took
        // them: the disc editor)
        #[cfg(feature = "gui")]
        let claimed = window.gui.as_mut().map(|gui| gui.take_claimed_drops()).unwrap_or_default();
        #[cfg(not(feature = "gui"))]
        let claimed: Vec<std::path::PathBuf> = Vec::new();
        // files dragged out of a window of the system, let go on the CPC: loaded
        #[cfg(feature = "gui")]
        if let Some(out) = window.gui.as_mut().and_then(|gui| gui.take_drag_out()) {
            if window.window.view_point_on_main(out.view, out.pos) {
                for command in out.commands() {
                    bus.push(command);
                }
            }
        }
        for path in window.window.take_dropped() {
            if claimed.contains(&path) {
                continue;
            }
            if let Ok(command) = commands::Command::with_arg(id!("file-open"), commands::Arg::Path(path)) {
                bus.push(command);
            }
        }
        // what the API asked of the host (/api/record, /api/command): the menus' own commands
        for (id, arg) in core.debugger.take_host_commands() {
            let command = match arg {
                Some(CommandArg::Number(number)) => commands::Command::with_arg(&id, commands::Arg::Number(number)),
                Some(CommandArg::Text(text)) => commands::Command::with_arg(&id, commands::Arg::Text(text)),
                None => commands::Command::new(&id),
            };
            match command {
                Ok(command) => bus.push(command),
                Err(e) => crate::record_note(format!("{id}: {e}")),
            }
        }
        bus.run(&mut core);
        for request in std::mem::take(&mut core.requests) {
            window.request(request, &mut core, &mut bus);
        }
        // what is recorded now, the commands taken above served
        let recorded: Vec<_> = RecordKind::ALL
            .into_iter()
            .filter(|kind| {
                core.recording.contains(&match kind {
                    RecordKind::Wav => Recording::Wav,
                    RecordKind::Ym => Recording::Ym,
                    RecordKind::Video => Recording::Video,
                    RecordKind::Screenshots => Recording::ScreenshotSeries,
                })
            })
            .collect();
        core.debugger.set_recording(&recorded);
        for note in crate::take_record_notes() {
            core.debugger.record_note(note);
        }
        let reports: Vec<_> = bus.take_reports().collect();
        unkept |= !reports.is_empty();
        // what the commands said, for the API that handed some over (GET /api/command's notes)
        for report in &reports {
            match &report.result {
                Ok(Some(message)) => core.debugger.record_note(message.clone()),
                Ok(None) => {}
                Err(e) => core.debugger.record_note(format!("{}: {e}", report.name())),
            }
        }
        #[cfg(feature = "gui")]
        let reports = match &mut window.gui {
            Some(gui) => {
                gui.report(reports.into_iter());
                Vec::new()
            }
            None => reports,
        };
        for report in reports {
            let name = report.name();
            match report.result {
                Ok(Some(message)) => eprintln!("{message}"),
                Ok(None) => {}
                Err(e) => eprintln!("{name}: {e}"),
            }
        }
        // (a video has one display: the machine's comes when it ends)
        if window.recorder.is_none() {
            unkept |= core.settings.follow_machine(core.motherboard.model().is_plus());
        }
        window.apply(&mut core, reloader, args);
        // what the commands changed is kept as the session goes, not only at its end: a crash
        // loses a second of it at most
        if kept_at.elapsed() >= KEPT_EVERY {
            kept_at = std::time::Instant::now();
            if std::mem::take(&mut unkept) {
                if let Some(Err(e)) = keeper.as_mut().map(|keeper| keeper.save(&mut core)) {
                    eprintln!("cannot keep the session for the next start: {e}");
                    keeper = None;
                }
            }
            // the windows move without a command
            #[cfg(feature = "gui")]
            if let Some(workspace) = window.workspace() {
                if workspace_kept.as_ref() != Some(&workspace) {
                    if let Err(e) = bemu::ui::workspace::save(&workspace) {
                        eprintln!("cannot keep the windows for the next session: {e}");
                    }
                    workspace_kept = Some(workspace);
                }
            }
        }

        if let Some(reloader) = reloader {
            reloader.poll(core.motherboard, typist);
        }
        // while the debugger types (Tools > Auto-type, the palette, CSL's key_output), the host
        // keyboard would release the key it holds down every frame
        if !core.debugger.is_typing() {
            window.host_keyboard.apply(core.motherboard, &input);
            #[cfg(feature = "gui")]
            if let Some(gui) = &window.gui {
                window
                    .host_keyboard
                    .apply_virtual_keys(core.motherboard, &gui.virtual_keys_held());
            }
        }
        // After the host keyboard, which would release the typed keys.
        type_due_keys(typist, core.motherboard);
        #[allow(unused_mut)]
        let mut mouse = input.mouse;
        // a beam position asked (Add raster breakpoint): a click on the picture gives it, not
        // the CPC's mouse or gun
        #[cfg(feature = "gui")]
        if let Some(gui) = window.gui.as_mut() {
            let (display, curvature) = (core.settings.display, core.settings.curvature);
            mouse = gui.pointer_of_the_machine(mouse, |at| {
                bemu::frame::beam_of_pointer(at, display, curvature, &*window.monitor)
            });
        }
        core.motherboard.pointer(&mouse);

        let turn = bemu::frame::turn(&mut core.debugger, core.motherboard, &mut *window.monitor);
        bemu::commands::forget_changed_discs(&mut core);
        for notice in turn.notices.into_iter().chain(core.motherboard.take_disc_errors()) {
            window.notify(notice, true);
        }
        // the screen as it was at the time gone to: the replay's last whole frame, not the one
        // shown when the step back was asked (it is what the paused picture has under the beam)
        if let Some(picture) = turn.back_picture {
            window.last_frame = Some(picture);
        }
        if core.debugger.quit_requested() {
            break;
        }
        if core.debugger.paused() {
            // stopped (paused, a breakpoint, the debugger): the window and its menus stay alive
            // the beam where the monitor stopped: for the windows (CRTC, Beam)
            core.debugger.set_beam(Beam::of(&*window.monitor));
            window.show_paused(&core.settings);
            if let Some(pacer) = &mut pacer {
                pacer.pause();
                pacer_sound.starved = true;
            }
            std::thread::sleep(std::time::Duration::from_millis(15));
            continue;
        }
        // --pacer: the frames of this turn are the shared pacer's to choose
        if let Some(pacer) = &mut pacer {
            let last_turn = last_turn_at.elapsed();
            last_turn_at = std::time::Instant::now();
            paced_turn(pacer, &mut core, &mut window, pacer_origin, last_turn, &mut pacer_sound);
            continue;
        }
        // At full speed the frames not shown run without any picture (a quarter faster): one
        // frame's time, then the next loop. A recording and the debug server see every frame.
        let turbo = core.settings.speed.is_max();
        core.settings.log_inputs(core.motherboard);
        let inputs_logged = core.settings.logs_inputs();
        let unseen = turbo
            && !inputs_logged
            && !window.is_linked()
            && core.csl.is_none()
            && window.recorder.is_none()
            && window.series.is_none()
            && !core.debugger.is_active()
            && bemu::frame::can_run_unseen(core.motherboard)
            && last_present.elapsed() < FRAME_SHOWN_EVERY;
        // Frame skip (Video > Skip frames when too slow), at the real speed: a machine behind real
        // time makes no picture for some frames, two in a row at most, so that the program keeps
        // its speed. The same emulation, the sound kept. A recording, the debugger, a script and
        // what draws on the picture see every frame.
        // Faster than real time (200 %, 400 %): a picture for each frame would ask the screen for
        // 100 or 200 pictures a second, and the window waits for the screen's refresh at each, so
        // 400 % ran at the refresh rate (240 % of a 120 Hz screen at best). One picture is shown
        // for several frames, the others run without one, as at full speed.
        let fast = frames_per_picture(core.settings.speed);
        // The auto precision (Machine > Precision) gives what the Gate Array's ticks give at the
        // real speed, on a host that keeps up. Faster than a CPC, and on a host that is behind,
        // the machine is told to give up the detail of its picture: the first thing given up,
        // before the picture of some frames (below).
        let real_time = core.settings.speed == Speed::Factor(1.0);
        if !real_time {
            auto_precision.reset();
        }
        // (a recording and the debugger see the picture of the ticks, as they see every frame)
        let watched =
            window.recorder.is_some() || window.series.is_some() || core.debugger.is_active();
        // (the machine that runs: a script's while one plays)
        let fallback = if watched {
            bemu::motherboard::Fallback::None
        } else {
            auto_precision.fallback(turbo || fast > 1)
        };
        CommandTarget::motherboard_mut(&mut core).set_fallback(fallback);
        let batched = fast > 1
            && !inputs_logged
            && !window.is_linked()
            && core.csl.is_none()
            && window.recorder.is_none()
            && window.series.is_none()
            && !core.debugger.is_active()
            && bemu::frame::can_run_unseen(core.motherboard);
        if batched != window.batched {
            window.batched = batched;
            let fps = window.target_fps(&core.settings);
            window.window.set_target_fps(fps);
        }
        if batched {
            for _ in 1..fast {
                bemu::frame::run_hidden_with(&mut core.debugger, core.motherboard, &mut *window.monitor);
                core.motherboard.take_audio_samples();
            }
        }
        let last_turn = last_turn_at.elapsed();
        last_turn_at = std::time::Instant::now();
        let behind = window.behind(&core.settings, last_turn);
        let emulation_starts = std::time::Instant::now();
        let skipped = core.settings.frame_skip
            && !inputs_logged
            && !window.is_linked()
            && !turbo
            && core.settings.speed == Speed::Factor(1.0)
            && core.csl.is_none()
            && core.recording.is_empty()
            && !recording_wav()
            && !recording_ym()
            && window.recorder.is_none()
            && window.series.is_none()
            && window.overlay.is_none()
            && window.keys_shown.is_none()
            && !core.debugger.is_active()
            && bemu::frame::can_run_unseen(core.motherboard)
            && behind
            && auto_precision.may_give_up_more(CommandTarget::motherboard(&core));
        let skipped = skip_picture(skipped, hidden_run);
        hidden_run = if skipped { hidden_run + 1 } else { 0 };
        if skipped || unseen {
            bemu::frame::run_hidden_with(&mut core.debugger, core.motherboard, &mut *window.monitor);
        }
        if skipped {
            auto_precision.frame(emulation_starts.elapsed().as_secs_f64() * 1e3, behind);
            core.settings.pictures_skipped += 1;
            core.settings.frame_times.push(frame_time(emulation_starts, last_turn, false));
            let samples = window.frame_sound(&mut core);
            window.play(&core.settings, &samples);
            continue;
        }
        if unseen {
            core.motherboard.take_audio_samples();
            continue;
        }
        // (a script has its own time; a frame of linked CPCs has the wait for the others in its)
        let timed = core.csl.is_none() && !window.is_linked();
        let frame = window.run_seen(&mut core);
        if real_time && timed {
            auto_precision.frame(emulation_starts.elapsed().as_secs_f64() * 1e3, behind);
        }
        let Some(mut frame) = frame else {
            // paused mid-frame, the script's frame not over, or other bemus waited for: the
            // window stays alive
            if window.is_linked() {
                window.show_again(&core.settings);
            }
            continue;
        };
        core.settings.frame_times.push(frame_time(emulation_starts, last_turn, true));
        let samples = window.frame_sound(&mut core);
        window.dress(&mut core, &mut frame, &samples);
        if turbo {
            // the sound of a fast-forward is dropped, and only some frames are shown
            if last_present.elapsed() < FRAME_SHOWN_EVERY {
                window.monitor.recycle(frame);
                continue;
            }
            last_present = std::time::Instant::now();
        } else {
            window.play(&core.settings, &samples);
        }
        window.show(&mut core, frame);
    }

    for recording in core.recording.clone() {
        window.stop_recording(recording, &mut core);
    }
    // a video stopped (now or before) is written before bemu ends: the window stays, with its
    // bar, until then (else the terminal says how far it is)
    window.show_encodings(&core, &mut bus);
    window.wait_encodings();
    // the windows as they are, for the next session
    #[cfg(feature = "gui")]
    if let Some(workspace) = window.workspace() {
        if let Err(e) = bemu::ui::workspace::save(&workspace) {
            eprintln!("cannot keep the windows for the next session: {e}");
        }
    }
    // the preferences, and the machine and the media for the next start with no argument
    if let Some(keeper) = &mut keeper {
        if let Err(e) = keeper.finish(&mut core) {
            eprintln!("cannot keep the session for the next start: {e}");
        }
    }
    // File > Snapshot > Save when the emulator exits, chosen in the menus (the command line's
    // one is saved by main)
    if let Some(path) = &core.settings.save_snapshot_on_exit {
        if args.save_sna.as_ref().map(PathBuf::from).as_ref() != Some(path) {
            match bemu::snapshot::save_sna(core.motherboard, &path.display().to_string()) {
                Ok(()) => eprintln!("snapshot saved: {}", path.display()),
                Err(e) => eprintln!("cannot save the snapshot: {e}"),
            }
        }
    }
    #[cfg(feature = "audio")]
    if let Some(audio) = &window.audio {
        let missing = audio.missing_frames();
        if missing > 0 {
            eprintln!(
                "sound: {:.1}s of gaps in total (the emulation ran slower than real time)",
                missing as f64 / audio.config().sample_rate as f64
            );
        }
    }
}

#[cfg(test)]
mod frame_skip_tests {
    use super::*;

    /// A machine always behind shows a picture every third frame, never two frames in a row without.
    #[test]
    fn a_picture_comes_at_least_every_third_frame() {
        let mut run = 0;
        let mut pictures = Vec::new();
        for frame in 0..9 {
            let skipped = skip_picture(true, run);
            run = if skipped { run + 1 } else { 0 };
            if !skipped {
                pictures.push(frame);
            }
        }
        assert_eq!(pictures, [2, 5, 8]);
        // not behind (or not wanted): every picture
        assert!((0..9).all(|_| !skip_picture(false, 0)));
    }
}

#[cfg(test)]
mod test {
    use super::Series;

    #[test]
    fn a_series_is_a_folder_and_how_often() {
        let read = |text: &str| {
            let series = Series::parse(text);
            (series.folder.display().to_string(), series.every)
        };
        assert_eq!(read("shots"), ("shots".into(), 100));
        assert_eq!(read("my shots every 3f"), ("my shots".into(), 3));
        assert_eq!(read("shots every 0.5"), ("shots".into(), 25));
        assert_eq!(read("every 1"), (".".into(), 50));
    }
}
