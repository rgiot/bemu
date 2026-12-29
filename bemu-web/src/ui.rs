//! The menus, the command palette and the debugger's windows of the page (`bemu::ui`), drawn
//! over the picture on WebGPU / WebGL: the page forwards the pointer and the keys
//! ([`WebUi::pointer`], [`WebUi::key`]), the commands run on the machine between two frames,
//! and what only the page can do (pick a file, download one, the speed, the volume,
//! fullscreen) goes back to it as requests (`Emulator::take_ui_requests`).

use bemu::name;
use bemu::commands::{
    ChordKey, Command, CommandBus, CommandError, CommandTarget, HostRequest, HostSettings, KeyPressed, Modifier,
    Press, Recording, Speed, Taken,
};
use bemu::debug_server::DebugServer;
use bemu::motherboard::Motherboard;
use bemu::ui::{FileRequest, Gui};
use serde::Serialize;

/// What the page is asked to do.
#[derive(Serialize, Debug)]
#[serde(tag = "type", rename_all = "camelCase")]
pub enum PageRequest {
    /// Choose a file for the command `id`, then `answerFile(id, name, bytes)`.
    PickFile {
        id: String,
        title: String,
        accept: String,
    },
    /// The menu item under the pointer that opens a file chooser (`None`: no more), in CSS
    /// pixels of the canvas: the page lays its file input over it, which the browser opens from
    /// the user's own click.
    FileTarget {
        target: Option<FileTarget>,
    },
    /// Save `data` as `name` (a download).
    Download {
        name: String,
        #[serde(with = "serde_bytes_as_array")]
        data: Vec<u8>,
    },
    /// The emulation's speed: times real time, or "max".
    Speed {
        value: f64,
    },
    Volume {
        volume: f64,
        muted: bool,
    },
    /// Fullscreen on or off.
    Fullscreen {
        on: bool,
    },
    /// Frame skip on (`'auto'`) or off.
    FrameSkip {
        on: bool,
    },
    /// Type the page's clipboard on the CPC keyboard.
    Paste,
    /// Put `text` in the page's clipboard (a field's Copy or Cut, a window's Copy button).
    CopyText {
        text: String,
    },
    /// Read the page's clipboard for the field that has the keyboard: the page answers with
    /// `uiPaste`.
    ReadClipboard,
    /// The pointer's shape over the interface, as CSS names it.
    Cursor {
        css: &'static str,
    },
    /// The last frame to the clipboard.
    CopyScreenshot,
    OpenUrl {
        url: String,
    },
    /// Play a CSL script, stop it.
    RunCsl {
        text: String,
    },
    StopCsl,
    /// The last frame, as a PNG download.
    Screenshot,
    /// The preferences and the windows changed: the page keeps `text` for its next load
    /// (`Emulator::ui_restore`).
    Keep {
        text: String,
    },
}

const PREFERENCES: &str = "preferences";
const WORKSPACE: &str = "workspace";

/// Where a menu item opening a file chooser is.
#[derive(Serialize, Debug, Clone, PartialEq)]
pub struct FileTarget {
    pub id: String,
    pub accept: String,
    pub x: f32,
    pub y: f32,
    pub width: f32,
    pub height: f32,
    /// Chosen by the keyboard (the palette's selected row), not under the pointer: the input
    /// takes the focus, a key opens a chooser only on it.
    pub keyboard: bool,
}

mod serde_bytes_as_array {
    pub fn serialize<S: serde::Serializer>(bytes: &[u8], serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_bytes(bytes)
    }
}

