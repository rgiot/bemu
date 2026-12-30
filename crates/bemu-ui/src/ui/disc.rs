//! The disc editor (Tools > Disc tools > Disc editor): a disc image it opens itself, in no drive
//! (see [`super::disc_desk`]), or the disc of a drive, as WinAPE's Disc Editor shows it. Its File system tab lists the AMSDOS files (cpclib-disc's reading, see
//! [`bemu_media::amsdos`]) to import, export, copy to the other drive, rename, delete and change
//! the attributes or header of, their names in the characters of the machine's ROM (those below
//! 32 too). Files of the host dropped on it are put on the disc; files dragged out of it and let
//! go on the CPC's picture are loaded in memory; an ASCII file or a BASIC program can be copied
//! as text. A program is run by the button before its name (the CPC restarts and `RUN"`s it).
//! Its Viewer tab shows a file (see [`super::disc_viewer`]). Its Sector editor tab shows a sector's bytes to change, and its ID, flags and
//! copies. Its CatArt tab shows what CAT shows (see [`super::catart`]). Every change to
//! the disc of a drive goes through the `disc-edit` and `drive-x-import-file` commands.

use std::collections::BTreeSet;
use std::hash::{Hash, Hasher};

use bemu_chips::fdc::FdcDrive;
use bemu_commands::commands::{Arg, CommandBus, CommandTarget};
use bemu_core::motherboard::Motherboard;
use bemu_media::amsdos::{self, Catalogue, FileInfo};
use bemu_media::disc_image::{DiscImage, SectorEdit};
use serde_json::{json, Value};

use super::catart::{CatArt, RomFont};
use super::disc_desk::Desk;
use super::disc_viewer::{file_text, Viewer};
use super::files::FileBrowser;
use super::theme;
use super::widgets::{icon_button, paint_icon, tabs, Icon};
use super::window::{Cx, ViewWindow};

#[derive(Clone, Copy, PartialEq, Eq, Default)]
enum Tab {
    #[default]
    Files,
    Viewer,
    Sectors,
    CatArt,
}

/// What the file browser shown in the window is for (where the system has no dialogs).
#[cfg_attr(feature = "native-dialogs", allow(dead_code))]
enum Browse {
    Import,
    Export(Vec<String>),
}

/// The properties of a file being changed.
struct Properties {
    key: String,
    name: String,
    user: u8,
    read_only: bool,
    system: bool,
    /// Type, load and execution addresses (hexadecimal), when the file has a header.
    header: Option<(u8, String, String)>,
    /// The attributes and the header as they were: what is the same is not written again.
    was: (bool, bool, Option<(u8, String, String)>),
}

/// The ID and flags of a sector being changed.
struct Details {
    side: u8,
    track: u8,
    index: usize,
    id: [String; 4],
    edit: SectorEdit,
}

/// The catalogue read, kept while the disc does not change.
#[derive(Default)]
struct Cached {
    hash: Option<u64>,
    catalogue: Option<Result<Catalogue, String>>,
    /// What the disc is now (its drive, the FDC's counts of writes and of discs put in), and
    /// what it was when it was read: the same, the same disc, not read again.
    now: (usize, u64, u64),
    read_at: Option<(usize, u64, u64)>,
}

impl Cached {
    fn of(&mut self, disc: &DiscImage) -> &Result<Catalogue, String> {
        if self.read_at == Some(self.now) && self.catalogue.is_some() {
            return self.catalogue.as_ref().expect("tested");
        }
        self.read_at = Some(self.now);
        let mut hasher = std::collections::hash_map::DefaultHasher::new();
        for track in 0..disc.nb_tracks() {
            if let Some(t) = disc.track(0, track) {
                for sector in &t.sectors {
                    (sector.r, &sector.data).hash(&mut hasher);
                }
            }
        }
        let hash = hasher.finish();
        if self.hash != Some(hash) || self.catalogue.is_none() {
            self.hash = Some(hash);
            self.catalogue = Some(amsdos::catalogue(disc));
        }
        self.catalogue.as_ref().expect("read above")
    }
}

pub(crate) struct DiscWindow {
    /// The disc shown: of drive A (0) or B (1), or the one opened here ([`DESK`]).
    pub(super) drive: usize,
    desk: Option<Desk>,
    tab: Tab,
    show_system: bool,
    /// A header is added to the files imported without one, and taken off the files exported.
    headers: bool,
    selected: BTreeSet<String>,
    /// The file the next Shift+click selects from.
    anchor: Option<String>,
    /// When the selection was last made by a click (a slower second click renames).
    selected_at: f64,
    renaming: Option<(String, String)>,
    properties: Option<Properties>,
    /// The files to delete, once confirmed.
    deleting: Option<Vec<String>>,
    /// The question's Delete button takes the keyboard when it appears (Enter confirms).
    focus_delete: bool,
    browser: Option<(Browse, FileBrowser)>,
    cached: Cached,
    // the sector editor
    side: u8,
    track: u8,
    sector: usize,
    copy: usize,
    cursor: usize,
    /// The high nibble typed of the byte under the cursor.
    nibble: Option<u8>,
    details: Option<Details>,
    /// The host has files (else what is exported is downloaded, and imported by the page).
    files_here: bool,
    catart: CatArt,
    viewer: Viewer,
    /// The CPC of the CatArt tab booted.
    prepared: bool,
    /// The files being dragged (see [`Self::drag`]), and where the pointer was last seen (egui
    /// forgets it when it leaves a window of the system).
    dragging: Vec<String>,
    drag_pos: Option<egui::Pos2>,
    /// The characters of the machine's ROM, the names drawn with.
    font: Option<RomFont>,
}

const ROW: f32 = 18.0;
/// The column of the run buttons, before the names.
const RUN: f32 = 18.0;
/// A name in mode 1 glyphs: its user and 12 characters ("10:FILENAME.EXT" is clipped a little).
const NAME: f32 = 14.0 * NAME_GLYPH;
const SIZE: f32 = 48.0;
const KIND: f32 = 150.0;
const ADDRESS: f32 = 52.0;
const ATTR: f32 = 36.0;
const BYTES_PER_ROW: usize = 16;
/// The height (and the width) of a character of a name: the ROM's 8×8 as mode 1 shows it, a
/// pixel two points each way (whole points: no column of the glyph lost).
const NAME_GLYPH: f32 = 16.0;

fn drive_of(index: usize) -> FdcDrive {
    if index == 0 {
        FdcDrive::A
    } else {
        FdcDrive::B
    }
}

/// The place of the disc opened in the window, after those of the drives.
const DESK: usize = 2;

/// A place, as the changes name it (`disc-edit`; a drive for all but [`DESK`]).
fn letter(index: usize) -> &'static str {
    ["a", "b", "desk"][index]
}

/// A place, as the window names it.
fn place(index: usize) -> &'static str {
    ["A", "B", "the disc image"][index]
}

/// What the window does to the discs: commands for that of a drive, kept until the window has drawn
/// for its own.
struct Edits<'a> {
    bus: &'a mut CommandBus,
    drive: usize,
    /// Changes of the disc opened in the window, or copies to it.
    changes: Vec<Value>,
    imports: Vec<Arg>,
}

impl Edits<'_> {
    fn edit(&mut self, change: Value) {
        if self.drive == DESK || change["to"] == letter(DESK) {
            self.changes.push(change);
        } else {
            self.bus.push_with(id!("disc-edit"), Some(Arg::Text(change.to_string())));
        }
    }

    fn import(&mut self, arg: Arg) {
        if self.drive == DESK {
            self.imports.push(arg);
        } else {
            self.bus.push_with(&format!("drive-{}-import-file", letter(self.drive)), Some(arg));
        }
    }
}

/// Whether a file can be run from the disc shown, or why not (`None`: it is no program).
fn runnable(drive: usize, file: &FileInfo) -> Option<Result<(), &'static str>> {
    file.runnable().map(|runnable| match drive {
        DESK => runnable.and(Err("Put the disc in a drive to run it")),
        _ => runnable,
    })
}

impl Default for DiscWindow {
    /// On no drive: a disc can be looked at with the CPC left as it is.
    fn default() -> Self {
        Self {
            drive: DESK,
            desk: None,
            tab: Tab::default(),
            show_system: false,
            headers: false,
            selected: BTreeSet::new(),
            anchor: None,
            selected_at: 0.0,
            renaming: None,
            properties: None,
            deleting: None,
            focus_delete: false,
            browser: None,
            cached: Cached::default(),
            side: 0,
            track: 0,
            sector: 0,
            copy: 0,
            cursor: 0,
            nibble: None,
            details: None,
            files_here: false,
            catart: CatArt::default(),
            viewer: Viewer::default(),
            prepared: false,
            dragging: Vec::new(),
            drag_pos: None,
            font: None,
        }
    }
}

/// A field that is all hexadecimal (an address of a file's header).
fn hex(text: &str) -> Option<u16> {
    super::widgets::parse_number(text, 16).and_then(|n| u16::try_from(n).ok())
}

/// A byte of a sector's ID, in hexadecimal.
fn hex_byte(text: &str) -> Option<u8> {
    super::widgets::parse_number(text, 16).and_then(|n| u8::try_from(n).ok())
}

