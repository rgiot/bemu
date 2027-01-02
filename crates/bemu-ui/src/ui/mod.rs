//! The user interface drawn over the picture (egui): the menu bar made from the command
//! registry, the command palette, the questions the commands ask, and the debugger's windows.
//!
//! Nothing here changes the machine: every item, button and field queues a
//! [`Command`](bemu_commands::commands::Command) on the [`CommandBus`], which the host runs between two
//! frames. The interface reads the machine through the [`CommandTarget`] to show the check
//! marks, the greyed items and the debugger's windows.
//!
//! The same code runs in the window (`frontend/winit_gpu.rs`, egui-winit for the input) and in
//! the web page (`bemu-web/`, its input forwarded from the page): [`Gui::run`] takes egui's input and
//! gives what to draw, [`Painter`] draws it with wgpu after the picture.

mod arcade_stick;
mod basic;
mod basic_arrows;
mod basic_changes;
mod breakpoints;
mod chips;
mod code_views;
mod cpc_keyboard;
#[cfg(all(feature = "assembler", not(target_arch = "wasm32")))]
mod assembler;
#[cfg(all(feature = "assembler", not(target_arch = "wasm32")))]
mod build;
mod completion;
mod counters;
#[cfg(all(feature = "assembler", not(target_arch = "wasm32")))]
mod script;
#[cfg(all(feature = "assembler", not(target_arch = "wasm32")))]
mod basic_editor;
#[cfg(all(feature = "assembler", not(target_arch = "wasm32")))]
mod source_breaks;
#[cfg(all(feature = "assembler", not(target_arch = "wasm32")))]
mod source_editor;
#[cfg(all(feature = "assembler", not(target_arch = "wasm32")))]
mod tabs;
mod compare;
mod find;
mod gx_pad;
mod csl_log;
mod monitor;
mod catart;
mod disc;
mod disc_desk;
mod disc_viewer;
mod dock;
mod events;
mod expansions;
mod expressions;
mod files;
pub use files::{last_folder, set_last_folder};
mod heat;
mod keys;
mod licences;
mod listing;
mod log;
mod loops;
mod machine;
#[cfg(not(target_arch = "wasm32"))]
mod media;
#[cfg(feature = "native-dialogs")]
mod native_dialog;
pub(crate) mod marquee;
mod menu;
mod menu_keys;
mod paging;
mod paint;
mod palette;
mod c4cpc;
mod gotek;
mod xmem;
mod picogx;
#[cfg(any(feature = "ext-c4cpc", feature = "ext-picogx", feature = "ext-gotek"))]
mod card_browser;
mod multiface;
mod playcity;
mod performance;
mod printer;
mod pokes;
mod profile;
mod prompt;
mod psg;
mod pixels;
mod screen;
mod shortcuts;
mod sound;
#[cfg(not(target_arch = "wasm32"))]
mod states;
mod theme;
mod views;
mod watch;
pub(crate) mod widgets;
pub mod window;
pub mod workspace;

pub use menu::{MenuAction, SystemItem};
pub use paint::Painter;

use std::collections::{BTreeMap, BTreeSet, VecDeque};

use bemu_commands::commands::{
    self, Arg, ArgKind, Arrange, CommandBus, CommandError, CommandTarget, HostRequest, Report, View,
};
use bemu_input::joystick::Joysticks;
use bemu_input::keyboard::CpcKey;
use window::{ViewKey, Windows, COPIES};
pub use window::WindowKey;

/// A file the host is asked to pick (a web page opens its file chooser): the command `id` then
/// runs with it.
#[derive(Clone, Debug, PartialEq)]
pub struct FileRequest {
    pub id: &'static str,
    pub title: &'static str,
    /// A file to write (a download), else to read.
    pub save: bool,
    pub extensions: &'static [&'static str],
    pub default_name: &'static str,
}

const HOVERED_FILE: &str = "hovered-file";
const SELECTED_FILE: &str = "selected-file";

type FileTarget = (&'static str, &'static [&'static str], egui::Rect);

/// The menu item under the pointer opens a file chooser: [`Gui::hovered_file`].
fn hover_file(
    ctx: &egui::Context,
    id: &'static str,
    extensions: &'static [&'static str],
    rect: egui::Rect,
) {
    ctx.data_mut(|data| data.insert_temp(egui::Id::unique(HOVERED_FILE), (id, extensions, rect)));
}

/// The palette's row chosen by the keyboard opens a file chooser: [`Gui::selected_file`].
fn select_file(
    ctx: &egui::Context,
    id: &'static str,
    extensions: &'static [&'static str],
    rect: egui::Rect,
) {
    ctx.data_mut(|data| data.insert_temp(egui::Id::unique(SELECTED_FILE), (id, extensions, rect)));
}

/// A message shown for a while at the bottom of the picture.
struct Toast {
    text: String,
    error: bool,
    until: f64,
}

/// A text the host shows, in a window.
struct ShownText {
    number: u32,
    title: String,
    text: String,
}

/// Where a window is drawn.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Place {
    /// Beside the picture, a tab of the main window.
    Docked,
    /// Over the picture, inside the main window.
    Inside,
    /// A window of the system.
    System,
}

/// The user interface's state.
pub struct Gui {
    ctx: egui::Context,
    palette: Option<palette::Palette>,
    prompt: Option<prompt::Prompt>,
    /// The command that waits to know what becomes of a disc's changes.
    losing: Option<bemu_commands::commands::Losing>,
    /// The end was asked, and waits for what becomes of the changes of the disc editor's own disc.
    quitting: bool,
    /// The end, that disc being saved or given up.
    quit: bool,
    views: BTreeSet<ViewKey>,
    windows: Windows,
    texts: Vec<ShownText>,
    /// The texts shown since the start.
    texts_shown: u32,
    toasts: VecDeque<Toast>,
    /// A long task's progress (a video being encoded): its text and how far it is, from 0 to 1.
    progress: Option<(String, f32)>,
    file_requests: Vec<FileRequest>,
    /// The windows docked around the picture.
    dock: dock::Dock,
    /// The main window has the whole screen.
    fullscreen: bool,
    /// The windows docked because the main one has the whole screen (a window of the system
    /// would be behind it): they have their own again when it has not.
    fullscreen_docked: BTreeSet<ViewKey>,
    /// The last click was on the picture, not in a window docked beside it or over it: the
    /// keys are the CPC's.
    keys_on_picture: bool,
    /// Where the CPC's picture goes, in points (`None`: hidden behind a docked window).
    picture: Option<egui::Rect>,
    /// The machine was paused at the last frame: a pause (the button, F8, a breakpoint) shows
    /// the Disassembly window.
    was_paused: bool,
    /// When the pointer was last used (moved, clicked, scrolled): in fullscreen the bars hide
    /// [`BARS_HIDE_S`] after it.
    pointer_seen: f64,
    /// The windows are windows of the system (the desktop), each with its own context, not windows
    /// drawn inside the main one (the web page): see [`Gui::place`].
    native_views: bool,
    contexts: BTreeMap<WindowKey, egui::Context>,
    /// The menus are in the system's own menu bar (macOS), not in the window.
    system_menu: bool,
    /// The windows to bring to the front: the embedded ones at the next frame, the system's
    /// by the host ([`Self::take_focus_requests`]).
    focus: Vec<WindowKey>,
    /// Where the windows of the system are (as the host last said, or a workspace).
    geometries: BTreeMap<ViewKey, workspace::Geometry>,
    /// The size each window's content last wanted (points): it opens at it next time.
    fitted: BTreeMap<ViewKey, [f32; 2]>,
    /// The files dropped on the window that a window of the interface took (not opened).
    claimed_drops: Vec<std::path::PathBuf>,
    /// Files dragged out of a window of the system, let go where the host is to say (on the
    /// CPC's picture: loaded): see [`Gui::take_drag_out`].
    drag_out: Option<DragOut>,
    /// A beam position asked: the one under the pointer on the picture, and the one clicked
    /// (line, NOP), from the host ([`Gui::beam_hovered`], [`Gui::beam_picked`]).
    beam_hovered: Option<(usize, usize)>,
    beam_picked: Option<(usize, usize)>,
    /// What the windows save (the file, its bytes), written by the host.
    files: Vec<(String, Vec<u8>)>,
    /// The pointer's button that picked a beam position is still held: not the CPC's.
    pick_held: bool,
}

/// Files dragged out of a window of the system.
pub struct DragOut {
    pub view: WindowKey,
    /// Where they were let go, in the window's points (outside it).
    pub pos: egui::Pos2,
    /// Their name and bytes (an AMSDOS file, header included).
    pub files: Vec<(String, Vec<u8>)>,
}

impl DragOut {
    /// What loads them in memory.
    pub fn commands(&self) -> Vec<commands::Command> {
        load_commands(&self.files)
    }
}

fn load_commands(files: &[(String, Vec<u8>)]) -> Vec<commands::Command> {
    files
        .iter()
        .filter_map(|(name, data)| {
            commands::Command::with_arg(id!("load-file"), Arg::Bytes { name: name.clone(), data: data.clone() }).ok()
        })
        .collect()
}

const NATIVE_VIEW: &str = "native-view";
const CLAIMED_DROPS: &str = "claimed-drops";
const DRAG_OUT: &str = "drag-out";
const PICTURE: &str = "picture-rect";
const SHORTCUTS: &str = "shortcuts";
const KEYS_ON_PICTURE: &str = "keys-on-picture";

/// Whether the keyboard is on the CPC's picture in the window of `ctx`: the function keys are
/// the CPC's there, the commands' elsewhere.
pub fn keys_on_picture(ctx: &egui::Context) -> bool {
    ctx.data(|data| data.get_temp(egui::Id::unique(KEYS_ON_PICTURE))).unwrap_or(false)
}

/// The place of the picture in the target's pixels (x, y, width, height), nothing when it is
/// hidden: see [`Gui::picture_rect`].
pub fn pixels(picture: Option<egui::Rect>, pixels_per_point: f32) -> [f32; 4] {
    picture.map_or([0.0; 4], |rect| {
        [rect.min.x, rect.min.y, rect.width(), rect.height()].map(|points| points * pixels_per_point)
    })
}

/// Whether the pointer is over a window drawn over the picture and the docked ones.
fn over_window(ctx: &egui::Context) -> bool {
    ctx.input(|i| i.pointer.interact_pos())
        .and_then(|pos| ctx.layer_id_at(pos))
        .is_some_and(|layer| layer.order != egui::Order::Background)
}

/// Whether the pointer is over the interface (a bar, a window, a docked one), not the CPC's
/// picture nor out of the window.
pub fn over_interface(ctx: &egui::Context) -> bool {
    let Some(pos) = ctx.input(|i| i.pointer.interact_pos()) else {
        return false;
    };
    let picture = ctx.data(|data| data.get_temp::<Option<egui::Rect>>(egui::Id::unique(PICTURE)));
    over_window(ctx) || !picture.flatten().is_some_and(|picture| picture.contains(pos))
}

type DraggedFiles = (Vec<(String, Vec<u8>)>, Option<egui::Pos2>);

/// Whether `ctx` is a debugger's window of the system's (its own window: what is dropped on it
/// is its).
fn in_native_view(ctx: &egui::Context) -> bool {
    ctx.data(|data| data.get_temp::<bool>(egui::Id::unique(NATIVE_VIEW))).unwrap_or(false)
}

/// A window took `path`, dropped on it: it is not opened as a medium.
fn claim_drop(ctx: &egui::Context, path: std::path::PathBuf) {
    ctx.data_mut(|data| {
        data.get_temp_mut_or_default::<Vec<std::path::PathBuf>>(egui::Id::unique(CLAIMED_DROPS))
            .push(path)
    });
}

/// Files dragged out of a window, let go at `pos`: loaded in memory when that is on the CPC's
/// picture.
fn drag_out(ctx: &egui::Context, files: Vec<(String, Vec<u8>)>, pos: Option<egui::Pos2>) {
    ctx.data_mut(|data| data.insert_temp::<DraggedFiles>(egui::Id::unique(DRAG_OUT), (files, pos)));
}

fn take_temp<T: Clone + Default + Send + Sync + 'static>(ctx: &egui::Context, name: &str) -> Option<T> {
    ctx.data_mut(|data| data.remove_temp::<T>(egui::Id::unique(name)))
}

/// A window of the system: its key, title and context (see [`Gui::native_views`]).
#[derive(Clone)]
pub struct NativeView {
    pub key: WindowKey,
    pub title: String,
    /// Sized by the user from this size (points), else to its content.
    pub resizable: Option<[f32; 2]>,
    /// Where it was (a workspace): the host opens it there.
    pub geometry: Option<workspace::Geometry>,
    /// The size its content wanted last time (points): the host opens it so, not to resize it
    /// once its content is measured.
    pub size_hint: Option<[f32; 2]>,
    /// A question: it stays over the main window, at this place of it.
    pub over_main: Option<egui::Align2>,
    /// It has changes that no file has.
    pub edited: bool,
    pub ctx: egui::Context,
}

/// Where egui keeps the window of `key` drawn inside the main one.
fn area_of(key: WindowKey) -> egui::Id {
    match key {
        WindowKey::View(key) => egui::Id::unique(key.title()),
        key => egui::Id::unique(("window", key)),
    }
}

fn new_context() -> egui::Context {
    let ctx = egui::Context::default();
    // the arrows and the like the interface's font has not: those of the font of the code
    let mut fonts = egui::FontDefinitions::default();
    let code = fonts.families.get(&egui::FontFamily::Monospace).cloned().unwrap_or_default();
    let its = fonts.families.entry(egui::FontFamily::Proportional).or_default();
    let more: Vec<_> = code.into_iter().filter(|font| !its.contains(font)).collect();
    its.extend(more);
    ctx.set_fonts(fonts);
    ctx.set_theme(egui::Theme::Dark);
    ctx.global_style_mut(|style| {
        style.interaction.tooltip_delay = 0.4;
    });
    ctx
}

impl Default for Gui {
    fn default() -> Self {
        Self::new()
    }
}

impl Gui {
    pub fn new() -> Self {
        licences::preload();
        let ctx = new_context();
        Self {
            ctx,
            palette: None,
            prompt: None,
            losing: None,
            quitting: false,
            quit: false,
            views: BTreeSet::new(),
            windows: Windows::default(),
            texts: Vec::new(),
            texts_shown: 0,
            toasts: VecDeque::new(),
            progress: None,
            file_requests: Vec::new(),
            dock: dock::Dock::default(),
            fullscreen: false,
            fullscreen_docked: BTreeSet::new(),
            keys_on_picture: true,
            picture: None,
            pointer_seen: 0.0,
            was_paused: false,
            native_views: false,
            contexts: BTreeMap::new(),
            system_menu: false,
            focus: Vec::new(),
            geometries: BTreeMap::new(),
            fitted: BTreeMap::new(),
            claimed_drops: Vec::new(),
            drag_out: None,
            beam_hovered: None,
            beam_picked: None,
            files: Vec::new(),
            pick_held: false,
        }
    }

    /// Where the window of the system of view `key` is now (the host says, each frame).
    pub fn note_geometry(&mut self, key: WindowKey, geometry: workspace::Geometry) {
        if let WindowKey::View(key) = key {
            self.geometries.insert(key, geometry);
        }
    }

    /// The workspace: the windows open, where they are, their settings (and those of the
    /// windows closed during the session, for when they open again).
    pub fn workspace(&self) -> workspace::Workspace {
        let mut keys: BTreeMap<ViewKey, serde_json::Value> =
            self.windows.saved().into_iter().collect();
        for key in &self.views {
            keys.entry(*key).or_default();
        }
        let windows = keys
            .into_iter()
            .filter(|(key, _)| key.view() != View::Palette)
            .map(|(key, settings)| workspace::SavedWindow {
                view: key.view().info().command.to_owned(),
                copy: key.copy_number(),
                open: self.views.contains(&key),
                geometry: self.geometries.get(&key).copied(),
                fitted: self.fitted.get(&key).copied(),
                settings,
            })
            .collect();
        // (the windows docked for the time of a fullscreen are windows of the system)
        let dock = self.dock.save_without(|key| self.fullscreen_docked.contains(&key));
        workspace::Workspace { windows, dock, ..Default::default() }
    }

    /// Back to a workspace: its windows opened again where they were, as they were.
    pub fn restore(&mut self, saved: &workspace::Workspace) {
        self.dock = dock::Dock::load(&saved.dock);
        for window in &saved.windows {
            let Some(view) = View::opened_by(&window.view) else {
                continue;
            };
            if view == View::Palette || (window.copy > 0 && !view.info().copies) {
                continue;
            }
            let key = ViewKey::copy(view, window.copy);
            if !window.settings.is_null() {
                self.windows.get(key).load(&window.settings);
            }
            if let Some(geometry) = window.geometry {
                self.geometries.insert(key, geometry);
            }
            if let Some(fitted) = window.fitted {
                self.fitted.insert(key, fitted);
            }
            if window.open {
                self.views.insert(key);
            }
        }
    }

    /// Open the windows as windows of the system (a host that can open several).
    pub fn set_native_views(&mut self, native: bool) {
        self.native_views = native;
    }

    /// The host shows the menus in the system's menu bar ([`Self::system_menus`]): the window has none.
    pub fn set_system_menu(&mut self, system: bool) {
        self.system_menu = system;
    }

    /// The menus as they are now, for the system's menu bar.
    pub fn system_menus(&mut self, target: &dyn CommandTarget) -> Vec<SystemItem> {
        let windows = self.menu_windows();
        menu::system(&self.ctx, target, &windows)
    }

    /// An item of the system's menus was chosen.
    pub fn run_menu(&mut self, action: MenuAction, bus: &mut CommandBus) {
        match action {
            MenuAction::Command(id, arg) => bus.push_with(id, arg.map(Arg::Text)),
            MenuAction::Window(action) => self.window_action(action),
        }
    }

    /// The windows the Window menu lists: all but the questions.
    fn menu_windows(&mut self) -> Vec<(WindowKey, String)> {
        let mut windows = self.open_windows();
        windows.retain(|key| self.over_main(*key).is_none());
        windows.into_iter().map(|key| (key, self.title(key))).collect()
    }