/// The interface's state, next to the machine.
pub struct WebUi {
    pub gui: Gui,
    pub bus: CommandBus,
    pub debugger: DebugServer,
    pub settings: HostSettings,
    /// What the page last applied of the settings it applies (speed, volume, fullscreen).
    applied: PageSettings,
    /// Right Alt, the emulator's modifier.
    modifier: Modifier,
    /// The shortcuts pressed, their commands chosen at the next frame (with the machine).
    presses: Vec<Press>,
    /// The key of the last shortcut, while it is held (`KeyboardEvent.code`).
    held_chord: Option<String>,
    requests: Vec<HostRequest>,
    /// The keys held (a key pressed again is a repeat), and the pointer's shape the page has.
    held: std::collections::HashSet<egui::Key>,
    cursor: &'static str,
    pub page: Vec<PageRequest>,
    /// The file target the page was last told of.
    file_target: Option<FileTarget>,
    events: Vec<egui::Event>,
    modifiers: egui::Modifiers,
    pixels_per_point: f32,
    start: f64,
    now: f64,
    /// Texture updates of outputs not drawn (no picture yet, a surface to configure again): the
    /// next output draws them first, else the menus lose their font.
    pending_textures: egui::TexturesDelta,
    /// The sound recorded (Audio > Record WAV): the samples the page played, their rate and
    /// channels; downloaded when the recording stops.
    pub wav: Option<(Vec<f32>, u32, u16)>,
    /// The AY's registers recorded (Audio > Record YM), by the PSG itself.
    ym: bool,
    /// The preferences and the windows as the page keeps them, and when they were last looked at.
    kept: Option<String>,
    /// The preferences the page's configuration sets.
    given: Option<bemu::commands::config::Given>,
    kept_at: f64,
}

/// The settings the page applies itself.
#[derive(Clone, Copy, PartialEq)]
struct PageSettings {
    speed: Speed,
    volume: u8,
    muted: bool,
    fullscreen: bool,
    frame_skip: bool,
}

impl PageSettings {
    fn of(settings: &HostSettings) -> Self {
        Self {
            speed: settings.speed,
            volume: settings.volume,
            muted: settings.muted,
            fullscreen: settings.fullscreen,
            frame_skip: settings.frame_skip,
        }
    }
}

/// Whose a key of the page is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum KeyOf {
    /// The interface's: a shortcut, a field, a menu.
    Interface,
    /// The CPC's.
    Cpc,
    /// Its character alone is the CPC's (typed with AltGr).
    CpcCharacter,
}

/// The commands' receiver in the page.
pub struct Target<'a> {
    pub motherboard: &'a mut Motherboard,
    pub debugger: &'a mut DebugServer,
    pub settings: &'a mut HostSettings,
    pub requests: &'a mut Vec<HostRequest>,
    pub csl_running: bool,
    /// What the script playing, or the last one, played.
    pub csl_log: Option<bemu::csl_runner::CslLog>,
    /// What is being recorded (WAV, YM).
    pub recording: (bool, bool),
}

impl CommandTarget for Target<'_> {
    fn motherboard(&self) -> &Motherboard {
        self.motherboard
    }
    fn motherboard_mut(&mut self) -> &mut Motherboard {
        self.motherboard
    }
    fn debugger(&self) -> Option<&DebugServer> {
        Some(self.debugger)
    }
    fn debugger_mut(&mut self) -> Option<&mut DebugServer> {
        Some(self.debugger)
    }
    fn debugger_and_motherboard(&mut self) -> Option<(&mut DebugServer, &mut Motherboard)> {
        Some((self.debugger, self.motherboard))
    }
    fn autorun(&mut self, text: &str) {
        self.debugger.autorun(self.motherboard, text);
    }
    fn when_ready(
        &mut self,
        text: &str,
        inject: Option<bemu::motherboard::PcTrigger>,
    ) -> Result<(), CommandError> {
        self.debugger.when_ready(self.motherboard, text, inject);
        Ok(())
    }
    fn settings(&self) -> Option<&HostSettings> {
        Some(self.settings)
    }
    fn settings_mut(&mut self) -> Option<&mut HostSettings> {
        Some(self.settings)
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
            // the sound the page plays (none without an audio context)
            HostRequest::StartRecording(Recording::Wav, _) => self.motherboard.psg().audio_config().is_some(),
            HostRequest::StartRecording(Recording::Ym, _) => true,
            HostRequest::StopRecording(recording) => self.is_recording(*recording),
            // a video or a series of screenshots would need the page's own recorder
            HostRequest::StartRecording(..) => false,
            HostRequest::SavePrintout => true,
            HostRequest::DebugServer(_) | HostRequest::Quit => false,
            HostRequest::StopCsl => self.csl_running,
            // (a page has no socket)
            HostRequest::LinkHost { .. } | HostRequest::LinkJoin(_) | HostRequest::LinkLeave => false,
            _ => true,
        }
    }
    fn is_recording(&self, recording: Recording) -> bool {
        match recording {
            Recording::Wav => self.recording.0,
            Recording::Ym => self.recording.1,
            _ => false,
        }
    }
    fn has_file_system(&self) -> bool {
        false
    }
    fn csl_running(&self) -> bool {
        self.csl_running
    }
    fn csl_log(&self) -> Option<bemu::csl_runner::CslLog> {
        self.csl_log.clone()
    }
}

