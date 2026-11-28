//! The CPCrulez.fr database browser: search the DSK database, list results, play a download.

use std::sync::{Arc, Mutex};

use crate::commands::Arg;
use databases::cpc_rulez::{self, CpcRulezProduction};
use databases::fetch::Http;

/// One window of the CPCrulez database.
pub struct CpcRulezView {
    http: Arc<Mutex<Http>>,
    state: Arc<Mutex<CpcRulezState>>,
}

impl Default for CpcRulezView {
    fn default() -> Self {
        Self {
            http: Arc::new(Mutex::new(Http::default())),
            state: Arc::new(Mutex::new(CpcRulezState::default())),
        }
    }
}

impl crate::ui::window::ViewWindow for CpcRulezView {
    fn ui(&mut self, ui: &mut egui::Ui, _cx: &mut crate::ui::window::Cx) {
        let ctx = ui.ctx().clone();
        let http = self.http.clone();
        let state = self.state.clone();

        let s = self.state.lock().unwrap().snapshot();

        if matches!(&s.catalogue, Catalogue::Idle) {
            start_catalogue(&http, &state, ctx.clone());
        }

        self.render(ui, &s, &state, &ctx);
    }

    fn save(&self) -> serde_json::Value {
        serde_json::Value::Null
    }
}

#[derive(Clone, Default)]
struct Snapshot {
    catalogue: Catalogue,
    selected: Option<usize>,
    status: String,
}

#[derive(Clone)]
enum Catalogue {
    Idle,
    Loading,
    Loaded(Vec<CpcRulezProduction>),
}

impl Default for Catalogue {
    fn default() -> Self {
        Catalogue::Idle
    }
}

struct CpcRulezState {
    catalogue: Catalogue,
    search: String,
    selected: Option<usize>,
    status: String,
}

impl Default for CpcRulezState {
    fn default() -> Self {
        Self {
            catalogue: Catalogue::default(),
            search: String::new(),
            selected: None,
            status: "idle".to_owned(),
        }
    }
}

impl CpcRulezState {
    fn snapshot(&self) -> Snapshot {
        Snapshot {
            catalogue: self.catalogue.clone(),
            selected: self.selected,
            status: self.status.clone(),
        }
    }
}

fn start_catalogue(
    http: &Arc<Mutex<Http>>,
    state: &Arc<Mutex<CpcRulezState>>,
    ctx: egui::Context,
) {
    let http = http.clone();
    let state = state.clone();

    state.lock().unwrap().catalogue = Catalogue::Loading;
    ctx.request_repaint();

    std::thread::spawn(move || {
        let q = {
            let st = state.lock().unwrap();
            // Empty search returns nothing; the user must type a query.
            st.search.trim().to_string()
        };
        if q.is_empty() {
            state.lock().unwrap().catalogue = Catalogue::Loaded(Vec::new());
            ctx.request_repaint();
            return;
        }
        match cpc_rulez::search(&http, &q) {
            Ok(prods) => {
                let mut prods = prods;
                prods.sort_by(|a, b| b.downloads_count.cmp(&a.downloads_count));
                state.lock().unwrap().catalogue = Catalogue::Loaded(prods);
            }
            Err(e) => {
                state.lock().unwrap().status = format!("search failed: {}", e);
            }
        }
        ctx.request_repaint();
    });
}

impl CpcRulezView {
    fn render(
        &mut self,
        ui: &mut egui::Ui,
        s: &Snapshot,
        state: &Arc<Mutex<CpcRulezState>>,
        ctx: &egui::Context,
    ) {
        ui.heading("CPCrulez — Amstrad CPC DSK database");

        // Search
        ui.horizontal(|ui| {
            let name = ui.text_edit_singleline(&mut state.lock().unwrap().search);
            if name.changed() || name.has_focus() {
                ctx.request_repaint();
            }
            if name.changed() {
                state.lock().unwrap().catalogue = Catalogue::Idle;
            }
            if ui.button("Search").clicked() {
                state.lock().unwrap().catalogue = Catalogue::Idle;
            }
        });

        ui.separator();

        // Catalogue list
        match &s.catalogue {
            Catalogue::Idle => {
                ui.label("Type a search and press Enter.");
            }
            Catalogue::Loading => {
                ui.horizontal(|ui| {
                    ui.spinner();
                    ui.label("Searching…");
                });
            }
            Catalogue::Loaded(prods) => {
                ui.label(format!("{} results", prods.len()));
                egui::ScrollArea::vertical()
                    .auto_shrink([false, false])
                    .show(ui, |ui| {
                        for (i, prod) in prods.iter().enumerate() {
                            let selected = s.selected == Some(i);
                            let resp = ui.selectable_label(selected, &prod.name);
                            if resp.clicked() {
                                state.lock().unwrap().selected = Some(i);
                                let url = cpc_rulez::download_url(&prod.code_url);
                                let _ = crate::commands::Command::with_arg(
                                    "drive-a-select-disc",
                                    Arg::Text(url),
                                );
                            }
                        }
                    });
            }
        }

        ui.separator();
        ui.label(format!("Status: {}", s.status));
    }
}