    fn window_action(&mut self, action: menu::WindowAction) {
        match action {
            menu::WindowAction::Focus(WindowKey::View(key)) => self.open(key),
            menu::WindowAction::Focus(key) => self.focus.push(key),
            menu::WindowAction::CloseAll => {
                for (key, _) in self.menu_windows() {
                    self.close_view(key);
                }
            }
        }
    }

    /// The windows open, whatever they show. One that is not listed here is drawn nowhere.
    fn open_windows(&self) -> Vec<WindowKey> {
        let views = self.views.iter().copied().map(WindowKey::View);
        let texts = self.texts.iter().map(|text| WindowKey::Text(text.number));
        // (one question at a time: Save as asks its file)
        let question = if self.prompt.is_some() {
            Some(WindowKey::Question)
        } else if self.losing.is_some() {
            Some(WindowKey::UnsavedDisc)
        } else {
            self.quitting.then_some(WindowKey::UnsavedImage)
        };
        views.chain(texts).chain(question).collect()
    }

    /// Where the window of `key` is drawn: the one place that says it, for all of them.
    fn place(&self, key: WindowKey) -> Place {
        match key {
            WindowKey::View(key) if self.dock.has(key) => Place::Docked,
            _ if !self.native_views => Place::Inside,
            WindowKey::View(_) => Place::System,
            // (one of the system would be behind the main one, which has the whole screen)
            _ if self.fullscreen => Place::Inside,
            _ => Place::System,
        }
    }

    fn title(&mut self, key: WindowKey) -> String {
        match key {
            WindowKey::View(key) => self.windows.title(key),
            WindowKey::Text(number) => self.text(number).map_or(String::new(), |text| text.title.clone()),
            WindowKey::Question => self.prompt.as_ref().map_or("", |prompt| prompt.title()).to_owned(),
            WindowKey::UnsavedDisc | WindowKey::UnsavedImage => "Disc not saved".to_owned(),
        }
    }

    fn text(&self, number: u32) -> Option<&ShownText> {
        self.texts.iter().find(|text| text.number == number)
    }

    /// Sized by the user from this size (points), else to its content.
    fn resizable(&self, key: WindowKey) -> Option<[f32; 2]> {
        match key {
            WindowKey::View(key) => key.view().info().resizable,
            WindowKey::Text(_) => Some([460.0, 440.0]),
            WindowKey::Question if self.prompt.as_ref().is_some_and(prompt::Prompt::browses) => Some([480.0, 460.0]),
            _ => None,
        }
    }

    /// Where a question is on the main window (`None`: a window that is no question).
    fn over_main(&self, key: WindowKey) -> Option<egui::Align2> {
        match key {
            WindowKey::View(_) | WindowKey::Text(_) => None,
            // a position on the picture is clicked there: the question keeps out of its way
            WindowKey::Question if self.prompt.as_ref().is_some_and(prompt::Prompt::asks_beam) => {
                Some(egui::Align2::RIGHT_BOTTOM)
            }
            _ => Some(egui::Align2::CENTER_CENTER),
        }
    }

    /// The windows open that are windows of the system: the host opens one for each (and closes
    /// the others), then runs [`Self::run_view`] with its input.
    pub fn native_views(&mut self) -> Vec<NativeView> {
        let mut open = self.open_windows();
        open.retain(|key| self.place(*key) == Place::System);
        self.contexts.retain(|key, _| open.contains(key));
        open.into_iter()
            .map(|key| {
                let (geometry, size_hint, edited) = match key {
                    WindowKey::View(key) => {
                        (self.geometries.get(&key).copied(), self.fitted.get(&key).copied(), self.windows.unsaved(key))
                    }
                    _ => (None, Some([460.0, 110.0]), false),
                };
                NativeView {
                    key,
                    title: self.title(key),
                    resizable: self.resizable(key),
                    geometry,
                    size_hint,
                    over_main: self.over_main(key),
                    edited,
                    ctx: self.contexts.entry(key).or_insert_with(new_context).clone(),
                }
            })
            .collect()
    }

    /// What the windows asked of the others (`Windows::links`): the Memory or
    /// Disassembly window (the first, or a new one) at the address, open and in front.
    fn follow_links(&mut self) {
        #[cfg(all(feature = "assembler", not(target_arch = "wasm32")))]
        self.tabs_leaving();
        for link in std::mem::take(&mut self.windows.links) {
            let copy = if link.new {
                match self.free_copy(link.view) {
                    Some(copy) => copy,
                    None => continue,
                }
            } else {
                0
            };
            let key = ViewKey::copy(link.view, copy);
            let window = if link.new {
                self.windows.reset(key)
            } else {
                self.windows.get(key)
            };
            window.go_to(widgets::fmt::address(link.address));
            self.open_copy(link.view, copy);
        }
    }

    /// The first window number of `view` not open (`None`: [`COPIES`] are).
    fn free_copy(&mut self, view: View) -> Option<u8> {
        (0..COPIES).find(|&copy| {
            let key = ViewKey::copy(view, copy);
            // (one closed with changes not saved keeps them)
            !self.views.contains(&key) && !self.windows.unsaved(key)
        })
    }

    /// The window for `file`: the one that has it, else one with a source nobody typed, else the
    /// one used last.
    #[cfg(all(feature = "assembler", not(target_arch = "wasm32")))]
    fn window_for(&mut self, view: View, file: &std::path::Path) -> ViewKey {
        let has = |windows: &mut Windows, is: &dyn Fn(&source_editor::SourceEditor) -> bool| {
            windows.sources(view).find(|(_, source)| is(source)).map(|(key, _)| key)
        };
        let known = has(&mut self.windows, &|source| source.is_of(file));
        if let Some(key) = known.or_else(|| has(&mut self.windows, &|source| source.is_blank())) {
            return key;
        }
        let used = self.windows.used(view);
        let open = |key: &ViewKey| self.views.contains(key);
        if open(&used) {
            return used;
        }
        (0..COPIES).map(|copy| ViewKey::copy(view, copy)).find(open).unwrap_or(used)
    }

    /// The line of a symbol's instruction is shown, `at`, and its definition asked to cpclib-lsp from
    /// there; or from the first of `files` there is, else from the source shown.
    #[cfg(all(feature = "assembler", not(target_arch = "wasm32")))]
    fn show_definition(&mut self, symbol: &str, files: &[String], at: Option<&(String, usize)>) {
        use bemu_base::source_lines::is_file;
        let line = |file: &String| at.and_then(|(of, line)| (of == file).then_some(*line));
        for file in at.map(|(file, _)| file).into_iter().chain(files) {
            let is = |source: &source_editor::SourceEditor| is_file(file, source.path());
            let open = self.windows.sources(View::Assembler).find(|(_, source)| is(source)).map(|(key, _)| key);
            let key = match (open, std::fs::read(file)) {
                (Some(key), _) => key,
                (None, Ok(bytes)) => {
                    let text = String::from_utf8_lossy(&bytes).into_owned();
                    let file = file.into();
                    self.handle(&HostRequest::OpenSource { view: View::Assembler, file, text, line: None });
                    self.windows.used(View::Assembler)
                }
                _ => continue,
            };
            self.open(key);
            self.windows.use_now(key);
            self.windows.get(key).seek(&is, symbol, line(file));
            return;
        }
        let key = self.windows.used(View::Assembler);
        self.open(key);
        self.windows.get(key).seek(&|_| true, symbol, None);
    }

    /// The language server chosen for a source is that of the others.
    #[cfg(all(feature = "assembler", not(target_arch = "wasm32")))]
    fn same_server(&mut self, view: View) {
        let chosen = self.windows.sources(view).find_map(|(_, source)| source.server_program().map(ToOwned::to_owned));
        let Some(program) = chosen else { return };
        for (_, source) in self.windows.sources(view).filter(|(_, source)| source.server_program().is_none()) {
            source.set_server(&program);
        }
    }

    /// The tabs that asked for a window of their own have one.
    #[cfg(all(feature = "assembler", not(target_arch = "wasm32")))]
    fn tabs_leaving(&mut self) {
        for view in [View::Assembler, View::Build, View::Script] {
            // (all its windows open: the tab stays where it is)
            let Some(copy) = self.free_copy(view) else { continue };
            let Some(window) = self.windows.leaving(view) else { continue };
            let key = ViewKey::copy(view, copy);
            self.windows.put(key, window);
            self.open(key);
            self.windows.use_now(key);
        }
    }

    /// Window `copy` of `view` open, and in front.
    fn open_copy(&mut self, view: View, copy: u8) {
        self.open(ViewKey::copy(view, copy));
    }

    /// Whether the picture has the whole screen, bars over it: fullscreen and nothing docked.
    fn picture_alone(&self) -> bool {
        self.fullscreen && !self.docked_open()
    }

    /// Whether a docked window is open.
    fn docked_open(&self) -> bool {
        self.views.iter().any(|key| self.dock.has(*key))
    }

    /// The main window takes the whole screen, or leaves it: the windows of the system, which
    /// would be behind it, are docked meanwhile.
    fn follow_fullscreen(&mut self, fullscreen: bool) {
        if fullscreen == self.fullscreen {
            return;
        }
        self.fullscreen = fullscreen;
        if fullscreen {
            for key in self.views.clone() {
                if self.place(key.into()) == Place::System {
                    self.dock(key);
                    self.fullscreen_docked.insert(key);
                }
            }
        } else {
            for key in std::mem::take(&mut self.fullscreen_docked) {
                if self.dock.has(key) {
                    self.undock(key);
                }
            }
        }
    }

    /// The window of `key` open (docked, if it was when it closed, or while the main window has
    /// the whole screen), and in front.
    fn open(&mut self, key: ViewKey) {
        if self.fullscreen && self.place(key.into()) == Place::System {
            self.dock(key);
            self.fullscreen_docked.insert(key);
        }
        let opened = self.views.insert(key);
        if self.dock.has(key) {
            self.dock.activate(key);
        } else if !opened {
            self.focus.push(key.into());
        }
    }

    /// Close the window of `key`; docked, its place is kept.
    fn close(&mut self, key: ViewKey) {
        self.windows.closed(key);
        self.views.remove(&key);
        self.contexts.remove(&key.into());
    }

    /// Dock the window of `key` in the main one: it leaves its window of the system.
    fn dock(&mut self, key: ViewKey) {
        self.windows.moved(key);
        self.contexts.remove(&key.into());
        self.dock.add(key);
    }

    /// The window of `key` in a window of its own again.
    fn undock(&mut self, key: ViewKey) {
        self.windows.moved(key);
        self.dock.remove(key);
    }

    /// Where the CPC's picture goes, in points: between the bars, beside the docked windows, the
    /// whole screen in fullscreen. `None`: it is behind a docked window, or no frame was laid out.
    pub fn picture_rect(&self) -> Option<egui::Rect> {
        self.picture
    }

    /// The windows of the system to bring to the front (the Window menu, a view opened again).
    pub fn take_focus_requests(&mut self) -> Vec<WindowKey> {
        let (system, others) = std::mem::take(&mut self.focus)
            .into_iter()
            .partition(|key| self.place(*key) == Place::System);
        self.focus = others;
        system
    }

    /// The window of `key` was closed: a question, without an answer.
    pub fn close_view(&mut self, key: WindowKey) {
        match key {
            WindowKey::View(key) => self.close(key),
            WindowKey::Text(number) => self.texts.retain(|text| text.number != number),
            WindowKey::Question => self.prompt = None,
            WindowKey::UnsavedDisc => self.losing = None,
            WindowKey::UnsavedImage => self.quitting = false,
        }
    }

    /// What the window of `key` shows. Whether it stays open.
    fn contents(&mut self, key: WindowKey, ui: &mut egui::Ui, target: &dyn CommandTarget, bus: &mut CommandBus) -> bool {
        let question = !matches!(key, WindowKey::View(_) | WindowKey::Text(_));
        if question && ui.ctx().input_mut(|i| i.consume_key(egui::Modifiers::NONE, egui::Key::Escape)) {
            return false;
        }
        match key {
            WindowKey::View(key) => self.windows.contents(key, ui, target, bus),
            WindowKey::Text(number) => {
                let Some(text) = self.text(number) else { return false };
                ui.add(egui::Label::new(egui::RichText::new(text.text.as_str()).monospace()));
            }
            WindowKey::Question => {
                let Some(prompt) = &mut self.prompt else { return false };
                let (id, arg, stays) = match prompt.show(ui, target) {
                    prompt::Answer::Waiting => return true,
                    prompt::Answer::Cancelled => return false,
                    prompt::Answer::Given(id, arg) => (id, arg, false),
                    prompt::Answer::Live(id, arg) => (id, arg, true),
                };
                if let Ok(command) = commands::Command::with_arg(id, arg) {
                    bus.push(command);
                }
                return stays;
            }
            WindowKey::UnsavedDisc => {
                let Some(losing) = &mut self.losing else { return false };
                match prompt::unsaved_disc(ui, target, bus, losing) {
                    None => {}
                    Some(false) => return false,
                    Some(true) => {
                        losing.agreed[losing.drive as usize] = true;
                        self.losing.take().into_iter().for_each(|losing| bus.push_losing(losing));
                        return false;
                    }
                }
            }
            WindowKey::UnsavedImage => {
                let Some(desk) = self.windows.unsaved_disc() else { return false };
                if let Some(quit) = prompt::unsaved_image(ui, bus, desk) {
                    self.quit = quit;
                    return false;
                }
            }
        }
        true
    }

    /// The window of `key` inside the main one: as large as its content, a long one scrolled,
    /// unless the user sizes it.
    fn show_inside(&mut self, key: WindowKey, ctx: &egui::Context, target: &dyn CommandTarget, bus: &mut CommandBus) {
        let (mut open, mut stays, mut dock) = (true, true, false);
        let resizable = self.resizable(key);
        let mut window = egui::Window::new(self.title(key))
            .id(area_of(key))
            .open(&mut open)
            .resizable(resizable.is_some());
        if let Some(size) = resizable {
            window = window.default_size(size);
        }
        if let Some(align) = self.over_main(key) {
            window = window
                .collapsible(false)
                .default_width(460.0)
                .anchor(align, egui::vec2(-12.0, -12.0) * (align.to_sign().max(egui::Vec2::ZERO)));
        }
        window.show(ctx, |ui| {
            if self.over_main(key).is_some() {
                stays = self.contents(key, ui, target, bus);
                return;
            }
            if let WindowKey::View(_) = key {
                dock = window::dock_button(ui);
            }
            // sized by the user: its content has the window's size, whatever it becomes;
            // else as large as its content, a long one scrolled
            let area = match resizable {
                Some(_) => egui::ScrollArea::both().auto_shrink([false, false]),
                None => egui::ScrollArea::both()
                    .auto_shrink([true, true])
                    .max_width(760.0)
                    .max_height(560.0),
            };
            area.show(ui, |ui| stays = self.contents(key, ui, target, bus));
        });
        if !open || !stays {
            self.close_view(key);
        } else if let (true, WindowKey::View(key)) = (dock, key) {
            self.dock(key);
        }
    }

    /// Lay out one frame of the window `key` (a window of the system), and the size
    /// its content wants, in points (the window takes it).
    pub fn run_view(
        &mut self,
        key: WindowKey,
        raw: egui::RawInput,
        target: &dyn CommandTarget,
        bus: &mut CommandBus,
    ) -> Option<(egui::FullOutput, egui::Vec2)> {
        // the interface zoom is the emulator window's: the others keep their size
        let ctx = self.contexts.get(&key)?.clone();
        ctx.data_mut(|data| data.insert_temp(egui::Id::unique(NATIVE_VIEW), true));
        apply_theme(&ctx, target);
        apply_shortcuts(&ctx, target);
        let mut wanted = egui::Vec2::ZERO;
        let (mut stays, mut dock) = (true, false);
        let resizable = self.resizable(key).is_some();
        let output = ctx.run_ui(raw, |ui| {
            let ctx = ui.ctx().clone();
            let panel = egui::CentralPanel::default().show(ui, |ui| {
                let top = ui.cursor().top();
                if let WindowKey::View(_) = key {
                    dock = window::dock_button(ui);
                }
                let bar = egui::vec2(0.0, ui.cursor().top() - top);
                egui::ScrollArea::both()
                    .auto_shrink([true, true])
                    .show(ui, |ui| {
                        window::keep_lines(ui, resizable);
                        stays = self.contents(key, ui, target, bus);
                    })
                    .content_size
                    + bar
            });
            // with the panel's margins
            wanted = panel.inner
                + egui::Frame::central_panel(&ctx.global_style())
                    .total_margin()
                    .sum();
        });
        if !stays {
            self.close_view(key);
        } else if let (true, WindowKey::View(key)) = (dock, key) {
            self.dock(key);
        }
        self.follow_links();
        self.claimed_drops
            .extend(take_temp::<Vec<std::path::PathBuf>>(&ctx, CLAIMED_DROPS).unwrap_or_default());
        // let go out of the window: the host knows whether that is on the CPC's picture
        if let Some((files, Some(pos))) = take_temp::<DraggedFiles>(&ctx, DRAG_OUT) {
            if !ctx.content_rect().contains(pos) {
                self.drag_out = Some(DragOut { view: key, pos, files });
            }
        }
        if let (WindowKey::View(key), true) = (key, wanted.x > 0.0 && wanted.y > 0.0) {
            self.fitted.insert(key, [wanted.x, wanted.y]);
        }
        Some((output, wanted))
    }

    /// The files dropped on the emulator's window that a window of the interface took (the
    /// disc editor puts them on its disc): the host does not open them.
    pub fn take_claimed_drops(&mut self) -> Vec<std::path::PathBuf> {
        std::mem::take(&mut self.claimed_drops)
    }

    /// Files dragged out of a debugger's window of the system and let go out of it: the host
    /// runs their commands when that is on the CPC's picture.
    pub fn take_drag_out(&mut self) -> Option<DragOut> {
        self.drag_out.take()
    }