impl WebUi {
    pub fn new(settings: HostSettings) -> Self {
        Self {
            gui: Gui::new(),
            bus: CommandBus::default(),
            debugger: bemu::commands::debugger(),
            applied: PageSettings::of(&settings),
            modifier: Modifier::default(),
            presses: Vec::new(),
            held_chord: None,
            settings,
            requests: Vec::new(),
            held: Default::default(),
            cursor: "default",
            page: Vec::new(),
            file_target: None,
            events: Vec::new(),
            modifiers: egui::Modifiers::default(),
            pixels_per_point: 1.0,
            start: js_sys::Date::now(),
            now: 0.0,
            pending_textures: egui::TexturesDelta::default(),
            wav: None,
            ym: false,
            kept: None,
            given: None,
            kept_at: 0.0,
        }
    }

    /// Back to the preferences and the windows the page kept (`text`, a `keep` request's; empty
    /// at its first load), but the preferences of `given`, which its configuration sets. They
    /// are kept from then on.
    pub fn restore(&mut self, text: &str, given: &[&str], motherboard: &mut Motherboard) {
        use bemu::commands::config;
        let kept: serde_json::Value = serde_json::from_str(text).unwrap_or_default();
        let mut target = Target {
            motherboard,
            debugger: &mut self.debugger,
            settings: &mut self.settings,
            requests: &mut self.requests,
            csl_running: false,
            csl_log: None,
            recording: (false, false),
        };
        self.given = Some(config::Given::new(&mut target, given, &kept[PREFERENCES]));
        for note in config::load_preferences(&mut target, &kept[PREFERENCES], given) {
            self.gui.notify(note, true);
        }
        if let Ok(workspace) = serde_json::from_value(kept[WORKSPACE].clone()) {
            self.gui.restore(&workspace);
        }
    }

    pub fn set_pixels_per_point(&mut self, ppp: f32) {
        if ppp > 0.0 {
            self.pixels_per_point = ppp;
        }
    }

    /// A pointer event at (`x`, `y`) CSS pixels of the canvas: "move", "down", "up" or "leave",
    /// `button` 0 (primary), 1 (middle), 2 (secondary). Whether the interface is under it.
    pub fn pointer(&mut self, kind: &str, x: f32, y: f32, button: u8) -> bool {
        // CSS pixels to egui's points: the interface zoom
        let zoom = self.gui.context().zoom_factor();
        let pos = egui::pos2(x / zoom, y / zoom);
        let button = match button {
            1 => egui::PointerButton::Middle,
            2 => egui::PointerButton::Secondary,
            _ => egui::PointerButton::Primary,
        };
        match kind {
            "move" => self.events.push(egui::Event::PointerMoved(pos)),
            "down" | "up" => {
                self.events.push(egui::Event::PointerMoved(pos));
                self.events.push(egui::Event::PointerButton {
                    pos,
                    button,
                    pressed: kind == "down",
                    modifiers: self.modifiers,
                });
            }
            _ => self.events.push(egui::Event::PointerGone),
        }
        // (a beam position asked: the picture is clicked, while the question keeps the keys)
        self.gui.wants_pointer() || (self.gui.wants_keyboard() && !self.gui.wants_beam_position())
    }

    pub fn wheel(&mut self, dx: f32, dy: f32) {
        self.events.push(egui::Event::MouseWheel {
            unit: egui::MouseWheelUnit::Point,
            delta: egui::vec2(-dx, -dy),
            modifiers: self.modifiers,
            phase: egui::TouchPhase::Move,
            source: egui::MouseWheelSource::Unknown,
        });
    }