impl ViewWindow for DiscWindow {
    fn forget_textures(&mut self) {
        self.font = None;
        self.catart.forget_texture();
    }
    fn ui(&mut self, ui: &mut egui::Ui, cx: &mut Cx) {
        let (target, bus, _) = cx.parts();
        if !self.prepared {
            self.prepared = true;
            CatArt::prepare();
        }
        let mut drive = self.drive;
        ui.horizontal(|ui| {
            let places = [
                (DESK, "Disc image", "A disc image opened here, in no drive: the CPC does not see it"),
                (0, "Drive A", ""),
                (1, "Drive B", ""),
            ];
            tabs(ui, &mut drive, &places);
            ui.separator();
            tabs(
                ui,
                &mut self.tab,
                &[
                    (Tab::Files, "File system", ""),
                    (Tab::Viewer, "Viewer", "A file's BASIC listing, text or bytes"),
                    (Tab::Sectors, "Sector editor", ""),
                    (Tab::CatArt, "CatArt", "What CAT shows of the disc on a CPC"),
                ],
            );
        });
        self.show(drive);
        if self.drive == DESK {
            let version = self.desk.as_ref().map(|desk| desk.version.0);
            Desk::bar(&mut self.desk, ui, target, bus);
            if self.desk.as_ref().map(|desk| desk.version.0) != version {
                self.leave();
            }
        }
        let fdc = target.motherboard().fdc();
        // the window's own disc is apart while it is drawn
        let mut desk = self.desk.take();
        let mut edits = Edits { bus, drive: self.drive, changes: Vec::new(), imports: Vec::new() };
        let disc = match self.drive {
            DESK => desk.as_ref().map(|desk| &desk.image),
            drive => fdc.image(drive_of(drive)),
        };
        self.cached.now = match &desk {
            Some(desk) if self.drive == DESK => (DESK, desk.version.0, desk.version.1),
            _ => (self.drive, fdc.disc_writes(), fdc.disc_swaps()),
        };
        // where its files can be copied: the other drive, and what else has a disc
        let others: Vec<(usize, bool)> = [0, 1, DESK]
            .into_iter()
            .filter(|&other| other != self.drive)
            .map(|other| (other, if other == DESK { desk.is_some() } else { fdc.has_disk(drive_of(other)) }))
            .filter(|&(other, has_disc)| other != DESK || has_disc)
            .collect();
        match disc {
            Some(disc) => self.disc(ui, target, &mut edits, disc, &others),
            None if self.drive == DESK => {
                ui.separator();
                ui.weak("No disc image open: Open… shows one here, and the CPC keeps the discs it has");
                self.drops(ui, &mut edits, false);
            }
            None => {
                ui.separator();
                ui.weak(format!("No disc in drive {}", super::widgets::drive_letter(self.drive)));
            }
        }
        let Edits { bus, changes, imports, .. } = edits;
        if let Some(desk) = &mut desk {
            imports.iter().for_each(|file| desk.import(file));
            for change in &changes {
                match self.drive {
                    DESK => desk.edit(bus, change),
                    drive => fdc.image(drive_of(drive)).into_iter().for_each(|source| desk.copy_from(source, change)),
                }
            }
        }
        self.desk = desk;
    }

    /// What the window has opened itself, written to `file`.
    #[cfg(not(target_arch = "wasm32"))]
    fn save_as(&mut self, file: &std::path::Path) -> Option<Result<(), String>> {
        self.desk.as_mut().map(|desk| desk.save_as(file))
    }

    fn file(&mut self, _id: &str, file: &std::path::Path) -> Option<Vec<u8>> {
        self.desk.as_mut()?.download(file)
    }

    /// Show the disc of a drive (`a` or `b`: File > Drive A/B > Disc editor…).
    fn go_to(&mut self, what: String) {
        let drive = match what.trim() {
            "a" | "A" => 0,
            "b" | "B" => 1,
            _ => return,
        };
        self.show(drive);
    }

    fn save(&self) -> Value {
        json!({ "drive": self.drive, "sectors": self.tab == Tab::Sectors,
                "catart": self.tab == Tab::CatArt, "viewer": self.tab == Tab::Viewer, "mode": self.catart.mode,
                "system": self.show_system, "headers": self.headers })
    }

    fn load(&mut self, saved: &Value) {
        self.drive = saved["drive"].as_u64().map_or(DESK, |drive| drive.min(DESK as u64) as usize);
        if saved["sectors"].as_bool() == Some(true) {
            self.tab = Tab::Sectors;
        }
        if saved["viewer"].as_bool() == Some(true) {
            self.tab = Tab::Viewer;
        }
        if saved["catart"].as_bool() == Some(true) {
            self.tab = Tab::CatArt;
        }
        self.catart.mode = saved["mode"].as_u64().unwrap_or(1).min(2) as u8;
        self.show_system = saved["system"].as_bool().unwrap_or(false);
        self.headers = saved["headers"].as_bool().unwrap_or(false);
    }
}

/// `DATA (SS 40)`: the format, the sides and the tracks.
fn geometry(format: &str, disc: &DiscImage) -> String {
    format!(
        "{format} ({} {})",
        if disc.is_double_sided() { "DS" } else { "SS" },
        disc.nb_tracks()
    )
}

/// Whether the DOS in AMSDOS's slot is ParaDOS, by the name in its ROM (any version of it): a
/// ROM fitted there, else the page of a CPC+'s cartridge.
fn has_parados(motherboard: &Motherboard) -> bool {
    let named = |rom: &[u8]| rom.windows(7).any(|name| name.eq_ignore_ascii_case(b"parados"));
    match (motherboard.upper_rom(7), motherboard.cartridge_page_of_upper_rom(7)) {
        (Some(rom), _) => named(rom),
        (None, Some(page)) => {
            let rom: Vec<u8> = (0..0x4000)
                .filter_map(|offset| motherboard.read_cartridge_byte(page, offset))
                .collect();
            named(&rom)
        }
        (None, None) => false,
    }
}

impl DiscWindow {
    /// Show the disc of another place.
    fn show(&mut self, drive: usize) {
        if drive != self.drive {
            self.drive = drive;
            self.leave();
        }
    }

    /// Another disc is shown: what was chosen of the last one is not its own.
    fn leave(&mut self) {
        self.selected.clear();
        self.anchor = None;
        self.renaming = None;
        self.properties = None;
        self.deleting = None;
        self.details = None;
        self.browser = None;
        self.nibble = None;
        self.viewer = Viewer::default();
    }

    /// Open a disc image in the window, in no drive.
    pub(super) fn open_disc(&mut self, file: String, image: DiscImage) {
        self.show(DESK);
        let version = self.desk.as_ref().map(|desk| desk.version.0);
        Desk::open(&mut self.desk, image, Some(file));
        if self.desk.as_ref().map(|desk| desk.version.0) != version {
            self.leave();
        }
    }

    /// Put a file of the host on the disc opened in the window. `false`: there is none.
    pub(super) fn import_here(&mut self, file: &Arg) -> bool {
        self.desk.as_mut().map(|desk| desk.import(file)).is_some()
    }

    /// The disc opened in the window, when no file has its changes.
    pub(super) fn unsaved(&mut self) -> Option<&mut Desk> {
        self.desk.as_mut().filter(|desk| desk.changed)
    }

    fn disc(&mut self, ui: &mut egui::Ui, target: &dyn CommandTarget, bus: &mut Edits, disc: &DiscImage, others: &[(usize, bool)]) {
        let file = target.settings().and_then(|s| s.media.discs.get(self.drive)?.clone());
        if let Some(file) = file {
            ui.weak(file);
        }
        ui.separator();
        match self.tab {
            Tab::Files => self.files(ui, target, bus, disc, others),
            Tab::Viewer => {
                self.view(ui, bus, disc);
                self.drops(ui, bus, true);
            }
            Tab::Sectors => {
                self.sectors(ui, bus, disc);
                self.drops(ui, bus, true);
            }
            Tab::CatArt => {
                self.cached.of(disc);
                let hash = self.cached.hash.unwrap_or_default();
                self.catart.show(ui, disc, hash);
                self.drops(ui, bus, true);
            }
        }
    }

