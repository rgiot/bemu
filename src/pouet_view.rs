//! The Pouët.net window: the catalogue of Amstrad CPC / Amstrad Plus productions,
//! a name/type filter, and a summary (screenshot, title, authors and downloads).

use std::sync::{Arc, Mutex};

use databases::{Production, ProductionDetails};
use databases::pouet::{fetch_platform, PLATFORM_CPC, PLATFORM_PLUS};

/// One window of the catalogue.
pub struct PouetView {
    http: Arc<Mutex<databases::fetch::Http>>,
    state: Arc<Mutex<PouetState>>,
}

impl Default for PouetView {
    fn default() -> Self {
        Self {
            http: Arc::new(Mutex::new(databases::fetch::Http::default())),
            state: Arc::new(Mutex::new(PouetState::default())),
        }
    }
}

impl crate::ui::window::ViewWindow for PouetView {
    fn ui(&mut self, ui: &mut egui::Ui, _cx: &mut crate::ui::window::Cx) {
        let ctx = ui.ctx().clone();
        self.state.lock().unwrap().ctx = Some(ctx.clone());
        let http = self.http.clone();
        let state = self.state.clone();

        // take a snapshot for rendering (no lock held while egui draws)
        let s = self.state.lock().unwrap().snapshot();

        // start loading the catalogue on first use
        if matches!(&s.catalogue, Catalogue::Idle) {
            start_catalogue(&http, &state, ctx.clone(), false);
        }

        // render the UI
        ui.heading("Pouët.net — Amstrad CPC / Amstrad Plus");

        // Filter bar
        ui.horizontal(|ui| {
            ui.label("Name:");
            let name_response = ui.text_edit_singleline(&mut state.lock().unwrap().filter.name);
            if name_response.changed() {
                ctx.request_repaint();
            }

            ui.separator();
            ui.label("Type:");
            let kind_response = ui.text_edit_singleline(&mut state.lock().unwrap().filter.kind);
            if kind_response.changed() {
                ctx.request_repaint();
            }

            ui.separator();
            ui.label("Platform:");
            egui::ComboBox::from_label("")
                .selected_text(match state.lock().unwrap().filter.platform.as_str() {
                    "" => "All",
                    "CPC" => "Amstrad CPC",
                    "Plus" => "Amstrad Plus",
                    _ => "All",
                })
                .show_ui(ui, |ui| {
                    if ui.selectable_value(&mut state.lock().unwrap().filter.platform, "".to_owned(), "All").changed() {
                        ctx.request_repaint();
                    }
                    if ui.selectable_value(&mut state.lock().unwrap().filter.platform, "CPC".to_owned(), "Amstrad CPC").changed() {
                        ctx.request_repaint();
                    }
                    if ui.selectable_value(&mut state.lock().unwrap().filter.platform, "Plus".to_owned(), "Amstrad Plus").changed() {
                        ctx.request_repaint();
                    }
                });
        });

        ui.separator();

        // Catalogue list
        match &s.catalogue {
            Catalogue::Idle => {
                ui.label("Click refresh to load catalogue");
            }
            Catalogue::Loading => {
                ui.horizontal(|ui| {
                    ui.spinner();
                    ui.label("Loading catalogue…");
                });
            }
            Catalogue::Loaded(prods) => {
                let filtered: Vec<&Production> = prods
                    .iter()
                    .filter(|p| {
                        let name_ok = s.filter.name.is_empty()
                            || p.title.to_lowercase().contains(&s.filter.name.to_lowercase());
                        let kind_ok = s.filter.kind.is_empty()
                            || p.r#type.to_lowercase().contains(&s.filter.kind.to_lowercase());
                        let platform_ok = s.filter.platform.is_empty()
                            || (s.filter.platform == "CPC" && p.platforms.iter().any(|pl| pl.contains("CPC")))
                            || (s.filter.platform == "Plus" && p.platforms.iter().any(|pl| pl.contains("Plus")));
                        name_ok && kind_ok && platform_ok
                    })
                    .collect();

                ui.label(format!("{} productions ({} filtered)", prods.len(), filtered.len()));

                egui::ScrollArea::vertical()
                    .auto_shrink([false, false])
                    .show(ui, |ui| {
                        for prod in filtered {
                            let selected = s.selected == Some(prod.id);
                            // Strip any stray <a> tags from the scraped title
                            let clean_title = strip_html_tags(&prod.title);
                            let resp = ui.selectable_label(selected, &clean_title);
                            if resp.clicked() {
                                let mut st = state.lock().unwrap();
                                st.selected = Some(prod.id);
                                st.details = None;
                                drop(st);
                                // Async fetch production details
                                let http = http.clone();
                                let state = state.clone();
                                let ctx = ctx.clone();
                                let id = prod.id;
                                std::thread::spawn(move || {
                                    let details = databases::pouet::fetch_production(&http, id).ok();
                                    let mut st = state.lock().unwrap();
                                    st.details = details;
                                    drop(st);
                                    ctx.request_repaint();
                                });
                            }
                        }
                    });
            }
        }

        ui.separator();

        // Detail pane
        if let Some(details) = &s.details {
            ui.heading(&details.production.title);
            ui.label(format!("Type: {}", details.production.r#type));
            ui.label(format!("Platforms: {}", details.production.platforms.join(", ")));
            if let Some(date) = &details.production.date {
                ui.label(format!("Release date: {}", date));
            }
            if !details.production.authors.is_empty() {
                ui.label("Authors:");
                for author in &details.production.authors {
                    ui.label(format!("  {} ({})", author.name, author.kind));
                }
            }
            ui.label(format!("URL: {}", details.production.url));
            if let Some(screenshot) = &details.screenshot {
                ui.separator();
                ui.label("Screenshot:");
                ui.label(&screenshot.standard_url);
            }
            if !details.downloads.is_empty() {
                ui.separator();
                ui.label("Downloads:");
                for dl in &details.downloads {
                    ui.horizontal(|ui| {
                        ui.label(&dl.name);
                        if ui.button("Play").clicked() {
                            let _ = crate::commands::Command::with_arg(
                                "drive-a-select-disc",
                                crate::commands::Arg::Text(dl.url.clone()),
                            );
                        }
                    });
                }
            }
            if !details.external_links.is_empty() {
                ui.separator();
                ui.label("External links:");
                for link in &details.external_links {
                    ui.horizontal(|ui| {
                        ui.label(&link.name);
                        if ui.button("Open").clicked() {
                            ctx.open_url(egui::OpenUrl::same_tab(link.url.clone()));
                        }
                    });
                }
            }
        } else if let Some(sel_id) = s.selected {
            ui.label(format!("Selected production: {}", sel_id));
        }

        ui.separator();
        ui.label(format!("Status: {}", s.status));
    }

    fn save(&self) -> serde_json::Value {
        serde_json::Value::Null
    }
}

/// A snapshot of the view's state, cloned for rendering without holding the lock.
#[derive(Clone, Default)]
struct Snapshot {
    catalogue: Catalogue,
    filter: Filter,
    selected: Option<u64>,
    details: Option<ProductionDetails>,
    status: String,
}

/// Filter state for the catalogue.
#[derive(Clone, Default)]
struct Filter {
    name: String,
    kind: String,
    platform: String,
}

#[derive(Clone)]
enum Catalogue {
    Idle,
    Loading,
    Loaded(Vec<Production>),
}

impl Default for Catalogue {
    fn default() -> Self {
        Catalogue::Idle
    }
}

struct PouetState {
    ctx: Option<egui::Context>,
    catalogue: Catalogue,
    filter: Filter,
    selected: Option<u64>,
    details: Option<ProductionDetails>,
    status: String,
}

impl Default for PouetState {
    fn default() -> Self {
        Self {
            ctx: None,
            catalogue: Catalogue::default(),
            filter: Filter::default(),
            selected: None,
            details: None,
            status: "idle".to_owned(),
        }
    }
}

impl PouetState {
    fn snapshot(&self) -> Snapshot {
        Snapshot {
            catalogue: self.catalogue.clone(),
            filter: self.filter.clone(),
            selected: self.selected,
            details: self.details.clone(),
            status: self.status.clone(),
        }
    }
}

/// Strip any remaining HTML tags from a scraped title string (e.g. stray `<a>` tags).
fn strip_html_tags(s: &str) -> String {
    let mut out = String::new();
    let mut in_tag = false;
    for c in s.chars() {
        match c {
            '<' => in_tag = true,
            '>' => in_tag = false,
            _ if !in_tag => out.push(c),
            _ => {}
        }
    }
    let cleaned: String = out.split_whitespace().collect::<Vec<_>>().join(" ");
    cleaned
}

fn start_catalogue(
    http: &Arc<Mutex<databases::fetch::Http>>,
    state: &Arc<Mutex<PouetState>>,
    ctx: egui::Context,
    force_refresh: bool,
) {
    let http = http.clone();
    let state = state.clone();

    // If not forced and we have a catalogue, don't reload
    if !force_refresh {
        let s = state.lock().unwrap();
        if !matches!(&s.catalogue, Catalogue::Idle) {
            return;
        }
    }

    state.lock().unwrap().catalogue = Catalogue::Loading;
    ctx.request_repaint();

    std::thread::spawn(move || {
        // Try CPC first
        let mut all_prods = Vec::new();
        match fetch_platform(&http, PLATFORM_CPC) {
            Ok(prods) => {
                all_prods.extend(prods);
            }
            Err(e) => {
                eprintln!("Pouet CPC fetch failed: {}", e);
            }
        }

        // Then Plus
        match fetch_platform(&http, PLATFORM_PLUS) {
            Ok(prods) => {
                all_prods.extend(prods);
            }
            Err(e) => {
                eprintln!("Pouet Plus fetch failed: {}", e);
            }
        }

        // Sort by title
        all_prods.sort_by(|a, b| a.title.cmp(&b.title));
        // Deduplicate: a production may exist for both Amstrad CPC and Amstrad Plus
        all_prods.dedup_by_key(|p| p.id);

        state.lock().unwrap().catalogue = Catalogue::Loaded(all_prods);
        ctx.request_repaint();
    });
}