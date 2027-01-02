//! The windows of the interface: each open window is a [`ViewWindow`], its own state with it
//! (a Memory window its address, the symbols window its filter...), made by [`new_window`] from
//! its [`View`] (whose [`ViewInfo`](bemu_commands::commands::ViewInfo) says the rest: title, command,
//! copies, sizing).

use std::any::Any;
use std::collections::{BTreeMap, VecDeque};

use super::code_views::{DisassemblyWindow, Link, MemoryWindow};
use super::views;
use bemu_chips::fdc::FdcDrive;
use bemu_commands::commands::{CommandBus, CommandTarget, View};
use bemu_input::joystick::Joysticks;
use bemu_input::keyboard::CpcKey;

/// What the windows give the machine, read by the host each frame: the simulated joysticks
/// and the virtual keyboard's keys.
#[derive(Default)]
pub struct VirtualInput {
    pub joysticks: Joysticks,
    /// CPC matrix keys held by the virtual keyboard.
    pub(crate) keys_held: Vec<CpcKey>,
    /// The pause button of the GX4000 held (the P key).
    pub(crate) pause: bool,
    /// Ctrl is a mouse modifier while Ctrl-clicking a virtual Shift key, not CPC input.
    pub(crate) ctrl_click: bool,
    /// The Keyboard shortcuts window waits for the chord of this command.
    pub(crate) asked_chord: Option<&'static str>,
    /// The chord pressed.
    pub(crate) chord: Option<bemu_commands::commands::Chord>,
}

/// What a window's content works with.
pub struct Cx<'a> {
    pub target: &'a dyn CommandTarget,
    pub bus: &'a mut CommandBus,
    /// What the window asks of the others (an address to disassemble...): the interface
    /// follows them after the frame.
    pub links: &'a mut Vec<Link>,
    pub input: &'a mut VirtualInput,
    /// What was said since the start, the oldest first.
    pub messages: &'a VecDeque<Message>,
}

/// Something the emulator said (the messages shown on the picture for a few seconds).
#[derive(Clone, Debug, PartialEq)]
pub struct Message {
    pub text: String,
    pub error: bool,
    /// The seconds since the interface started.
    pub at: f64,
}

/// The messages kept.
pub(crate) const MESSAGES: usize = 1000;

impl<'a> Cx<'a> {
    /// The parts most windows need, borrowed apart.
    pub fn parts(&mut self) -> (&'a dyn CommandTarget, &mut CommandBus, &mut Vec<Link>) {
        (self.target, self.bus, self.links)
    }
}

/// An open window: its state, and how it draws.
pub trait ViewWindow: Any {
    fn ui(&mut self, ui: &mut egui::Ui, cx: &mut Cx);
    /// Another window asks it to show `address` (a Memory or Disassembly window).
    fn go_to(&mut self, _address: String) {}
    /// It is closed: what it gave the machine is taken back.
    fn closed(&mut self, _input: &mut VirtualInput) {}
    /// Its pictures are of a context it leaves (a window of the system closed: its context
    /// goes with it, the state stays): they are made again where it draws next.
    fn forget_textures(&mut self) {}
    /// Its own settings, for a workspace (see [`super::workspace`]).
    fn save(&self) -> serde_json::Value {
        serde_json::Value::Null
    }
    /// What the command `id` saves of it (`None`: nothing to save), to be written to `file`.
    fn file(&mut self, _id: &str, _file: &std::path::Path) -> Option<Vec<u8>> {
        None
    }
    /// What it has, written by itself to `file`, its own from now on (`None`: it does not, see
    /// [`Self::file`]).
    #[cfg(not(target_arch = "wasm32"))]
    fn save_as(&mut self, _file: &std::path::Path) -> Option<Result<(), String>> {
        None
    }
    /// The source it has, and gives it another: `text`, of `file`, at a line.
    #[cfg(all(feature = "assembler", not(target_arch = "wasm32")))]
    fn source(&mut self) -> Option<&mut super::source_editor::SourceEditor> {
        None
    }
    #[cfg(all(feature = "assembler", not(target_arch = "wasm32")))]
    fn set_file(&mut self, _file: &std::path::Path, _text: String, _line: Option<usize>) {}
    /// All those it has.
    #[cfg(all(feature = "assembler", not(target_arch = "wasm32")))]
    fn sources(&mut self) -> Vec<&mut super::source_editor::SourceEditor> {
        self.source().into_iter().collect()
    }
    /// Another source is opened: it asks what becomes of the changes it would replace.
    #[cfg(all(feature = "assembler", not(target_arch = "wasm32")))]
    fn open_file(&mut self, file: &std::path::Path, text: String, line: Option<usize>) {
        // (a line of the source being typed: it is where it was moved to)
        let being_typed =
            |source: &&mut super::source_editor::SourceEditor| source.changed && source.is_of(file);
        if let (Some(line), Some(source)) = (line, self.source().filter(being_typed)) {
            source.go =
                Some(super::source_editor::moved(&text, &source.text, line).unwrap_or(line));
            return;
        }
        if !self.source().is_some_and(|source| source.hold(file, &text, line)) {
            self.set_file(file, text, line);
        }
    }
    /// The source that `is` the one wanted is shown, and the definition of `symbol` asked there, its
    /// instruction being at `line` of the program.
    #[cfg(all(feature = "assembler", not(target_arch = "wasm32")))]
    fn seek(
        &mut self,
        is: &dyn Fn(&super::source_editor::SourceEditor) -> bool,
        symbol: &str,
        line: Option<usize>,
    ) {
        if let Some(source) = self.source().filter(|source| is(source)) {
            source.go = line;
            source.seek(symbol, line.is_some());
        }
    }
    /// The part of it that asked to be a window of its own.
    #[cfg(all(feature = "assembler", not(target_arch = "wasm32")))]
    fn leaving(&mut self) -> Option<Box<dyn ViewWindow>> {
        None
    }
    /// Its settings from a workspace.
    fn load(&mut self, _saved: &serde_json::Value) {}
}