    fn files(&mut self, ui: &mut egui::Ui, target: &dyn CommandTarget, bus: &mut Edits, disc: &DiscImage, others: &[(usize, bool)]) {
        let catalogue = match self.cached.of(disc) {
            Ok(catalogue) => catalogue.clone(),
            Err(error) => {
                ui.label(error);
                ui.weak("Its sectors are in the Sector editor");
                return;
            }
        };
        let shown: Vec<&FileInfo> = catalogue
            .files
            .iter()
            .filter(|f| self.show_system || !f.system)
            .collect();
        self.selected
            .retain(|key| catalogue.files.iter().any(|f| f.key() == *key));
        let selection: Vec<String> = shown
            .iter()
            .map(|f| f.key())
            .filter(|key| self.selected.contains(key))
            .collect();
        if catalogue.format == "PARADOS" && !has_parados(target.motherboard()) {
            super::widgets::warning(
                ui,
                "A ParaDOS disc, and the ROM in slot 7 is not ParaDOS: the CPC cannot read it (Machine > ROMs > ParaDOS)",
            );
        }
        let files_here = target.has_file_system();
        self.files_here = files_here;

        ui.horizontal_wrapped(|ui| {
            ui.checkbox(&mut self.show_system, "Show system files");
            ui.checkbox(&mut self.headers, "Add/Remove AMSDOS headers")
                .on_hover_text("A binary header is added to the files imported without one; the header is taken off the files exported");
        });
        ui.horizontal_wrapped(|ui| {
            if ui.button("Import…").on_hover_text("Write a file of the host on the disc").clicked() {
                if files_here {
                    // the system's dialog where there is one (cancelled: nothing), else bemu's own
                    #[cfg(feature = "native-dialogs")]
                    match super::native_dialog::pick_files("Put files on the disc") {
                        super::native_dialog::Answer::Chosen(paths) => {
                            for path in paths {
                                self.import(bus, &path);
                            }
                        }
                        super::native_dialog::Answer::Cancelled => {}
                        super::native_dialog::Answer::Unavailable => {
                            self.browser = Some((Browse::Import, FileBrowser::open(&[])));
                        }
                    }
                    #[cfg(not(feature = "native-dialogs"))]
                    {
                        self.browser = Some((Browse::Import, FileBrowser::open(&[])));
                    }
                } else {
                    // (the page asks the file)
                    match self.drive {
                        DESK => bus.bus.push_id(id!("disc-editor-import")),
                        drive => bus.bus.push_id(&format!("drive-{}-import-file", letter(drive))),
                    }
                }
            }
            let one = (selection.len() == 1)
                .then(|| catalogue.files.iter().find(|f| f.key() == selection[0]))
                .flatten();
            let runnable = one.and_then(|file| runnable(self.drive, file));
            if icon_button(ui, Icon::Run, "Run", runnable == Some(Ok(())))
                .on_hover_text("Restart the CPC and RUN the file selected")
                .on_disabled_hover_text(runnable.and_then(Result::err).unwrap_or("Select a BASIC or binary program"))
                .clicked()
            {
                self.run(bus, &selection[0]);
            }
            if ui.add_enabled(one.is_some(), egui::Button::new("View"))
                .on_hover_text("Show what the file selected holds (double-click)")
                .clicked()
            {
                self.tab = Tab::Viewer;
            }
            ui.separator();
            let some = !selection.is_empty();
            if ui.add_enabled(some, egui::Button::new("Export…")).on_hover_text("Write the files selected on the host").clicked() {
                self.export_asking(bus, &selection);
            }
            for &(other, has_disc) in others {
                if ui
                    .add_enabled(some && has_disc, egui::Button::new(format!("Copy to {}", place(other))))
                    .on_hover_text("Copy the files selected to that disc")
                    .clicked()
                {
                    bus.edit(json!({ "op": "copy", "drive": letter(self.drive), "files": selection, "to": letter(other) }));
                }
            }
            if ui.add_enabled(selection.len() == 1, egui::Button::new("Rename")).clicked() {
                self.start_renaming(&selection[0]);
            }
            if ui.add_enabled(some, egui::Button::new("Delete")).clicked() {
                self.deleting = Some(selection.clone());
            }
            if ui.add_enabled(selection.len() == 1, egui::Button::new("Properties")).clicked() {
                if let Some(file) = catalogue.files.iter().find(|f| f.key() == selection[0]) {
                    self.properties = Some(Properties::of(file));
                }
            }
        });

        self.drops(ui, bus, true);

        if let Some((browse, mut browser)) = self.browser.take() {
            ui.separator();
            ui.label(match browse {
                Browse::Import => "The file to put on the disc:",
                Browse::Export(_) => "The folder to write the files in:",
            });
            let chosen = browser.show(ui);
            let cancelled = ui.button("Cancel").clicked();
            if let Some(path) = chosen {
                match browse {
                    Browse::Import => self.import(bus, &path),
                    Browse::Export(files) => self.export(bus, &files, Some(path.display().to_string())),
                }
            } else if !cancelled {
                self.browser = Some((browse, browser));
            }
            return;
        }

        if let Some(files) = self.deleting.take() {
            // a file deleted is not brought back: asked first
            let mut answer = None;
            egui::Frame::group(ui.style()).show(ui, |ui| {
                ui.horizontal(|ui| {
                    ui.label(match files.as_slice() {
                        [file] => format!("Delete {file} from the disc?"),
                        files => format!("Delete {} files from the disc?", files.len()),
                    });
                    let delete = ui.button("Delete");
                    if std::mem::take(&mut self.focus_delete) {
                        delete.request_focus();
                    }
                    if delete.clicked() {
                        answer = Some(true);
                    }
                    if ui.button("Cancel").clicked() || ui.input(|i| i.key_pressed(egui::Key::Escape)) {
                        answer = Some(false);
                    }
                });
            });
            match answer {
                Some(true) => self.delete(bus, &files),
                Some(false) => {}
                None => self.deleting = Some(files),
            }
            ui.separator();
        } else {
            self.focus_delete = true;
        }

        if let Some(properties) = &mut self.properties {
            if let Some(change) = properties.show(ui) {
                if let Some(changes) = change {
                    for change in changes {
                        bus.edit(json!(change).as_object().map_or(Value::Null, |c| {
                            let mut c = c.clone();
                            c.insert("drive".into(), json!(letter(self.drive)));
                            Value::Object(c)
                        }));
                    }
                }
                self.properties = None;
            }
            ui.separator();
        }

        let mut font = self.font.take();
        RomFont::of(&mut font, ui.ctx(), target.motherboard());
        self.list(ui, bus, disc, &shown, others, font.as_ref());
        self.font = font;
        self.drag(ui, disc);

        ui.separator();
        ui.horizontal(|ui| {
            ui.label(format!(
                "{} selected of {} ({}K free)",
                selection.len(),
                shown.len(),
                catalogue.free_kilobytes
            ));
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                ui.label(geometry(catalogue.format, disc));
            });
        });
    }

    fn run(&self, bus: &mut Edits, file: &str) {
        bus.edit(json!({ "op": "run", "drive": letter(self.drive), "file": file }));
    }

    /// The Viewer tab: the file selected (the first of them), another chosen there.
    fn view(&mut self, ui: &mut egui::Ui, bus: &mut Edits, disc: &DiscImage) {
        let files = match self.cached.of(disc) {
            Ok(catalogue) => catalogue.files.clone(),
            Err(error) => {
                ui.label(error);
                return;
            }
        };
        let shown: Vec<&FileInfo> = files.iter().filter(|f| self.show_system || !f.system).collect();
        let Some(file) = shown
            .iter()
            .find(|f| self.selected.contains(&f.key()))
            .or(shown.first())
        else {
            ui.weak("No files");
            return;
        };
        let version = (self.drive, self.cached.hash.unwrap_or_default());
        let answer = self.viewer.show(ui, disc, version, &shown, file, runnable(self.drive, file));
        if let Some(key) = answer.chosen {
            self.anchor = Some(key.clone());
            self.selected = BTreeSet::from([key]);
        }
        if answer.run {
            self.run(bus, &file.key());
        }
    }

    /// Put the file `path` of the host on the disc (a header added as the window says).
    fn import(&self, bus: &mut Edits, path: &std::path::Path) {
        bus.import(Arg::Text(json!({ "path": path, "header": self.headers }).to_string()));
    }

    /// Export `files` to a folder the user chooses (the system's dialog where there is one;
    /// cancelled: nothing), or download them (a page).
    fn export_asking(&mut self, bus: &mut Edits, files: &[String]) {
        if !self.files_here {
            self.export(bus, files, None);
            return;
        }
        #[cfg(feature = "native-dialogs")]
        match super::native_dialog::pick_folder("The folder to write the files in") {
            super::native_dialog::Answer::Chosen(folder) => {
                self.export(bus, files, Some(folder.display().to_string()));
            }
            super::native_dialog::Answer::Cancelled => {}
            super::native_dialog::Answer::Unavailable => {
                self.browser = Some((Browse::Export(files.to_vec()), FileBrowser::folder()));
            }
        }
        #[cfg(not(feature = "native-dialogs"))]
        {
            self.browser = Some((Browse::Export(files.to_vec()), FileBrowser::folder()));
        }
    }

    fn start_renaming(&mut self, key: &str) {
        let name = key.split_once(':').map_or(key, |(_, n)| n).to_owned();
        self.renaming = Some((key.to_owned(), name));
    }

    /// The files of the host dropped on the window are put on the disc, whatever its tab shows
    /// (a page has its own drop zone, which opens what is dropped).
    fn drops(&mut self, ui: &mut egui::Ui, bus: &mut Edits, disc: bool) {
        let (hovering, dropped) = ui.input(|i| {
            #[cfg(not(target_arch = "wasm32"))]
            let dropped: Vec<std::path::PathBuf> =
                i.raw.dropped_files.iter().map(|f| f.path().to_path_buf()).collect();
            #[cfg(target_arch = "wasm32")]
            let dropped: Vec<std::path::PathBuf> = Vec::new();
            (!i.raw.hovered_files.is_empty(), dropped)
        });
        let over = super::in_native_view(ui.ctx())
            || ui
                .input(|i| i.pointer.latest_pos())
                .is_some_and(|pos| ui.clip_rect().contains(pos));
        if hovering && over {
            ui.colored_label(ui.visuals().hyperlink_color, if disc { "Let go to put the files on the disc" } else { "Let go to open the disc image" });
        }
        if over {
            for path in dropped {
                // a disc image dropped on the window's own disc is the one to show
                let image = self.drive == DESK
                    && path.extension().is_some_and(|extension| ["dsk", "hfe"].iter().any(|disc| extension.eq_ignore_ascii_case(disc)));
                if image {
                    bus.bus.push_with(id!("disc-editor-open"), Some(Arg::Path(path.clone())));
                } else if disc {
                    self.import(bus, &path);
                } else {
                    // (the host opens it)
                    continue;
                }
                super::claim_drop(ui.ctx(), path);
            }
        }
    }

    fn delete(&mut self, bus: &mut Edits, files: &[String]) {
        bus.edit(json!({ "op": "delete", "drive": letter(self.drive), "files": files }));
        self.selected.clear();
    }

    fn export(&self, bus: &mut Edits, files: &[String], folder: Option<String>) {
        bus.edit(json!({ "op": "export", "drive": letter(self.drive), "files": files,
                          "folder": folder, "header": !self.headers }));
    }

    /// The files dragged from the list, while the button is held: let go out of the window, on
    /// the CPC's picture, they are loaded in its memory (as File > Amsdos file > Load does).
    fn drag(&mut self, ui: &egui::Ui, disc: &DiscImage) {
        if self.dragging.is_empty() {
            return;
        }
        if let Some(pos) = ui.input(|i| i.pointer.latest_pos()) {
            self.drag_pos = Some(pos);
        }
        let pos = self.drag_pos;
        if let Some(pos) = pos {
            let names = self.dragging.join(", ");
            egui::Area::new(egui::Id::unique("disc-drag"))
                .order(egui::Order::Tooltip)
                .fixed_pos(pos + egui::vec2(12.0, 12.0))
                .interactable(false)
                .show(ui.ctx(), |ui| {
                    super::widgets::whole_width(ui);
                    egui::Frame::popup(ui.style()).show(ui, |ui| {
                        ui.label(format!("{names}\nLet go on the CPC's screen to load it in memory"));
                    });
                });
        }
        if ui.input(|i| i.pointer.any_down()) {
            return;
        }
        self.drag_pos = None;
        let files = std::mem::take(&mut self.dragging)
            .into_iter()
            .filter_map(|key| {
                let data = amsdos::read_file(disc, &key, true).ok()?;
                let name = key.split_once(':').map_or(key.as_str(), |(_, n)| n).to_owned();
                Some((name, data))
            })
            .collect();
        super::drag_out(ui.ctx(), files, pos);
    }

    /// The table of the files.
    fn list(
        &mut self,
        ui: &mut egui::Ui,
        bus: &mut Edits,
        disc: &DiscImage,
        shown: &[&FileInfo],
        others: &[(usize, bool)],
        rom_font: Option<&RomFont>,
    ) {
        let columns = [
            ("", RUN),
            ("Name", NAME),
            ("Size", SIZE),
            ("Type", KIND),
            ("Load", ADDRESS),
            ("Exec", ADDRESS),
            ("Attr", ATTR),
        ];
        let x_of = |i: usize| -> f32 { columns[..i].iter().map(|c| c.1 + 8.0).sum() };
        let width: f32 = x_of(columns.len());
        // the header
        let (rect, _) = ui.allocate_exact_size(egui::vec2(width, ROW), egui::Sense::hover());
        for (i, (title, _)) in columns.iter().enumerate() {
            ui.painter().text(
                rect.left_center() + egui::vec2(x_of(i) + 2.0, 0.0),
                egui::Align2::LEFT_CENTER,
                *title,
                egui::FontId::proportional(13.0),
                ui.visuals().strong_text_color(),
            );
        }
        let list_id = ui.make_persistent_id("disc-files");
        let height = (ui.available_height() - 30.0).max(ROW * 4.0);
        egui::ScrollArea::vertical()
            .id_salt("disc-files")
            .max_height(height)
            .auto_shrink([false, true])
            .show(ui, |ui| {
                let (area, _) = ui.allocate_exact_size(
                    egui::vec2(width.max(ui.available_width()), (shown.len().max(1) as f32) * ROW),
                    egui::Sense::hover(),
                );
                let background = ui.interact(area, list_id, egui::Sense::click());
                if background.clicked() {
                    background.request_focus();
                    self.selected.clear();
                }
                if shown.is_empty() {
                    ui.painter().text(
                        area.left_center(),
                        egui::Align2::LEFT_CENTER,
                        "No files",
                        egui::FontId::proportional(13.0),
                        ui.visuals().weak_text_color(),
                    );
                }
                let now = ui.input(|i| i.time);
                let focused = background.has_focus();
                if focused {
                    ui.memory_mut(|m| {
                        m.set_focus_lock_filter(
                            list_id,
                            egui::EventFilter {
                                vertical_arrows: true,
                                ..Default::default()
                            },
                        )
                    });
                }
                let mut renamed = None;
                for (row, file) in shown.iter().enumerate() {
                    let key = file.key();
                    let rect = egui::Rect::from_min_size(
                        area.min + egui::vec2(0.0, row as f32 * ROW),
                        egui::vec2(area.width(), ROW),
                    );
                    let response = ui.interact(rect, list_id.with(&key), egui::Sense::click_and_drag());
                    // dragged out of the window: on the CPC's picture, loaded in memory
                    if response.drag_started() && self.renaming.is_none() {
                        if !self.selected.contains(&key) {
                            self.selected = BTreeSet::from([key.clone()]);
                        }
                        self.dragging = shown
                            .iter()
                            .map(|f| f.key())
                            .filter(|k| self.selected.contains(k))
                            .collect();
                    }
                    let selected = self.selected.contains(&key);
                    if selected {
                        ui.painter().rect_filled(rect, 2.0, ui.visuals().selection.bg_fill);
                    } else if response.hovered() {
                        ui.painter().rect_filled(rect, 2.0, ui.visuals().widgets.hovered.weak_bg_fill);
                    }
                    let color = if selected {
                        ui.visuals().selection.stroke.color
                    } else if file.system {
                        ui.visuals().weak_text_color()
                    } else {
                        ui.visuals().text_color()
                    };
                    let header = file.header.as_ref();
                    let cells = [
                        String::new(),
                        {
                            // the ROM font draws every byte, egui's fonts lack the codes below 32
                            let name = if rom_font.is_some() { &file.printed } else { &file.name };
                            if file.user == 0 { name.clone() } else { format!("{}:{}", file.user, name) }
                        },
                        format!("{}K", file.kilobytes),
                        header.map_or("ASCII (no header)".to_owned(), |h| h.type_name.clone()),
                        header.map_or(String::new(), |h| super::widgets::fmt::address(h.load)),
                        header.map_or(String::new(), |h| super::widgets::fmt::address(h.exec)),
                        format!("{}{}", if file.read_only { "R" } else { "" }, if file.system { "S" } else { "" }),
                    ];
                    let editing = self.renaming.as_ref().is_some_and(|(k, _)| *k == key);
                    for (i, cell) in cells.iter().enumerate() {
                        if i == 1 && editing {
                            continue;
                        }
                        let font = if i == 1 || i >= 4 {
                            egui::FontId::monospace(12.0)
                        } else {
                            egui::FontId::proportional(13.0)
                        };
                        let cell_rect = egui::Rect::from_min_size(
                            rect.min + egui::vec2(x_of(i) + 2.0, 0.0),
                            egui::vec2(columns[i].1, ROW),
                        );
                        // the name as the CPC prints it: its ROM's characters, those below 32 too
                        if let (1, Some(rom_font)) = (i, rom_font) {
                            rom_font.paint(&ui.painter().with_clip_rect(cell_rect), cell_rect.left_center(), cell, NAME_GLYPH, color);
                            continue;
                        }
                        ui.painter().with_clip_rect(cell_rect).text(
                            cell_rect.left_center(),
                            egui::Align2::LEFT_CENTER,
                            cell,
                            font,
                            color,
                        );
                    }
                    if editing {
                        let name_rect = egui::Rect::from_min_size(
                            rect.min + egui::vec2(x_of(1), 0.0),
                            egui::vec2(NAME + 8.0, ROW),
                        );
                        if let Some((_, name)) = &mut self.renaming {
                            let field = ui.put(
                                name_rect,
                                egui::TextEdit::singleline(name)
                                    .font(egui::TextStyle::Monospace)
                                    .char_limit(12),
                            );
                            if !field.has_focus() && !field.lost_focus() {
                                field.request_focus();
                            }
                            let (enter, escape) = ui.input(|i| {
                                (i.key_pressed(egui::Key::Enter), i.key_pressed(egui::Key::Escape))
                            });
                            if escape {
                                renamed = Some(None);
                            } else if enter || field.lost_focus() {
                                renamed = Some(Some((key.clone(), name.trim().to_owned())));
                            }
                        }
                    }
                    let tip = format!(
                        "{} bytes on the disc{}{}",
                        file.bytes,
                        header.map_or(String::new(), |h| format!(", {} after the header", h.length)),
                        file.first.map_or(String::new(), |(t, s)| format!("\nStarts on track {t}, sector 0x{s:02X}")),
                    );
                    let response = response.on_hover_text(tip);
                    // over the row, so that the click is the button's
                    if let Some(runnable) = runnable(self.drive, file) {
                        let button = egui::Rect::from_min_size(rect.min, egui::vec2(RUN + 4.0, ROW));
                        let run = ui.interact(button, list_id.with(("run", &key)), egui::Sense::click());
                        let tint = match runnable {
                            Err(_) => ui.visuals().weak_text_color().gamma_multiply(0.5),
                            Ok(()) if run.hovered() => ui.visuals().strong_text_color(),
                            Ok(()) => color,
                        };
                        paint_icon(ui.painter(), button.shrink2(egui::vec2(5.0, 3.0)), Icon::Run, tint);
                        let tip = runnable.err().unwrap_or("Restart the CPC and RUN it");
                        if run.on_hover_text(tip).clicked() && runnable.is_ok() {
                            self.selected = BTreeSet::from([key.clone()]);
                            self.anchor = Some(key.clone());
                            self.run(bus, &key);
                        }
                    }
                    if response.double_clicked() {
                        self.selected = BTreeSet::from([key.clone()]);
                        self.anchor = Some(key.clone());
                        self.renaming = None;
                        self.tab = Tab::Viewer;
                    } else if response.clicked() {
                        background.request_focus();
                        let modifiers = ui.input(|i| i.modifiers);
                        if modifiers.command {
                            if !self.selected.remove(&key) {
                                self.selected.insert(key.clone());
                            }
                            self.anchor = Some(key.clone());
                        } else if modifiers.shift {
                            let from = self
                                .anchor
                                .as_ref()
                                .and_then(|a| shown.iter().position(|f| f.key() == *a))
                                .unwrap_or(row);
                            self.selected = shown[from.min(row)..=from.max(row)]
                                .iter()
                                .map(|f| f.key())
                                .collect();
                        } else if selected && self.selected.len() == 1 && now - self.selected_at > 0.6 {
                            // a click on the file already selected renames it (WinAPE)
                            self.start_renaming(&key);
                        } else {
                            self.selected = BTreeSet::from([key.clone()]);
                            self.anchor = Some(key.clone());
                            self.selected_at = now;
                        }
                    }
                    response.context_menu(|ui| {
                        if !self.selected.contains(&key) {
                            self.selected = BTreeSet::from([key.clone()]);
                        }
                        let selection: Vec<String> = shown
                            .iter()
                            .map(|f| f.key())
                            .filter(|k| self.selected.contains(k))
                            .collect();
                        if runnable(self.drive, file) == Some(Ok(())) && ui.button("Run").clicked() {
                            self.run(bus, &key);
                            ui.close();
                        }
                        if ui.button("View").clicked() {
                            self.selected = BTreeSet::from([key.clone()]);
                            self.tab = Tab::Viewer;
                            ui.close();
                        }
                        ui.separator();
                        if ui.button("Rename").clicked() {
                            self.start_renaming(&key);
                            ui.close();
                        }
                        if ui.button("Delete").clicked() {
                            self.deleting = Some(selection.clone());
                            ui.close();
                        }
                        for &(other, _) in others.iter().filter(|(_, has_disc)| *has_disc) {
                            if ui.button(format!("Copy to {}", place(other))).clicked() {
                                bus.edit(json!({ "op": "copy", "drive": letter(self.drive), "files": selection, "to": letter(other) }));
                                ui.close();
                            }
                        }
                        if ui.button("Export…").clicked() {
                            self.export_asking(bus, &selection);
                            ui.close();
                        }
                        let text = (selection.len() == 1).then(|| file_text(disc, file)).flatten();
                        if ui
                            .add_enabled(text.is_some(), egui::Button::new("Copy as text"))
                            .on_hover_text("The text of an ASCII file, or the listing of a BASIC program, to paste in an editor")
                            .clicked()
                        {
                            if let Some(text) = text {
                                ui.ctx().copy_text(text);
                            }
                            ui.close();
                        }
                        if let Some((track, sector)) = file.first {
                            if ui.button("Show in the sector editor").clicked() {
                                self.show_sector(track, sector);
                                ui.close();
                            }
                        }
                        ui.separator();
                        if ui.button("Properties").clicked() {
                            self.properties = Some(Properties::of(file));
                            ui.close();
                        }
                    });
                }
                match renamed {
                    Some(Some((key, to))) => {
                        let current = key.split_once(':').map_or(key.as_str(), |(_, n)| n);
                        if !to.is_empty() && !to.eq_ignore_ascii_case(current) {
                            bus.edit(json!({ "op": "rename", "drive": letter(self.drive), "file": key, "to": to }));
                            let user = key.split_once(':').map_or("0", |(u, _)| u);
                            self.selected = BTreeSet::from([format!("{user}:{}", to.to_ascii_uppercase())]);
                        }
                        self.renaming = None;
                    }
                    Some(None) => self.renaming = None,
                    None => {}
                }
                // the keys of the list
                if focused && self.renaming.is_none() {
                    let (delete, all, f2, up, down) = ui.input(|i| {
                        (
                            i.key_pressed(egui::Key::Delete),
                            i.modifiers.command && i.key_pressed(egui::Key::A),
                            i.key_pressed(egui::Key::F2),
                            i.key_pressed(egui::Key::ArrowUp),
                            i.key_pressed(egui::Key::ArrowDown),
                        )
                    });
                    let selection: Vec<String> = shown
                        .iter()
                        .map(|f| f.key())
                        .filter(|k| self.selected.contains(k))
                        .collect();
                    if delete && !selection.is_empty() {
                        self.deleting = Some(selection.clone());
                    }
                    if all {
                        self.selected = shown.iter().map(|f| f.key()).collect();
                    }
                    if f2 && selection.len() == 1 {
                        self.start_renaming(&selection[0]);
                    }
                    if (up || down) && !shown.is_empty() {
                        let at = self
                            .anchor
                            .as_ref()
                            .and_then(|a| shown.iter().position(|f| f.key() == *a));
                        let next = match (at, up) {
                            (None, _) => 0,
                            (Some(at), true) => at.saturating_sub(1),
                            (Some(at), false) => (at + 1).min(shown.len() - 1),
                        };
                        let key = shown[next].key();
                        self.selected = BTreeSet::from([key.clone()]);
                        self.anchor = Some(key);
                        self.selected_at = now;
                    }
                }
            });
    }

    /// The sector editor on track `track`, sector number `r` (side 0).
    fn show_sector(&mut self, track: u8, r: u8) {
        self.tab = Tab::Sectors;
        self.side = 0;
        self.track = track;
        self.sector = usize::from(r);
        // the index is found by its number when the tab draws (see `sectors`)
        self.copy = usize::MAX;
        self.cursor = 0;
    }

    fn sectors(&mut self, ui: &mut egui::Ui, bus: &mut Edits, disc: &DiscImage) {
        if !disc.is_double_sided() {
            self.side = 0;
        }
        self.track = self.track.min(disc.nb_tracks().saturating_sub(1));
        // a sector asked by its number (Show in the sector editor)
        if self.copy == usize::MAX {
            self.copy = 0;
            if let Some(index) = disc
                .track(self.side, self.track)
                .and_then(|t| t.sectors.iter().position(|s| usize::from(s.r) == self.sector))
            {
                self.sector = index;
            } else {
                self.sector = 0;
            }
        }
        let bitstream = disc.is_bitstream();
        let track = disc.track(self.side, self.track);
        let count = track.map_or(0, |t| t.sectors.len());
        self.sector = self.sector.min(count.saturating_sub(1));
        let sector = track.and_then(|t| t.sectors.get(self.sector));
        let copies = sector.map_or(1, |s| s.copies());
        self.copy = self.copy.min(copies - 1);

        let mut moved = false;
        ui.horizontal_wrapped(|ui| {
            if disc.is_double_sided() {
                ui.label("Side:");
                moved |= ui.selectable_value(&mut self.side, 0, "A").changed();
                moved |= ui.selectable_value(&mut self.side, 1, "B").changed();
            }
            ui.label("Track:");
            moved |= ui
                .add(egui::DragValue::new(&mut self.track).range(0..=disc.nb_tracks().saturating_sub(1)))
                .changed();
            ui.label("Sector:");
            let current = sector.map_or("—".to_owned(), |s| format!("{:02X}", s.r));
            egui::ComboBox::from_id_salt("disc-sector")
                .selected_text(current)
                .width(56.0)
                .show_ui(ui, |ui| {
                    if let Some(t) = track {
                        for (index, s) in t.sectors.iter().enumerate() {
                            moved |= ui
                                .selectable_value(&mut self.sector, index, format!("{:02X}", s.r))
                                .changed();
                        }
                    }
                });
            if let Some(s) = sector {
                ui.label("Copy:");
                let mut shown = self.copy + 1;
                if ui.add(egui::DragValue::new(&mut shown).range(1..=copies)).changed() {
                    self.copy = shown - 1;
                }
                let place = json!({ "drive": letter(self.drive), "side": self.side, "track": self.track, "sector": self.sector });
                let with = |op: &str| {
                    let mut change = place.clone();
                    change["op"] = json!(op);
                    change
                };
                if ui.add_enabled(!bitstream, egui::Button::new("+").small())
                    .on_hover_text("Add a copy of the sector (a weak sector: the FDC reads its copies in turn)")
                    .clicked()
                {
                    bus.edit(with("add-copy"));
                }
                if ui.add_enabled(!bitstream && copies > 1, egui::Button::new("−").small())
                    .on_hover_text("Remove the last copy of the sector")
                    .clicked()
                {
                    bus.edit(with("remove-copy"));
                }
                let id = format!("({:02X} {:02X} {:02X} {:02X})", s.c, s.h, s.r, s.n);
                let link = ui.link(id).on_hover_text(if bitstream {
                    "The sector's ID (C H R N); an HFE disc's IDs are in its bitstream, edit them on a DSK"
                } else {
                    "The sector's ID (C H R N): double-click to change it, its flags and size"
                });
                if link.double_clicked() || (link.clicked() && self.details.is_none()) {
                    self.details = Some(Details {
                        side: self.side,
                        track: self.track,
                        index: self.sector,
                        id: [s.c, s.h, s.r, s.n].map(|b| format!("{b:02X}")),
                        edit: SectorEdit::of(s),
                    });
                }
                if copies > 1 {
                    ui.label(format!("(x{copies})"));
                }
            }
            if let Some(t) = track {
                ui.label(format!("{} sectors, Gap3: {:02X}", t.sectors.len(), t.gap3));
            } else {
                ui.weak("unformatted");
            }
        });
        if moved {
            self.copy = 0;
            self.cursor = 0;
            self.nibble = None;
            self.details = None;
        }

        if let Some(details) = &mut self.details {
            let timing = disc
                .track_timing(details.side, details.track)
                .and_then(|t| t.data_start.get(details.index).copied());
            match details.show(ui, bitstream, timing) {
                Some(true) => {
                    let id: Vec<u8> = details
                        .id
                        .iter()
                        .map(|t| hex_byte(t).unwrap_or(0))
                        .collect();
                    let e = &details.edit;
                    bus.edit(json!({
                        "op": "sector", "drive": letter(self.drive), "side": details.side,
                        "track": details.track, "sector": details.index,
                        "c": id[0], "h": id[1], "r": id[2], "n": id[3],
                        "deleted": e.deleted, "id_error": e.id_error, "data_error": e.data_error,
                        "stored": e.stored,
                    }));
                    self.details = None;
                }
                Some(false) => self.details = None,
                None => {}
            }
            ui.separator();
        }

        let (Some(t), Some(s)) = (track, sector) else {
            ui.weak("No sector on this track");
            return;
        };
        if s.is_deleted() || s.st1 & bemu_media::disc_image::flag::ST1_DATA_ERROR != 0 {
            let flags = SectorEdit::of(s);
            ui.horizontal(|ui| {
                if flags.deleted {
                    ui.colored_label(theme::legible(ui.visuals(), theme::sector::DELETED), "Deleted data");
                }
                if flags.id_error {
                    ui.colored_label(theme::legible(ui.visuals(), theme::sector::ID_ERROR), "Data error in ID");
                }
                if flags.data_error {
                    ui.colored_label(theme::legible(ui.visuals(), theme::sector::DATA_ERROR), "Data error in data");
                }
            });
        }
        let data = s.read_copy(self.copy, t.filler);
        self.dump(ui, bus, &data);

        ui.separator();
        ui.horizontal(|ui| {
            ui.label(format!(
                "Offset 0x{:04X} · {} bytes stored{}",
                self.cursor,
                s.data.len(),
                if bitstream { " · HFE: written to its bitstream" } else { "" }
            ));
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                let format = self.cached.of(disc).as_ref().map_or("Unknown format", |c| c.format);
                ui.label(geometry(format, disc));
            });
        });
        // Ctrl + arrows move between the sectors (left, right) and the tracks (up, down)
        let (left, right, up, down) = ui.input(|i| {
            let ctrl = i.modifiers.command;
            (
                ctrl && i.key_pressed(egui::Key::ArrowLeft),
                ctrl && i.key_pressed(egui::Key::ArrowRight),
                ctrl && i.key_pressed(egui::Key::ArrowUp),
                ctrl && i.key_pressed(egui::Key::ArrowDown),
            )
        });
        if ui.memory(|m| m.has_focus(ui.make_persistent_id("disc-dump"))) {
            let last_track = disc.nb_tracks().saturating_sub(1);
            if left {
                if self.sector > 0 {
                    self.sector -= 1;
                } else if self.track > 0 {
                    self.track -= 1;
                    self.sector = usize::MAX;
                }
            }
            if right {
                if self.sector + 1 < count {
                    self.sector += 1;
                } else if self.track < last_track {
                    self.track += 1;
                    self.sector = 0;
                }
            }
            if up && self.track > 0 {
                self.track -= 1;
            }
            if down && self.track < last_track {
                self.track += 1;
            }
            if left || right || up || down {
                self.copy = 0;
                self.nibble = None;
                self.details = None;
            }
        }
    }

    /// The bytes of the sector, in hexadecimal and as text: a click puts the cursor on a byte,
    /// hexadecimal digits change it, the arrows move the cursor.
    fn dump(&mut self, ui: &mut egui::Ui, bus: &mut Edits, data: &[u8]) {
        let font = egui::FontId::monospace(12.0);
        let char_width = ui
            .painter()
            .layout_no_wrap("0".into(), font.clone(), egui::Color32::WHITE)
            .size()
            .x;
        let hex_x = 6.0 * char_width;
        let byte_x = |i: usize| hex_x + (i * 3 + usize::from(i >= 8)) as f32 * char_width;
        let text_x = byte_x(BYTES_PER_ROW) + 2.0 * char_width;
        let width = text_x + BYTES_PER_ROW as f32 * char_width + 8.0;
        let rows = data.len().div_ceil(BYTES_PER_ROW);
        let id = ui.make_persistent_id("disc-dump");
        self.cursor = self.cursor.min(data.len().saturating_sub(1));
        let height = (ui.available_height() - 30.0).max(ROW * 4.0);
        egui::ScrollArea::vertical()
            .id_salt("disc-dump-scroll")
            .max_height(height)
            .auto_shrink([false, true])
            .show(ui, |ui| {
                let (rect, _) = ui.allocate_exact_size(
                    egui::vec2(width.max(ui.available_width()), rows as f32 * ROW),
                    egui::Sense::hover(),
                );
                let response = ui.interact(rect, id, egui::Sense::click());
                let focused = response.has_focus();
                if focused {
                    ui.memory_mut(|m| {
                        m.set_focus_lock_filter(
                            id,
                            egui::EventFilter {
                                horizontal_arrows: true,
                                vertical_arrows: true,
                                ..Default::default()
                            },
                        )
                    });
                }
                if response.clicked() {
                    response.request_focus();
                    if let Some(pos) = response.interact_pointer_pos() {
                        let row = ((pos.y - rect.top()) / ROW) as usize;
                        let x = pos.x - rect.left();
                        let column = if x >= text_x {
                            ((x - text_x) / char_width) as usize
                        } else {
                            (0..BYTES_PER_ROW)
                                .rev()
                                .find(|&i| x >= byte_x(i) - char_width * 0.5)
                                .unwrap_or(0)
                        };
                        self.cursor = (row * BYTES_PER_ROW + column.min(BYTES_PER_ROW - 1))
                            .min(data.len().saturating_sub(1));
                        self.nibble = None;
                    }
                }
                let visible = ui.clip_rect();
                let painter = ui.painter();
                let text_color = ui.visuals().text_color();
                let weak = ui.visuals().weak_text_color();
                for row in 0..rows {
                    let top = rect.top() + row as f32 * ROW;
                    if top + ROW < visible.top() || top > visible.bottom() {
                        continue;
                    }
                    let y = top + ROW / 2.0;
                    painter.text(
                        egui::pos2(rect.left(), y),
                        egui::Align2::LEFT_CENTER,
                        format!("{:04X}", row * BYTES_PER_ROW),
                        font.clone(),
                        weak,
                    );
                    for i in 0..BYTES_PER_ROW {
                        let at = row * BYTES_PER_ROW + i;
                        let Some(&byte) = data.get(at) else { break };
                        let x = rect.left() + byte_x(i);
                        let chr = rect.left() + text_x + i as f32 * char_width;
                        if at == self.cursor {
                            let fill = if focused {
                                ui.visuals().selection.bg_fill
                            } else {
                                ui.visuals().widgets.inactive.bg_fill
                            };
                            painter.rect_filled(
                                egui::Rect::from_min_size(egui::pos2(x - 1.0, top + 1.0), egui::vec2(char_width * 2.0 + 2.0, ROW - 2.0)),
                                2.0,
                                fill,
                            );
                            painter.rect_filled(
                                egui::Rect::from_min_size(egui::pos2(chr, top + 1.0), egui::vec2(char_width, ROW - 2.0)),
                                1.0,
                                fill,
                            );
                        }
                        let shown = match (at == self.cursor, self.nibble) {
                            (true, Some(high)) => format!("{high:X}_"),
                            _ => format!("{byte:02X}"),
                        };
                        painter.text(egui::pos2(x, y), egui::Align2::LEFT_CENTER, shown, font.clone(), text_color);
                        let c = if (0x20..0x7f).contains(&byte) { byte as char } else { '.' };
                        painter.text(
                            egui::pos2(chr, y),
                            egui::Align2::LEFT_CENTER,
                            c.to_string(),
                            font.clone(),
                            if c == '.' && byte != b'.' { weak } else { text_color },
                        );
                    }
                }
                if !focused || data.is_empty() {
                    return;
                }
                // the keys: hexadecimal digits change the byte, the arrows move
                let (events, modifiers) = ui.input(|i| (i.events.clone(), i.modifiers));
                let mut cursor = self.cursor as isize;
                for event in events {
                    match event {
                        egui::Event::Text(text) => {
                            for digit in text.chars().filter_map(|c| c.to_digit(16)) {
                                let digit = digit as u8;
                                match self.nibble.take() {
                                    None => self.nibble = Some(digit),
                                    Some(high) => {
                                        bus.edit(json!({
                                            "op": "write", "drive": letter(self.drive), "side": self.side,
                                            "track": self.track, "sector": self.sector, "copy": self.copy,
                                            "offset": cursor.clamp(0, data.len() as isize - 1), "bytes": [high << 4 | digit],
                                        }));
                                        // (several digits of one frame: each its byte)
                                        cursor += 1;
                                    }
                                }
                            }
                        }
                        egui::Event::Key { key, pressed: true, .. } if !modifiers.command => {
                            let step = match key {
                                egui::Key::ArrowLeft => -1,
                                egui::Key::ArrowRight => 1,
                                egui::Key::ArrowUp => -(BYTES_PER_ROW as isize),
                                egui::Key::ArrowDown => BYTES_PER_ROW as isize,
                                egui::Key::Home => -cursor,
                                egui::Key::End => data.len() as isize,
                                egui::Key::Escape => {
                                    self.nibble = None;
                                    0
                                }
                                _ => 0,
                            };
                            if step != 0 {
                                self.nibble = None;
                                cursor += step;
                            }
                        }
                        _ => {}
                    }
                }
                self.cursor = cursor.clamp(0, data.len() as isize - 1) as usize;
                // the cursor kept in view
                let row_top = rect.top() + (self.cursor / BYTES_PER_ROW) as f32 * ROW;
                let row = egui::Rect::from_min_size(egui::pos2(rect.left(), row_top), egui::vec2(10.0, ROW));
                if !visible.contains_rect(row) {
                    ui.scroll_to_rect(row, None);
                }
            });
    }
}

