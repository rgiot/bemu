//! The Demozoo window: the catalogue of Amstrad CPC / Amstrad Plus demos, a name/kind filter, a
//! summary (screenshot, title, authors) and a play button that downloads a demo and inserts it in
//! drive A.

use std::path::PathBuf;
use std::sync::{Arc, Mutex};

use crate::commands::{Arg, Command};
use crate::autorun::{analyze_amsdos_file, AmsdosFileAnalysis};
use databases::{CpcPowerProduction, Demozoo, Production, ProductionDetails};

/// Extensions to ignore as downloads (videos, images, docs).
const IGNORE_EXTENSIONS: &[&str] = &[
    "mp4", "webm", "avi", "mov", "mkv", "wmv", "flv", "ogg",
    "png", "jpg", "jpeg", "gif", "bmp", "webp",
    "txt", "pdf", "doc", "docx", "nfo", "diz", "ini", "cfg",
];

/// Disc image extensions we can insert into drive A.
const DISC_EXTENSIONS: &[&str] = &["dsk", "hfe", "img"];

/// BASIC file extension we can run.
const BASIC_EXTENSION: &str = "bas";

/// Check if a filename has an extension we should ignore (videos, images, docs).
fn is_ignored(filename: &str) -> bool {
    let Some(ext) = std::path::Path::new(filename).extension() else { return false };
    let lower = ext.to_string_lossy().to_ascii_lowercase();
    IGNORE_EXTENSIONS.iter().any(|&e| e == lower)
}

/// Check if a filename is a disc image extension.
fn is_disc_image(filename: &str) -> bool {
    let Some(ext) = std::path::Path::new(filename).extension() else { return false };
    let lower = ext.to_string_lossy().to_ascii_lowercase();
    DISC_EXTENSIONS.iter().any(|&e| e == lower)
}

/// Check if a filename is a BASIC extension.
fn is_basic(filename: &str) -> bool {
    let Some(ext) = std::path::Path::new(filename).extension() else { return false };
    let lower = ext.to_string_lossy().to_ascii_lowercase();
    lower == BASIC_EXTENSION
}

/// Check if a filename is an archive extension (zip, 7z, tar.gz, tgz).
fn is_archive(filename: &str) -> bool {
    let Some(ext) = std::path::Path::new(filename).extension() else { return false };
    let lower = ext.to_string_lossy().to_ascii_lowercase();
    ["zip", "7z", "gz", "tgz"].iter().any(|&e| e == lower)
}

/// One window of the catalogue.
pub struct DemozooView {
    demozoo: Arc<Mutex<Demozoo>>,
    state: Arc<Mutex<DemozooState>>,
    /// The decoded screenshot of the selected production, held in the view (single-threaded) so
    /// no background thread can drop the egui texture while it is being painted. Keyed by the
    /// bytes it was decoded from: recreated only when the selection's screenshot changes.
    screenshot: Option<(Vec<u8>, egui::TextureHandle)>,
}

impl Default for DemozooView {
    fn default() -> Self {
        Self {
            demozoo: Arc::new(Mutex::new(Demozoo::default())),
            state: Arc::new(Mutex::new(DemozooState::default())),
            screenshot: None,
        }
    }
}