/// A window with nothing of its own to remember.
struct Plain(fn(&mut egui::Ui, &mut Cx));

impl ViewWindow for Plain {
    fn ui(&mut self, ui: &mut egui::Ui, cx: &mut Cx) {
        (self.0)(ui, cx)
    }
}

/// A Memory window, its egui ids its own (several share a context on the web).
pub struct Memory {
    id: String,
    pub window: MemoryWindow,
}

impl ViewWindow for Memory {
    fn ui(&mut self, ui: &mut egui::Ui, cx: &mut Cx) {
        super::code_views::memory(ui, cx.target, cx.bus, &mut self.window, cx.links, &self.id);
    }
    fn go_to(&mut self, address: String) {
        self.window.go_to(address);
    }
    fn save(&self) -> serde_json::Value {
        self.window.save()
    }
    fn load(&mut self, saved: &serde_json::Value) {
        self.window.load(saved);
    }
}

pub struct Disassembly {
    id: String,
    pub window: DisassemblyWindow,
}

impl ViewWindow for Disassembly {
    fn ui(&mut self, ui: &mut egui::Ui, cx: &mut Cx) {
        super::code_views::disassembly(ui, cx.target, cx.bus, &mut self.window, cx.links, &self.id);
    }
    fn go_to(&mut self, address: String) {
        self.window.go_to(address);
    }
    fn save(&self) -> serde_json::Value {
        self.window.save()
    }
    fn load(&mut self, saved: &serde_json::Value) {
        self.window.load(saved);
    }
}

impl ViewWindow for super::printer::PrinterWindow {
    fn ui(&mut self, ui: &mut egui::Ui, cx: &mut Cx) {
        super::printer::show(ui, cx.target.motherboard(), self, cx.bus);
    }
    fn forget_textures(&mut self) {
        self.forget_textures();
    }

    fn save(&self) -> serde_json::Value {
        super::printer::PrinterWindow::save(self)
    }

    fn load(&mut self, saved: &serde_json::Value) {
        super::printer::PrinterWindow::load(self, saved);
    }
}

impl ViewWindow for super::screen::ScreenState {
    fn ui(&mut self, ui: &mut egui::Ui, cx: &mut Cx) {
        super::screen::show(ui, cx.target, cx.bus, self);
    }
    fn file(&mut self, id: &str, _file: &std::path::Path) -> Option<Vec<u8>> {
        super::screen::ScreenState::file(self, id)
    }
    fn save(&self) -> serde_json::Value {
        serde_json::to_value(self).unwrap_or_default()
    }
    fn load(&mut self, saved: &serde_json::Value) {
        if let Ok(saved) = serde::Deserialize::deserialize(saved) {
            *self = saved;
        }
    }
    fn forget_textures(&mut self) {
        self.forget_texture();
    }
}