impl Properties {
    fn of(file: &FileInfo) -> Self {
        Self {
            key: file.key(),
            name: file.name.clone(),
            user: file.user,
            read_only: file.read_only,
            system: file.system,
            header: Self::header_of(file),
            was: (file.read_only, file.system, Self::header_of(file)),
        }
    }

    fn header_of(file: &FileInfo) -> Option<(u8, String, String)> {
        file.header
            .as_ref()
            .map(|h| (h.file_type, format!("{:04X}", h.load), format!("{:04X}", h.exec)))
    }

    /// What stops OK: a name of nothing, an address that is not one.
    fn problem(&self) -> Option<&'static str> {
        if self.name.trim().is_empty() {
            return Some("A file has a name");
        }
        match &self.header {
            Some((_, load, exec)) if hex(load).is_none() || hex(exec).is_none() => {
                Some("The addresses are hexadecimal numbers (0 to FFFF)")
            }
            _ => None,
        }
    }

    /// The properties to change; `Some` once closed (with the changes when OK).
    fn show(&mut self, ui: &mut egui::Ui) -> Option<Option<Vec<Value>>> {
        let mut answer = None;
        egui::Frame::group(ui.style()).show(ui, |ui| {
            ui.strong(format!("Properties of {}", self.key));
            egui::Grid::new("disc-properties").num_columns(2).show(ui, |ui| {
                ui.label("Name:");
                ui.add(egui::TextEdit::singleline(&mut self.name).font(egui::TextStyle::Monospace).char_limit(12));
                ui.end_row();
                ui.label("User:");
                ui.add(egui::DragValue::new(&mut self.user).range(0..=15));
                ui.end_row();
                ui.label("Attributes:");
                ui.horizontal(|ui| {
                    ui.checkbox(&mut self.read_only, "Read-only");
                    ui.checkbox(&mut self.system, "System (hidden)");
                });
                ui.end_row();
                if let Some((file_type, load, exec)) = &mut self.header {
                    ui.label("Type:");
                    egui::ComboBox::from_id_salt("disc-file-type")
                        .selected_text(type_name(*file_type))
                        .show_ui(ui, |ui| {
                            for value in [0u8, 1, 2, 3, 4, 5, 6] {
                                ui.selectable_value(file_type, value, type_name(value));
                            }
                        });
                    ui.end_row();
                    for (label, text) in [("Load address: &", load), ("Execution address: &", exec)] {
                        ui.label(label);
                        let wrong = hex(text).is_none().then(|| ui.visuals().error_fg_color);
                        ui.add(
                            egui::TextEdit::singleline(text)
                                .desired_width(48.0)
                                .char_limit(4)
                                .text_color_opt(wrong),
                        );
                        ui.end_row();
                    }
                } else {
                    ui.label("Header:");
                    ui.weak("none (an ASCII file)");
                    ui.end_row();
                }
            });
            let problem = self.problem();
            ui.horizontal(|ui| {
                let ok = ui.add_enabled(problem.is_none(), egui::Button::new("OK"));
                if ok.on_disabled_hover_text(problem.unwrap_or_default()).clicked() {
                    answer = Some(Some(self.changes()));
                }
                if ui.button("Cancel").clicked() {
                    answer = Some(None);
                }
            });
        });
        answer
    }

    /// The changes, the header and attributes first (on the file as it is named), the name last.
    fn changes(&self) -> Vec<Value> {
        let mut changes = Vec::new();
        // (only what changed: a disc is modified by what is written on it)
        if let Some((file_type, load, exec)) = self.header.as_ref().filter(|_| self.header != self.was.2) {
            if let (Some(load), Some(exec)) = (hex(load), hex(exec)) {
                changes.push(json!({ "op": "header", "file": self.key, "type": file_type, "load": load, "exec": exec }));
            }
        }
        if (self.read_only, self.system) != (self.was.0, self.was.1) {
            changes.push(json!({ "op": "attributes", "file": self.key, "read_only": self.read_only, "system": self.system }));
        }
        let to = format!("{}:{}", self.user, self.name.trim().to_ascii_uppercase());
        if to != self.key {
            changes.push(json!({ "op": "rename", "file": self.key, "to": to }));
        }
        changes
    }
}