impl crate::ui::window::ViewWindow for DemozooView {
    fn ui(&mut self, ui: &mut egui::Ui, cx: &mut crate::ui::window::Cx) {
        let ctx = ui.ctx().clone();
        self.state.lock().unwrap().ctx = Some(ctx.clone());
        let demozoo = self.demozoo.clone();
        let state = self.state.clone();

        // take a snapshot for rendering (no lock held while egui draws)
        let s = self.state.lock().unwrap().snapshot();

        // start loading the catalogue on first use
        if matches!(&s.catalogue, Catalogue::Idle) {
            start_catalogue(self, &demozoo, &state, ctx.clone(), false);
        }

        // a downloaded file ready to insert: push the disc / autotype command on the main thread
        if let Play::Insert(ref path) = s.play {
            let path = path.clone();
            let filename = path.file_name().unwrap_or_default().to_string_lossy().to_string();
            if is_ignored(&filename) {
                self.state.lock().unwrap().play = Play::Idle;
                self.state.lock().unwrap().status = "file ignored (video / non-ROM)".to_owned();
            } else if is_disc_image(&filename) {
                cx.bus.push(
                    Command::with_arg(
                        "drive-a-select-disc",
                        Arg::Text(path.to_string_lossy().into_owned()),
                    )
                    .expect("drive-a-select-disc exists"),
                );
                self.state.lock().unwrap().play = Play::Idle;
                self.state.lock().unwrap().status = "inserted in drive A — autorunning…".to_owned();
            } else if is_archive(&filename) {
                // ZIP / 7z / tar.gz: read the archive and inspect contents.
                let bytes = std::fs::read(&path).unwrap_or_default();
                let discs = crate::disc_image::archive_disc_entries(&bytes);
                if !discs.is_empty() {
                    // Archive holds one or more disc images: pass to drive-a-select-disc.
                    cx.bus.push(
                        Command::with_arg(
                            "drive-a-select-disc",
                            Arg::Text(path.to_string_lossy().into_owned()),
                        )
                        .expect("drive-a-select-disc exists"),
                    );
                    self.state.lock().unwrap().play = Play::Idle;
                    self.state.lock().unwrap().status = "archive in drive A — autorunning…".to_owned();
                } else {
                    // No disc images inside: look for a BASIC file and run it.
let has_bas = bytes.starts_with(b"PK\x03\x04") && {
                    zip::ZipArchive::new(std::io::Cursor::new(&bytes))
                        .map(|a| a.file_names().any(|n| n.to_ascii_lowercase().ends_with(".bas")))
                        .unwrap_or(false)
                };
                    let analysis = if has_bas {
                        Some(analyze_amsdos_file(&filename, &bytes))
                    } else {
                        None
                    };
                    self.state.lock().unwrap().play = Play::Idle;
                    self.state.lock().unwrap().status = match analysis {
                        Some(AmsdosFileAnalysis::Basic { load_address, data }) => {
                            format!("BASIC at {:04X} in archive ({} bytes data)", load_address, data.len())
                        }
                        Some(AmsdosFileAnalysis::Binary { load_address, .. }) => {
                            format!("binary at {:04X} in archive (unsupported)", load_address)
                        }
                        Some(AmsdosFileAnalysis::Ascii { .. }) => {
                            format!("downloaded archive with BASIC text: {}", filename)
                        }
                        None => format!("downloaded archive (no disc or BASIC): {}", filename),
                    };
                }
            } else if is_basic(&filename) {
                // Plain .bas file: analyse AMSDOS header, show status.
                let bytes = std::fs::read(&path).unwrap_or_default();
                let analysis = analyze_amsdos_file(&filename, &bytes);
                match analysis {
                    AmsdosFileAnalysis::Ascii { .. } => {
                        self.state.lock().unwrap().play = Play::Idle;
                        self.state.lock().unwrap().status = format!("downloaded BASIC (text): {}", filename);
                    }
                    AmsdosFileAnalysis::Basic { load_address, data } => {
                        self.state.lock().unwrap().play = Play::Idle;
                        self.state.lock().unwrap().status = format!("BASIC header at {:04X} loaded ({} bytes data)", load_address, data.len());
                    }
                    AmsdosFileAnalysis::Binary { load_address, .. } => {
                        self.state.lock().unwrap().play = Play::Idle;
                        self.state.lock().unwrap().status = format!("binary at {:04X} (unsupported from demozoo)", load_address);
                    }
                }
            } else {
                // Unknown file type: just show as downloaded
                self.state.lock().unwrap().play = Play::Idle;
                self.state.lock().unwrap().status = format!("downloaded: {}", filename);
            }
        }

        self.render(ui, &s, &demozoo, &state, &ctx);
    }

    fn save(&self) -> serde_json::Value {
        serde_json::Value::Null
    }
}

/// A snapshot of the view's state, cloned for rendering without holding the lock.
#[derive(Clone, Default)]
struct Snapshot {
    catalogue: Catalogue,
    search: String,
    kind: String,
    author: String,
    filtered: Vec<Production>,
    selected: Option<u64>,
    details: Option<ProductionDetails>,
    details_error: Option<String>,
    details_loading: bool,
    screenshot_url: Option<String>,
    screenshot_bytes: Option<Vec<u8>>,
    status: String,
    play: Play,
    kinds: Vec<String>,
    authors: Vec<String>,
    cpc_power: Option<CpcPowerProduction>,
    cpc_power_loading: bool,
    cpc_power_error: Option<String>,
}