/// Window `copy` of `view`, as it opens.
#[allow(unreachable_patterns)]
pub(crate) fn new_window(view: View, copy: u8) -> Box<dyn ViewWindow> {
    let plain = |draw: fn(&mut egui::Ui, &mut Cx)| -> Box<dyn ViewWindow> { Box::new(Plain(draw)) };
    match view {
        View::Z80 => Box::<views::Z80>::default(),
        View::Stack => plain(views::stack),
        View::Crtc => plain(views::crtc),
        View::GateArray => plain(views::gate_array),
        View::Psg => plain(views::psg),
        View::PlayCity => plain(|ui, cx| super::playcity::show(ui, cx.target.motherboard(), cx.bus)),
        View::Fdc => Box::<views::Fdc>::default(),
        View::MemoryMap => plain(views::memory_map),
        View::Beam => plain(views::beam),
        View::History => Box::<views::History>::default(),
        View::Shortcuts => Box::<super::shortcuts::ShortcutsWindow>::default(),
        View::About => plain(views::about),
        View::Licences => Box::<super::licences::Licences>::default(),
        View::Ppi => plain(|ui, cx| super::chips::ppi(ui, cx.target.motherboard())),
        View::Tape => plain(|ui, cx| super::chips::tape(ui, cx.target.motherboard(), cx.bus)),
        View::Asic => plain(|ui, cx| {
            super::chips::asic(ui, cx.target.motherboard(), cx.bus);
            super::widgets::raw_section(ui, cx.target, &["asic"]);
        }),
        View::Printer => Box::<super::printer::PrinterWindow>::default(),
        View::CslLog => Box::<super::csl_log::CslLogWindow>::default(),
        View::Watch => Box::<super::watch::WatchWindow>::default(),
        View::Preferences => plain(|ui, cx| views::preferences(ui, cx.target, cx.bus)),
        // drawn by the interface itself
        View::Palette => plain(|_, _| {}),
        View::Screen => Box::<super::screen::ScreenState>::default(),
        View::Symbols => Box::<views::Symbols>::default(),
        View::Counters => Box::<super::counters::Counters>::default(),
        View::Breakpoints => Box::<views::Breakpoints>::default(),
        View::Joystick => Box::<views::Joystick>::default(),
        View::Keyboard => Box::<views::Keyboard>::default(),
        View::C4Cpc => plain(|ui, cx| super::c4cpc::show(ui, cx.target.motherboard(), cx.bus)),
        View::XMem => plain(super::xmem::show),
        View::GotekA => plain(|ui, cx| super::gotek::show(ui, cx.target.motherboard(), FdcDrive::A, cx.bus)),
        View::GotekB => plain(|ui, cx| super::gotek::show(ui, cx.target.motherboard(), FdcDrive::B, cx.bus)),
        View::PicoGx => plain(|ui, cx| super::picogx::show(ui, cx.target.motherboard(), cx.bus)),
        View::Multiface => plain(|ui, cx| super::multiface::multiface(ui, cx.target.motherboard(), cx.bus)),
        View::MirageImager => plain(|ui, cx| super::multiface::imager(ui, cx.target.motherboard(), cx.bus)),
        #[cfg(all(feature = "databases", not(target_arch = "wasm32")))]
        View::Demozoo => crate::catalogue_view::demozoo(),
        #[cfg(all(feature = "databases", not(target_arch = "wasm32")))]
        View::Pouet => crate::catalogue_view::pouet(),
        #[cfg(all(feature = "databases", not(target_arch = "wasm32")))]
        View::CpcPower => crate::catalogue_view::cpc_power(),
        #[cfg(all(feature = "databases", not(target_arch = "wasm32")))]
        View::CpcRulez => crate::catalogue_view::cpc_rulez(),
        #[cfg(all(feature = "databases", not(target_arch = "wasm32")))]
        View::Nvg => crate::catalogue_view::nvg(),
        View::Memory => Box::new(Memory {
            id: format!("memory-{copy}"),
            window: MemoryWindow::default(),
        }),
        View::Basic => Box::<super::basic::BasicWindow>::default(),
        View::BasicVariables => Box::<super::basic::BasicVariablesWindow>::default(),
        View::Disc => Box::<super::disc::DiscWindow>::default(),
        View::Compare => Box::<super::compare::CompareWindow>::default(),
        View::Find => Box::<super::find::FindWindow>::default(),
        View::Profile => Box::<super::profile::ProfileWindow>::default(),
        View::Pokes => Box::<super::pokes::PokesWindow>::default(),
        View::Machine => Box::<super::machine::MachineWindow>::default(),
        View::Log => Box::<super::log::LogWindow>::default(),
        View::Monitor => Box::<super::monitor::MonitorWindow>::default(),
        #[cfg(not(target_arch = "wasm32"))]
        View::States => Box::<super::states::StatesWindow>::default(),
        #[cfg(not(target_arch = "wasm32"))]
        View::Media => Box::<super::media::MediaWindow>::default(),
        View::Keys => Box::<super::keys::KeysWindow>::default(),
        View::Sound => Box::<super::sound::SoundWindow>::default(),
        View::Expansions => Box::<super::expansions::ExpansionsWindow>::default(),
        View::Performance => Box::<super::performance::PerformanceWindow>::default(),
        View::Events => Box::<super::events::EventsWindow>::default(),
        #[cfg(all(feature = "assembler", not(target_arch = "wasm32")))]
        View::Assembler => Box::<super::tabs::Tabs<super::assembler::AssemblerWindow>>::default(),
        #[cfg(all(feature = "assembler", not(target_arch = "wasm32")))]
        View::Build => Box::<super::tabs::Tabs<super::build::BuildWindow>>::default(),
        #[cfg(all(feature = "assembler", not(target_arch = "wasm32")))]
        View::Script => Box::<super::tabs::Tabs<super::script::ScriptWindow>>::default(),
        #[cfg(all(feature = "assembler", not(target_arch = "wasm32")))]
        View::BasicEditor => Box::<super::basic_editor::BasicEditorWindow>::default(),
        View::Disassembly => Box::new(Disassembly {
            id: format!("disassembly-{copy}"),
            window: DisassemblyWindow::default(),
        }),
        // demozoo not compiled in: an empty window (View::Demozoo still exists in the enum)
        _ => plain(|_, _| {}),
    }
}

