//! The CPC-Power database browser: browse listings with pagination, select a production to view
//! its details (download links).

use std::sync::{Arc, Mutex};

use databases::cpc_power::{self, CpcPowerListing, CpcPowerProduction};
use databases::fetch::Http;

/// One window of the CPC-Power database.
pub struct CpcPowerView {
    http: Arc<Mutex<Http>>,
    state: Arc<Mutex<PowerState>>,
}

impl Default for CpcPowerView {
    fn default() -> Self {
        Self {
            http: Arc::new(Mutex::new(Http::default())),
            state: Arc::new(Mutex::new(PowerState::default())),
        }
    }
}

impl crate::ui::window::ViewWindow for CpcPowerView {
    fn ui(&mut self, ui: &mut egui::Ui, _cx: &mut crate::ui::window::Cx) {
        let ctx = ui.ctx().clone();
        self.state.lock().unwrap().ctx = Some(ctx.clone());
        let http = self.http.clone();
        let state = self.state.clone();

        let s = self.state.lock().unwrap().snapshot();

        if matches!(&s.catalogue, Catalogue::Idle) {
            start_catalogue(&http, &state, ctx.clone());
        }

        self.render(ui, &s, &http, &state, &ctx);
    }

    fn save(&self) -> serde_json::Value {
        serde_json::Value::Null
    }
}

#[derive(Clone, Default)]
struct Snapshot {
    catalogue: Catalogue,
    selected: Option<u64>,
    details: Option<CpcPowerProduction>,
    status: String,
    page: u32,
    last_page: Option<u32>,
}

#[derive(Clone)]
enum Catalogue {
    Idle,
    Loading,
    Loaded(Vec<CpcPowerListing>),
}

impl Default for Catalogue {
    fn default() -> Self {
        Catalogue::Idle
    }
}

struct PowerState {
    ctx: Option<egui::Context>,
    catalogue: Catalogue,
    selected: Option<u64>,
    details: Option<CpcPowerProduction>,
    status: String,
    query: String,
    page: u32,
    last_page: Option<u32>,
}

impl Default for PowerState {
    fn default() -> Self {
        Self {
            ctx: None,
            catalogue: Catalogue::default(),
            selected: None,
            details: None,
            status: "idle".to_owned(),
            query: String::new(),
            page: 1,
            last_page: None,
        }
    }
}

impl PowerState {
    fn snapshot(&self) -> Snapshot {
        Snapshot {
            catalogue: self.catalogue.clone(),
            selected: self.selected,
            details: self.details.clone(),
            status: self.status.clone(),
            page: self.page,
            last_page: self.last_page,
        }
    }
}

fn start_catalogue(
    http: &Arc<Mutex<Http>>,
    state: &Arc<Mutex<PowerState>>,
    ctx: egui::Context,
) {
    let http = http.clone();
    let state = state.clone();

    let (query, page) = {
        let st = state.lock().unwrap();
        (st.query.clone(), st.page)
    };

    state.lock().unwrap().catalogue = Catalogue::Loading;
    ctx.request_repaint();

    std::thread::spawn(move || {
        match cpc_power::fetch_database(&http, &query, page) {
            Ok((listings, last_page)) => {
                let mut listings = listings;
                listings.sort_by(|a, b| a.title.cmp(&b.title));
                let mut st = state.lock().unwrap();
                st.catalogue = Catalogue::Loaded(listings);
                st.last_page = last_page;
                st.status = last_page.map_or_else(
                    || "Loaded listings".to_string(),
                    |lp| format!("Loaded listings (page {} / {})", page, lp),
                );
            }
            Err(e) => {
                state.lock().unwrap().status = format!("fetch failed: {}", e);
            }
        }
        ctx.request_repaint();
    });
}

impl CpcPowerView {
    fn render(
        &mut self,
        ui: &mut egui::Ui,
        s: &Snapshot,
        http: &Arc<Mutex<Http>>,
        state: &Arc<Mutex<PowerState>>,
        ctx: &egui::Context,
    ) {
        ui.heading("CPC-Power Database");

        // Search bar + refresh
        ui.horizontal(|ui| {
            ui.label("Search:");
            let search_response = ui.text_edit_singleline(&mut state.lock().unwrap().query);
            if search_response.changed() {
                state.lock().unwrap().page = 1;
                state.lock().unwrap().catalogue = Catalogue::Idle;
                ctx.request_repaint();
            }
            if ui.button("Search").clicked() {
                state.lock().unwrap().page = 1;
                state.lock().unwrap().catalogue = Catalogue::Idle;
                ctx.request_repaint();
            }
            ui.separator();
            if ui.button("Refresh").clicked() {
                state.lock().unwrap().catalogue = Catalogue::Idle;
            }
        });

        ui.separator();

        // Catalogue list
        match &s.catalogue {
            Catalogue::Idle => {
                ui.label("Click refresh to load CPC-Power database");
            }
            Catalogue::Loading => {
                ui.horizontal(|ui| {
                    ui.spinner();
                    ui.label("Loading CPC-Power database…");
                });
            }
            Catalogue::Loaded(listings) => {
                ui.label(format!("{} listings", listings.len()));

                // Pagination buttons
                let page = s.page;
                let last_page = s.last_page;
                ui.horizontal(|ui| {
                    if page > 1 {
                        if ui.button("Previous page").clicked() {
                            let mut st = state.lock().unwrap();
                            st.page = page - 1;
                            st.catalogue = Catalogue::Idle;
                        }
                    } else {
                        ui.add_enabled_ui(false, |ui| {
                            let _ = ui.button("Previous page");
                        });
                    }
                    ui.label(match last_page {
                        Some(lp) => format!("Page {} / {}", page, lp),
                        None => format!("Page {}", page),
                    });
                    let can_next = last_page.map_or(false, |lp| page < lp);
                    if can_next {
                        if ui.button("Next page").clicked() {
                            let mut st = state.lock().unwrap();
                            st.page = page + 1;
                            st.catalogue = Catalogue::Idle;
                        }
                    } else {
                        ui.add_enabled_ui(false, |ui| {
                            let _ = ui.button("Next page");
                        });
                    }
                });

                egui::ScrollArea::vertical()
                    .auto_shrink([false, false])
                    .show(ui, |ui| {
                        for listing in listings {
                            let selected = s.selected == Some(listing.num);
                            let resp = ui.selectable_label(selected, &listing.title);
                            if resp.clicked() {
                                let num = listing.num;
                                let mut st = state.lock().unwrap();
                                st.selected = Some(num);
                                st.details = None;
                                drop(st);
                                // Async fetch production details
                                let http = http.clone();
                                let state = state.clone();
                                let ctx = ctx.clone();
                                std::thread::spawn(move || {
                                    let prod = cpc_power::fetch_production(&http, num).ok();
                                    let mut st = state.lock().unwrap();
                                    st.details = prod;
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
            ui.heading(&details.title);
            ui.label("Downloads:");
            for dl in &details.downloads {
                let dl = dl.clone();
                if ui.button(&dl.name).clicked() {
                    let _ = crate::commands::Command::with_arg(
                        "drive-a-select-disc",
                        crate::commands::Arg::Text(dl.url.clone()),
                    );
                }
            }
        } else if let Some(sel_id) = s.selected {
            ui.label(format!("Selected production: {}", sel_id));
        }

        ui.separator();
        ui.label(format!("Status: {}", s.status));
    }
}