#[derive(Clone, Default)]
enum Catalogue {
    #[default]
    Idle,
    /// Pages fetched / total pages while loading.
    Loading,
    Loaded(Vec<Production>),
    Error(String),
}

#[derive(Clone, Default)]
enum Play {
    #[default]
    Idle,
    /// Downloading the selected file.
    Loading,
    /// Path ready to insert into drive A.
    Insert(PathBuf),
    Error(String),
}

struct DemozooState {
    ctx: Option<egui::Context>,
    catalogue: Catalogue,
    search: String,
    kind: String,
    author: String,
    filtered: Vec<Production>,
    selected: Option<u64>,
    details: Option<ProductionDetails>,
    details_error: Option<String>,
    details_loading: bool,
    screenshot_url: Option<String>,
    screenshot_bytes: Option<Vec<u8>>,
    status: String,
    play: Play,
    kinds: Vec<String>,
    authors: Vec<String>,
    /// CPC Power production details (fetched on demand)
    cpc_power: Option<CpcPowerProduction>,
    cpc_power_loading: bool,
    cpc_power_error: Option<String>,
}

impl Default for DemozooState {
    fn default() -> Self {
        Self {
            ctx: None,
            catalogue: Catalogue::Idle,
            search: String::new(),
            kind: String::new(),
            author: String::new(),
            filtered: Vec::new(),
            selected: None,
            details: None,
            details_error: None,
            details_loading: false,
            screenshot_url: None,
            screenshot_bytes: None,
            status: String::new(),
            play: Play::Idle,
            kinds: Vec::new(),
            authors: Vec::new(),
            cpc_power: None,
            cpc_power_loading: false,
            cpc_power_error: None,
        }
    }
}

impl DemozooState {
    fn snapshot(&self) -> Snapshot {
        Snapshot {
            catalogue: self.catalogue.clone(),
            search: self.search.clone(),
            kind: self.kind.clone(),
            author: self.author.clone(),
            filtered: self.filtered.clone(),
            selected: self.selected,
            details: self.details.clone(),
            details_error: self.details_error.clone(),
            details_loading: self.details_loading,
            screenshot_url: self.screenshot_url.clone(),
            screenshot_bytes: self.screenshot_bytes.clone(),
            status: self.status.clone(),
            play: self.play.clone(),
            kinds: self.kinds.clone(),
            authors: self.authors.clone(),
            cpc_power: self.cpc_power.clone(),
            cpc_power_loading: self.cpc_power_loading,
            cpc_power_error: self.cpc_power_error.clone(),
        }
    }
}