    pub fn context(&self) -> &egui::Context {
        &self.ctx
    }

    /// The host's request the interface answers itself (its windows): `true` when it did.
    pub fn handle(&mut self, request: &HostRequest) -> bool {
        match request {
            HostRequest::Open(View::Palette) => {
                self.palette = Some(palette::Palette::default());
                true
            }
            // another Memory or Disassembly window, of its own
            HostRequest::OpenAnother(view) => {
                if let Some(copy) = self.free_copy(*view) {
                    self.windows.reset(ViewKey::copy(*view, copy));
                    self.open_copy(*view, copy);
                    self.windows.use_now(ViewKey::copy(*view, copy));
                }
                true
            }
            HostRequest::Open(view) => {
                // open, or brought to the front when it is already
                let key = ViewKey::of(*view);
                self.open(key);
                true
            }
            HostRequest::OpenAt(view, what) => {
                let key = ViewKey::of(*view);
                self.open(key);
                self.windows.get(key).go_to(what.clone());
                true
            }
            HostRequest::Arrange(arrange) => {
                match arrange {
                    Arrange::DockAll => {
                        for key in self.views.clone() {
                            if !self.dock.has(key) {
                                self.dock(key);
                            }
                        }
                    }
                    // those closed too: they open in their own windows from now on
                    Arrange::UndockAll => {
                        self.fullscreen_docked.clear();
                        for key in self.dock.keys().collect::<Vec<_>>() {
                            self.undock(key);
                        }
                    }
                }
                true
            }
            HostRequest::ShowText { title, text } => {
                self.texts_shown += 1;
                self.texts.push(ShownText { number: self.texts_shown, title: title.clone(), text: text.clone() });
                true
            }
            HostRequest::EditDisc { file, image } => {
                self.open(ViewKey::of(View::Disc));
                self.windows.disc().open_disc(file.clone(), (**image).clone());
                true
            }
            HostRequest::ImportToDisc(file) => {
                if !self.windows.disc().import_here(file) {
                    self.notify("No disc image is open in the disc editor", true);
                }
                true
            }
            HostRequest::Quit => {
                self.quitting = self.unsaved_disc();
                self.focus.push(WindowKey::UnsavedImage);
                self.quitting
            }
            HostRequest::Compare { side, name, sna } => {
                let key = ViewKey::of(View::Compare);
                self.open(key);
                self.windows.compare().set_file(*side, name, sna);
                true
            }
            #[cfg(all(feature = "assembler", not(target_arch = "wasm32")))]
            HostRequest::OpenSource { view, file, text, line } => {
                let key = self.window_for(*view, file);
                self.open(key);
                self.windows.use_now(key);
                self.windows.get(key).open_file(file, text.clone(), *line);
                self.same_server(*view);
                true
            }
            #[cfg(all(feature = "assembler", not(target_arch = "wasm32")))]
            HostRequest::ShowDefinition { symbol, files, at } => {
                self.show_definition(symbol, files, at.as_ref());
                true
            }
            #[cfg(all(feature = "assembler", not(target_arch = "wasm32")))]
            HostRequest::Build { target, command, open } => {
                let key = self.windows.used(View::Build);
                self.open(key);
                // the sources being typed are part of what is built
                let saved: Vec<bool> = self.windows.sources(View::Assembler).map(|(_, source)| source.save_now()).collect();
                if saved.iter().all(|saved| *saved) {
                    let ctx = self.contexts.get(&key.into()).unwrap_or(&self.ctx).clone();
                    self.windows.build(key).build(&ctx, bemu_commands::builder::Wanted::of(target, *command), *open);
                } else {
                    self.notify("A source of the Assembler windows could not be saved: nothing is built", true);
                }
                true
            }
            #[cfg(all(feature = "assembler", not(target_arch = "wasm32")))]
            HostRequest::LanguageServer(program) => {
                for view in [View::Assembler, View::Build, View::Script, View::BasicEditor] {
                    // (the first one has it for those opened later)
                    self.windows.get(ViewKey::of(view));
                    for (_, source) in self.windows.sources(view) {
                        source.set_server(program);
                    }
                }
                self.windows.basic().colours.set_server(program);
                true
            }
            HostRequest::SaveFrom { view, id, file } => {
                let window = self.windows.get(self.windows.used(*view));
                #[cfg(not(target_arch = "wasm32"))]
                if let Some(written) = window.save_as(file) {
                    let failed = written.is_err();
                    self.notify(written.err().unwrap_or_else(|| format!("{} written", file.display())), failed);
                    return true;
                }
                let data = window.file(id, file);
                // (a source has changes until its file has them; it may be in a tab behind another)
                #[cfg(all(feature = "assembler", not(target_arch = "wasm32")))]
                if let Some(source) = window.sources().into_iter().find(|source| source.is_to_write(file)) {
                    let written = source.write();
                    let trouble = source.trouble().map(str::to_owned);
                    self.notify(trouble.unwrap_or_else(|| format!("{} written", file.display())), !written);
                    return true;
                }
                match data {
                    Some(data) => self.files.push((file.display().to_string(), data)),
                    None => self.notify("Nothing to save: open the window first", true),
                }
                true
            }
            _ => false,
        }
    }

    /// Whether the disc editor's own disc has changes that no file has.
    pub fn unsaved_disc(&mut self) -> bool {
        self.windows.unsaved_disc().is_some()
    }

    /// The end was asked, and nothing keeps it waiting any more (told once).
    pub fn take_quit(&mut self) -> bool {
        std::mem::take(&mut self.quit)
    }

    /// Whether the interface answers `request` (for [`CommandTarget::can`]).
    pub fn can(request: &HostRequest) -> bool {
        matches!(
            request,
            HostRequest::Open(_)
                | HostRequest::OpenAt(..)
                | HostRequest::Arrange(_)
                | HostRequest::ShowText { .. }
                | HostRequest::Compare { .. }
                | HostRequest::EditDisc { .. }
                | HostRequest::ImportToDisc(_)
                | HostRequest::SaveFrom { .. }
        ) || cfg!(all(feature = "assembler", not(target_arch = "wasm32")))
            && matches!(request, HostRequest::OpenSource { .. } | HostRequest::ShowDefinition { .. } | HostRequest::LanguageServer(_) | HostRequest::Build { .. })
    }

    /// The simulated joystick window's current state (stick + fire buttons).
    pub fn simulated_joysticks(&self) -> Joysticks {
        self.windows.input.joysticks
    }

    /// The CPC keys currently held down by the virtual keyboard (mouse held on a key), and P by
    /// the GX4000's pause button.
    pub fn virtual_keys_held(&self) -> Vec<CpcKey> {
        let input = &self.windows.input;
        input.keys_held.iter().copied().chain(input.pause.then_some(CpcKey::P)).collect()
    }

    /// Whether Ctrl is being used as a mouse modifier on the virtual Shift key.
    pub fn virtual_keyboard_ctrl_click(&self) -> bool {
        self.windows.input.ctrl_click
    }

    /// Show a message for a few seconds.
    pub fn notify(&mut self, text: impl Into<String>, error: bool) {
        let now = self.ctx.input(|i| i.time);
        let text = text.into();
        let messages = &mut self.windows.messages;
        if messages.len() == window::MESSAGES {
            messages.pop_front();
        }
        messages.push_back(window::Message { text: text.clone(), error, at: now });
        self.toasts.push_back(Toast {
            // (long enough to be read: some 15 characters a second)
            until: now + (text.chars().count() as f64 / 15.0).max(if error { 6.0 } else { 3.0 }),
            text,
            error,
        });
        while self.toasts.len() > 4 {
            self.toasts.pop_front();
        }
    }

    /// Whether the host's pointer is captured for the CPC's mouse: the status bar says how to have it
    /// back.
    pub fn set_pointer_captured(&mut self, captured: bool) {
        self.ctx.data_mut(|data| data.insert_temp(chips::pointer_captured_id(), captured));
    }

    /// Show a long task's progress over the picture (a bar), or nothing with `None`.
    pub fn set_progress(&mut self, progress: Option<(String, f32)>) {
        self.progress = progress;
    }

    /// Show what the commands reported (their messages, their errors).
    pub fn report(&mut self, reports: impl Iterator<Item = Report>) {
        for report in reports {
            let name = report.name();
            match report.result {
                Ok(Some(message)) => self.notify(message, false),
                Ok(None) => {}
                Err(CommandError::Unsupported) => {
                    self.notify(format!("{name}: not available here"), true)
                }
                Err(error) => self.notify(format!("{name}: {error}"), true),
            }
        }
    }

    /// The files the host is to pick for the commands (where the interface has no file
    /// browser: a web page).
    pub fn take_file_requests(&mut self) -> Vec<FileRequest> {
        std::mem::take(&mut self.file_requests)
    }

    /// Whether the keys go to the interface (a field, the palette, a menu) rather than the CPC.
    pub fn wants_keyboard(&self) -> bool {
        // (a window of the system takes the keys typed in it only)
        self.ctx.egui_wants_keyboard_input()
            || !self.keys_on_picture
            || self.palette.is_some()
            || self.prompt.is_some() && self.place(WindowKey::Question) == Place::Inside
            || self.ctx.any_popup_open()
    }

    /// The menu item under the pointer that opens a file chooser, if any: its command, the
    /// extensions of the file, and where it is (in points). A page puts its file input there.
    pub fn hovered_file(&self) -> Option<FileTarget> {
        self.ctx.data(|data| data.get_temp(egui::Id::unique(HOVERED_FILE)))
    }

    /// The palette's row the keyboard chose, when it opens a file chooser: Enter runs it, and a
    /// page has the focus on its file input then (a key opens a chooser only on the input).
    pub fn selected_file(&self) -> Option<FileTarget> {
        self.ctx.data(|data| data.get_temp(egui::Id::unique(SELECTED_FILE)))
    }

    /// Whether the pointer is over the interface.
    pub fn wants_pointer(&self) -> bool {
        self.ctx.egui_is_using_pointer()
            || (over_interface(&self.ctx) && !self.ctx.input(|i| i.pointer.any_down()))
    }

    /// Whether a beam position is asked (Add raster breakpoint, Run to the beam): the host
    /// gives the one under the pointer ([`Self::beam_hovered`]), a click on the picture answers
    /// ([`Self::beam_picked`]) and is not the CPC's.
    pub fn wants_beam_position(&self) -> bool {
        self.prompt.as_ref().is_some_and(|prompt| prompt.asks_beam())
            || self.palette.as_ref().is_some_and(|palette| palette.asks_beam().is_some())
    }

    /// The beam position (line, NOP) under the pointer on the picture, `None` off it.
    pub fn beam_hovered(&mut self, at: Option<(usize, usize)>) {
        self.beam_hovered = at;
    }

    /// The picture was clicked at this beam position (line, NOP): the answer asked.
    pub fn beam_picked(&mut self, at: (usize, usize)) {
        self.beam_picked = Some(at);
        self.pick_held = true;
    }

    /// Whether the pointer's buttons (`held`: one of them is down) are the debugger's, not the
    /// CPC's: while a beam position is asked, and after a pick until they are let go (the click
    /// that answered does not reach the CPC's mouse or gun when the question closes).
    pub fn takes_pointer_buttons(&mut self, held: bool) -> bool {
        self.pick_held &= held;
        self.wants_beam_position() || self.pick_held
    }

    /// The host's pointer as the machine gets it, the same on every host: while a beam position
    /// is asked, the one under the pointer (`beam_at`: of a point of the picture) is told and a
    /// click on the picture answers; the
    /// buttons the debugger takes are not the CPC's mouse's or gun's.
    pub fn pointer_of_the_machine(
        &mut self,
        mut pointer: bemu_input::joystick_port::Pointer,
        beam_at: impl FnOnce((f32, f32)) -> Option<(usize, usize)>,
    ) -> bemu_input::joystick_port::Pointer {
        if self.wants_beam_position() {
            let at = pointer.at.and_then(beam_at);
            self.beam_hovered(at);
            if let (Some(at), true) = (at, pointer.buttons[0]) {
                self.beam_picked(at);
            }
        }
        if self.takes_pointer_buttons(pointer.buttons.contains(&true)) {
            pointer.buttons = [false; 3];
        }
        pointer
    }

    /// The colour around the CPC's picture, where the host draws it: the light theme's own, as
    /// the bars and the windows; black with the dark one, and in fullscreen.
    pub fn surround(&self) -> [u8; 3] {
        let visuals = &self.ctx.global_style().visuals;
        if visuals.dark_mode || self.fullscreen {
            return [0; 3];
        }
        let [r, g, b, _] = visuals.panel_fill.to_array();
        [r, g, b]
    }

    /// Whether the menu and status bars are shown: always in a window; in fullscreen while the
    /// pointer is used, and [`BARS_HIDE_S`] after, or while a menu, the palette or a question is
    /// open. Hidden, the pointer is too.
    fn bars_shown(&mut self, ctx: &egui::Context, target: &dyn CommandTarget) -> bool {
        let now = ctx.input(|i| i.time);
        let used = ctx.input(|i| {
            i.pointer.delta() != egui::Vec2::ZERO
                || i.pointer.any_down()
                || i.pointer.any_click()
                || i.smooth_scroll_delta != egui::Vec2::ZERO
        });
        if used {
            self.pointer_seen = now;
        }
        // (windows docked beside the picture: someone is working there)
        if !target.settings().is_some_and(|s| s.fullscreen) || self.docked_open() {
            return true;
        }
        let busy = egui::Popup::is_any_open(ctx)
            || menu_keys::active(ctx)
            || self.palette.is_some()
            || self.prompt.is_some();
        let shown = busy || now - self.pointer_seen < BARS_HIDE_S;
        if shown {
            // to hide them on time even without events
            ctx.request_repaint_after(std::time::Duration::from_secs_f64(
                (BARS_HIDE_S - (now - self.pointer_seen)).max(0.05),
            ));
        } else {
            ctx.set_cursor_icon(egui::CursorIcon::None);
        }
        shown
    }

    /// Lay out one frame of the interface. Its commands are queued on `bus`.
    pub fn run(
        &mut self,
        mut raw: egui::RawInput,
        target: &dyn CommandTarget,
        bus: &mut CommandBus,
    ) -> egui::FullOutput {
        let ctx = self.ctx.clone();
        apply_zoom(&ctx, target);
        #[cfg(all(feature = "assembler", not(target_arch = "wasm32")))]
        bemu_commands::language_server::use_own(
            target.settings().is_some_and(|s| s.own_language_server),
        );
        apply_theme(&ctx, target);
        apply_shortcuts(&ctx, target);
        menu_keys::take(&ctx, &mut raw);
        for (name, data) in self.files.drain(..) {
            bus.push_with(id!("file-write"), Some(Arg::Bytes { name, data }));
        }
        ctx.data_mut(|data| {
            data.remove::<FileTarget>(egui::Id::unique(HOVERED_FILE));
            data.remove::<FileTarget>(egui::Id::unique(SELECTED_FILE));
        });
        let output = ctx.run_ui(raw, |ui| self.ui(ui, target, bus));
        self.follow_links();
        self.claimed_drops
            .extend(take_temp::<Vec<std::path::PathBuf>>(&ctx, CLAIMED_DROPS).unwrap_or_default());
        // let go on the picture (no window of the interface under it): loaded
        if let Some((files, pos)) = take_temp::<DraggedFiles>(&ctx, DRAG_OUT) {
            let on_picture = pos.is_some_and(|pos| {
                self.picture.is_some_and(|picture| picture.contains(pos))
                    && ctx.layer_id_at(pos).is_none_or(|layer| layer.order == egui::Order::Background)
            });
            if on_picture {
                for command in load_commands(&files) {
                    bus.push(command);
                }
            }
        }
        output
    }