    /// The page's clipboard, read for the field that has the keyboard (a `readClipboard`
    /// request).
    pub fn paste(&mut self, text: &str) {
        if !text.is_empty() {
            self.events.push(egui::Event::Paste(text.to_owned()));
        }
    }

    /// The page lost the keyboard.
    pub fn release_keys(&mut self) {
        self.modifier.reset();
        self.held_chord = None;
        self.held.clear();
    }

    /// What the shortcuts make of a key pressed: a letter as the layout has it, a digit by its
    /// place.
    fn shortcut(&mut self, code: &str, key: &str, shift: bool) -> Taken {
        let chord_key = match (code.strip_prefix("Digit"), code.strip_prefix("Key")) {
            (Some(digit), _) => ChordKey::named(digit),
            // AltGr types another character than the letter's (the @ of a QWERTZ keyboard's Q):
            // its place then
            (_, Some(place)) => ChordKey::named(key).or_else(|| ChordKey::named(place)),
            _ => ChordKey::named(key),
        };
        let mut typed = key.chars();
        let pressed = KeyPressed {
            key: chord_key,
            shift,
            typed: typed.next().filter(|_| typed.next().is_none()),
            on_picture: bemu::ui::keys_on_picture(self.gui.context()),
            in_field: self.gui.context().egui_wants_keyboard_input(),
            asked: self.gui.asks_chord(),
        };
        self.modifier.take(pressed, &self.settings.shortcuts)
    }

    /// A key of the page: whose it is.
    #[allow(clippy::too_many_arguments)]
    pub fn key(&mut self, code: &str, key: &str, pressed: bool, ctrl: bool, shift: bool, alt: bool, meta: bool) -> KeyOf {
        self.modifiers = egui::Modifiers { alt, ctrl, shift, mac_cmd: meta, command: ctrl || meta };
        // right Alt, the emulator's modifier (AltGraph on some layouts)
        if code == "AltRight" {
            if pressed {
                self.modifier.press();
            } else if self.modifier.release() {
                self.presses.push(Press::Modifier);
            }
            return KeyOf::Interface;
        }
        if pressed && !matches!(key, "Shift" | "Control" | "Alt" | "Meta") {
            match self.shortcut(code, key, shift) {
                Taken::No => {}
                // once a press
                Taken::Chord(_) if self.held_chord.as_deref() == Some(code) => return KeyOf::Interface,
                Taken::Chord(chord) => {
                    self.held_chord = Some(code.to_owned());
                    let on_picture = bemu::ui::keys_on_picture(self.gui.context());
                    // the palette at once: the next keys are its own
                    if !self.gui.asks_chord()
                        && self.settings.shortcuts.command(chord, on_picture) == Some(name!("palette-open"))
                    {
                        self.gui.handle(&HostRequest::Open(bemu::commands::View::Palette));
                    } else {
                        self.presses.push(Press::Chord { chord, on_picture });
                    }
                    return KeyOf::Interface;
                }
                Taken::Dropped => return KeyOf::Interface,
                Taken::Character(c) => {
                    if self.gui.wants_keyboard() {
                        self.events.push(egui::Event::Text(c.to_string()));
                        return KeyOf::Interface;
                    }
                    return KeyOf::CpcCharacter;
                }
            }
        } else if !pressed && self.held_chord.as_deref() == Some(code) {
            self.held_chord = None;
            return KeyOf::Interface;
        }
        let taken = self.gui.wants_keyboard();
        // a field has the keyboard: Ctrl+C, X and V are its own (the page's clipboard)
        if taken && (ctrl || meta) && !shift && !alt {
            let clipboard = match key.to_ascii_lowercase().as_str() {
                "c" => Some(Some(egui::Event::Copy)),
                "x" => Some(Some(egui::Event::Cut)),
                "v" => Some(None),
                _ => None,
            };
            if let Some(event) = clipboard {
                if pressed {
                    match event {
                        Some(event) => self.events.push(event),
                        None => self.page.push(PageRequest::ReadClipboard),
                    }
                }
                return KeyOf::Interface;
            }
        }
        if let Some(egui_key) = egui::Key::from_name(key).or_else(|| egui::Key::from_name(code.trim_start_matches("Key"))) {
            // a key held is pressed again by the browser: a repeat (a field's arrows, Backspace)
            let repeat = pressed && self.held.contains(&egui_key);
            if pressed {
                self.held.insert(egui_key);
            } else {
                self.held.remove(&egui_key);
            }
            self.events.push(egui::Event::Key {
                key: egui_key,
                physical_key: None,
                pressed,
                repeat,
                modifiers: self.modifiers
            });
        }
        if taken && pressed && key.chars().count() == 1 && !ctrl && !meta {
            self.events.push(egui::Event::Text(key.to_owned()));
        }
        if taken { KeyOf::Interface } else { KeyOf::Cpc }
    }