impl DemozooView {
    fn render(
        &mut self,
        ui: &mut egui::Ui,
        s: &Snapshot,
        demozoo: &Arc<Mutex<Demozoo>>,
        state: &Arc<Mutex<DemozooState>>,
        ctx: &egui::Context,
    ) {
        let mut search = s.search.clone();
        let mut kind = s.kind.clone();
        let mut author = s.author.clone();

        // heading with status bar
        ui.heading("Demozoo — Amstrad CPC / Amstrad Plus");
        if !s.status.is_empty() {
            let color = if s.status.starts_with("error") || s.status.starts_with("Error") {
                egui::Color32::RED
            } else if s.status == "ready" {
                egui::Color32::from_rgb(0, 200, 0)
            } else {
                egui::Color32::from_rgb(200, 200, 0)
            };
            ui.colored_label(
                color,
                egui::RichText::new(&s.status).strong().small(),
            );
        }

        egui::Grid::new("demozoo-filters").striped(true).show(ui, |ui| {
            ui.label("Search by name");
            ui.text_edit_singleline(&mut search);
            if ui.button("Clear").clicked() {
                search.clear();
            }
            ui.end_row();
            ui.label("Kind");
            egui::ComboBox::from_label("")
                .selected_text(if s.kind.is_empty() { "all" } else { &s.kind })
                .show_ui(ui, |ui| {
                    if ui.selectable_label(s.kind.is_empty(), "all").clicked() {
                        kind.clear();
                    }
                    for k in &s.kinds {
                        if ui.selectable_label(s.kind == *k, k).clicked() {
                            kind = k.clone();
                        }
                    }
                });
            ui.end_row();
            ui.label("Author");
            let author_resp = ui.add(
                egui::TextEdit::singleline(&mut author)
                    .hint_text("type a name…")
                    .desired_width(180.0),
            );
            if author_resp.has_focus() {
                let q = author.to_lowercase();
                let matches: Vec<String> = s
                    .authors
                    .iter()
                    .filter(|a| q.is_empty() || a.to_lowercase().contains(&q))
                    .take(10)
                    .cloned()
                    .collect();
                if !matches.is_empty() {
                    egui::Frame::popup(ui.style()).show(ui, |ui| {
                        egui::ScrollArea::vertical().max_height(160.0).show(ui, |ui| {
                            for a in matches {
                                if ui.selectable_label(false, &a).clicked() {
                                    author = a;
                                }
                            }
                        });
                    });
                }
            }
            ui.end_row();
            if ui.button("Refresh catalogue").clicked() {
                start_catalogue(self, demozoo, state, ctx.clone(), true);
            }
        });

        // progress during catalogue loading
        if matches!(s.catalogue, Catalogue::Loading) {
            ui.separator();
            ui.label("Loading catalogue…");
        }

        // recompute the filtered list when the filters change
        if search != s.search || kind != s.kind || author != s.author {
            let mut st = self.state.lock().unwrap();
            st.search = search;
            st.kind = kind;
            st.author = author;
            st.filtered = filter_catalogue(&st.catalogue, &st.search, &st.kind, &st.author);
            drop(st);
        }

        ui.separator();

        ui.columns(2, |uis| {
            let (left, right) = uis.split_at_mut(1);
            let list_ui = &mut left[0];
            let summary_ui = &mut right[0];

            list_ui.label("Productions");
            match &s.catalogue {
                Catalogue::Loading => {
                    let _ = list_ui.spinner();
                }
                Catalogue::Error(error) => {
                    list_ui.colored_label(egui::Color32::RED, error);
                    if list_ui.button("Retry").clicked() {
                        start_catalogue(self, demozoo, state, ctx.clone(), true);
                    }
                }
                Catalogue::Loaded(_) => {
                    let filtered = filter_catalogue(&s.catalogue, &s.search, &s.kind, &s.author);
                    egui::ScrollArea::vertical()
                        .max_height(420.0)
                        .show(list_ui, |ui| {
                            let mut newly_selected = None;
                            for production in &filtered {
                                let chosen = s.selected == Some(production.id);
                                if ui.selectable_label(chosen, &production.title).clicked() {
                                    newly_selected = Some(production.id);
                                }
                                ui.label(
                                    egui::RichText::new(format!(
                                        "{} · {}",
                                        production.r#type,
                                        production.date.as_deref().unwrap_or("")
                                    ))
                                    .small()
                                    .color(egui::Color32::GRAY),
                                );
                            }
                            if let Some(id) = newly_selected {
                                let mut st = self.state.lock().unwrap();
                                st.selected = Some(id);
                                st.details = None;
                                st.details_error = None;
                                st.screenshot_url = None;
                                st.screenshot_bytes = None;
                                drop(st);
                            }
                            if filtered.is_empty() && !s.search.is_empty() {
                                ui.label("no production matches");
                            }
                        });
                }
                Catalogue::Idle => {}
            }

            // summary on the right
            summary_ui.heading("Summary");
            let selected_id = s.selected;
            let production = s
                .filtered
                .iter()
                .find(|p| p.id == selected_id.unwrap_or(0));

            match production {
                None => {
                    summary_ui.label("Select a production to see its summary.");
                }
                Some(production) => {
                    // load the details (screenshot, downloads) on demand
                    let details_ready = s.details.is_some() || s.details_error.is_some();
                    if !details_ready && !s.details_loading && s.selected == Some(production.id) {
                        let mut st = self.state.lock().unwrap();
                        st.details_loading = true;
                        let demozoo = demozoo.clone();
                        let state = state.clone();
                        let ctx = (*ctx).clone();
                        let id = production.id;
                        drop(st);
                        std::thread::spawn(move || {
                            let mut demozoo = demozoo.lock().unwrap();
                            let result = demozoo.details(id);
                            let mut s = state.lock().unwrap();
                            s.details_loading = false;
                            match result {
                                Ok(details) => {
                                    let screenshot_url = details
                                        .screenshot
                                        .as_ref()
                                        .and_then(|sc| Some(sc.standard_url.clone()));
                                    let bytes = screenshot_url
                                        .as_ref()
                                        .and_then(|url| demozoo.fetch_bytes(url).ok());
                                    s.details = Some(details);
                                    s.screenshot_url = screenshot_url;
                                    s.screenshot_bytes = bytes;
                                    // auto-fetch cpc-power if linked
                                    if let Some(details) = s.details.as_ref() {
                                        if details.external_links.iter().any(|l| l.url.contains("cpc-power.com")) {
                                            let _ = demozoo.cpc_production(id);
                                        }
                                    }
                                }
                                Err(error) => s.details_error = Some(error),
                            }
                            drop(s);
                            ctx.request_repaint();
                        });
                    }

                    summary_ui.heading(&production.title);
                    if !production.platforms.is_empty() {
                        let plus = production
                            .platforms
                            .iter()
                            .any(|p| p.contains("Plus"));
                        let color = if plus {
                            egui::Color32::from_rgb(255, 165, 0)
                        } else {
                            egui::Color32::GRAY
                        };
                        summary_ui.label(
                            egui::RichText::new(production.platforms.join(", "))
                                .small()
                                .color(color),
                        );
                    }
                    summary_ui.label(
                        egui::RichText::new(format!(
                            "{} · {}",
                            production.r#type,
                            production.date.as_deref().unwrap_or("")
                        ))
                        .small(),
                    );
                    if !production.authors.is_empty() {
                        summary_ui.label("by");
                        let names: Vec<String> = production
                            .authors
                            .iter()
                            .map(|a| format!("{} ({})", a.name, a.kind))
                            .collect();
                        summary_ui.label(names.join(" · "));
                    }

                    summary_ui.separator();
                    summary_ui.label("Screenshot");
                    // Decode + upload on demand, caching in the view (single-threaded) so the
                    // egui texture handle is never dropped by a background thread mid-paint.
                    let texture: Option<egui::TextureHandle> = if let Some(bytes) = &s.screenshot_bytes {
                        let same = self
                            .screenshot
                            .as_ref()
                            .is_some_and(|(prev, _)| prev.as_slice() == bytes.as_slice());
                        if same {
                            self.screenshot.as_ref().map(|(_, t)| t.clone())
                        } else {
                            match image::load_from_memory(bytes) {
                                Ok(img) => {
                                    let rgba = img.to_rgba8();
                                    let size = [rgba.width() as _, rgba.height() as _];
                                    let color_image =
                                        egui::ColorImage::from_rgba_unmultiplied(size, rgba.as_raw());
                                    let tex = ctx.load_texture(
                                        format!("demozoo-screenshot-{}", bytes.len()),
                                        color_image,
                                        egui::TextureOptions::LINEAR,
                                    );
                                    self.screenshot = Some((bytes.clone(), tex.clone()));
                                    Some(tex)
                                }
                                Err(_) => None,
                            }
                        }
                    } else {
                        self.screenshot = None;
                        None
                    };
                    if let Some(texture) = &texture {
                        summary_ui.add(
                            egui::Image::new(texture)
                                .max_width(340.0)
                                .fit_to_original_size(1.0),
                        );
                    } else if let Some(url) = &s.screenshot_url {
                        summary_ui.label(url);
                        if summary_ui.button("open in browser").clicked() {
                            ctx.open_url(egui::OpenUrl::same_tab(url.clone()));
                        }
                    } else if s.details_loading {
                        summary_ui.spinner();
                    } else {
                        summary_ui.label("no screenshot");
                    }

                    summary_ui.separator();
                    summary_ui.label("Downloads");
                    let downloads = match &s.details {
                        Some(details) => &details.downloads,
                        None => &Vec::new(),
                    };
                    if downloads.is_empty() {
                        summary_ui.label("no downloadable file");
                    }
                    for link in downloads {
                        summary_ui.horizontal(|ui| {
                            ui.label(&link.name);
                            let disabled = matches!(&s.play, Play::Loading);
                            let loading = matches!(&s.play, Play::Loading);
                            if loading {
                                ui.spinner();
                            } else if ui.add_enabled(!disabled, egui::Button::new("Play")).clicked() {
                                let mut st = self.state.lock().unwrap();
                                st.play = Play::Loading;
                                let demozoo = demozoo.clone();
                                let state = state.clone();
                                let ctx = (*ctx).clone();
                                let link = link.clone();
                                drop(st);
                                std::thread::spawn(move || {
                                    let demozoo_locked = demozoo.lock().unwrap();
                                    let resolved = demozoo_locked.resolve_download(&link);
                                    drop(demozoo_locked);
                                    let path = demozoo.lock().unwrap().download(&resolved);
                                    let mut s = state.lock().unwrap();
                                    s.play = match path {
                                        Ok(p) => Play::Insert(p),
                                        Err(error) => Play::Error(error),
                                    };
                                    drop(s);
                                    ctx.request_repaint();
                                });
                            }
                            if let Play::Error(error) = &s.play {
                                ui.colored_label(egui::Color32::RED, error);
                            }
                        });
                    }
                    // External links (Pouët, YouTube, cpc-power…)
                    let links = match &s.details {
                        Some(details) => &details.external_links,
                        None => &Vec::new(),
                    };
                    if !links.is_empty() {
                        summary_ui.separator();
                        summary_ui.label("External links");
                        for link in links {
                            summary_ui.horizontal(|ui| {
                                let label = if link.url.contains("cpc-power.com") {
                                    format!("{} (cpc-power)", link.name)
                                } else if link.url.contains("cpcrulez") {
                                    format!("{} (cpcrulez)", link.name)
                                } else {
                                    link.name.clone()
                                };
                                ui.label(&label);
                                if link.url.contains("cpc-power.com") {
                                    // Offer opening CPC-Power window instead of browsing URL
                                    if ui.button("Open in CPC-Power").clicked() {
                                        let _ = crate::commands::Command::new("cpc-power-open");
                                    }
                                    if ui.button("Open in browser").clicked() {
                                        ctx.open_url(egui::OpenUrl::same_tab(link.url.clone()));
                                    }
                                } else if link.url.contains("cpcrulez") {
                                    // Offer opening CPC-Rulez window
                                    if ui.button("Open in CPC-Rulez").clicked() {
                                        let _ = crate::commands::Command::new("cpc-rulez-open");
                                    }
                                    if ui.button("Open in browser").clicked() {
                                        ctx.open_url(egui::OpenUrl::same_tab(link.url.clone()));
                                    }
                                } else if ui.button("Open in browser").clicked() {
                                    ctx.open_url(egui::OpenUrl::same_tab(link.url.clone()));
                                }
                            });
                        }
                    }
                    // cpc-power: fetch a detail page when the user asks
                    let cpc_url = links.iter().find(|l| l.url.contains("cpc-power.com"));
                    if let Some(link) = cpc_url {
                        if let Some(id) = cpc_power_id(&link.url) {
                            summary_ui.horizontal(|ui| {
                                let disabled = s.cpc_power_loading;
                                if ui.add_enabled(!disabled, egui::Button::new("Load cpc-power downloads")).clicked() {
                                    let mut st = self.state.lock().unwrap();
                                    st.cpc_power_loading = true;
                                    st.cpc_power_error = None;
                                    st.cpc_power = None;
                                    let demozoo = demozoo.clone();
                                    let state = state.clone();
                                    let ctx = (*ctx).clone();
                                    drop(st);
                                    std::thread::spawn(move || {
                                        let mut d = demozoo.lock().unwrap();
                                        let result = d.cpc_production(id);
                                        let mut s = state.lock().unwrap();
                                        s.cpc_power_loading = false;
                                        match result {
                                            Ok(p) => s.cpc_power = Some(p),
                                            Err(e) => s.cpc_power_error = Some(e),
                                        }
                                        drop(s);
                                        ctx.request_repaint();
                                    });
                                }
                            });
                            if let Some(err) = &s.cpc_power_error {
                                summary_ui.colored_label(egui::Color32::RED, err);
                            }
                            if let Some(p) = &s.cpc_power {
                                if let Some(captcha) = &p.captcha_url {
                                    summary_ui.colored_label(egui::Color32::YELLOW, "Captcha required:");
                                    if summary_ui.button("open captcha").clicked() {
                                        ctx.open_url(egui::OpenUrl::same_tab(captcha.clone()));
                                    }
                                }
                                for dl in &p.downloads {
                                    summary_ui.horizontal(|ui| {
                                        ui.label(&dl.name);
                                        if ui.button("Play").clicked() {
                                            let mut st = self.state.lock().unwrap();
                                            st.play = Play::Loading;
                                            let demozoo = demozoo.clone();
                                            let state = state.clone();
                                            let link = dl.clone();
                                            let ctx_clone = (*ctx).clone();
                                            drop(st);
                                            std::thread::spawn(move || {
                                                let demozoo_locked = demozoo.lock().unwrap();
                                                let resolved = demozoo_locked.resolve_download(&link);
                                                drop(demozoo_locked);
                                                let path = demozoo.lock().unwrap().download(&resolved);
                                                let mut s = state.lock().unwrap();
                                                s.play = match path {
                                                    Ok(p) => Play::Insert(p),
                                                    Err(e) => Play::Error(e),
                                                };
                                                drop(s);
                                                ctx_clone.request_repaint();
                                            });
                                        }
                                    });
                                }
                            }
                        }
                    }
                }
            }
        });
    }
}