    fn ui(&mut self, ui: &mut egui::Ui, target: &dyn CommandTarget, bus: &mut CommandBus) {
        let ctx = &ui.ctx().clone();
        #[cfg(target_os = "macos")]
        paste(ctx, bus);
        // stopped (Pause, F8, a breakpoint, a step done): the code where it stopped is what one
        // looks at, the first Disassembly window back on the PC, in front
        let paused = target.debugger().is_some_and(|d| d.paused());
        if paused && !self.was_paused {
            // a BASIC stop (a BASIC breakpoint, step, pause): the BASIC program, not the ROM's code
            let basic = target
                .debugger()
                .is_some_and(|d| d.basic_stopped(target.motherboard()));
            if basic {
                self.open_copy(View::Basic, 0);
            } else {
                self.windows
                    .get(ViewKey::of(View::Disassembly))
                    .go_to(String::new());
                self.open_copy(View::Disassembly, 0);
                // stopped while BASIC waits at its prompt: its window too, in front, which says
                // that no program runs and shows the one typed
                if bemu_basic::basic_program::direct_mode(target.motherboard()) {
                    self.open_copy(View::Basic, 0);
                }
            }
        }
        self.was_paused = paused;
        // a command run from the palette asks its argument there (a file: in the browser)
        if let Some(id) = self.palette.as_ref().and_then(palette::Palette::waiting) {
            match bus.prompt() {
                Some(question) if question.id == id && palette::Palette::asks(&question.kind) => {
                    let question = bus.take_prompt().expect("a prompt");
                    if let Some(palette) = &mut self.palette {
                        palette.ask(question);
                    }
                }
                _ => self.palette = None,
            }
        }
        // a command asks its argument
        // (one in a window of the system may be out of sight: the new one takes its place)
        if self.prompt.is_none() || self.place(WindowKey::Question) == Place::System {
            if let Some(question) = bus.take_prompt() {
                match (&question.kind, target.has_file_system()) {
                    (ArgKind::OpenFile(extensions), false) => {
                        self.file_requests.push(FileRequest {
                            id: question.id,
                            title: question.title,
                            save: false,
                            extensions,
                            default_name: "",
                        })
                    }
                    (ArgKind::SaveFile(extensions, name), false) => {
                        // a page downloads what it saves: the name is enough
                        bus.push(
                            commands::Command::with_arg(question.id, Arg::Text((*name).to_owned()))
                                .expect("a command of the registry"),
                        );
                        let _ = extensions;
                    }
                    (ArgKind::Folder, false) => {
                        self.notify(format!("{}: no folders here", question.title), true)
                    }
                    // the system's own dialog, where the host has files
                    #[cfg(feature = "native-dialogs")]
                    (ArgKind::OpenFile(_) | ArgKind::SaveFile(..) | ArgKind::Folder, true) => {
                        match native_dialog::ask(&question) {
                            native_dialog::Answer::Chosen(path) => {
                                if let Ok(command) =
                                    commands::Command::with_arg(question.id, Arg::Path(path))
                                {
                                    bus.push(command);
                                }
                            }
                            native_dialog::Answer::Cancelled => {}
                            native_dialog::Answer::Unavailable => {
                                self.prompt = Some(prompt::Prompt::new(question));
                            }
                        }
                    }
                    _ => self.prompt = Some(prompt::Prompt::new(question)),
                }
                self.focus.push(WindowKey::Question);
            }
        }
        let screen = ui.max_rect();
        let fullscreen = target.settings().is_some_and(|s| s.fullscreen);
        self.follow_fullscreen(fullscreen);
        let visible =
            target.settings().is_none_or(|s| s.menu_visible) && self.bars_shown(ctx, target);
        let menus = visible && !self.system_menu;
        if menus {
            let windows = self.menu_windows();
            let panel = egui::Panel::top("menu")
                .show(ui, |ui| menu::bar(ui, target, bus, &windows));
            if let Some(action) = panel.inner {
                self.window_action(action);
            }
        }
        if !menus {
            menu_keys::hidden(ctx);
        }
        // the status bar, with the menus (shown and hidden together)
        if visible {
            egui::Panel::bottom("status").show(ui, |ui| chips::status_bar(ui, target, bus));
        }
        // the picture and the windows docked around it; in fullscreen with none of them, the
        // picture alone, under the bars
        let mut asked = dock::Asked::default();
        let rect = ui.available_rect_before_wrap();
        self.picture = if self.picture_alone() {
            Some(screen)
        } else {
            let views = &self.views;
            self.dock
                .show(ui, rect, |key| views.contains(&key), &mut self.windows, target, bus, &mut asked)
        };
        for key in asked.close {
            self.close(key);
        }
        for key in asked.undock {
            self.fullscreen_docked.remove(&key);
            self.undock(key);
        }
        self.note_keys(ctx, rect);
        ctx.data_mut(|data| data.insert_temp(egui::Id::unique(PICTURE), self.picture));
        // a beam position asked, clicked on the picture: the command runs with it
        if let Some((line, nop)) = self.beam_picked.take() {
            let asking = match (&self.prompt, &self.palette) {
                (Some(prompt), _) if prompt.asks_beam() => Some(prompt.id()),
                (_, Some(palette)) => palette.asks_beam(),
                _ => None,
            };
            if let Some(id) = asking {
                if let Ok(command) = commands::Command::with_arg(id, Arg::Text(format!("{line},{nop}")))
                {
                    bus.push(command);
                }
                self.prompt = None;
                self.palette = None;
            }
        }
        if self.wants_beam_position() {
            if self.beam_hovered.is_some() && !over_interface(ctx) {
                ctx.set_cursor_icon(egui::CursorIcon::Crosshair);
            }
            if let Some(prompt) = &mut self.prompt {
                prompt.hovered_beam = self.beam_hovered;
            }
            if let Some(palette) = &mut self.palette {
                palette.hovered_beam = self.beam_hovered;
            }
        }
        if let Some(palette) = &mut self.palette {
            let recent: Vec<_> = bus.recent().collect();
            if !palette.show(ctx, target, bus, &recent) {
                self.palette = None;
            }
        }
        if let Some(losing) = bus.take_losing() {
            self.losing = Some(losing);
            self.focus.push(WindowKey::UnsavedDisc);
        }
        // (saved meanwhile: nothing to ask)
        if self.losing.as_ref().is_some_and(|losing| !target.motherboard().fdc().is_modified(losing.drive)) {
            self.losing.take().into_iter().for_each(|losing| bus.push_losing(losing));
        }
        if self.quitting && !self.unsaved_disc() {
            (self.quitting, self.quit) = (false, true);
        }
        for key in self.open_windows() {
            if self.place(key) == Place::Inside {
                self.show_inside(key, ctx, target, bus);
            }
        }
        // the windows inside asked for: in front (the system's ones: the host's)
        for key in std::mem::take(&mut self.focus) {
            match self.place(key) {
                Place::System => self.focus.push(key),
                Place::Inside => ctx.move_to_top(egui::LayerId::new(egui::Order::Middle, area_of(key))),
                Place::Docked => {}
            }
        }
        self.toasts(ctx);
    }

    /// Where the keyboard is after this frame's clicks, said by a frame around the picture when
    /// there is something else to type in. `area`: the picture's and the docked windows'.
    fn note_keys(&mut self, ctx: &egui::Context, area: egui::Rect) {
        let others = self.views.iter().any(|key| self.place((*key).into()) != Place::System);
        if self.picture_alone() || !others {
            self.keys_on_picture = true;
        } else if self.picture.is_none() {
            self.keys_on_picture = false;
        } else if self.palette.is_none() && (self.prompt.is_none() || self.place(WindowKey::Question) == Place::System) {
            let pressed = ctx.input(|i| i.pointer.any_pressed().then(|| i.pointer.interact_pos()).flatten());
            if let (Some(pos), Some(picture)) = (pressed, self.picture) {
                match ctx.layer_id_at(pos).map(|layer| layer.order) {
                    None | Some(egui::Order::Background) => {
                        if picture.contains(pos) {
                            self.keys_on_picture = true;
                        } else if area.contains(pos) {
                            // (the bars are not a place to type)
                            self.keys_on_picture = false;
                        }
                    }
                    Some(egui::Order::Middle) => self.keys_on_picture = false,
                    _ => {}
                }
            }
        }
        ctx.data_mut(|data| data.insert_temp(egui::Id::unique(KEYS_ON_PICTURE), self.keys_on_picture));
        if let (true, true, Some(picture)) = (others && !self.picture_alone(), self.keys_on_picture, self.picture) {
            let stroke = egui::Stroke::new(1.0, ctx.global_style().visuals.selection.bg_fill);
            ctx.layer_painter(egui::LayerId::background()).rect_stroke(
                picture,
                0.0,
                stroke,
                egui::StrokeKind::Inside,
            );
        }
    }

    /// Whether the Keyboard shortcuts window waits for a chord: the host gives the next one
    /// pressed, whatever command has it ([`Self::press`]).
    pub fn asks_chord(&self) -> bool {
        self.windows.input.asked_chord.is_some()
    }

    /// The keys of a shortcut were pressed, or the emulator's modifier alone.
    pub fn press(&mut self, press: commands::Press, target: &dyn CommandTarget, bus: &mut CommandBus) {
        match press {
            commands::Press::Chord { chord, .. } if self.asks_chord() => {
                self.windows.input.chord = Some(chord);
                self.ctx.request_repaint();
            }
            commands::Press::Chord { .. } => bus.press(press, target),
            commands::Press::Modifier => menu_keys::toggle(&self.ctx),
        }
    }

    fn toasts(&mut self, ctx: &egui::Context) {
        let now = ctx.input(|i| i.time);
        self.toasts.retain(|toast| toast.until > now);
        if self.toasts.is_empty() && self.progress.is_none() {
            return;
        }
        show_toasts(ctx, &self.toasts, &self.progress);
        ctx.request_repaint_after(std::time::Duration::from_millis(250));
    }
}

/// The messages at the bottom of the picture, under a long task's progress, each in the middle: where they are.
fn show_toasts(
    ctx: &egui::Context,
    toasts: &VecDeque<Toast>,
    progress: &Option<(String, f32)>,
) -> Vec<egui::Rect> {
    let id = egui::Id::unique("toasts");
    let before = egui::AreaState::load(ctx, id).and_then(|area| area.size);
    let shown = egui::Area::new(id)
        .anchor(egui::Align2::CENTER_BOTTOM, [0.0, -12.0])
        .interactable(false)
        .show(ctx, |ui| {
            // (the area is as wide as the window, each message in the middle of it)
            widgets::whole_width(ui);
            let width = ui.available_width();
            ui.allocate_space(egui::vec2(width, 0.0));
            let (plain, error) = (ui.visuals().text_color(), ui.visuals().error_fg_color);
            let font = egui::TextStyle::Body.resolve(ui.style());
            let frame = egui::Frame::popup(ui.style());
            let around = frame.total_margin().sum().x;
            // `text` and what comes under it, in a frame as wide as they need
            let mut middle =
                |text: &str, color: egui::Color32, least: f32, under: &dyn Fn(&mut egui::Ui)| {
                    let text =
                        ui.painter()
                            .layout(text.to_owned(), font.clone(), color, width - around);
                    // (rounded up, for the text not to be wrapped again)
                    let wide = (text.size().x.max(least) + around).ceil().min(width);
                    let row = ui.available_rect_before_wrap();
                    let row =
                        egui::Rect::from_center_size(row.center(), egui::vec2(wide, row.height()));
                    let shown = ui.scope_builder(egui::UiBuilder::new().max_rect(row), |ui| {
                        frame.show(ui, |ui| {
                            ui.label(text);
                            under(ui);
                        })
                    });
                    shown.inner.response.rect
                };
            let mut rects = Vec::new();
            if let Some((text, fraction)) = progress {
                const BAR: f32 = 320.0;
                let bar = |ui: &mut egui::Ui| {
                    ui.add(
                        egui::ProgressBar::new(*fraction)
                            .desired_width(BAR)
                            .show_percentage(),
                    );
                };
                rects.push(middle(text, plain, BAR, &bar));
            }
            for toast in toasts {
                rects.push(middle(
                    &toast.text,
                    if toast.error { error } else { plain },
                    0.0,
                    &|_| {},
                ));
            }
            rects
        });
    // (at the bottom by the size it had before: drawn again where it goes)
    if before != Some(shown.response.rect.size()) {
        ctx.request_discard("the messages changed");
    }
    shown.inner
}

/// In fullscreen, the bars hide this many seconds after the pointer was last used.
const BARS_HIDE_S: f64 = 3.0;

/// The colours chosen (Tools > Theme), on a context before its pass: every window follows.
fn apply_theme(ctx: &egui::Context, target: &dyn CommandTarget) {
    let wanted = match target.settings().map(|s| s.theme).unwrap_or_default() {
        commands::Theme::Dark => egui::ThemePreference::Dark,
        commands::Theme::Light => egui::ThemePreference::Light,
        commands::Theme::System => egui::ThemePreference::System,
    };
    if ctx.options(|o| o.theme_preference) != wanted {
        ctx.set_theme(wanted);
    }
}

/// The shortcuts the commands have, for the menus and the buttons of `ctx` to say them.
fn apply_shortcuts(ctx: &egui::Context, target: &dyn CommandTarget) {
    let shortcuts = target.settings().map(|s| s.shortcuts.clone()).unwrap_or_default();
    ctx.data_mut(|data| data.insert_temp(egui::Id::unique(SHORTCUTS), shortcuts));
}

/// Cmd+V comes as a paste: typed on the CPC, unless a field of the interface has the keyboard.
#[cfg(target_os = "macos")]
fn paste(ctx: &egui::Context, bus: &mut CommandBus) {
    if ctx.egui_wants_keyboard_input() {
        return;
    }
    let text = ctx.input_mut(|i| {
        let at = i.events.iter().position(|event| matches!(event, egui::Event::Paste(_)))?;
        match i.events.remove(at) {
            egui::Event::Paste(text) => Some(text),
            _ => None,
        }
    });
    if let Some(text) = text.filter(|text| !text.is_empty()) {
        bus.push_with(id!("autotype-text"), Some(Arg::Text(text)));
    }
}

/// The interface's zoom (Video > Interface zoom), on a context before its pass: the menus and
/// every window follow it at once. egui's own Ctrl +/- zoom is off: the setting is the one zoom.
fn apply_zoom(ctx: &egui::Context, target: &dyn CommandTarget) {
    let zoom = target.settings().map_or(1.0, |s| s.ui_zoom);
    ctx.options_mut(|o| o.zoom_with_keyboard = false);
    if (ctx.zoom_factor() - zoom).abs() > 1e-3 {
        ctx.set_zoom_factor(zoom);
    }
}

#[cfg(test)]
mod render_dump;

#[cfg(test)]
mod tests {
    use super::*;
    use bemu_commands::commands::{CommandBus, CommandTarget, HostSettings};
    use bemu_debug_server::debug_server::DebugServer;
    use bemu_core::motherboard::Motherboard;