fn type_name(value: u8) -> String {
    let kind = ["BASIC", "Binary", "Screen image", "ASCII"].get(usize::from((value >> 1) & 7)).copied().unwrap_or("Unknown");
    if value & 1 != 0 {
        format!("Protected {kind}")
    } else {
        kind.to_owned()
    }
}

impl Details {
    /// The ID, flags and size to change; `Some(true)` for OK, `Some(false)` for Cancel.
    fn show(&mut self, ui: &mut egui::Ui, bitstream: bool, position: Option<u64>) -> Option<bool> {
        let mut answer = None;
        egui::Frame::group(ui.style()).show(ui, |ui| {
            ui.strong("Sector details");
            ui.add_enabled_ui(!bitstream, |ui| {
                egui::Grid::new("disc-sector-details").num_columns(2).show(ui, |ui| {
                    ui.label("Track / head:");
                    ui.label(format!("{} / {}", self.track, self.side));
                    ui.end_row();
                    ui.label("Sector ID (C H R N):");
                    ui.horizontal(|ui| {
                        for field in &mut self.id {
                            let wrong = hex_byte(field).is_none().then(|| ui.visuals().error_fg_color);
                            ui.add(
                                egui::TextEdit::singleline(field)
                                    .desired_width(22.0)
                                    .char_limit(2)
                                    .font(egui::TextStyle::Monospace)
                                    .text_color_opt(wrong),
                            );
                        }
                    });
                    ui.end_row();
                    ui.label("Flags:");
                    ui.vertical(|ui| {
                        ui.checkbox(&mut self.edit.deleted, "Deleted data");
                        if ui.checkbox(&mut self.edit.id_error, "Data error in ID").changed() && self.edit.id_error {
                            self.edit.data_error = false;
                        }
                        if ui.checkbox(&mut self.edit.data_error, "Data error in data").changed() && self.edit.data_error {
                            self.edit.id_error = false;
                        }
                    });
                    ui.end_row();
                    ui.label("Bytes stored:");
                    ui.add(egui::DragValue::new(&mut self.edit.stored).range(1..=0x8000).hexadecimal(4, false, true));
                    ui.end_row();
                    if let Some(position) = position {
                        ui.label("Position:");
                        ui.label(format!("{position} µs after the index hole"));
                        ui.end_row();
                    }
                });
            });
            if bitstream {
                ui.weak("An HFE disc: its IDs and flags are cells of its bitstream (convert it to a DSK to change them)");
            }
            ui.horizontal(|ui| {
                // an ID that is no number is not written as 0
                let valid = self.id.iter().all(|field| hex_byte(field).is_some());
                let ok = ui.add_enabled(!bitstream && valid, egui::Button::new("OK"));
                if ok.on_disabled_hover_text("C, H, R and N are hexadecimal bytes (00 to FF)").clicked() {
                    answer = Some(true);
                }
                if ui.button("Cancel").clicked() {
                    answer = Some(false);
                }
            });
        });
        answer
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use bemu_commands::commands::HostRequest;

    /// Properties left as they are write nothing (the disc is not modified); an address that
    /// is none, or no name, stops OK.
    #[test]
    fn parados_is_known_by_its_rom() {
        let mut motherboard = bemu_core::motherboard::MotherboardBuilder::default().build();
        assert!(!has_parados(&motherboard), "AMSDOS");
        let mut rom = vec![0; 0x4000];
        rom[100..107].copy_from_slice(b"ParaDOS");
        motherboard.set_upper_rom(7, Some(&rom)).unwrap();
        assert!(has_parados(&motherboard));

        // a CPC+ whose system cartridge has it in the place of AMSDOS
        let mut builder = bemu_core::motherboard::MotherboardBuilder::default();
        builder.set_model("6128plus".parse().unwrap());
        let mut plus = builder.build();
        assert!(!has_parados(&plus), "the system cartridge's AMSDOS");
        let page = usize::from(plus.cartridge_page_of_upper_rom(7).unwrap());
        // a CPR: a "cbNN" chunk for each page
        let mut chunks = b"AMS!".to_vec();
        for number in 0..=page {
            let mut rom = vec![0; 0x4000];
            if number == page {
                rom[100..107].copy_from_slice(b"PARADOS");
            }
            chunks.extend_from_slice(format!("cb{number:02}").as_bytes());
            chunks.extend_from_slice(&0x4000u32.to_le_bytes());
            chunks.extend(rom);
        }
        let mut cpr = b"RIFF".to_vec();
        cpr.extend_from_slice(&u32::try_from(chunks.len()).unwrap().to_le_bytes());
        cpr.extend(chunks);
        plus.fill_cartridge_device(bemu_chips::asic::Cartridge::from_bytes(&cpr, "test.cpr", None).unwrap());
        assert!(has_parados(&plus));
    }

    #[test]
    fn properties_write_what_changed() {
        let mut disc = DiscImage::formatted_data();
        amsdos::add_file(&mut disc, "0:CODE.BIN", &[0xc9; 10], true).unwrap();
        let catalogue = amsdos::catalogue(&disc).unwrap();
        let mut properties = Properties::of(&catalogue.files[0]);
        assert!(properties.changes().is_empty());
        assert_eq!(properties.problem(), None);
        properties.read_only = true;
        let changes = properties.changes();
        assert_eq!(changes.len(), 1);
        assert_eq!(changes[0]["op"], "attributes");
        if let Some((_, load, _)) = &mut properties.header {
            *load = "XYZ".into();
        }
        assert!(properties.problem().is_some());
        properties = Properties::of(&catalogue.files[0]);
        properties.name = "  ".into();
        assert!(properties.problem().is_some());
    }

    /// The window on a disc of drive A, on a machine, as the pointer uses it.
    struct Shown {
        gui: crate::ui::Gui,
        target: crate::ui::tests::Target,
        bus: CommandBus,
        time: f64,
        /// The texts of the last frame, and where each is (its centre).
        texts: Vec<(String, egui::Pos2)>,
    }

    impl Shown {
        /// `name` of `validation/parados` in drive A, a blank AMSDOS disc in drive B; with the
        /// ParaDOS ROM in the place of AMSDOS or not.
        fn new(name: &str, parados: bool) -> Self {
            let folder = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../validation/parados");
            let disc = DiscImage::from_bytes(&std::fs::read(folder.join(name)).unwrap()).unwrap();
            let mut motherboard = Motherboard::default();
            if parados {
                let mut rom = vec![0; 0x4000];
                rom[100..107].copy_from_slice(b"ParaDOS");
                motherboard.set_upper_rom(7, Some(&rom)).unwrap();
            }
            motherboard.fdc_mut().insert_image(FdcDrive::A, Some(disc));
            motherboard.fdc_mut().insert_image(FdcDrive::B, Some(DiscImage::formatted_data()));
            let target = crate::ui::tests::Target(
                motherboard,
                bemu_commands::commands::debugger(),
                bemu_commands::commands::HostSettings::default(),
            );
            let mut gui = crate::ui::Gui::new();
            gui.handle(&HostRequest::OpenAt(bemu_commands::commands::View::Disc, "a".into()));
            let mut shown = Self { gui, target, bus: CommandBus::default(), time: 0.0, texts: Vec::new() };
            shown.settle();
            shown
        }

        fn frame(&mut self, events: Vec<egui::Event>) {
            fn texts(shape: &egui::Shape, found: &mut Vec<(String, egui::Pos2)>) {
                match shape {
                    egui::Shape::Text(t) => found.push((t.galley.text().to_owned(), t.pos + t.galley.rect.center().to_vec2())),
                    egui::Shape::Vec(shapes) => shapes.iter().for_each(|s| texts(s, found)),
                    _ => {}
                }
            }
            self.time += 0.5; // (two clicks are not a double click)
            let raw = egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1400.0, 900.0))),
                time: Some(self.time),
                focused: true,
                events,
                ..Default::default()
            };
            let mut output = self.gui.run(raw, &self.target, &mut self.bus);
            output.textures_delta.clear();
            self.texts.clear();
            for clipped in &output.shapes {
                texts(&clipped.shape, &mut self.texts);
            }
        }

        /// The commands run, and the window drawn until it shows what they did.
        fn settle(&mut self) {
            self.bus.run(&mut self.target);
            for _ in 0..4 {
                self.frame(Vec::new());
            }
        }

        fn says(&self, part: &str) -> bool {
            self.texts.iter().any(|(text, _)| text.contains(part))
        }

        fn count(&self, text: &str) -> usize {
            self.texts.iter().filter(|(t, _)| t == text).count()
        }

        /// Click the lowest place where `text` is drawn (a question's button is under the bar's).
        fn click(&mut self, text: &str) {
            let at = self
                .texts
                .iter()
                .filter(|(t, _)| t == text)
                .map(|(_, at)| *at)
                .max_by(|a, b| a.y.total_cmp(&b.y))
                .unwrap_or_else(|| panic!("no {text:?} among {:?}", self.texts));
            let button = |pressed| egui::Event::PointerButton {
                pos: at,
                button: egui::PointerButton::Primary,
                pressed,
                modifiers: egui::Modifiers::NONE,
            };
            self.frame(vec![egui::Event::PointerMoved(at), button(true), button(false)]);
            self.settle();
        }

        fn catalogue(&self, drive: FdcDrive) -> Catalogue {
            amsdos::catalogue(self.target.0.fdc().image(drive).unwrap()).unwrap()
        }

        fn names(&self, drive: FdcDrive) -> Vec<String> {
            self.catalogue(drive).files.iter().map(FileInfo::key).collect()
        }
    }

    /// The discs ParaDOS wrote (`tests/parados_discs.rs`), one of each format read.
    const PARADOS_DISCS: [&str; 2] = ["parados_400k.dsk", "parados_10_sectors.dsk"];
    /// What the warning starts with.
    const NOT_PARADOS: &str = "A ParaDOS disc, and the ROM in slot 7 is not ParaDOS";

    #[test]
    fn a_parados_disc_is_listed_and_warned_of_without_parados() {
        for disc in PARADOS_DISCS {
            let shown = Shown::new(disc, true);
            assert_eq!(shown.names(FdcDrive::A), ["0:HELLO.BAS", "0:LISTING.TXT", "0:CODE.BIN", "0:SCREEN.SCR"], "{disc}");
            assert!(shown.says("PARADOS (SS 80)"), "{disc}: {:?}", shown.texts);
            let free = shown.catalogue(FdcDrive::A).free_kilobytes;
            assert!(shown.says(&format!("0 selected of 4 ({free}K free)")), "{disc}");
            for cell in ["BASIC", "ASCII (no header)", "Binary", "0x8000", "0xC000"] {
                assert!(shown.says(cell), "{disc}: {cell}");
            }
            assert!(!shown.says(NOT_PARADOS), "{disc}: with ParaDOS");
            assert!(Shown::new(disc, false).says(NOT_PARADOS), "{disc}: with AMSDOS");
        }
    }

    #[test]
    fn a_program_of_a_parados_disc_is_viewed() {
        for disc in PARADOS_DISCS {
            let mut shown = Shown::new(disc, true);
            shown.click("BASIC");
            assert!(shown.says("1 selected of 4"), "{disc}");
            shown.click("View");
            assert!(shown.says("HELLO FROM PARADOS"), "{disc}: {:?}", shown.texts);
        }
    }

    #[test]
    fn a_file_of_a_parados_disc_is_copied_and_deleted() {
        for disc in PARADOS_DISCS {
            let mut shown = Shown::new(disc, true);
            let free = shown.catalogue(FdcDrive::A).free_kilobytes;
            shown.click("0x8000"); // the load address of CODE.BIN
            shown.click("Copy to B");
            assert_eq!(shown.names(FdcDrive::B), ["0:CODE.BIN"], "{disc}");
            let of = |shown: &Shown, drive| amsdos::read_file(shown.target.0.fdc().image(drive).unwrap(), "0:CODE.BIN", false).unwrap();
            assert_eq!(of(&shown, FdcDrive::B), of(&shown, FdcDrive::A), "{disc}: as ParaDOS wrote it");

            shown.click("Delete");
            assert!(shown.says("Delete 0:CODE.BIN from the disc?"), "{disc}: asked first");
            assert_eq!(shown.count("Delete"), 2, "{disc}");
            shown.click("Delete");
            assert_eq!(shown.names(FdcDrive::A), ["0:HELLO.BAS", "0:LISTING.TXT", "0:SCREEN.SCR"], "{disc}");
            assert!(shown.catalogue(FdcDrive::A).free_kilobytes > free, "{disc}");
            assert!(shown.says("0 selected of 3"), "{disc}");
        }
    }

    /// A disc is opened, changed and saved in the window, the drives left as they are; then put in one.
    #[test]
    fn a_disc_is_edited_in_no_drive() {
        let mut shown = Shown::new(PARADOS_DISCS[0], true);
        let folder = std::env::temp_dir().join(format!("bemu-disc-desk-{}", std::process::id()));
        std::fs::create_dir_all(&folder).unwrap();
        let file = folder.join("mine.dsk");
        let mut disc = DiscImage::formatted_data();
        amsdos::add_file(&mut disc, "0:ONE.BIN", &[1; 300], true).unwrap();
        amsdos::add_file(&mut disc, "0:TWO.BIN", &[2; 300], true).unwrap();
        // (found in the list by their load addresses)
        amsdos::set_header(&mut disc, "0:ONE.BIN", 2, 0x1000, 0x1000).unwrap();
        amsdos::set_header(&mut disc, "0:TWO.BIN", 2, 0x2000, 0x2000).unwrap();
        std::fs::write(&file, disc.to_bytes()).unwrap();
        let on_file = || {
            let disc = DiscImage::from_bytes(&std::fs::read(&file).unwrap()).unwrap();
            amsdos::catalogue(&disc).unwrap().files.iter().map(FileInfo::key).collect::<Vec<_>>()
        };
        let drives = |shown: &Shown| [FdcDrive::A, FdcDrive::B].map(|drive| shown.target.0.fdc().image(drive).cloned());
        let before = drives(&shown);

        shown.click("Disc image");
        assert!(shown.says("No disc image open"), "{:?}", shown.texts);
        let open = |shown: &mut Shown, file: &std::path::Path| {
            let image = bemu_media::disc_image::load_disc_file(&file.display().to_string()).unwrap();
            shown.gui.handle(&HostRequest::EditDisc { file: file.display().to_string(), image: Box::new(image) });
            shown.settle();
        };
        open(&mut shown, &file);
        assert!(shown.says("0 selected of 2") && shown.says("mine.dsk"), "{:?}", shown.texts);

        // changed there only
        shown.click("0x1000");
        shown.click("Delete");
        shown.click("Delete");
        assert!(shown.says("0 selected of 1") && shown.says("mine.dsk (changed)"), "{:?}", shown.texts);
        assert_eq!(on_file(), ["0:ONE.BIN", "0:TWO.BIN"]);
        assert!(drives(&shown) == before);

        // another one waits for an answer, and the end too
        let other = folder.join("other.dsk");
        std::fs::write(&other, DiscImage::formatted_data().to_bytes()).unwrap();
        open(&mut shown, &other);
        assert!(shown.says("Open other.dsk? The changes made here are not saved"));
        shown.click("Cancel");
        assert!(shown.says("mine.dsk (changed)"));
        assert!(shown.gui.handle(&HostRequest::Quit), "asked first");
        shown.settle();
        assert!(shown.says("(mine.dsk) has changes that are not saved") && !shown.gui.take_quit());
        shown.click("Cancel");
        assert!(!shown.says("has changes that are not saved") && !shown.gui.take_quit());

        // copied from a drive, saved
        shown.click("Drive A");
        shown.click("0x8000"); // the load address of CODE.BIN
        shown.click("Copy to the disc image");
        assert!(drives(&shown) == before);
        shown.click("Disc image");
        shown.click("Save");
        assert_eq!(on_file(), ["0:CODE.BIN", "0:TWO.BIN"]);
        assert!(!shown.says("(changed)"));
        assert!(!shown.gui.handle(&HostRequest::Quit), "nothing to lose");

        // to the disc of a drive, then in the drive
        shown.click("0x8000");
        shown.click("Copy to B");
        assert_eq!(shown.names(FdcDrive::B), ["0:CODE.BIN"]);
        shown.click("Insert in A");
        assert_eq!(shown.names(FdcDrive::A), ["0:CODE.BIN", "0:TWO.BIN"]);
        std::fs::remove_dir_all(&folder).unwrap();
    }

    /// Written to another file, the disc is that one's; a file another program wrote is not lost at once.
    #[test]
    fn a_disc_edited_is_saved_as_another() {
        let folder = std::env::temp_dir().join(format!("bemu-disc-desk-as-{}", std::process::id()));
        std::fs::create_dir_all(&folder).unwrap();
        let (dsk, hfe) = (folder.join("new.dsk"), folder.join("new.hfe"));
        let mut desk = None;
        Desk::open(&mut desk, DiscImage::formatted_data(), None);
        let mut desk = desk.unwrap();
        assert!(!desk.save(), "a new disc has no file");
        desk.edit(&mut CommandBus::default(), &json!({ "op": "put", "contents": [["0:A.BIN", [1, 2, 3]]] }));
        assert!(desk.changed);
        desk.edit(&mut CommandBus::default(), &json!({ "op": "rename", "file": "0:NONE", "to": "0:B" }));
        assert!(desk.trouble().is_some());
        desk.save_as(&dsk).unwrap();
        assert!(!desk.changed && desk.trouble().is_none());
        desk.save_as(&hfe).unwrap();
        assert!(desk.image.is_hfe() && desk.name() == "new.hfe");
        assert_eq!(amsdos::read_file(&desk.image, "0:A.BIN", true).unwrap()[..3], [1, 2, 3]);
        assert!(!DiscImage::from_bytes(&std::fs::read(&dsk).unwrap()).unwrap().is_hfe());

        desk.save_as(&dsk).unwrap();
        let later = std::time::SystemTime::now() + std::time::Duration::from_secs(10);
        std::fs::File::options().write(true).open(&dsk).unwrap().set_modified(later).unwrap();
        desk.edit(&mut CommandBus::default(), &json!({ "op": "delete", "files": ["0:A.BIN"] }));
        assert!(!desk.save() && desk.trouble().is_some_and(|why| why.contains("wrote the file since")));
        assert!(desk.save(), "asked again");
        std::fs::remove_dir_all(&folder).unwrap();
    }
}