/// The numeric id of a cpc-power URL (`…page=detail&num=7744`).
fn cpc_power_id(url: &str) -> Option<u64> {
    for token in url.split(['?', '&']) {
        if let Some(rest) = token.strip_prefix("num=") {
            return rest.parse().ok();
        }
    }
    None
}

/// Start (or restart) loading the catalogue in the background.
fn start_catalogue(
    view: &mut DemozooView,
    demozoo: &Arc<Mutex<Demozoo>>,
    state: &Arc<Mutex<DemozooState>>,
    ctx: egui::Context,
    force: bool,
) {
    let mut st = view.state.lock().unwrap();
    st.catalogue = Catalogue::Loading;
    let demozoo = demozoo.clone();
    let state = state.clone();
    drop(st);
    std::thread::spawn(move || {
        let mut demozoo = demozoo.lock().unwrap();
        let result = demozoo.catalogue(force);
        let mut s = state.lock().unwrap();
        s.catalogue = match result {
            Ok(productions) => Catalogue::Loaded(productions.to_vec()),
            Err(error) => Catalogue::Error(error),
        };
        if s.kinds.is_empty() {
            s.kinds = demozoo.kinds();
        }
        if s.authors.is_empty() {
            s.authors = all_authors(&s.catalogue);
        }
        s.filtered = filter_catalogue(&s.catalogue, &s.search, &s.kind, &s.author);
        drop(s);
        ctx.request_repaint();
    });
}

/// Keep only productions matching the name, kind and/or author.
fn filter_catalogue(
    catalogue: &Catalogue,
    search: &str,
    kind: &str,
    author: &str,
) -> Vec<Production> {
    let q = search.to_lowercase();
    match catalogue {
        Catalogue::Loaded(productions) => productions
            .iter()
            .filter(|p| {
                let name = p.title.to_lowercase().contains(&q);
                let k = kind.is_empty() || p.r#type.eq_ignore_ascii_case(kind);
                let a = author.is_empty() || p.authors.iter().any(|au| au.name == author);
                name && k && a
            })
            .cloned()
            .collect(),
        _ => Vec::new(),
    }
}

/// All unique author names (sceners and groups) from the catalogue.
fn all_authors(catalogue: &Catalogue) -> Vec<String> {
    match catalogue {
        Catalogue::Loaded(productions) => {
            let mut authors: Vec<String> = productions
                .iter()
                .flat_map(|p| p.authors.iter().map(|a| a.name.clone()))
                .collect();
            authors.sort();
            authors.dedup();
            authors
        }
        _ => Vec::new(),
    }
}