    /// Lay out the interface for a canvas of `size` pixels, running its commands on `target`'s
    /// machine first.
    pub fn frame(
        &mut self,
        size: (u32, u32),
        motherboard: &mut Motherboard,
        csl_running: bool,
        csl_log: Option<bemu::csl_runner::CslLog>,
    ) -> egui::FullOutput {
        self.now = (js_sys::Date::now() - self.start) / 1000.0;
        let mut target = Target {
            motherboard: &mut *motherboard,
            debugger: &mut self.debugger,
            settings: &mut self.settings,
            requests: &mut self.requests,
            csl_running,
            csl_log,
            recording: (self.wav.is_some(), self.ym),
        };
        for press in std::mem::take(&mut self.presses) {
            self.gui.press(press, &target, &mut self.bus);
        }
        self.bus.run(&mut target);
        target.settings.follow_machine(target.motherboard.model().is_plus());
        // what the cards and the drives have to tell, as the desktop's window shows it
        for notice in target.motherboard.take_notices() {
            self.gui.notify(notice, true);
        }
        // egui's points: the device's pixel ratio (given as native) times the interface zoom
        let native = self.pixels_per_point;
        let ppp = native * self.gui.context().zoom_factor();
        let mut viewport = egui::ViewportInfo::default();
        viewport.native_pixels_per_point = Some(native);
        let raw = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(
                egui::Pos2::ZERO,
                egui::vec2(size.0 as f32 / ppp, size.1 as f32 / ppp),
            )),
            viewports: std::iter::once((egui::ViewportId::ROOT, viewport)).collect(),
            time: Some(self.now),
            events: std::iter::once(egui::Event::ModifiersChanged(self.modifiers))
                .chain(std::mem::take(&mut self.events))
                .collect(),
            focused: true,
            ..Default::default()
        };
        let mut output = self.gui.run(raw, &target, &mut self.bus);
        // what egui asks its host: the clipboard and the pointer's shape are the page's
        for command in std::mem::take(&mut output.platform_output.commands) {
            match command {
                egui::OutputCommand::CopyText(text) => self.page.push(PageRequest::CopyText { text }),
                egui::OutputCommand::OpenUrl(open) => self.page.push(PageRequest::OpenUrl { url: open.url }),
                _ => {}
            }
        }
        let cursor = cursor_css(output.platform_output.cursor_icon);
        if cursor != self.cursor {
            self.cursor = cursor;
            self.page.push(PageRequest::Cursor { css: cursor });
        }
        if !self.pending_textures.is_empty() {
            let mut textures = std::mem::take(&mut self.pending_textures);
            textures.append(std::mem::take(&mut output.textures_delta));
            output.textures_delta = textures;
        }
        for FileRequest {
            id,
            title,
            extensions,
            ..
        } in self.gui.take_file_requests()
        {
            let accept = extensions
                .iter()
                .map(|ext| format!(".{ext}"))
                .collect::<Vec<_>>()
                .join(",");
            self.page.push(PageRequest::PickFile {
                id: id.to_owned(),
                title: title.to_owned(),
                accept,
            });
        }
        let zoom = self.gui.context().zoom_factor();
        let selected = self.gui.selected_file();
        // the pointer over the row the keyboard chose is both: the input has the focus too
        let hovered = self
            .gui
            .hovered_file()
            .map(|target| (target, selected.is_some_and(|selected| selected.0 == target.0)));
        let selected = selected.map(|target| (target, true));
        let file_target = hovered.or(selected).map(|((id, extensions, rect), keyboard)| FileTarget {
            keyboard,
            id: id.to_owned(),
            accept: extensions.iter().map(|ext| format!(".{ext}")).collect::<Vec<_>>().join(","),
            x: rect.min.x * zoom,
            y: rect.min.y * zoom,
            width: rect.width() * zoom,
            height: rect.height() * zoom,
        });
        if file_target != self.file_target {
            self.file_target = file_target.clone();
            self.page.push(PageRequest::FileTarget { target: file_target });
        }
        // looked at once a second, given to the page only when it changed (not as it starts)
        if let Some(given) = self.given.as_ref().filter(|_| self.now - self.kept_at >= 1.0) {
            self.kept_at = self.now;
            let text = serde_json::json!({
                PREFERENCES: given.preferences(&mut target),
                WORKSPACE: self.gui.workspace(),
            })
            .to_string();
            if self.kept.as_ref() != Some(&text) && self.kept.replace(text.clone()).is_some() {
                self.page.push(PageRequest::Keep { text });
            }
        }
        let reports: Vec<_> = self.bus.take_reports().collect();
        self.gui.report(reports.into_iter());
        for request in std::mem::take(&mut self.requests) {
            if self.gui.handle(&request) {
                continue;
            }
            let downloads = self.record(&request, motherboard);
            self.page
                .extend(downloads.into_iter().map(|(name, data)| PageRequest::Download { name, data }));
            self.page.extend(match request {
                HostRequest::SaveFile { name, data } => Some(PageRequest::Download { name, data }),
                HostRequest::Screenshot(_) => Some(PageRequest::Screenshot),
                HostRequest::OpenUrl(url) => Some(PageRequest::OpenUrl { url }),
                HostRequest::RunCsl { text, .. } => Some(PageRequest::RunCsl { text }),
                HostRequest::StopCsl => Some(PageRequest::StopCsl),
                HostRequest::PasteClipboard => Some(PageRequest::Paste),
                HostRequest::CopyScreenshot => Some(PageRequest::CopyScreenshot),
                _ => None,
            });
        }
        self.apply();
        output
    }

    /// The recordings and the printout, kept in memory: the files to download.
    fn record(&mut self, request: &HostRequest, motherboard: &mut Motherboard) -> Vec<(String, Vec<u8>)> {
        match request {
            HostRequest::StartRecording(Recording::Wav, _) => {
                if let Some(config) = motherboard.psg().audio_config() {
                    let channels = if config.stereo { 2 } else { 1 };
                    self.wav = Some((Vec::new(), config.sample_rate, channels));
                }
                Vec::new()
            }
            HostRequest::StopRecording(Recording::Wav) => match self.wav.take() {
                Some((samples, rate, channels)) => vec![("bemu.wav".into(), wav(&samples, rate, channels))],
                None => Vec::new(),
            },
            HostRequest::StartRecording(Recording::Ym, _) => {
                motherboard.psg_mut().log_frames(true);
                self.ym = true;
                Vec::new()
            }
            HostRequest::StopRecording(Recording::Ym) => {
                self.ym = false;
                let frames = motherboard.psg_mut().take_logged_frames();
                motherboard.psg_mut().log_frames(false);
                vec![("bemu.ym".into(), bemu::sound_export::ym6(&frames, 50, "bemu"))]
            }
            HostRequest::SavePrintout => {
                let prefix = self.settings.devices.dmp2000_prefix.clone().unwrap_or_else(|| "printout".into());
                motherboard
                    .printer_port()
                    .and_then(|port| port.device())
                    .and_then(|device| device.as_any().downcast_ref::<bemu::dmp2000::Dmp2000>())
                    .map(|printer| printer.files(&prefix))
                    .unwrap_or_default()
            }
            _ => Vec::new(),
        }
    }

    /// The settings the page applies itself.
    fn apply(&mut self) {
        let wanted = PageSettings::of(&self.settings);
        let applied = self.applied;
        if wanted.speed != applied.speed {
            self.page.push(PageRequest::Speed {
                value: match wanted.speed {
                    Speed::Max => f64::INFINITY,
                    Speed::Factor(factor) => f64::from(factor),
                },
            });
        }
        if wanted.volume != applied.volume || wanted.muted != applied.muted {
            self.page.push(PageRequest::Volume {
                volume: f64::from(wanted.volume) / 100.0,
                muted: wanted.muted,
            });
        }
        if wanted.fullscreen != applied.fullscreen {
            self.page.push(PageRequest::Fullscreen { on: wanted.fullscreen });
        }
        if wanted.frame_skip != applied.frame_skip {
            self.page.push(PageRequest::FrameSkip { on: wanted.frame_skip });
        }
        self.applied = wanted;
    }

    /// The page changed the speed (F10, its own controls): the menus follow, nothing to send.
    pub fn page_speed(&mut self, speed: Speed) {
        self.settings.speed = speed;
        self.applied.speed = speed;
    }

    /// The page went in or out of fullscreen (F11, Escape).
    pub fn page_fullscreen(&mut self, on: bool) {
        self.settings.fullscreen = on;
        self.applied.fullscreen = on;
    }

    /// The page's frame skip (its configuration, `setFrameSkip`).
    pub fn page_frame_skip(&mut self, on: bool) {
        self.settings.frame_skip = on;
        self.applied.frame_skip = on;
    }

    /// The page's volume (its own controls).
    pub fn page_volume(&mut self, volume: f64, muted: bool) {
        self.settings.volume = (volume * 100.0).round().clamp(0.0, 100.0) as u8;
        self.settings.muted = muted;
        self.applied.volume = self.settings.volume;
        self.applied.muted = muted;
    }

    /// An output that was not drawn: its texture updates go with the next one.
    pub fn not_drawn(&mut self, output: egui::FullOutput) {
        let mut textures = std::mem::take(&mut self.pending_textures);
        textures.append(output.textures_delta);
        self.pending_textures = textures;
    }

    /// A file the page picked for the command `id`.
    pub fn answer_file(&mut self, id: &str, name: String, data: Vec<u8>) {
        if let Ok(command) = Command::with_arg(id, bemu::commands::Arg::Bytes { name, data }) {
            self.bus.push(command);
        }
    }

    pub fn paused(&self) -> bool {
        self.debugger.paused()
    }
}