    /// A message takes the lines it needs, whatever the width of the one before it.
    #[test]
    fn a_message_after_a_short_one_is_on_a_line() {
        let ctx = egui::Context::default();
        let input = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(800.0, 600.0))),
            ..Default::default()
        };
        let shown = |text: &str| {
            let toasts = VecDeque::from([Toast { text: text.to_owned(), error: false, until: 10.0 }]);
            let mut rect = egui::Rect::NOTHING;
            ctx.run_ui(input.clone(), |root| {
                rect = show_toasts(root.ctx(), &toasts, &None)[0]
            })
            .textures_delta
            .clear();
            rect
        };
        shown("ok");
        let short = shown("ok");
        let long = shown("the disc of the drive A is written back to its file: a_game_with_a_name.dsk");
        assert_eq!(long.height(), short.height());
        assert!(long.width() > 4.0 * short.width(), "{long:?} {short:?}");
        assert!((long.center().x - 400.0).abs() < 1.0, "in the middle at once: {long:?}");
        let again = shown("ok");
        assert_eq!(again.size(), short.size());
        assert!(shown(&"a very long message ".repeat(20)).height() > short.height(), "wider than the picture");
    }

    /// Each message is centred, not only the widest one of them.
    #[test]
    fn the_messages_are_each_in_the_middle() {
        let ctx = egui::Context::default();
        let input = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(
                egui::Pos2::ZERO,
                egui::vec2(800.0, 600.0),
            )),
            ..Default::default()
        };
        let toast = |text: &str| Toast {
            text: text.to_owned(),
            error: false,
            until: 10.0,
        };
        let toasts = VecDeque::from([
            toast("ok"),
            toast("the disc of the drive A is written back to its file"),
            toast("saved"),
        ]);
        let progress = Some(("A download".to_owned(), 0.5));
        let mut rects = Vec::new();
        for _ in 0..2 {
            ctx.run_ui(input.clone(), |root| {
                rects = show_toasts(root.ctx(), &toasts, &progress)
            })
            .textures_delta
            .clear();
        }
        assert_eq!(rects.len(), 4);
        for rect in &rects {
            assert!((rect.center().x - 400.0).abs() < 1.0, "{rects:?}");
        }
        assert!(
            rects.windows(2).all(|two| two[0].bottom() < two[1].top()),
            "one under the other: {rects:?}"
        );
        assert!(
            rects[3].bottom() > 560.0 && rects[3].bottom() < 600.0,
            "{rects:?}"
        );
    }

    /// egui (since 0.37) has no fonts unless `default_fonts` is on: every character of the interface was a
    /// square.
    #[test]
    fn the_interface_has_its_fonts() {
        assert!(
            !egui::FontDefinitions::default().font_data.is_empty(),
            "egui is built without its fonts: enable its `default_fonts` feature"
        );
        let ctx = Gui::new().ctx;
        ctx.run_ui(Default::default(), |_| {}).textures_delta.clear();
        let font = egui::FontId::proportional(13.0);
        assert!(ctx.fonts_mut(|fonts| fonts.has_glyphs(&font, "◀▶→⬆−…é")));
    }

    pub(super) struct Target(
        pub(super) Motherboard,
        pub(super) DebugServer,
        pub(super) HostSettings,
    );

    impl CommandTarget for Target {
        fn motherboard(&self) -> &Motherboard {
            &self.0
        }
        fn motherboard_mut(&mut self) -> &mut Motherboard {
            &mut self.0
        }
        fn debugger(&self) -> Option<&DebugServer> {
            Some(&self.1)
        }
        fn debugger_mut(&mut self) -> Option<&mut DebugServer> {
            Some(&mut self.1)
        }
        fn debugger_and_motherboard(&mut self) -> Option<(&mut DebugServer, &mut Motherboard)> {
            Some((&mut self.1, &mut self.0))
        }
        fn settings(&self) -> Option<&HostSettings> {
            Some(&self.2)
        }
        fn settings_mut(&mut self) -> Option<&mut HostSettings> {
            Some(&mut self.2)
        }
        fn has_file_system(&self) -> bool {
            false
        }
    }

    /// A frame as the web page gives it: no window size from a backend, its own clock.
    fn frame(gui: &mut Gui, target: &Target, bus: &mut CommandBus, time: f64) {
        let raw = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(
                egui::Pos2::ZERO,
                egui::vec2(1068.0, 756.0),
            )),
            time: Some(time),
            focused: true,
            ..Default::default()
        };
        gui.run(raw, target, bus).textures_delta.clear();
    }

    /// The pointer the hosts give the machine: its buttons are the CPC's, but while a beam
    /// position is asked, when the click on the picture answers, until the button is let go.
    #[test]
    fn the_pointer_is_the_machines_but_for_a_beam_asked() {
        use bemu_input::joystick_port::Pointer;
        let mut target = Target(
            Motherboard::default(),
            bemu_commands::commands::debugger(),
            HostSettings::default(),
        );
        let mut bus = CommandBus::default();
        let mut gui = Gui::new();
        let click = Pointer { buttons: [true, false, false], at: Some((0.5, 0.5)), ..Pointer::default() };
        let given = gui.pointer_of_the_machine(click, |_| Some((120, 33)));
        assert!(given.buttons[0], "nothing asked: the CPC's click");
        bus.push_id(id!("breakpoint-add-raster"));
        bus.run(&mut target);
        frame(&mut gui, &target, &mut bus, 0.0);
        let given = gui.pointer_of_the_machine(click, |_| Some((120, 33)));
        assert!(!given.buttons[0], "the click answers");
        assert_eq!(given.at, click.at);
        frame(&mut gui, &target, &mut bus, 0.02);
        assert!(!gui.wants_beam_position(), "answered");
        assert!(!gui.pointer_of_the_machine(click, |_| None).buttons[0], "still held");
        gui.pointer_of_the_machine(Pointer::default(), |_| None);
        assert!(gui.pointer_of_the_machine(click, |_| None).buttons[0], "a new click is the CPC's");
    }

    /// Add raster breakpoint, from the menu or the palette, asks a beam position: the picture
    /// clicked gives it (the host tells where), and the breakpoint is there.
    #[test]
    fn a_click_on_the_picture_gives_the_beam_position() {
        let mut target = Target(
            Motherboard::default(),
            bemu_commands::commands::debugger(),
            HostSettings::default(),
        );
        let mut bus = CommandBus::default();
        let mut gui = Gui::new();
        bus.push_id(id!("breakpoint-add-raster"));
        bus.run(&mut target);
        frame(&mut gui, &target, &mut bus, 0.0);
        assert!(gui.wants_beam_position());
        gui.beam_hovered(Some((120, 33)));
        frame(&mut gui, &target, &mut bus, 0.02);
        gui.beam_picked((120, 33));
        frame(&mut gui, &target, &mut bus, 0.04);
        assert!(!gui.wants_beam_position(), "answered");
        // the click that answered is not the CPC's until the button is let go
        assert!(gui.takes_pointer_buttons(true));
        assert!(gui.takes_pointer_buttons(true));
        assert!(!gui.takes_pointer_buttons(false));
        assert!(!gui.takes_pointer_buttons(true), "a new click is the CPC's");
        bus.run(&mut target);
        let (server, mb) = (&mut target.1, &mut target.0);
        let listed = server.api("GET", "/api/raster_bp", &[], "", mb).unwrap().to_string();
        assert!(listed.contains("\"line\":120"), "{listed}");
        assert!(listed.contains("\"nop\":33"), "{listed}");
    }

    #[test]
    fn a_window_opened_stays_open() {
        let target = Target(
            Motherboard::default(),
            bemu_commands::commands::debugger(),
            HostSettings::default(),
        );
        let mut bus = CommandBus::default();
        let mut gui = Gui::new();
        for view in [View::Disassembly, View::About, View::Licences, View::Z80] {
            frame(&mut gui, &target, &mut bus, 0.0);
            gui.handle(&HostRequest::Open(view));
            for n in 1..5 {
                frame(&mut gui, &target, &mut bus, f64::from(n) * 0.02);
            }
            assert_eq!(gui.views.len(), 1, "{view:?}");
            gui.views.clear();
        }
    }

    /// A BASIC stop shows the BASIC program, not the ROM's code; the BASIC and BASIC variables
    /// windows draw it (more views than 32: the keys hold them).
    #[test]
    fn a_basic_stop_opens_the_basic_window() {
        let mut mb = Motherboard::default();
        while mb.t_state_counter().value() < bemu_debug_server::debug_server::BASIC_BOOT_T_STATES {
            mb.execute_next_opcode_no_video();
        }
        let mut target = Target(mb, bemu_commands::commands::debugger(), HostSettings::default());
        let mut bus = CommandBus::default();
        let mut gui = Gui::new();
        frame(&mut gui, &target, &mut bus, 0.0);
        let (server, mb) = (&mut target.1, &mut target.0);
        server
            .api("POST", "/api/basic_bp", &[], "20", mb)
            .unwrap();
        server
            .api("POST", "/api/basic", &[("run", "1")], "10 a%=1:DIM m(3)\n20 PRINT a%\n30 GOTO 30\n", mb)
            .unwrap();
        for _ in 0..20_000_000 {
            mb.execute_next_opcode_no_video();
            server.after_instruction(mb);
            if server.paused() {
                break;
            }
        }
        assert!(target.1.basic_stopped(&target.0));
        frame(&mut gui, &target, &mut bus, 0.02);
        assert!(gui.views.contains(&ViewKey::of(View::Basic)));
        assert!(!gui.views.contains(&ViewKey::of(View::Disassembly)));
        gui.handle(&HostRequest::Open(View::BasicVariables));
        for n in 2..5 {
            frame(&mut gui, &target, &mut bus, f64::from(n) * 0.02);
        }
        assert!(gui.views.contains(&ViewKey::of(View::BasicVariables)));
        // File > Drive B > Disc editor…: the disc editor, on drive B
        assert!(Gui::can(&HostRequest::OpenAt(View::Disc, String::new())));
        gui.handle(&HostRequest::OpenAt(View::Disc, "b".into()));
        frame(&mut gui, &target, &mut bus, 0.2);
        let key = ViewKey::of(View::Disc);
        assert!(gui.views.contains(&key));
        assert_eq!(gui.windows.state::<disc::DiscWindow>(key).map(|w| w.drive), Some(1));
        assert_eq!(ViewKey::of(View::Online).view(), View::Online, "the last view");
        assert_eq!(ViewKey::copy(View::Online, 7).copy_number(), 7);
    }

    /// Files dragged out of the disc editor and let go on the CPC's picture are loaded (File >
    /// Amsdos file > Load); let go on a window of the interface, nothing. Files of the host a
    /// window takes are not opened by the host.
    #[test]
    fn files_let_go_on_the_picture_are_loaded() {
        let mut target = Target(
            Motherboard::default(),
            bemu_commands::commands::debugger(),
            HostSettings::default(),
        );
        let mut bus = CommandBus::default();
        let mut gui = Gui::new();
        frame(&mut gui, &target, &mut bus, 0.0);
        let file = vec![("HELLO.BIN".to_owned(), vec![0; 130])];
        drag_out(&gui.ctx, file.clone(), Some(egui::pos2(500.0, 400.0)));
        frame(&mut gui, &target, &mut bus, 0.02);
        bus.run(&mut target);
        let ran: Vec<&str> = bus.take_reports().map(|report| report.name()).collect();
        assert_eq!(ran, [name!("load-file")]);
        // on the menu bar: nothing
        drag_out(&gui.ctx, file.clone(), Some(egui::pos2(500.0, 2.0)));
        frame(&mut gui, &target, &mut bus, 0.03);
        bus.run(&mut target);
        assert_eq!(bus.take_reports().count(), 0);
        // out of the window: nothing
        drag_out(&gui.ctx, file, Some(egui::pos2(5000.0, 400.0)));
        frame(&mut gui, &target, &mut bus, 0.04);
        bus.run(&mut target);
        assert_eq!(bus.take_reports().count(), 0);
        // the window of a debugger: its own, dropped files taken
        assert!(!in_native_view(&gui.ctx));
        claim_drop(&gui.ctx, "/tmp/a.bin".into());
        frame(&mut gui, &target, &mut bus, 0.06);
        assert_eq!(gui.take_claimed_drops(), [std::path::PathBuf::from("/tmp/a.bin")]);
        assert!(gui.take_claimed_drops().is_empty());
    }

    /// A pause shows the code where the machine stopped: the first Disassembly window, back on
    /// the PC.
    #[test]
    fn a_pause_opens_the_disassembly_on_the_pc() {
        let mut target = Target(
            Motherboard::default(),
            bemu_commands::commands::debugger(),
            HostSettings::default(),
        );
        let mut bus = CommandBus::default();
        let mut gui = Gui::new();
        let key = ViewKey::of(View::Disassembly);
        gui.windows.get(key).go_to("&4000".into());
        frame(&mut gui, &target, &mut bus, 0.0);
        assert!(!gui.views.contains(&key));
        target.1.set_paused(true);
        frame(&mut gui, &target, &mut bus, 0.02);
        assert!(gui.views.contains(&key));
        assert!(!gui.views.contains(&ViewKey::of(View::Z80)));
        let window = gui.windows.state::<window::Disassembly>(key).expect("open");
        assert_eq!(window.window.address, "");
    }

    /// A workspace brings the windows back open, where they were, with their settings.
    #[test]
    fn a_workspace_brings_the_windows_back() {
        let target = Target(
            Motherboard::default(),
            bemu_commands::commands::debugger(),
            HostSettings::default(),
        );
        let mut bus = CommandBus::default();
        let mut gui = Gui::new();
        gui.handle(&HostRequest::Open(View::Crtc));
        gui.handle(&HostRequest::OpenAnother(View::Memory));
        gui.handle(&HostRequest::OpenAnother(View::Memory));
        gui.windows
            .get(ViewKey::copy(View::Memory, 1))
            .go_to("&C000".into());
        let geometry = workspace::Geometry {
            position: [100, 200],
            size: Some([300.0, 400.0]),
        };
        gui.note_geometry(ViewKey::of(View::Crtc).into(), geometry);
        frame(&mut gui, &target, &mut bus, 0.0);
        let saved = gui.workspace();
        // as a file would give it back
        let saved: workspace::Workspace =
            serde_json::from_str(&serde_json::to_string(&saved).unwrap()).unwrap();

        let mut again = Gui::new();
        again.restore(&saved);
        assert!(again.views.contains(&ViewKey::of(View::Crtc)));
        assert!(again.views.contains(&ViewKey::copy(View::Memory, 1)));
        assert_eq!(memory_address(&mut again, 1), "&C000");
        assert_eq!(
            again.geometries.get(&ViewKey::of(View::Crtc)),
            Some(&geometry)
        );
    }

    /// The windows docked leave the picture its place, the pointer is the CPC's there only; one
    /// closed opens docked again where it was, after a restart too.
    #[test]
    fn a_docked_window_is_beside_the_picture_and_comes_back_there() {
        let mut target = Target(
            Motherboard::default(),
            bemu_commands::commands::debugger(),
            HostSettings::default(),
        );
        let mut bus = CommandBus::default();
        let mut gui = Gui::new();
        gui.set_native_views(true);
        let (z80, crtc) = (ViewKey::of(View::Z80), ViewKey::of(View::Crtc));
        gui.handle(&HostRequest::Open(View::Z80));
        gui.handle(&HostRequest::Open(View::Crtc));
        frame(&mut gui, &target, &mut bus, 0.0);
        let whole = gui.picture_rect().unwrap();
        assert_eq!(whole.width(), 1068.0, "nothing docked: between the bars");
        assert!(whole.top() > 0.0 && whole.bottom() < 756.0);
        assert_eq!(gui.native_views().len(), 2);
        assert_eq!(gui.workspace().dock, serde_json::Value::Null);

        gui.handle(&HostRequest::Arrange(Arrange::DockAll));
        assert!(gui.native_views().is_empty(), "no windows of the system");
        for n in 1..4 {
            frame(&mut gui, &target, &mut bus, f64::from(n) * 0.02);
        }
        let beside = gui.picture_rect().unwrap();
        assert_eq!((beside.top(), beside.bottom()), (whole.top(), whole.bottom()));
        assert!(beside.width() < 0.7 * whole.width() && beside.width() > 0.5 * whole.width());
        // the pointer
        let at = |gui: &mut Gui, x: f32| {
            let raw = egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1068.0, 756.0))),
                events: vec![egui::Event::PointerMoved(egui::pos2(x, 400.0))],
                ..Default::default()
            };
            gui.run(raw, &target, &mut CommandBus::default()).textures_delta.clear();
            gui.wants_pointer()
        };
        assert!(!at(&mut gui, 200.0), "on the picture");
        assert!(at(&mut gui, 1000.0), "on a docked window");

        // closed, then the same place; the other one still there
        gui.close(crtc);
        frame(&mut gui, &target, &mut bus, 0.2);
        assert_eq!(gui.picture_rect(), Some(beside));
        gui.close(z80);
        frame(&mut gui, &target, &mut bus, 0.22);
        assert_eq!(gui.picture_rect(), Some(whole), "none open: the whole place");
        gui.handle(&HostRequest::Open(View::Crtc));
        assert!(gui.native_views().is_empty());
        frame(&mut gui, &target, &mut bus, 0.24);
        assert_eq!(gui.picture_rect(), Some(beside));

        let text = serde_json::to_string(&gui.workspace()).unwrap();
        let mut again = Gui::new();
        again.set_native_views(true);
        again.restore(&serde_json::from_str(&text).unwrap());
        frame(&mut again, &target, &mut bus, 0.0);
        assert_eq!(again.picture_rect(), Some(beside));
        assert_eq!(again.views, BTreeSet::from([crtc]));

        // fullscreen: the docked windows stay beside the picture
        target.2.fullscreen = true;
        frame(&mut again, &target, &mut bus, 0.1);
        assert_eq!(again.picture_rect(), Some(beside));
        // with none of them, the picture alone
        again.close(crtc);
        frame(&mut again, &target, &mut bus, 0.12);
        assert_eq!(again.picture_rect().unwrap().size(), egui::vec2(1068.0, 756.0));
        again.open(crtc);
        target.2.fullscreen = false;
        frame(&mut again, &target, &mut bus, 0.14);
        assert_eq!(again.picture_rect(), Some(beside), "docked before: docked after");

        again.handle(&HostRequest::Arrange(Arrange::UndockAll));
        frame(&mut again, &target, &mut bus, 0.2);
        assert_eq!(again.picture_rect(), Some(whole));
        assert_eq!(again.native_views().len(), 1, "a window of the system again");
        again.handle(&HostRequest::Open(View::Z80));
        assert_eq!(again.native_views().len(), 2, "undocked while closed");
    }

    /// Where the host opens windows of the system, all are: every view, a text, each question. In
    /// fullscreen the views are docked, the questions over the picture.
    #[test]
    fn every_window_is_one_of_the_system() {
        let mut target = Target(
            Motherboard::default(),
            bemu_commands::commands::debugger(),
            HostSettings::default(),
        );
        let mut bus = CommandBus::default();
        let mut gui = Gui::new();
        gui.set_native_views(true);
        // (the palette is no window: a list over the picture, gone with a click)
        let views: Vec<View> = View::ALL.into_iter().filter(|view| *view != View::Palette).collect();
        for view in &views {
            gui.handle(&HostRequest::Open(*view));
        }
        gui.handle(&HostRequest::ShowText { title: "A file".into(), text: "its text".into() });
        let inside = |gui: &Gui| {
            gui.ctx.memory(|memory| memory.areas().visible_layer_ids().iter().filter(|layer| layer.order == egui::Order::Middle).count())
        };
        let mut time = 0.0;
        let mut check = |gui: &mut Gui, target: &Target, bus: &mut CommandBus, question: WindowKey, title: &str| {
            for _ in 0..3 {
                time += 0.02;
                frame(gui, target, bus, time);
            }
            assert_eq!(inside(gui), 0, "{question:?}");
            let native = gui.native_views();
            assert_eq!(native.len(), views.len() + 2, "{question:?}");
            for view in &views {
                assert!(native.iter().any(|window| window.key == ViewKey::of(*view).into()), "{view:?}");
            }
            let window = native.iter().find(|window| window.key == question).expect("asked");
            assert_eq!(window.title, title);
            assert!(window.over_main.is_some());
            // Escape in it: no answer
            let raw = egui::RawInput {
                events: vec![egui::Event::Key {
                    key: egui::Key::Escape,
                    physical_key: None,
                    pressed: true,
                    repeat: false,
                    modifiers: egui::Modifiers::NONE,
                }],
                ..Default::default()
            };
            gui.run_view(question, raw, target, bus).expect("open").0.textures_delta.clear();
            assert_eq!(gui.native_views().len(), views.len() + 1, "{question:?} closed");
        };
        bus.push_id(id!("debug-run-to-address"));
        bus.run(&mut target);
        let title = bus.prompt().expect("it asks").title;
        check(&mut gui, &target, &mut bus, WindowKey::Question, title);

        target.0.fdc_mut().insert_image(bemu_chips::fdc::FdcDrive::A, Some(bemu_media::disc_image::DiscImage::formatted_data()));
        target.0.fdc_mut().edit_image(bemu_chips::fdc::FdcDrive::A, |disc| disc.write_sector_bytes(0, 0, 0, 0, 0, &[1])).unwrap().unwrap();
        gui.losing = Some(commands::Losing {
            command: commands::Command::new(id!("drive-a-remove-disc")).unwrap(),
            drive: bemu_chips::fdc::FdcDrive::A,
            agreed: Default::default(),
        });
        check(&mut gui, &target, &mut bus, WindowKey::UnsavedDisc, "Disc not saved");

        gui.windows.disc().open_disc("mine.dsk".into(), bemu_media::disc_image::DiscImage::formatted_data());
        gui.windows.disc().import_here(&Arg::Bytes { name: "A.BIN".into(), data: vec![1; 10] });
        assert!(gui.handle(&HostRequest::Quit));
        check(&mut gui, &target, &mut bus, WindowKey::UnsavedImage, "Disc not saved");
        assert!(!gui.take_quit());

        assert!(gui.handle(&HostRequest::Quit));
        target.2.fullscreen = true;
        frame(&mut gui, &target, &mut bus, 5.0);
        frame(&mut gui, &target, &mut bus, 5.1);
        assert!(gui.native_views().is_empty());
        assert_eq!(inside(&gui), 2, "the text and the question");
    }

    /// egui's own windows are made at one place, which [`Gui::place`] leads to: no other can be
    /// drawn inside the main window by mistake.
    #[test]
    fn a_window_is_made_at_one_place() {
        fn sources(folder: &std::path::Path, found: &mut Vec<(String, usize)>) {
            for entry in std::fs::read_dir(folder).unwrap() {
                let path = entry.unwrap().path();
                if path.is_dir() {
                    sources(&path, found);
                } else if path.extension().is_some_and(|extension| extension == "rs") {
                    let made = std::fs::read_to_string(&path).unwrap().matches(concat!("egui::Window::", "new(")).count();
                    if made > 0 {
                        found.push((path.file_name().unwrap().to_string_lossy().into_owned(), made));
                    }
                }
            }
        }
        let mut found = Vec::new();
        sources(&std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src"), &mut found);
        found.sort();
        assert_eq!(found, [("mod.rs".to_owned(), 1), ("palette.rs".to_owned(), 1)]);
    }

    /// The menus of the system's bar are the window's, which has none then: an item chosen there
    /// runs its command.
    #[test]
    fn the_menus_are_the_systems_when_asked() {
        fn find<'a>(items: &'a [SystemItem], path: &[&str]) -> Option<&'a SystemItem> {
            items.iter().find_map(|item| match item {
                SystemItem::Menu { label, items, .. } if *label == path[0] && path.len() > 1 => find(items, &path[1..]),
                SystemItem::Menu { label, .. } | SystemItem::Item { label, .. } if *label == path[0] && path.len() == 1 => Some(item),
                _ => None,
            })
        }
        let mut target = Target(Motherboard::default(), bemu_commands::commands::debugger(), HostSettings::default());
        let mut bus = CommandBus::default();
        let mut gui = Gui::new();
        gui.set_native_views(true);
        frame(&mut gui, &target, &mut bus, 0.0);
        let with_bar = gui.picture_rect().unwrap();
        gui.set_system_menu(true);
        gui.handle(&HostRequest::Open(View::Z80));
        frame(&mut gui, &target, &mut bus, 0.02);
        assert!(gui.picture_rect().unwrap().top() < with_bar.top(), "no bar in the window");
        let menus = gui.system_menus(&target);
        let tops: Vec<&str> = menus.iter().map(|menu| match menu {
            SystemItem::Menu { label, .. } => label.as_str(),
            _ => panic!("{menu:?}"),
        }).collect();
        assert_eq!((tops[0], tops[tops.len() - 1]), ("File", "Help"));
        // every command of the menus is there
        fn count(items: &[SystemItem]) -> usize {
            items.iter().map(|item| match item {
                SystemItem::Menu { items, .. } => count(items),
                SystemItem::Item { action: Some(MenuAction::Command(..)), .. } => 1,
                _ => 0,
            }).sum()
        }
        let commands = commands::all().iter().filter(|spec| {
            !spec.path.is_empty() && !commands::absent(spec.id) && spec.kind != commands::Kind::Submenu
        });
        assert_eq!(count(&menus), commands.count());

        let choose = |gui: &mut Gui, target: &mut Target, bus: &mut CommandBus, menus: &[SystemItem], path: &[&str]| {
            let Some(SystemItem::Item { action: Some(action), enabled: true, .. }) = find(menus, path) else {
                panic!("no {path:?}");
            };
            gui.run_menu(action.clone(), bus);
            bus.run(target);
        };
        choose(&mut gui, &mut target, &mut bus, &menus, &["Tools", "Theme", "Light"]);
        assert_eq!(target.2.theme, commands::Theme::Light);
        let checked = gui.system_menus(&target);
        assert!(matches!(find(&checked, &["Tools", "Theme", "Light"]), Some(SystemItem::Item { checked: true, .. })));
        gui.take_focus_requests();
        choose(&mut gui, &mut target, &mut bus, &menus, &["Window", "Z80"]);
        assert_eq!(gui.take_focus_requests(), [ViewKey::of(View::Z80).into()]);
        choose(&mut gui, &mut target, &mut bus, &menus, &["Window", "Close all windows"]);
        assert!(gui.native_views().is_empty());
    }

    /// The light theme: the bars, the windows and what is around the picture, of one colour.
    #[test]
    fn the_light_theme_is_light_around_the_picture() {
        let mut target = Target(
            Motherboard::default(),
            bemu_commands::commands::debugger(),
            HostSettings::default(),
        );
        let mut bus = CommandBus::default();
        let mut gui = Gui::new();
        frame(&mut gui, &target, &mut bus, 0.0);
        assert_eq!(gui.surround(), [0; 3], "dark: black");
        bus.push_id(id!("ui-theme-light"));
        bus.run(&mut target);
        frame(&mut gui, &target, &mut bus, 0.02);
        let panel = gui.ctx.global_style().visuals.panel_fill;
        assert_eq!(gui.surround(), [panel.r(), panel.g(), panel.b()]);
        assert!(panel.r() > 200, "{panel:?}");
        // a window of the system too
        gui.set_native_views(true);
        gui.handle(&HostRequest::Open(View::Z80));
        let view = gui.native_views().remove(0);
        let (mut output, _) = gui.run_view(view.key, egui::RawInput::default(), &target, &mut bus).expect("open");
        output.textures_delta.clear();
        assert!(!view.ctx.global_style().visuals.dark_mode);
        target.2.fullscreen = true;
        frame(&mut gui, &target, &mut bus, 0.04);
        assert_eq!(gui.surround(), [0; 3], "fullscreen: black");
    }

    /// In fullscreen a window of the system would be behind the main one: those open are docked
    /// for that time, one opened then is docked too, and all have their own window again after.
    /// One undocked by hand meanwhile keeps its own.
    #[test]
    fn the_windows_are_docked_while_in_fullscreen() {
        let mut target = Target(
            Motherboard::default(),
            bemu_commands::commands::debugger(),
            HostSettings::default(),
        );
        let mut bus = CommandBus::default();
        let mut gui = Gui::new();
        gui.set_native_views(true);
        let (z80, crtc, psg) = (ViewKey::of(View::Z80), ViewKey::of(View::Crtc), ViewKey::of(View::Psg));
        gui.handle(&HostRequest::Open(View::Z80));
        frame(&mut gui, &target, &mut bus, 0.0);
        let whole = gui.picture_rect().unwrap();
        assert_eq!(gui.native_views().len(), 1);

        target.2.fullscreen = true;
        frame(&mut gui, &target, &mut bus, 0.02);
        assert!(gui.native_views().is_empty(), "docked: no window behind the main one");
        assert!(gui.dock.has(z80));
        let beside = gui.picture_rect().unwrap();
        assert!(beside.width() < whole.width(), "{beside:?}");
        // one opened in fullscreen
        gui.handle(&HostRequest::Open(View::Crtc));
        gui.handle(&HostRequest::Open(View::Psg));
        frame(&mut gui, &target, &mut bus, 0.04);
        assert!(gui.native_views().is_empty());
        assert!(gui.dock.has(crtc) && gui.dock.has(psg));
        // a workspace kept now (the emulator left in fullscreen) has them as windows of the system
        assert_eq!(gui.workspace().dock, serde_json::Value::Null);
        // one given its own window by hand keeps it
        gui.fullscreen_docked.remove(&psg);
        gui.undock(psg);
        assert_eq!(gui.native_views().len(), 1);

        target.2.fullscreen = false;
        frame(&mut gui, &target, &mut bus, 0.06);
        assert_eq!(gui.native_views().len(), 3, "their own windows again");
        assert!(!gui.dock.has(z80) && !gui.dock.has(crtc));
        assert_eq!(gui.picture_rect(), Some(whole));
        // and one opened after is a window of the system, as before
        gui.close(crtc);
        gui.handle(&HostRequest::Open(View::Crtc));
        assert_eq!(gui.native_views().len(), 3);
    }

    /// The keys are the CPC's until a click in a docked window, and again after one on the
    /// picture; the buttons say the modifier only where it is needed.
    #[test]
    fn the_keyboard_follows_the_clicks() {
        let mut target = Target(
            Motherboard::default(),
            bemu_commands::commands::debugger(),
            HostSettings::default(),
        );
        let mut bus = CommandBus::default();
        let mut gui = Gui::new();
        gui.dock(ViewKey::of(View::Z80));
        gui.handle(&HostRequest::Open(View::Z80));
        frame(&mut gui, &target, &mut bus, 0.0);
        frame(&mut gui, &target, &mut bus, 0.1);
        assert!(!gui.wants_keyboard() && keys_on_picture(&gui.ctx));
        assert!(widgets::chord(&gui.ctx, name!("debug-step-over")).unwrap().ends_with("+F10"));
        let picture = gui.picture_rect().expect("shown");
        let click = |gui: &mut Gui, target: &Target, bus: &mut CommandBus, pos: egui::Pos2, time: f64| {
            for (n, pressed) in [true, false].into_iter().enumerate() {
                let raw = egui::RawInput {
                    time: Some(time + 0.02 * n as f64),
                    screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1280.0, 800.0))),
                    events: vec![
                        egui::Event::PointerMoved(pos),
                        egui::Event::PointerButton {
                            pos,
                            button: egui::PointerButton::Primary,
                            pressed,
                            modifiers: Default::default(),
                        },
                    ],
                    ..Default::default()
                };
                gui.run(raw, target, bus).textures_delta.clear();
            }
        };
        click(&mut gui, &target, &mut bus, picture.center(), 0.15);
        let picture = gui.picture_rect().expect("shown");
        let docked = egui::pos2(picture.right() + 60.0, picture.bottom() - 10.0);
        click(&mut gui, &target, &mut bus, docked, 0.2);
        assert!(gui.wants_keyboard() && !keys_on_picture(&gui.ctx));
        assert_eq!(widgets::chord(&gui.ctx, name!("debug-step-over")).as_deref(), Some("F10"));
        click(&mut gui, &target, &mut bus, picture.center(), 0.4);
        assert!(!gui.wants_keyboard());
        // the last window closed: the CPC's
        click(&mut gui, &target, &mut bus, docked, 0.6);
        gui.close(ViewKey::of(View::Z80));
        frame(&mut gui, &target, &mut bus, 0.8);
        assert!(!gui.wants_keyboard());
        target.2.fullscreen = true;
        frame(&mut gui, &target, &mut bus, 0.9);
        assert!(!gui.wants_keyboard());
    }

    /// The menus from the keyboard: the modifier alone, then letters and arrows; an item runs.
    #[test]
    fn the_menus_are_used_from_the_keyboard() {
        let mut target = Target(
            Motherboard::default(),
            bemu_commands::commands::debugger(),
            HostSettings::default(),
        );
        let mut bus = CommandBus::default();
        let mut gui = Gui::new();
        let mut time = 0.0;
        let mut keys = |gui: &mut Gui, target: &Target, bus: &mut CommandBus, keys: &[egui::Key]| {
            for key in keys.iter().map(Some).chain([None, None, None, None]) {
                time += 0.05;
                let events = key.map(|key| egui::Event::Key {
                    key: *key,
                    physical_key: None,
                    pressed: true,
                    repeat: false,
                    modifiers: Default::default(),
                });
                let raw = egui::RawInput {
                    time: Some(time),
                    screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1280.0, 800.0))),
                    events: events.into_iter().collect(),
                    ..Default::default()
                };
                gui.run(raw, target, bus).textures_delta.clear();
            }
        };
        use egui::Key;
        keys(&mut gui, &target, &mut bus, &[]);
        assert!(!gui.wants_keyboard());
        gui.press(commands::Press::Modifier, &target, &mut bus);
        keys(&mut gui, &target, &mut bus, &[]);
        assert!(gui.wants_keyboard(), "on the bar");
        // Tools, its Theme submenu, Light: by their letters
        keys(&mut gui, &target, &mut bus, &[Key::T]);
        assert!(egui::Popup::is_any_open(&gui.ctx), "Tools is open");
        let theme = menu_keys::letter_of(&gui.ctx, 1, "Theme").expect("a letter");
        keys(&mut gui, &target, &mut bus, &[Key::from_name(&theme.to_string()).unwrap()]);
        let light = menu_keys::letter_of(&gui.ctx, 2, "Light").expect("the submenu is open");
        keys(&mut gui, &target, &mut bus, &[Key::from_name(&light.to_string()).unwrap()]);
        bus.run(&mut target);
        assert_eq!(target.2.theme, commands::Theme::Light);
        keys(&mut gui, &target, &mut bus, &[]);
        assert!(!gui.wants_keyboard(), "the item run, the keys are the CPC's again");
        // the arrows: the second menu, down to its first item, and Enter
        gui.press(commands::Press::Modifier, &target, &mut bus);
        keys(&mut gui, &target, &mut bus, &[]);
        keys(&mut gui, &target, &mut bus, &[Key::ArrowRight]);
        keys(&mut gui, &target, &mut bus, &[Key::ArrowDown]);
        assert_eq!(menu_keys::focused_label(&gui.ctx).as_deref(), Some("Reset"));
        // to the next menu, and back out
        keys(&mut gui, &target, &mut bus, &[Key::ArrowRight]);
        assert!(menu_keys::focused_label(&gui.ctx).is_some_and(|label| label != "Reset"));
        gui.press(commands::Press::Modifier, &target, &mut bus);
        keys(&mut gui, &target, &mut bus, &[]);
        assert!(!gui.wants_keyboard());
    }

    /// The Assembler window: its source assembled, put in the machine, its symbols known.
    #[cfg(feature = "assembler")]
    #[test]
    fn a_source_is_assembled_into_the_machine() {
        let mut target = Target(
            Motherboard::default(),
            bemu_commands::commands::debugger(),
            HostSettings::default(),
        );
        let mut bus = CommandBus::default();
        let mut gui = Gui::new();
        let key = ViewKey::of(View::Assembler);
        let text = " org &8000\nhere\n ld a,&12\n ret\n";
        gui.handle(&HostRequest::OpenSource { view: View::Assembler, file: "a.asm".into(), text: text.into(), line: None });
        frame(&mut gui, &target, &mut bus, 0.0);
        gui.windows.assembler(ViewKey::of(View::Assembler)).assemble_now(&gui.ctx);
        let mut time = 0.1;
        while target.0.read_byte(0x8001) != 0x12 && time < 30.0 {
            std::thread::sleep(std::time::Duration::from_millis(20));
            time += 0.02;
            frame(&mut gui, &target, &mut bus, time);
            bus.run(&mut target);
        }
        assert_eq!([0x8000, 0x8001, 0x8002].map(|at| target.0.read_byte(at)), [0x3e, 0x12, 0xc9]);
        assert_eq!(target.1.symbols().address_of("here"), Some(0x8000));
        let saved = &gui.windows.get(key).save()["tabs"][0];
        assert_eq!((saved["file"].as_str(), saved["text"].as_str()), (Some("a.asm"), None));
    }

    /// The margins of a source and of the file it includes, clicked before they are assembled, its
    /// tab being behind the other's: both stop the program the first time it runs.
    #[cfg(feature = "assembler")]
    #[test]
    fn breakpoints_are_put_beside_the_sources() {
        let mut target = Target(
            Motherboard::default(),
            bemu_commands::commands::debugger(),
            HostSettings::default(),
        );
        let (mut bus, mut gui) = (CommandBus::default(), Gui::new());
        let folder = std::env::temp_dir().join(format!("bemu-breakpoints-{}", std::process::id()));
        std::fs::create_dir_all(&folder).unwrap();
        let mut time = 0.0;
        for (name, text, line) in [
            ("lib.asm", "; what main calls\nlib\n xor a\n ret\n", 1),
            (
                "main.asm",
                " org &8000\n call lib\n ret\n include \"lib.asm\"\n",
                3,
            ),
            // (the tab it has)
            (
                "main.asm",
                " org &8000\n call lib\n ret\n include \"lib.asm\"\n",
                0,
            ),
        ] {
            let file = folder.join(name);
            std::fs::write(&file, text).unwrap();
            gui.handle(&HostRequest::OpenSource {
                view: View::Assembler,
                file,
                text: text.into(),
                line: None,
            });
            if line > 0 {
                let (_, source) = gui
                    .windows
                    .sources(View::Assembler)
                    .find(|(_, source)| source.text == text)
                    .unwrap();
                source.break_clicked = Some(line);
            }
            for _ in 0..2 {
                time += 0.02;
                frame(&mut gui, &target, &mut bus, time);
                bus.run(&mut target);
            }
        }
        assert_eq!(target.1.exec_breakpoint_count(), 0);
        gui.windows
            .assembler(ViewKey::of(View::Assembler))
            .assemble_now(&gui.ctx);
        while target.0.read_byte(0x8000) != 0xcd && time < 30.0 {
            std::thread::sleep(std::time::Duration::from_millis(20));
            time += 0.02;
            frame(&mut gui, &target, &mut bus, time);
            bus.run(&mut target);
        }
        // `ret` of main, `xor a` of lib for its comment
        assert_eq!(
            target.1.exec_breakpoints_mapped(&target.0),
            [0x8003, 0x8004]
        );
        std::fs::remove_dir_all(folder).unwrap();
    }

    /// The `BREAKPOINT`s of a source stop at each use of its macro, and go when they are taken out.
    #[cfg(feature = "assembler")]
    #[test]
    fn the_breakpoints_written_in_a_source_are_set() {
        let mut target = Target(
            Motherboard::default(),
            bemu_commands::commands::debugger(),
            HostSettings::default(),
        );
        let (mut bus, mut gui) = (CommandBus::default(), Gui::new());
        let key = ViewKey::of(View::Assembler);
        let text = " org &8000\n macro two\n breakpoint\n inc a\n dec a\n endm\n two (void)\n nop\n two (void)\n ret\n";
        gui.handle(&HostRequest::OpenSource {
            view: View::Assembler,
            file: "b.asm".into(),
            text: text.into(),
            line: None,
        });
        let mut time = 0.0;
        for (text, last, expected) in [
            (text.to_owned(), 0x8005, vec![0x8000, 0x8003]),
            (text.replace(" nop\n", " nop\n nop\n"), 0x8006, vec![0x8000, 0x8004]),
            (text.replace(" breakpoint\n", "").replace(" nop\n", ""), 0x8004, vec![]),
        ] {
            gui.windows.sources(View::Assembler).next().unwrap().1.text = text;
            (0x8000..0x8010).for_each(|at| target.0.write_base_ram(at, 0));
            frame(&mut gui, &target, &mut bus, time);
            gui.windows.assembler(key).assemble_now(&gui.ctx);
            let end = time + 30.0;
            while target.0.read_byte(last) != 0xc9 && time < end {
                std::thread::sleep(std::time::Duration::from_millis(20));
                time += 0.02;
                frame(&mut gui, &target, &mut bus, time);
                bus.run(&mut target);
            }
            assert_eq!(target.1.exec_breakpoints_mapped(&target.0), expected);
        }
    }

    /// A symbol clicked goes to the line of its instruction, in the tab behind or in a file not open
    /// yet, and is asked to the language server from there.
    #[cfg(feature = "assembler")]
    #[test]
    fn a_symbol_goes_to_its_source() {
        let mut target = Target(
            Motherboard::default(),
            bemu_commands::commands::debugger(),
            HostSettings::default(),
        );
        /// What `symbol-source` asks the window.
        struct Asking<'a>(&'a mut Target, Option<HostRequest>);
        impl CommandTarget for Asking<'_> {
            fn motherboard(&self) -> &Motherboard {
                &self.0 .0
            }
            fn motherboard_mut(&mut self) -> &mut Motherboard {
                &mut self.0 .0
            }
            fn debugger(&self) -> Option<&DebugServer> {
                Some(&self.0 .1)
            }
            fn debugger_mut(&mut self) -> Option<&mut DebugServer> {
                Some(&mut self.0 .1)
            }
            fn debugger_and_motherboard(&mut self) -> Option<(&mut DebugServer, &mut Motherboard)> {
                Some((&mut self.0 .1, &mut self.0 .0))
            }
            fn can(&self, _: &HostRequest) -> bool {
                true
            }
            fn request(&mut self, request: HostRequest) -> Result<(), commands::CommandError> {
                self.1 = Some(request);
                Ok(())
            }
        }
        let asked = |target: &mut Target, symbol: &str| {
            let (mut asking, mut bus) = (Asking(target, None), CommandBus::default());
            bus.push_with(id!("symbol-source"), Some(commands::Arg::Text(symbol.into())));
            bus.run(&mut asking);
            asking.1.expect("a request")
        };
        let mut gui = Gui::new();
        let folder = std::env::temp_dir().join(format!("bemu-definition-{}", std::process::id()));
        std::fs::create_dir_all(&folder).unwrap();
        let (main, lib) = (folder.join("main.asm"), folder.join("lib.asm"));
        std::fs::write(&main, "start\n call draw\n ret").unwrap();
        std::fs::write(&lib, "width equ 40\ndraw\n.loop\n djnz .loop\n ret").unwrap();
        gui.handle(&HostRequest::OpenSource {
            view: View::Assembler,
            file: main.clone(),
            text: std::fs::read_to_string(&main).unwrap(),
            line: None,
        });
        let name = |file: &std::path::Path| file.to_str().unwrap().to_owned();
        let row = |file, line, address, first| bemu_base::source_lines::Row { file, line, address, len: 1, page: 0, first };
        let rows = vec![row(0, 2, 0x4000, 1), row(1, 4, 0x4001, 2)];
        target.1.set_source_lines(bemu_base::source_lines::SourceLines::new(vec![name(&main), name(&lib)], rows));
        let mut symbols = bemu_base::symbols::SymbolTable::default();
        for (symbol, address) in [("start", 0x4000), ("draw.loop", 0x4001), ("width", 40), ("made_by_a_macro", 0x4001)] {
            symbols.insert(symbol, address);
        }
        target.1.add_symbols(&symbols);
        target.0.write_base_ram(0x4000, 1);
        target.0.write_base_ram(0x4001, 2);
        frame(&mut gui, &target, &mut CommandBus::default(), 0.0);
        // typed since
        let (_, source) = gui.windows.sources(View::Assembler).next().unwrap();
        source.text.insert_str(0, "; new\n");
        source.changed = true;
        for (symbol, file, line) in [
            ("start", &main, Some(3)),
            ("0x4001", &lib, Some(4)),
            ("start", &main, Some(3)),
            ("width", &main, None),
        ] {
            gui.handle(&asked(&mut target, symbol));
            let shown = &mut gui.windows.assembler(ViewKey::of(View::Assembler)).source;
            assert_eq!((shown.file.as_ref(), shown.go.take()), (Some(file), line), "{symbol}");
            assert!(shown.changed == (file == &main), "what is typed stays");
        }
        assert_eq!(gui.windows.sources(View::Assembler).count(), 2);
        // opened again at a line, a source being typed is shown there, and nothing is asked
        gui.handle(&HostRequest::OpenSource {
            view: View::Assembler,
            file: main.clone(),
            text: std::fs::read_to_string(&main).unwrap(),
            line: Some(3),
        });
        let shown = &gui.windows.assembler(ViewKey::of(View::Assembler)).source;
        assert_eq!((shown.go, shown.text.starts_with("; new")), (Some(4), true));
        std::fs::remove_dir_all(folder).unwrap();
    }

    /// A file is in one tab only, of any window; a tab may have a window of its own.
    #[cfg(all(feature = "assembler", not(target_arch = "wasm32")))]
    #[test]
    fn a_source_is_open_once() {
        let mut gui = Gui::new();
        let open = |gui: &mut Gui, file: &str| {
            let text = file.replace(".csl", "");
            gui.handle(&HostRequest::OpenSource { view: View::Script, file: file.into(), text, line: None });
            gui.windows.sources(View::Script).map(|(key, source)| (key.copy_number(), source.text.clone())).collect::<Vec<_>>()
        };
        let is = |sources: &[(u8, String)], expected: &[(u8, &str)]| {
            assert_eq!(sources.iter().map(|(copy, text)| (*copy, text.as_str())).collect::<Vec<_>>(), expected);
        };
        is(&open(&mut gui, "a.csl"), &[(0, "a")]);
        is(&open(&mut gui, "b.csl"), &[(0, "a"), (0, "b")]);
        let (first, second) = (ViewKey::of(View::Script), ViewKey::copy(View::Script, 1));
        assert_eq!(gui.windows.title(first), "b.csl - CSL script");
        let mut own = window::new_window(View::Script, 1);
        own.open_file("c.csl".as_ref(), "c".into(), None);
        gui.windows.put(second, own);
        gui.open(second);
        // opened again where it is, the others in the window used last
        is(&open(&mut gui, "c.csl"), &[(0, "a"), (0, "b"), (1, "c")]);
        is(&open(&mut gui, "d.csl"), &[(0, "a"), (0, "b"), (1, "c"), (1, "d")]);
        gui.windows.use_now(first);
        let folder = std::env::temp_dir().join(format!("bemu-save-source-{}", std::process::id()));
        std::fs::create_dir_all(&folder).unwrap();
        let save = |gui: &mut Gui, file: &std::path::Path| {
            gui.handle(&HostRequest::SaveFrom { view: View::Script, id: name!("csl-save"), file: file.into() });
            gui.windows.title(first)
        };
        // it has changes until they are written
        assert_eq!(save(&mut gui, &folder.join("none/e.csl")), "e.csl* - CSL script");
        assert_eq!(save(&mut gui, &folder.join("e.csl")), "e.csl - CSL script");
        assert_eq!(std::fs::read(folder.join("e.csl")).unwrap(), b"b");
        // the tab that asked is written, not the one shown since
        gui.windows.sources(View::Script).next().unwrap().1.saving = true;
        assert_eq!(save(&mut gui, &folder.join("f.csl")), "e.csl - CSL script");
        assert_eq!(std::fs::read(folder.join("f.csl")).unwrap(), b"a");
        assert!(gui.windows.sources(View::Script).all(|(_, source)| !source.changed));
        std::fs::remove_dir_all(&folder).unwrap();
    }

    /// The Keyboard shortcuts window takes the next chord, whatever command has it.
    #[test]
    fn a_chord_asked_is_not_run() {
        let target = Target(
            Motherboard::default(),
            bemu_commands::commands::debugger(),
            HostSettings::default(),
        );
        let mut bus = CommandBus::default();
        let mut gui = Gui::new();
        gui.handle(&HostRequest::Open(View::Shortcuts));
        frame(&mut gui, &target, &mut bus, 0.0);
        let chord = commands::Chord::parse("Emu+O").unwrap();
        let press = commands::Press::Chord { chord, on_picture: true };
        gui.windows.input.asked_chord = Some("exit");
        gui.press(press, &target, &mut bus);
        assert_eq!(gui.windows.input.chord, Some(chord));
        frame(&mut gui, &target, &mut bus, 0.1);
        gui.close(ViewKey::of(View::Shortcuts));
        assert!(!gui.asks_chord());
    }

    /// Every window draws docked, all in one place.
    #[test]
    fn every_window_draws_docked() {
        let target = Target(
            Motherboard::default(),
            bemu_commands::commands::debugger(),
            HostSettings::default(),
        );
        let mut bus = CommandBus::default();
        let mut gui = Gui::new();
        for view in View::ALL.into_iter().filter(|view| *view != View::Palette) {
            gui.handle(&HostRequest::Open(view));
            gui.handle(&HostRequest::Arrange(Arrange::DockAll));
            frame(&mut gui, &target, &mut bus, 0.0);
            frame(&mut gui, &target, &mut bus, 0.02);
            assert!(gui.windows.has(ViewKey::of(view)), "{view:?} is the tab shown");
        }
        assert!(gui.picture_rect().is_some());
    }

    /// The address Memory window `copy` shows.
    fn memory_address(gui: &mut Gui, copy: u8) -> String {
        let key = ViewKey::copy(View::Memory, copy);
        let memory = gui.windows.state::<window::Memory>(key).expect("open");
        memory.window.address.clone()
    }

    #[test]
    fn memory_windows_open_several_each_its_own() {
        use code_views::Link;
        let target = Target(
            Motherboard::default(),
            bemu_commands::commands::debugger(),
            HostSettings::default(),
        );
        let mut bus = CommandBus::default();
        let mut gui = Gui::new();
        for address in [0x4000, 0xc000] {
            gui.windows.links.push(Link {
                view: View::Memory,
                address,
                new: true,
            });
            gui.follow_links();
        }
        frame(&mut gui, &target, &mut bus, 0.0);
        let keys: Vec<ViewKey> = gui.views.iter().copied().collect();
        assert_eq!(
            keys,
            vec![
                ViewKey::copy(View::Memory, 0),
                ViewKey::copy(View::Memory, 1)
            ]
        );
        assert_eq!(keys[1].title(), "Memory 2");
        assert_eq!(memory_address(&mut gui, 0), "0x4000");
        assert_eq!(memory_address(&mut gui, 1), "0xC000");
        // the first window, not a new one
        gui.windows.links.push(Link {
            view: View::Memory,
            address: 0x1234,
            new: false,
        });
        gui.follow_links();
        assert_eq!(gui.views.len(), 2);
        assert_eq!(memory_address(&mut gui, 0), "0x1234");
        // 8 at most
        for _ in 0..10 {
            gui.handle(&HostRequest::OpenAnother(View::Memory));
        }
        assert_eq!(gui.views.len(), usize::from(COPIES));
    }

    #[test]
    fn closing_native_joystick_window_releases_controls() {
        let mut gui = Gui::new();
        gui.handle(&HostRequest::Open(View::Joystick));
        gui.windows.input.joysticks.joy0.x = 1;
        gui.windows.input.joysticks.joy1.fire[0] = true;
        gui.close_view(ViewKey::of(View::Joystick).into());
        assert_eq!(gui.simulated_joysticks(), Joysticks::default());
    }

    /// A window of the system closed loses its context: the pictures kept in its state were
    /// of it, and are made again when it opens (they were drawn blank).
    #[test]
    fn a_window_closed_forgets_its_pictures() {
        let target = Target(
            Motherboard::default(),
            bemu_commands::commands::debugger(),
            HostSettings::default(),
        );
        let mut bus = CommandBus::default();
        let mut gui = Gui::new();
        gui.set_native_views(true);
        let key = ViewKey::of(View::Screen);
        let mut draw = |gui: &mut Gui| {
            gui.handle(&HostRequest::Open(View::Screen));
            let _ = gui.native_views();
            let raw = egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(900.0, 700.0))),
                ..Default::default()
            };
            let (mut output, _) = gui.run_view(key.into(), raw, &target, &mut bus).expect("open");
            output.textures_delta.clear();
        };
        draw(&mut gui);
        assert!(gui.windows.state::<screen::ScreenState>(key).unwrap().has_texture());
        gui.close_view(key.into());
        assert!(!gui.windows.state::<screen::ScreenState>(key).unwrap().has_texture());
        draw(&mut gui);
        assert!(gui.windows.state::<screen::ScreenState>(key).unwrap().has_texture());
    }

    /// The virtual keyboard closed lets its keys go: a Shift latched does not stay held.
    #[test]
    fn closing_the_keyboard_window_releases_its_keys() {
        let mut gui = Gui::new();
        gui.handle(&HostRequest::Open(View::Keyboard));
        gui.windows.input.keys_held.push(CpcKey::Shift);
        gui.windows.input.ctrl_click = true;
        gui.close_view(ViewKey::of(View::Keyboard).into());
        assert!(gui.virtual_keys_held().is_empty());
        assert!(!gui.virtual_keyboard_ctrl_click());
    }

    #[test]
    fn closing_the_joystick_window_releases_the_pause_button() {
        let mut gui = Gui::new();
        gui.handle(&HostRequest::Open(View::Joystick));
        gui.windows.input.pause = true;
        assert_eq!(gui.virtual_keys_held(), [CpcKey::P]);
        gui.close_view(ViewKey::of(View::Joystick).into());
        assert!(gui.virtual_keys_held().is_empty());
    }

    #[test]
    fn every_window_draws_on_a_cpc_and_a_cpc_plus() {
        for model in [
            bemu_core::motherboard::CpcModel::Cpc6128,
            bemu_core::motherboard::CpcModel::Cpc6128Plus,
        ] {
            let mut builder = bemu_core::motherboard::MotherboardBuilder::default();
            builder.set_model(model);
            let mut motherboard = builder.build();
            for _ in 0..200_000 {
                motherboard.execute_next_opcode_no_video();
            }
            let target = Target(motherboard, bemu_commands::commands::debugger(), HostSettings::default());
            let mut bus = CommandBus::default();
            let mut gui = Gui::new();
            for view in View::ALL {
                frame(&mut gui, &target, &mut bus, 0.0);
                gui.handle(&HostRequest::Open(view));
                frame(&mut gui, &target, &mut bus, 0.02);
                gui.views.clear();
            }
        }
    }

    /// A frame of a question (`prompt`) over a field of the interface, which has the keyboard
    /// when `elsewhere`; Enter typed when `enter`. What the question answers.
    fn question_frame(
        ctx: &egui::Context,
        prompt: &mut prompt::Prompt,
        target: &Target,
        elsewhere: bool,
        enter: bool,
    ) -> prompt::Answer {
        let key = |pressed| egui::Event::Key {
            key: egui::Key::Enter,
            physical_key: Some(egui::Key::Enter),
            pressed,
            repeat: false,
            modifiers: egui::Modifiers::NONE,
        };
        let raw = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(900.0, 700.0))),
            events: if enter { vec![key(true), key(false)] } else { Vec::new() },
            focused: true,
            ..Default::default()
        };
        let mut answer = prompt::Answer::Waiting;
        let mut field = String::new();
        ctx.run_ui(raw, |root| {
            egui::CentralPanel::default().show(root, |ui| {
                let field = ui.text_edit_singleline(&mut field);
                if elsewhere {
                    field.request_focus();
                }
                answer = prompt.show(ui, target);
            });
        })
        .textures_delta
        .clear();
        answer
    }

    /// Enter answers a number asked when it is typed on the question, not in a field of
    /// another window.
    #[test]
    fn enter_typed_elsewhere_answers_no_question() {
        use bemu_commands::commands::{ArgKind, ArgPrompt};
        let target = Target(Motherboard::default(), bemu_commands::commands::debugger(), HostSettings::default());
        let question = |kind| ArgPrompt { id: name!("debug-server-set-port"), title: "A number", kind };
        for kind in [
            ArgKind::Number { min: 0, max: 100, default: 50 },
            ArgKind::Decimal { min: 0.0, max: 1.0, default: 0.5 },
        ] {
            let ctx = egui::Context::default();
            let mut prompt = prompt::Prompt::new(question(kind.clone()));
            // (a few frames: the keyboard just lost still counts for two)
            for _ in 0..4 {
                question_frame(&ctx, &mut prompt, &target, true, false);
            }
            let answer = question_frame(&ctx, &mut prompt, &target, true, true);
            assert!(matches!(answer, prompt::Answer::Waiting), "{kind:?}: typed elsewhere");
            // the question has the keyboard when it opens
            let ctx = egui::Context::default();
            let mut prompt = prompt::Prompt::new(question(kind.clone()));
            question_frame(&ctx, &mut prompt, &target, false, false);
            question_frame(&ctx, &mut prompt, &target, false, false);
            let answer = question_frame(&ctx, &mut prompt, &target, false, true);
            assert!(matches!(answer, prompt::Answer::Given(..)), "{kind:?}: typed on the question");
        }
    }

    /// The list of a BASIC line asked takes Enter typed in its field, not elsewhere.
    #[test]
    fn enter_typed_elsewhere_takes_no_basic_line() {
        use bemu_commands::commands::{Arg, ArgKind, ArgPrompt};
        let mut mb = Motherboard::default();
        while mb.t_state_counter().value() < bemu_debug_server::debug_server::BASIC_BOOT_T_STATES {
            mb.execute_next_opcode_no_video();
        }
        let mut target = Target(mb, bemu_commands::commands::debugger(), HostSettings::default());
        let (server, mb) = (&mut target.1, &mut target.0);
        server.api("POST", "/api/basic", &[], "10 PRINT 1\n20 GOTO 10\n", mb).unwrap();
        let question = ArgPrompt { id: "basic-run-to-line", title: "A line", kind: ArgKind::BasicLine };
        let ctx = egui::Context::default();
        let mut prompt = prompt::Prompt::new(question.clone());
        // (the field has the keyboard when the question opens: the other field takes it)
        question_frame(&ctx, &mut prompt, &target, false, false);
        for _ in 0..4 {
            question_frame(&ctx, &mut prompt, &target, true, false);
        }
        let answer = question_frame(&ctx, &mut prompt, &target, true, true);
        assert!(matches!(answer, prompt::Answer::Waiting), "typed elsewhere");
        let ctx = egui::Context::default();
        let mut prompt = prompt::Prompt::new(question);
        question_frame(&ctx, &mut prompt, &target, false, false);
        question_frame(&ctx, &mut prompt, &target, false, false);
        let answer = question_frame(&ctx, &mut prompt, &target, false, true);
        assert!(matches!(answer, prompt::Answer::Given(_, Arg::Number(10))), "typed in its field");
    }

    /// Where `text` is drawn in `output` (the centre of its first line), if anywhere.
    fn text_at(output: &egui::FullOutput, text: &str) -> Option<egui::Pos2> {
        fn find(shape: &egui::Shape, text: &str) -> Option<egui::Pos2> {
            match shape {
                egui::Shape::Text(t) if t.galley.text() == text => {
                    Some(t.pos + t.galley.rect.center().to_vec2())
                }
                egui::Shape::Vec(shapes) => shapes.iter().find_map(|s| find(s, text)),
                _ => None,
            }
        }
        output.shapes.iter().find_map(|clipped| find(&clipped.shape, text))
    }

    /// The past kept is said in the status bar (never while it is not), and stops being kept
    /// from there; the debugger's Back buttons are shown either way, the switch with them.
    #[cfg(feature = "rewind")]
    #[test]
    fn the_status_bar_says_the_past_is_kept() {
        let mut target = Target(Motherboard::default(), bemu_commands::commands::debugger(), HostSettings::default());
        let mut bus = CommandBus::default();
        let mut gui = Gui::new();
        let mut time = 0.0;
        let mut step = |gui: &mut Gui, target: &Target, bus: &mut CommandBus, events: Vec<egui::Event>| {
            time += 0.02;
            let raw = egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1400.0, 756.0))),
                time: Some(time),
                focused: true,
                events,
                ..Default::default()
            };
            let mut output = gui.run(raw, target, bus);
            output.textures_delta.clear();
            output
        };
        let click = |pos: egui::Pos2| {
            let button = |pressed| egui::Event::PointerButton {
                pos,
                button: egui::PointerButton::Primary,
                pressed,
                modifiers: egui::Modifiers::NONE,
            };
            vec![egui::Event::PointerMoved(pos), button(true), button(false)]
        };
        gui.handle(&HostRequest::Open(View::Z80));
        step(&mut gui, &target, &mut bus, Vec::new());
        let output = step(&mut gui, &target, &mut bus, Vec::new());
        assert!(text_at(&output, "past 0 s").is_none(), "not kept: not said");
        for label in ["Keep the past", "Back", "Run back"] {
            assert!(text_at(&output, label).is_some(), "{label} shown while the past is not kept");
        }
        // the switch, by hand
        step(&mut gui, &target, &mut bus, click(text_at(&output, "Keep the past").unwrap()));
        bus.run(&mut target);
        assert!(target.1.rewind().is_some());
        let output = step(&mut gui, &target, &mut bus, Vec::new());
        let at = text_at(&output, "past 0 s").expect("the past kept, said in the status bar");
        step(&mut gui, &target, &mut bus, click(at));
        let output = step(&mut gui, &target, &mut bus, Vec::new());
        let at = text_at(&output, "Stop keeping the past").expect("its menu");
        step(&mut gui, &target, &mut bus, click(at));
        bus.run(&mut target);
        assert!(target.1.rewind().is_none());
        let output = step(&mut gui, &target, &mut bus, Vec::new());
        assert!(text_at(&output, "past 0 s").is_none());
    }

    /// Whatever the window's width, no text of the status bar is drawn over another, nor out of
    /// the window: the right side takes its room, the machine's description is cut where it starts.
    #[test]
    fn the_parts_of_the_status_bar_never_overlap() {
        fn texts(shape: &egui::Shape, clip: egui::Rect, found: &mut Vec<(String, egui::Rect)>) {
            match shape {
                egui::Shape::Text(t) => {
                    let seen = t.galley.rect.translate(t.pos.to_vec2()).intersect(clip);
                    if seen.is_positive() {
                        found.push((t.galley.text().to_owned(), seen));
                    }
                }
                egui::Shape::Vec(shapes) => shapes.iter().for_each(|s| texts(s, clip, found)),
                _ => {}
            }
        }
        for width in [700.0, 900.0, 1150.0, 1400.0, 1900.0] {
            let mut settings = HostSettings::default();
            settings.crt_renderer = "GPU · Some Graphics Card (Metal)".to_owned();
            let target = Target(Motherboard::default(), bemu_commands::commands::debugger(), settings);
            let mut bus = CommandBus::default();
            let mut gui = Gui::new();
            let mut output = None;
            for frame in 0..3 {
                let raw = egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(width, 756.0))),
                    time: Some(0.02 * f64::from(frame)),
                    focused: true,
                    ..Default::default()
                };
                let mut out = gui.run(raw, &target, &mut bus);
                out.textures_delta.clear();
                output = Some(out);
            }
            let mut found = Vec::new();
            for clipped in &output.unwrap().shapes {
                texts(&clipped.shape, clipped.clip_rect, &mut found);
            }
            // the bar is the last row of the window
            let bar: Vec<_> = found.into_iter().filter(|(_, rect)| rect.center().y > 756.0 - 30.0).collect();
            assert!(bar.iter().any(|(text, _)| text.ends_with('%')), "{width}: the speed is shown: {bar:?}");
            for (i, (text, rect)) in bar.iter().enumerate() {
                assert!(rect.left() >= 0.0 && rect.right() <= width, "{width}: {text} at {rect:?}");
                for (other, other_rect) in &bar[i + 1..] {
                    assert!(
                        !rect.shrink(0.5).intersects(other_rect.shrink(0.5)),
                        "{width}: {text:?} ({rect:?}) over {other:?} ({other_rect:?})"
                    );
                }
            }
        }
    }

    /// The C4CPC's window: its browser follows the switches and enters folders, a
    /// click on a cartridge starts it, the switches are read by the reset button.
    #[cfg(feature = "ext-c4cpc")]
    #[test]
    fn the_c4cpcs_window_sets_its_switches_and_resets_it() {
        use bemu_ext_c4cpc::c4cpc::C4Cpc;
        let card = std::env::temp_dir().join(format!("bemu_ui_c4cpc_{}", std::process::id()));
        for (slot, name) in [("3/Games", "three.bin"), ("3", "top.bin"), ("F", "menu.bin")] {
            let folder = card.join("_C4CPC").join(slot);
            std::fs::create_dir_all(&folder).unwrap();
            std::fs::write(folder.join(name), [0x18, 0xfe]).unwrap();
        }
        let mut mb = Motherboard::default();
        mb.change_model("6128plus".parse().unwrap());
        mb.plug_cartridge_device(Box::new(C4Cpc::open(&card).unwrap())).unwrap();
        let mut target = Target(mb, bemu_commands::commands::debugger(), HostSettings::default());
        let mut bus = CommandBus::default();
        let ctx = egui::Context::default();
        let mut time = 0.0;
        let mut step = |target: &Target, bus: &mut CommandBus, events: Vec<egui::Event>| {
            time += 0.02;
            let raw = egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(700.0, 700.0))),
                time: Some(time),
                focused: true,
                events,
                ..Default::default()
            };
            let mut output = ctx.run_ui(raw, |ui| super::c4cpc::show(ui, &target.0, bus));
            output.textures_delta.clear();
            output
        };
        let click = |pos: egui::Pos2| {
            let button = |pressed| egui::Event::PointerButton {
                pos,
                button: egui::PointerButton::Primary,
                pressed,
                modifiers: egui::Modifiers::NONE,
            };
            vec![egui::Event::PointerMoved(pos), button(true), button(false)]
        };
        step(&target, &mut bus, Vec::new());
        let output = step(&target, &mut bus, Vec::new());
        assert!(text_at(&output, "/_C4CPC/F/").is_none() && text_at(&output, "menu.bin").is_some());
        let c4cpc = |target: &Target| {
            let c4cpc = target.0.cartridge_device::<C4Cpc>().unwrap();
            (c4cpc.switches(), c4cpc.loaded().unwrap().file_name().unwrap().to_owned())
        };
        let mut click_on = |target: &mut Target, bus: &mut CommandBus, text: &str| {
            let output = step(target, bus, Vec::new());
            let at = text_at(&output, text).unwrap_or_else(|| panic!("no {text}"));
            step(target, bus, click(at));
            bus.run(target);
        };
        // from F to 3: the switches 3 and 4 off
        click_on(&mut target, &mut bus, "3");
        click_on(&mut target, &mut bus, "4");
        assert_eq!(c4cpc(&target), (3, "menu.bin".into()), "read by the reset button only");
        click_on(&mut target, &mut bus, "RESET");
        assert_eq!(c4cpc(&target), (3, "top.bin".into()));
        click_on(&mut target, &mut bus, "Games/");
        click_on(&mut target, &mut bus, "three.bin");
        assert_eq!(c4cpc(&target), (3, "three.bin".into()), "started from the slot's folder");
        click_on(&mut target, &mut bus, "Up");
        click_on(&mut target, &mut bus, "top.bin");
        assert_eq!(c4cpc(&target), (3, "top.bin".into()));
        std::fs::remove_dir_all(&card).unwrap();
    }

    /// The media have a slot each in the status bar, of the same width whatever the machine and the names.
    #[test]
    fn the_slots_of_the_media_keep_their_place() {
        let long = |kind: &str| {
            Some(format!(
                "/somewhere/{}.{kind}",
                "a very long name ".repeat(8)
            ))
        };
        for width in [700.0, 1100.0, 1900.0] {
            let places = |plus: bool, loaded: bool| {
                let mut builder = bemu_core::motherboard::MotherboardBuilder::default();
                if plus {
                    builder.set_model(bemu_core::motherboard::CpcModel::Cpc6128Plus);
                }
                let mut mb = builder.build();
                let mut settings = HostSettings::default();
                if loaded {
                    for (unit, drive) in
                        [bemu_chips::fdc::FdcDrive::A, bemu_chips::fdc::FdcDrive::B]
                            .into_iter()
                            .enumerate()
                    {
                        mb.insert_disc(
                            drive,
                            Some(bemu_media::disc_image::DiscImage::blank_data()),
                        );
                        settings.media.discs[unit] = long("dsk");
                    }
                    settings.media.cartridge = long("cpr");
                }
                let target = Target(mb, bemu_commands::commands::debugger(), settings);
                let (mut gui, mut bus, mut output) = (Gui::new(), CommandBus::default(), None);
                for frame in 0..3 {
                    let raw = egui::RawInput {
                        screen_rect: Some(egui::Rect::from_min_size(
                            egui::Pos2::ZERO,
                            egui::vec2(width, 756.0),
                        )),
                        time: Some(0.02 * f64::from(frame)),
                        focused: true,
                        ..Default::default()
                    };
                    let mut out = gui.run(raw, &target, &mut bus);
                    out.textures_delta.clear();
                    output = Some(out);
                }
                fn left(shape: &egui::Shape, start: &str) -> Option<f32> {
                    match shape {
                        egui::Shape::Text(t) if t.galley.text().starts_with(start) => Some(t.pos.x),
                        egui::Shape::Vec(shapes) => shapes.iter().find_map(|s| left(s, start)),
                        _ => None,
                    }
                }
                let output = output.unwrap();
                ["A: ", "B: ", "tape: ", "cart: "].map(|start| {
                    let bar = output
                        .shapes
                        .iter()
                        .filter(|clipped| clipped.clip_rect.top() > 700.0);
                    bar.filter_map(|clipped| left(&clipped.shape, start))
                        .next()
                        .unwrap_or_else(|| panic!("{width}: no {start}"))
                })
            };
            let empty = places(false, false);
            assert!((empty[1] - empty[0]) > width * 0.08, "{width}: {empty:?}");
            for (plus, loaded) in [(false, true), (true, false), (true, true)] {
                assert_eq!(
                    places(plus, loaded),
                    empty,
                    "{width}, a CPC+: {plus}, media: {loaded}"
                );
            }
        }
    }

    /// The wheel and the right button over a part of the status bar do its usual thing at once:
    /// the volume and mute on the sound, the next speed and pause on the speed.
    #[test]
    fn the_wheel_and_the_right_button_act_on_a_part_of_the_status_bar() {
        use bemu_commands::commands::Speed;
        let mut target = Target(Motherboard::default(), bemu_commands::commands::debugger(), HostSettings::default());
        let mut bus = CommandBus::default();
        let mut gui = Gui::new();
        let mut time = 0.0;
        let mut step = |gui: &mut Gui, target: &Target, bus: &mut CommandBus, events: Vec<egui::Event>| {
            time += 0.02;
            let raw = egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1400.0, 756.0))),
                time: Some(time),
                focused: true,
                events,
                ..Default::default()
            };
            let mut output = gui.run(raw, target, bus);
            output.textures_delta.clear();
            output
        };
        let right_click = |pos: egui::Pos2| {
            let button = |pressed| egui::Event::PointerButton {
                pos,
                button: egui::PointerButton::Secondary,
                pressed,
                modifiers: egui::Modifiers::NONE,
            };
            vec![egui::Event::PointerMoved(pos), button(true), button(false)]
        };
        let wheel = |notches: f32| egui::Event::MouseWheel {
            unit: egui::MouseWheelUnit::Line,
            delta: egui::vec2(0.0, notches),
            phase: egui::TouchPhase::Move,
            source: egui::MouseWheelSource::Wheel,
            modifiers: egui::Modifiers::NONE,
        };
        let volume = target.2.volume;
        let text = format!("vol {volume} %");
        step(&mut gui, &target, &mut bus, Vec::new());
        let output = step(&mut gui, &target, &mut bus, Vec::new());
        let at = text_at(&output, &text).expect("the volume in the status bar");
        // the pointer over it, then the wheel down a notch
        step(&mut gui, &target, &mut bus, vec![egui::Event::PointerMoved(at)]);
        step(&mut gui, &target, &mut bus, vec![wheel(-1.0)]);
        bus.run(&mut target);
        assert!(target.2.volume < volume, "quieter: {} from {volume}", target.2.volume);
        step(&mut gui, &target, &mut bus, right_click(at));
        step(&mut gui, &target, &mut bus, Vec::new());
        bus.run(&mut target);
        assert!(target.2.muted, "muted by the right button");
        // the speed: a notch up is 200 %
        let output = step(&mut gui, &target, &mut bus, Vec::new());
        let at = text_at(&output, "… %").expect("the speed in the status bar");
        step(&mut gui, &target, &mut bus, vec![egui::Event::PointerMoved(at)]);
        step(&mut gui, &target, &mut bus, vec![wheel(1.0)]);
        bus.run(&mut target);
        assert_eq!(target.2.speed, Speed::Factor(2.0));
    }

    /// The status bar's parts open their menus: a click on the CRTC, then on another type, gives
    /// the machine that CRTC; a drive's menu lists its recent discs.
    #[test]
    fn the_status_bar_opens_the_menus_of_its_parts() {
        let mut settings = HostSettings::default();
        settings.media.recent_discs[0] = vec!["/somewhere/game.dsk".into()];
        settings.media.recent_cartridges = vec!["/somewhere/game.cpr".into()];
        let mut target = Target(Motherboard::default(), bemu_commands::commands::debugger(), settings);
        let mut bus = CommandBus::default();
        let mut gui = Gui::new();
        let mut time = 0.0;
        let mut step = |gui: &mut Gui, target: &Target, bus: &mut CommandBus, events: Vec<egui::Event>| {
            time += 0.02;
            let raw = egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1400.0, 756.0))),
                time: Some(time),
                focused: true,
                events,
                ..Default::default()
            };
            let mut output = gui.run(raw, target, bus);
            output.textures_delta.clear();
            output
        };
        let click = |pos: egui::Pos2| {
            let button = |pressed| egui::Event::PointerButton {
                pos,
                button: egui::PointerButton::Primary,
                pressed,
                modifiers: egui::Modifiers::NONE,
            };
            vec![egui::Event::PointerMoved(pos), button(true), button(false)]
        };
        // a click on a part, then on an item of its menu
        let mut choose = |gui: &mut Gui, target: &Target, bus: &mut CommandBus, part: &str, item: &str| {
            let output = step(gui, target, bus, Vec::new());
            let at = text_at(&output, part).unwrap_or_else(|| panic!("no {part} in the status bar"));
            step(gui, target, bus, click(at));
            let output = step(gui, target, bus, Vec::new());
            let at = text_at(&output, item).unwrap_or_else(|| panic!("no {item} in the menu of {part}"));
            step(gui, target, bus, click(at));
        };
        choose(&mut gui, &target, &mut bus, "CRTC 0", "CRTC 2");
        bus.run(&mut target);
        assert_eq!(target.0.crtc_type().number(), 2);
        choose(&mut gui, &target, &mut bus, "A: empty", "game.dsk");
        bus.run(&mut target);
        let reports: Vec<String> = bus.take_reports().map(|r| format!("{r:?}")).collect();
        assert!(
            reports.iter().any(|r| r.contains("game.dsk")),
            "the recent disc was asked for: {reports:?}"
        );
        // the cartridge has its slot on a CPC too
        choose(&mut gui, &target, &mut bus, "cart: empty", "game.cpr");
        bus.run(&mut target);
        let reports: Vec<String> = bus.take_reports().map(|r| format!("{r:?}")).collect();
        assert!(
            reports.iter().any(|r| r.contains("game.cpr")),
            "the recent cartridge was asked for: {reports:?}"
        );
        // the sound, the joysticks and the monitor have their menus too; the monitor's lets the
        // GPU be left for the CPU, the speed's the frames be skipped
        let volume = format!("vol {} %", target.2.volume);
        for (part, item) in [
            (volume.as_str(), "Mute"),
            ("joy", "Open simulated window"),
            ("CTM", "GPU acceleration"),
        ] {
            let output = step(&mut gui, &target, &mut bus, Vec::new());
            let at = text_at(&output, part).unwrap_or_else(|| panic!("no {part} in the status bar"));
            step(&mut gui, &target, &mut bus, click(at));
            let output = step(&mut gui, &target, &mut bus, Vec::new());
            assert!(text_at(&output, item).is_some(), "no {item} in the menu of {part}");
            // closed again: a click away from it
            step(&mut gui, &target, &mut bus, click(egui::pos2(700.0, 300.0)));
            step(&mut gui, &target, &mut bus, Vec::new());
        }
    }
}