/// The [`View`] in its key's low 6 bits: its place in [`View::ALL`] (64 views at most).
const VIEW_BITS: u16 = 6;
const _: () = assert!(View::ALL.len() <= 1 << VIEW_BITS, "more views than a key's bits hold");

/// The windows of one view at most.
pub(crate) const COPIES: u8 = 8;

/// A window: its view, and which of its windows (0: the first; a view whose
/// [`ViewInfo::copies`](bemu_commands::commands::ViewInfo::copies) opens several, [`COPIES`] at most).
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct ViewKey(u16);

impl ViewKey {
    pub fn of(view: View) -> Self {
        Self::copy(view, 0)
    }
    pub fn copy(view: View, copy: u8) -> Self {
        let index = View::ALL.iter().position(|v| *v == view).unwrap_or(0) as u16;
        Self(index | (u16::from(copy.min(COPIES - 1)) << VIEW_BITS))
    }
    pub fn view(self) -> View {
        View::ALL[usize::from(self.0 & ((1 << VIEW_BITS) - 1))]
    }
    pub(crate) fn copy_number(self) -> u8 {
        (self.0 >> VIEW_BITS) as u8
    }
    /// Its title: the view's, numbered from the second ("Memory 2").
    pub fn title(self) -> String {
        let title = self.view().info().title;
        match self.copy_number() {
            0 => title.to_owned(),
            n => format!("{title} {}", n + 1),
        }
    }
}

/// A window of the interface, whatever it shows: what the hosts know of it. All of them are drawn
/// by [`super::Gui`] from this key, in the main window or in one of the system.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum WindowKey {
    View(ViewKey),
    /// A text to read, by its number.
    Text(u32),
    /// A command asks its argument.
    Question,
    /// What becomes of the changes of a drive's disc, which a command would lose.
    UnsavedDisc,
    /// The same of the disc editor's own disc, bemu being left.
    UnsavedImage,
}

impl From<ViewKey> for WindowKey {
    fn from(key: ViewKey) -> Self {
        Self::View(key)
    }
}

/// The windows' states (kept when a window closes: it opens again as it was), what they asked
/// of the others, and what they give the machine.
#[derive(Default)]
pub struct Windows {
    windows: BTreeMap<ViewKey, Box<dyn ViewWindow>>,
    pub links: Vec<Link>,
    pub input: VirtualInput,
    pub messages: VecDeque<Message>,
    /// The window used last of those a view has several of, by its first one: what a command
    /// about "the" window is for.
    used: BTreeMap<ViewKey, ViewKey>,
}