/// `samples` (interleaved, -1 to 1) as a 16-bit PCM WAV file: the library's writer.
fn wav(samples: &[f32], rate: u32, channels: u16) -> Vec<u8> {
    bemu::sound_export::wav_bytes(samples, rate, channels)
}

#[cfg(test)]
mod test {
    #[test]
    fn a_wav_has_its_header_and_samples() {
        let file = super::wav(&[0.0, 1.0, -1.0, 0.5], 48_000, 2);
        assert_eq!(&file[..4], b"RIFF");
        assert_eq!(file.len(), 44 + 8);
        assert_eq!(u32::from_le_bytes(file[24..28].try_into().unwrap()), 48_000);
        assert_eq!(i16::from_le_bytes([file[46], file[47]]), 32767);
    }
}

/// The pointer's shape, as CSS names it (the ones the interface uses; the others the arrow).
fn cursor_css(icon: egui::CursorIcon) -> &'static str {
    use egui::CursorIcon::*;
    match icon {
        PointingHand => "pointer",
        Text => "text",
        Crosshair => "crosshair",
        Grab => "grab",
        Grabbing => "grabbing",
        Move => "move",
        NotAllowed | NoDrop => "not-allowed",
        ResizeHorizontal | ResizeColumn | ResizeEast | ResizeWest => "ew-resize",
        ResizeVertical | ResizeRow | ResizeNorth | ResizeSouth => "ns-resize",
        ResizeNeSw | ResizeNorthEast | ResizeSouthWest => "nesw-resize",
        ResizeNwSe | ResizeNorthWest | ResizeSouthEast => "nwse-resize",
        Help => "help",
        Wait => "wait",
        Progress => "progress",
        None => "none",
        _ => "default",
    }
}