impl Windows {
    /// The window of `view` used last (the first, if none was).
    pub fn used(&self, view: View) -> ViewKey {
        let first = ViewKey::of(view);
        self.used.get(&first).copied().unwrap_or(first)
    }

    pub fn use_now(&mut self, key: ViewKey) {
        if key.view().info().copies {
            self.used.insert(ViewKey::of(key.view()), key);
        }
    }

    /// The title of the window of `key`: its file's name first, if it has a source of one.
    pub fn title(&mut self, key: ViewKey) -> String {
        #[cfg(all(feature = "assembler", not(target_arch = "wasm32")))]
        if let Some(name) = self.windows.get_mut(&key).and_then(|window| window.source()).and_then(|source| source.name()) {
            return format!("{name} - {}", key.view().info().title);
        }
        key.title()
    }

    /// Whether the window of `key` has a source, or a disc, with changes that no file has.
    pub fn unsaved(&mut self, key: ViewKey) -> bool {
        if key.view() == View::Disc {
            return self.unsaved_disc().is_some();
        }
        #[cfg(all(feature = "assembler", not(target_arch = "wasm32")))]
        if let Some(window) = self.windows.get_mut(&key) {
            return window.sources().iter().any(|source| source.changed);
        }
        let _ = key;
        false
    }

    /// The windows made so far of `view`.
    #[cfg(all(feature = "assembler", not(target_arch = "wasm32")))]
    pub(super) fn sources(&mut self, view: View) -> impl Iterator<Item = (ViewKey, &mut super::source_editor::SourceEditor)> {
        self.windows
            .iter_mut()
            .filter(move |(key, _)| key.view() == view)
            .flat_map(|(key, window)| window.sources().into_iter().map(|source| (*key, source)))
    }

    /// The part of a window of `view` that asked to be a window of its own.
    #[cfg(all(feature = "assembler", not(target_arch = "wasm32")))]
    pub(super) fn leaving(&mut self, view: View) -> Option<Box<dyn ViewWindow>> {
        self.windows.iter_mut().filter(|(key, _)| key.view() == view).find_map(|(_, window)| window.leaving())
    }

    #[cfg(all(feature = "assembler", not(target_arch = "wasm32")))]
    pub(super) fn put(&mut self, key: ViewKey, window: Box<dyn ViewWindow>) {
        self.windows.insert(key, window);
    }

    /// The sources a source being assembled may include are written first, as asked.
    #[cfg(all(feature = "assembler", not(target_arch = "wasm32")))]
    fn save_others(&mut self, view: View) -> bool {
        if !self.sources(view).any(|(_, source)| source.save_others) {
            return false;
        }
        let kept: Vec<String> = self
            .sources(view)
            .filter(|(_, source)| !source.save_others)
            .filter_map(|(_, source)| (!source.save_now()).then(|| source.name().unwrap_or_default()))
            .collect();
        for (_, source) in self.sources(view) {
            if std::mem::take(&mut source.save_others) && !kept.is_empty() {
                source.warn(format!("Assembled without the changes of {}: it could not be saved", kept.join(", ")));
            }
        }
        true
    }
    /// The window of `key`, made when it first opens.
    pub fn get(&mut self, key: ViewKey) -> &mut dyn ViewWindow {
        self.windows
            .entry(key)
            .or_insert_with(|| new_window(key.view(), key.copy_number()))
            .as_mut()
    }

    /// The Compare states window (made when it first opens).
    pub(crate) fn compare(&mut self) -> &mut super::compare::CompareWindow {
        let window: &mut dyn Any = self
            .windows
            .entry(ViewKey::of(View::Compare))
            .or_insert_with(|| new_window(View::Compare, 0))
            .as_mut();
        window.downcast_mut().expect("the Compare states window")
    }

    /// The disc editor (made when it first opens).
    pub(crate) fn disc(&mut self) -> &mut super::disc::DiscWindow {
        let window: &mut dyn Any = self.get(ViewKey::of(View::Disc));
        window.downcast_mut().expect("the disc editor")
    }

    /// The disc opened in the disc editor, when no file has its changes.
    pub(super) fn unsaved_disc(&mut self) -> Option<&mut super::disc_desk::Desk> {
        let window: &mut dyn Any = self.windows.get_mut(&ViewKey::of(View::Disc))?.as_mut();
        window.downcast_mut::<super::disc::DiscWindow>()?.unsaved()
    }

    /// The Assembler window (made when it first opens).
    #[cfg(all(test, feature = "assembler", not(target_arch = "wasm32")))]
    pub(super) fn assembler(&mut self, key: ViewKey) -> &mut super::assembler::AssemblerWindow {
        let window: &mut dyn Any = self.get(key);
        window.downcast_mut::<super::tabs::Tabs<_>>().expect("the Assembler window").shown()
    }

    /// The bndbuild window (made when it first opens).
    #[cfg(all(feature = "assembler", not(target_arch = "wasm32")))]
    pub(super) fn build(&mut self, key: ViewKey) -> &mut super::build::BuildWindow {
        let window: &mut dyn Any = self.get(key);
        window.downcast_mut::<super::tabs::Tabs<_>>().expect("the bndbuild window").shown()
    }

    /// The BASIC window (made when it first opens).
    #[cfg(all(feature = "assembler", not(target_arch = "wasm32")))]
    pub(super) fn basic(&mut self) -> &mut super::basic::BasicWindow {
        let window: &mut dyn Any = self.get(ViewKey::of(View::Basic));
        window.downcast_mut().expect("the BASIC window")
    }

    /// The settings of the windows made so far (open or closed since), for a workspace.
    pub fn saved(&self) -> Vec<(ViewKey, serde_json::Value)> {
        self.windows
            .iter()
            .map(|(key, window)| (*key, window.save()))
            .collect()
    }

    /// The window of `key` as it first opens (a new window, not the last one closed).
    pub fn reset(&mut self, key: ViewKey) -> &mut dyn ViewWindow {
        self.windows.remove(&key);
        self.get(key)
    }

    /// The window of `key` was closed.
    pub fn closed(&mut self, key: ViewKey) {
        // made if it never drew: what it gives the machine may have been set from outside
        let window = self
            .windows
            .entry(key)
            .or_insert_with(|| new_window(key.view(), key.copy_number()));
        window.closed(&mut self.input);
        window.forget_textures();
    }

    /// The window of `key` draws in another context from now on (docked, undocked).
    pub fn moved(&mut self, key: ViewKey) {
        if let Some(window) = self.windows.get_mut(&key) {
            window.forget_textures();
        }
    }

    /// The window of `key` was made (for the tests).
    #[cfg(test)]
    pub fn has(&self, key: ViewKey) -> bool {
        self.windows.contains_key(&key)
    }

    /// The state of the window of `key`, as its type (for the tests).
    #[cfg(test)]
    pub fn state<T: ViewWindow>(&mut self, key: ViewKey) -> Option<&T> {
        let window: &dyn Any = self.windows.get(&key)?.as_ref();
        window.downcast_ref()
    }

    /// Draw the content of the window of `key`.
    pub fn contents(
        &mut self,
        key: ViewKey,
        ui: &mut egui::Ui,
        target: &dyn CommandTarget,
        bus: &mut CommandBus,
    ) {
        let window = self
            .windows
            .entry(key)
            .or_insert_with(|| new_window(key.view(), key.copy_number()));
        let mut cx = Cx {
            target,
            bus,
            links: &mut self.links,
            input: &mut self.input,
            messages: &self.messages,
        };
        let queued = cx.bus.queued();
        window.ui(ui, &mut cx);
        // a click in it, or a key that asked something of it
        let queued = cx.bus.queued() > queued;
        let clicked = ui.ui_contains_pointer() && ui.input(|i| i.pointer.any_released());
        if clicked || queued && ui.input(|i| !i.events.is_empty()) {
            self.use_now(key);
        }
        #[cfg(all(feature = "assembler", not(target_arch = "wasm32")))]
        if self.save_others(key.view()) {
            ui.ctx().request_repaint();
        }
    }
}

/// The texts of a window sized to its content are not wrapped to its width: the content's size is
/// its own, and says the window's. Those of a window `resizable` by the user are.
pub(super) fn keep_lines(ui: &mut egui::Ui, resizable: bool) {
    if !resizable {
        ui.style_mut().wrap_mode = Some(egui::TextWrapMode::Extend);
    }
}

/// The button at the top of a window out of the main one's arrangement: clicked, it is docked.
pub(crate) fn dock_button(ui: &mut egui::Ui) -> bool {
    ui.small_button("Dock")
        .on_hover_text("Put this window beside the CPC's picture; drag its tab to arrange it")
        .clicked()
}
