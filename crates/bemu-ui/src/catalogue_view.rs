//! The windows of the online catalogues (Demozoo, Pouet, CPC Power, CPCRulez, NVG): one window for the
//! five, a search form on top, the paged list of productions on the left, the sheet of the one
//! selected on the right (title, authors, screenshot, links) and a Run button that downloads the
//! file and hands it to `file-open`, which puts it where it belongs.
//!
//! The network is the catalogue's ([`cpclib_amstrad_database::catalogue::Catalogue`]): every call runs on a thread
//! of its own and the window only keeps the last answer it asked for.

use std::sync::{Arc, Mutex, OnceLock};

use cpclib_amstrad_database::catalogue::{
    Captcha, Catalogue, Entry, Field, FieldKind, Link, Page, Query, Resolved, Sheet,
};
use cpclib_amstrad_database::net::Client;

use bemu_commands::commands::{Arg, Command};
use crate::ui::marquee;
use crate::ui::window::{Cx, ViewWindow};

/// The HTTP client of every window (its pauses between requests are shared).
fn client() -> Arc<Client> {
    static CLIENT: OnceLock<Arc<Client>> = OnceLock::new();
    CLIENT.get_or_init(Client::new).clone()
}

/// The window of Demozoo.
pub fn demozoo() -> Box<dyn ViewWindow> {
    Box::new(CatalogueView::new(Arc::new(cpclib_amstrad_database::demozoo_api::DemozooApi::new(client()))))
}

/// The window of Pouet.
pub fn pouet() -> Box<dyn ViewWindow> {
    Box::new(CatalogueView::new(Arc::new(cpclib_amstrad_database::pouet_api::PouetApi::new(client()))))
}

/// The window of CPC Power.
pub(crate) fn cpc_power() -> Box<dyn ViewWindow> {
    Box::new(CatalogueView::new(Arc::new(cpclib_amstrad_database::power::CpcPower::new(client()))))
}

/// The window of CPCRulez.
pub(crate) fn cpc_rulez() -> Box<dyn ViewWindow> {
    Box::new(CatalogueView::new(Arc::new(cpclib_amstrad_database::rulez::CpcRulez::new(client()))))
}

/// The window of the archive of NVG.
pub(crate) fn nvg() -> Box<dyn ViewWindow> {
    Box::new(CatalogueView::new(Arc::new(cpclib_amstrad_database::nvg::Nvg::new(client()))))
}

/// What a request to the catalogue has become.
enum Job<T> {
    Idle,
    Loading,
    Done(T),
    Failed(String),
}

impl<T> Job<T> {
    fn is_loading(&self) -> bool {
        matches!(self, Job::Loading)
    }
}

/// What to do with a file once it is downloaded.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Action {
    /// Open it (a disc in drive A that starts by itself with File > Autorun).
    Run,
    /// A disc in drive A, nothing started.
    InsertA,
    /// A disc in drive B.
    InsertB,
    /// A copy in the Downloads folder.
    Save,
}

/// What the Run button is doing.
enum Run {
    Idle,
    Downloading(String),
    /// The site wants a captcha answered.
    Captcha(Captcha),
    /// A page, not a file: its address.
    Page(String),
    /// A copy was saved there.
    Saved(String),
    Failed(String),
}

/// What the threads write, and the window reads: behind one lock, held for a moment only.
struct Shared {
    /// Which search and which sheet the window waits for: an older answer is dropped.
    search_id: u64,
    sheet_id: u64,
    run_id: u64,
    search: Job<Page>,
    sheet: Job<(String, Sheet)>,
    /// The pictures of the sheet that came (address, bytes), the first first.
    screens: Vec<(String, Vec<u8>)>,
    /// What the download running is for, and what the captcha waiting was asked for.
    action: Action,
    captcha_action: Action,
    run: Run,
    /// A file downloaded, to act on on the main thread.
    opened: Option<(Action, String, Vec<u8>)>,
}

/// A window on a catalogue.
pub(crate) struct CatalogueView {
    catalogue: Arc<dyn Catalogue>,
    fields: Vec<Field>,
    shared: Arc<Mutex<Shared>>,
    /// The form, being edited, and the search it was last started with.
    query: Query,
    searched: Option<Query>,
    page: usize,
    selected: Option<String>,
    /// The textures of the sheet's pictures, by address.
    textures: std::collections::HashMap<String, egui::TextureHandle>,
    /// The texture of the captcha, and its bytes' length.
    captcha_texture: Option<(u64, egui::TextureHandle)>,
    captcha_answer: String,
    key_input: String,
    key_error: String,
    /// File > Autorun, as of the last frame: without it the file is only put in, not started.
    autorun: bool,
    /// How many rows of the list the last frame drew, and the size of the sheet's content (the
    /// layout tests read them).
    rows_shown: usize,
    sheet_content: egui::Vec2,
}

impl CatalogueView {
    /// The list on the left, the sheet on the right. Each pane has a column layout of its own:
    /// `allocate_ui` alone would keep the row layout of the parent, and everything in the panes
    /// (the pager, the rows, the sheet's lines) would flow side by side.
    fn panes(&mut self, ui: &mut egui::Ui, ctx: &egui::Context) {
        let width = ui.available_width();
        // the window is resizable: the panes take what is left, and never less than a usable size
        let height = ui.available_height().max(320.0);
        let list_width = (width * 0.42).max(260.0);
        let sheet_width = (width - list_width - 24.0).max(260.0);
        let column = egui::Layout::top_down(egui::Align::LEFT);
        ui.horizontal_top(|ui| {
            ui.allocate_ui_with_layout(egui::vec2(list_width, height), column, |ui| {
                ui.set_min_size(egui::vec2(list_width, height));
                self.list(ui, ctx);
            });
            ui.separator();
            ui.allocate_ui_with_layout(egui::vec2(sheet_width, height), column, |ui| {
                ui.set_min_size(egui::vec2(sheet_width, height));
                self.sheet(ui, ctx);
            });
        });
    }

    pub fn new(catalogue: Arc<dyn Catalogue>) -> Self {
        let fields = catalogue.fields();
        let mut query = Query::default();
        for field in &fields {
            if let FieldKind::Choice(values) = &field.kind {
                if let Some((value, _)) = values.first() {
                    query.fields.insert(field.key.to_owned(), (*value).to_owned());
                }
            }
        }
        Self {
            catalogue,
            fields,
            shared: Arc::new(Mutex::new(Shared {
                search_id: 0,
                sheet_id: 0,
                run_id: 0,
                search: Job::Idle,
                sheet: Job::Idle,
                screens: Vec::new(),
                action: Action::Run,
                captcha_action: Action::Run,
                run: Run::Idle,
                opened: None,
            })),
            query,
            searched: None,
            page: 0,
            selected: None,
            textures: std::collections::HashMap::new(),
            captcha_texture: None,
            captcha_answer: String::new(),
            key_input: String::new(),
            key_error: String::new(),
            autorun: true,
            rows_shown: 0,
            sheet_content: egui::Vec2::ZERO,
        }
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, Shared> {
        self.shared.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// Whether the form asks nothing: no text, no field typed (a choice always has a value).
    fn form_is_empty(&self) -> bool {
        self.query.text.trim().is_empty()
            && self.fields.iter().all(|field| {
                matches!(field.kind, FieldKind::Choice(_)) || self.query.field(field.key).trim().is_empty()
            })
    }

    /// What is asked of the network and not answered yet is no more waited for: its answer is
    /// dropped when it comes (the request itself cannot be stopped).
    fn stop_waiting(&mut self) {
        let mut shared = self.lock();
        shared.search_id += 1;
        shared.sheet_id += 1;
        shared.run_id += 1;
        if shared.search.is_loading() {
            shared.search = Job::Idle;
        }
        if shared.sheet.is_loading() {
            shared.sheet = Job::Idle;
        }
        if matches!(shared.run, Run::Downloading(_)) {
            shared.run = Run::Idle;
        }
        shared.opened = None;
    }

    /// Ask the catalogue for page `page` of what the form says.
    fn search(&mut self, ctx: &egui::Context, page: usize) {
        self.search_of(ctx, self.query.clone(), page);
    }

    /// The window, on `catalogue` from now on.
    #[cfg(test)]
    pub(crate) fn set_catalogue(&mut self, catalogue: Arc<dyn Catalogue>) {
        self.catalogue = catalogue;
    }

    /// Search `text` and open the production titled `title` (else the first one), its picture
    /// come: for a picture of the window.
    #[cfg(test)]
    pub(crate) fn prepare(&mut self, text: &str, title: &str) -> Result<(), String> {
        let ctx = egui::Context::default();
        let start = std::time::Instant::now();
        let wait = || {
            std::thread::sleep(std::time::Duration::from_millis(50));
            start.elapsed() < std::time::Duration::from_secs(60)
        };
        self.query.text = text.to_owned();
        self.search(&ctx, 0);
        while self.lock().search.is_loading() && wait() {}
        let entry = match &self.lock().search {
            Job::Done(page) => page
                .entries
                .iter()
                .find(|entry| entry.title.eq_ignore_ascii_case(title))
                .or(page.entries.first())
                .cloned()
                .ok_or("nothing found")?,
            Job::Failed(error) => return Err(error.clone()),
            _ => return Err("no answer".into()),
        };
        self.select(&ctx, &entry);
        while self.lock().sheet.is_loading() && wait() {}
        let pictures = match &self.lock().sheet {
            Job::Done((_, sheet)) => sheet.screenshot.is_some(),
            Job::Failed(error) => return Err(error.clone()),
            _ => return Err("no answer".into()),
        };
        while pictures && self.lock().screens.is_empty() && wait() {}
        Ok(())
    }

    /// Another page of the search already made (the form may have been edited since).
    fn search_page(&mut self, ctx: &egui::Context, page: usize) {
        let query = self.searched.clone().unwrap_or_else(|| self.query.clone());
        self.search_of(ctx, query, page);
    }

    fn search_of(&mut self, ctx: &egui::Context, query: Query, page: usize) {
        self.page = page;
        self.searched = Some(query.clone());
        let id = {
            let mut shared = self.lock();
            shared.search_id += 1;
            shared.search = Job::Loading;
            shared.search_id
        };
        let (catalogue, shared, ctx) = (self.catalogue.clone(), self.shared.clone(), ctx.clone());
        std::thread::spawn(move || {
            let result = catalogue.search(&query, page);
            let mut shared = shared.lock().unwrap_or_else(|e| e.into_inner());
            if shared.search_id == id {
                shared.search = match result {
                    Ok(found) => Job::Done(found),
                    Err(error) => Job::Failed(error),
                };
            }
            ctx.request_repaint();
        });
    }

    /// Show the sheet of `entry`.
    fn select(&mut self, ctx: &egui::Context, entry: &Entry) {
        self.selected = Some(entry.id.clone());
        let id = {
            let mut shared = self.lock();
            shared.sheet_id += 1;
            shared.sheet = Job::Loading;
            shared.screens.clear();
            // a download or a captcha of the production left is not this one's
            shared.run_id += 1;
            shared.run = Run::Idle;
            shared.sheet_id
        };
        self.textures.clear();
        self.captcha_texture = None;
        self.captcha_answer.clear();
        let (catalogue, shared, entry_id, ctx) =
            (self.catalogue.clone(), self.shared.clone(), entry.id.clone(), ctx.clone());
        std::thread::spawn(move || {
            let result = catalogue.sheet(&entry_id);
            let urls: Vec<String> = result
                .as_ref()
                .ok()
                .map(|sheet| sheet.screenshot.iter().chain(sheet.more_screenshots.iter()).cloned().collect())
                .unwrap_or_default();
            {
                // the sheet shows at once, its picture when it comes
                let mut shared = shared.lock().unwrap_or_else(|e| e.into_inner());
                if shared.sheet_id != id {
                    return;
                }
                shared.sheet = match result {
                    Ok(sheet) => Job::Done((entry_id, sheet)),
                    Err(error) => Job::Failed(error),
                };
            }
            ctx.request_repaint();
            for url in urls {
                if let Ok(bytes) = catalogue.image(&url) {
                    let mut shared = shared.lock().unwrap_or_else(|e| e.into_inner());
                    if shared.sheet_id != id {
                        return;
                    }
                    shared.screens.push((url, bytes));
                }
                ctx.request_repaint();
            }
        });
    }

    /// Download what `link` gives and open it.
    fn run(&mut self, ctx: &egui::Context, link: Link, action: Action) {
        let id = {
            let mut shared = self.lock();
            shared.action = action;
            shared.run_id += 1;
            shared.run = Run::Downloading(link.label.clone());
            shared.run_id
        };
        let (catalogue, shared, ctx) = (self.catalogue.clone(), self.shared.clone(), ctx.clone());
        std::thread::spawn(move || {
            let result = catalogue.resolve(&link);
            finish(&shared, id, result);
            ctx.request_repaint();
        });
    }

    /// Send the user's answer to the captcha.
    fn answer(&mut self, ctx: &egui::Context, captcha: Captcha) {
        let id = {
            let mut shared = self.lock();
            shared.action = shared.captcha_action;
            shared.run_id += 1;
            shared.run = Run::Downloading("the answer".to_owned());
            shared.run_id
        };
        let answer = std::mem::take(&mut self.captcha_answer);
        let (catalogue, shared, ctx) = (self.catalogue.clone(), self.shared.clone(), ctx.clone());
        std::thread::spawn(move || {
            let result = catalogue.answer(&captcha, &answer);
            finish(&shared, id, result);
            ctx.request_repaint();
        });
    }

    /// What a downloaded file is for: handed to the commands, or saved.
    fn act_on(&mut self, cx: &mut Cx, action: Action, name: String, data: Vec<u8>) {
        let command = match action {
            Action::Run => Some(name!("file-open")),
            // the disc goes in, whatever File > Autorun says
            Action::InsertA => Some(name!("drive-a-insert-no-autorun")),
            Action::InsertB => Some(name!("drive-b-select-disc")),
            Action::Save => None,
        };
        let outcome = match command {
            // (from a file, it is among the recent ones, comes back with the session, and what is
            // written to a disc is kept)
            Some(id) => Command::with_arg(
                id,
                match keep(&name, &data) {
                    Some(path) => Arg::Path(path),
                    None => Arg::Bytes { name, data },
                },
            )
            .map(|command| cx.bus.push(command))
            .map_err(|error| error.to_string()),
            None => save_in_downloads(&name, &data).map(|path| {
                self.lock().run = Run::Saved(path.display().to_string());
            }),
        };
        if let Err(error) = outcome {
            self.lock().run = Run::Failed(error);
        }
    }

    /// The form: the text, the catalogue's other fields, Search.
    fn form(&mut self, ui: &mut egui::Ui) -> bool {
        let mut go = false;
        ui.horizontal_wrapped(|ui| {
            let text = ui.add(
                egui::TextEdit::singleline(&mut self.query.text)
                    .hint_text("title, group…")
                    .desired_width(220.0),
            );
            if crate::ui::widgets::submitted(&text) {
                go = true;
            }
            for field in &self.fields {
                if let FieldKind::Choice(values) = &field.kind {
                    let current = self.query.fields.get(field.key).cloned().unwrap_or_default();
                    let shown = values
                        .iter()
                        .find(|(value, _)| *value == current)
                        .map_or("", |(_, label)| *label);
                    egui::ComboBox::from_label(field.label)
                        .selected_text(shown)
                        .show_ui(ui, |ui| {
                            for (value, label) in values {
                                let mut chosen = current.clone();
                                if ui.selectable_value(&mut chosen, (*value).to_owned(), *label).changed() {
                                    self.query.fields.insert(field.key.to_owned(), chosen);
                                    go = true;
                                }
                            }
                        });
                } else {
                    let value = self.query.fields.entry(field.key.to_owned()).or_default();
                    ui.label(field.label);
                    let edit = ui.add(egui::TextEdit::singleline(value).desired_width(120.0));
                    if crate::ui::widgets::submitted(&edit) {
                        go = true;
                    }
                }
            }
            if ui.button("Search").clicked() {
                go = true;
            }
        });
        go
    }

    /// The form of the secret (an API key) the catalogue needs and does not have yet.
    fn key_form(&mut self, ui: &mut egui::Ui) {
        let Some(need) = self.catalogue.secret() else { return };
        ui.style_mut().wrap_mode = Some(egui::TextWrapMode::Wrap);
        ui.heading(format!("{} needs {}", self.catalogue.name(), need.what));
        ui.horizontal_wrapped(|ui| {
            ui.label("Create one on");
            ui.hyperlink(need.help_url);
            ui.label("and paste it here; it is kept in your configuration folder, for you only.");
        });
        ui.horizontal(|ui| {
            ui.add(egui::TextEdit::singleline(&mut self.key_input).password(true).desired_width(320.0));
            if ui.button("Save").clicked() && !self.key_input.trim().is_empty() {
                let secret = cpclib_amstrad_database::secrets::Secret::new(std::mem::take(&mut self.key_input));
                match cpclib_amstrad_database::secrets::set(need.name, &secret) {
                    Ok(()) => {
                        self.key_error.clear();
                        self.searched = None;
                    }
                    Err(error) => self.key_error = error,
                }
            }
        });
        if !self.key_error.is_empty() {
            crate::ui::widgets::error(ui, &self.key_error);
        }
    }

    /// The list of productions, with its pages.
    fn list(&mut self, ui: &mut egui::Ui, ctx: &egui::Context) {
        let (entries, number, more, total, failed, loading) = {
            let shared = self.lock();
            match &shared.search {
                Job::Done(page) => {
                    (page.entries.clone(), page.number, page.more, page.total, None, false)
                }
                Job::Failed(error) => (Vec::new(), self.page, false, None, Some(error.clone()), false),
                Job::Loading => (Vec::new(), self.page, false, None, None, true),
                Job::Idle => (Vec::new(), self.page, false, None, None, false),
            }
        };
        if let Some(error) = &failed {
            crate::ui::widgets::error(ui, error);
        }
        ui.horizontal(|ui| {
            if ui.add_enabled(number > 0 && !loading, egui::Button::new("Previous")).clicked() {
                self.search_page(ctx, number - 1);
            }
            ui.label(match total {
                Some(total) => format!("page {} · {total} productions", number + 1),
                None => format!("page {}", number + 1),
            });
            if ui.add_enabled(more && !loading, egui::Button::new("Next")).clicked() {
                self.search_page(ctx, number + 1);
            }
            if loading {
                ui.spinner();
            }
        });
        crate::ui::widgets::rule(ui);
        // a fixed height: a text too long for its row scrolls (the hovered and the selected row)
        // or ends with an ellipsis, it does not make the row taller
        let row_height =
            ui.text_style_height(&egui::TextStyle::Body) + ui.text_style_height(&egui::TextStyle::Small) + 8.0;
        let mut clicked = None;
        let drawn = std::cell::Cell::new(0);
        egui::ScrollArea::vertical().id_salt("catalogue-list").auto_shrink([false, false]).show_rows(
            ui,
            row_height,
            entries.len(),
            |ui, rows| {
                drawn.set(rows.end - rows.start);
                for index in rows {
                    let entry = &entries[index];
                    let selected = self.selected.as_deref() == Some(entry.id.as_str());
                    if list_row(ui, row_height, selected, entry).clicked() {
                        clicked = Some(entry.clone());
                    }
                }
            },
        );
        self.rows_shown = drawn.get();
        if let Some(entry) = clicked {
            self.select(ctx, &entry);
        }
        if entries.is_empty() && !loading && failed.is_none() {
            ui.weak(if self.searched.is_some() {
                "Nothing found."
            } else {
                "Type a title or a group, or Search for all of them."
            });
        }
    }

    /// The sheet of the production selected: title, screenshot, links, Run.
    fn sheet(&mut self, ui: &mut egui::Ui, ctx: &egui::Context) {
        let (sheet, error, loading, screens) = {
            let shared = self.lock();
            let sheet = match &shared.sheet {
                Job::Done((_, sheet)) => Some(sheet.clone()),
                _ => None,
            };
            let error = match &shared.sheet {
                Job::Failed(error) => Some(error.clone()),
                _ => None,
            };
            (sheet, error, shared.sheet.is_loading(), shared.screens.clone())
        };
        if loading {
            ui.spinner();
        }
        if let Some(error) = error {
            crate::ui::widgets::error(ui, error);
        }
        let Some(sheet) = sheet else {
            if !loading && self.selected.is_none() {
                ui.weak("Select a production.");
            }
            return;
        };
        let area = egui::ScrollArea::vertical().id_salt("catalogue-sheet").auto_shrink([false, false]).show(ui, |ui| {
            // the texts wrap in the pane, whatever the window says (a window of the system does
            // not wrap: its width is its content's)
            ui.style_mut().wrap_mode = Some(egui::TextWrapMode::Wrap);
            ui.heading(&sheet.title);
            if !sheet.authors.is_empty() {
                ui.label(sheet.authors.join(", "));
            }
            let details = [sheet.kind.as_str(), sheet.date.as_str(), &sheet.platforms.join(", ")]
                .iter()
                .filter(|text| !text.is_empty())
                .copied()
                .collect::<Vec<_>>()
                .join(" · ");
            ui.weak(details);
            if let Some(url) = &sheet.page_url {
                ui.hyperlink_to("Open the page in the browser", url);
            }
            if let Some(texture) = self.screenshot_texture(ctx, &screens) {
                // the picture's size, enlarged by a whole factor while it fits the pane (a CPC
                // picture is under 400 points wide), shrunk to the pane when it does not
                let size = texture.resolution_vec2();
                let room = ui.available_width();
                let scale = if room >= size.x { (room / size.x).floor().min(4.0) } else { room / size.x };
                ui.add(egui::Image::new(&texture).fit_to_exact_size(size * scale));
            }
            if !sheet.description.is_empty() {
                ui.add_space(4.0);
                ui.label(&sheet.description);
            }
            crate::ui::widgets::rule(ui);
            self.run_ui(ui, ctx, &sheet);
        });
        self.sheet_content = area.content_size;
    }

    /// The texture of the picture shown now: with several pictures they follow each other, three
    /// seconds each.
    fn screenshot_texture(&mut self, ctx: &egui::Context, screens: &[(String, Vec<u8>)]) -> Option<egui::TextureHandle> {
        if screens.is_empty() {
            return None;
        }
        let at = if screens.len() > 1 {
            ctx.request_repaint_after(std::time::Duration::from_millis(500));
            (ctx.input(|i| i.time) / 3.0) as usize % screens.len()
        } else {
            0
        };
        let (url, bytes) = &screens[at];
        if let Some(texture) = self.textures.get(url) {
            return Some(texture.clone());
        }
        let texture = texture_of(ctx, &format!("catalogue-screenshot-{url}"), bytes)?;
        self.textures.insert(url.clone(), texture.clone());
        Some(texture)
    }

    /// The Run button, the other links, and what the download is doing.
    fn run_ui(&mut self, ui: &mut egui::Ui, ctx: &egui::Context, sheet: &Sheet) {
        enum Next {
            Link(Link, Action),
            Answer(Captcha),
        }
        let mut next = None;
        let (busy, status) = {
            let shared = self.lock();
            let busy = matches!(shared.run, Run::Downloading(_));
            let status = match &shared.run {
                Run::Downloading(what) => Some(format!("downloading {what}…")),
                Run::Page(url) => Some(format!("a web page, not a file: {url}")),
                Run::Saved(path) => Some(format!("saved: {path}")),
                Run::Failed(error) => Some(error.clone()),
                _ => None,
            };
            (busy, status)
        };
        if busy {
            ui.spinner();
        }
        if sheet.links.is_empty() {
            ui.weak("No download known for this production.");
        }
        let (run_label, run_hover) = if self.autorun {
            ("Run", "Download the file and run it: a disc in drive A that starts by itself, a cartridge, an AMSDOS file...")
        } else {
            ("Insert", "Download the file and put it in: a disc in drive A, a cartridge, an AMSDOS file in memory. Nothing starts: File > Autorun is off.")
        };
        // a row a file: its name, then what to do with it
        for (index, link) in sheet.links.iter().enumerate() {
            ui.horizontal(|ui| {
                let primary = egui::Button::new(run_label).min_size(egui::vec2(if index == 0 { 90.0 } else { 60.0 }, 0.0));
                if ui.add_enabled(!busy, primary).on_hover_text(run_hover).clicked() {
                    next = Some(Next::Link(link.clone(), Action::Run));
                }
                if self.autorun
                    && ui.add_enabled(!busy, egui::Button::new("Insert A")).on_hover_text("Put it in drive A, nothing starts").clicked()
                {
                    next = Some(Next::Link(link.clone(), Action::InsertA));
                }
                if ui.add_enabled(!busy, egui::Button::new("Insert B")).on_hover_text("Put it in drive B").clicked() {
                    next = Some(Next::Link(link.clone(), Action::InsertB));
                }
                if ui.add_enabled(!busy, egui::Button::new("Save")).on_hover_text("Copy the file to your Downloads folder").clicked() {
                    next = Some(Next::Link(link.clone(), Action::Save));
                }
                crate::ui::marquee::Marquee::new(link.label.clone())
                    .max_width(ui.available_width())
                    .show(ui)
                    .on_hover_text(&link.url);
            });
        }
        if let Some(status) = status {
            let failed = matches!(self.lock().run, Run::Failed(_));
            if failed {
                crate::ui::widgets::error(ui, status);
            } else {
                ui.label(status);
            }
        }
        let page = match &self.lock().run {
            Run::Page(url) => Some(url.clone()),
            _ => None,
        };
        if let Some(url) = page {
            ui.hyperlink_to("Open the page in the browser", url);
        }
        let captcha = match &self.lock().run {
            Run::Captcha(captcha) => Some(captcha.clone()),
            _ => None,
        };
        if let Some(captcha) = captcha {
            crate::ui::widgets::rule(ui);
            ui.label("The site wants a captcha answered before the download:");
            // by what the picture holds: a new captcha of the same size is another picture
            let hash = {
                use std::hash::{Hash, Hasher};
                let mut hasher = std::collections::hash_map::DefaultHasher::new();
                captcha.image.hash(&mut hasher);
                hasher.finish()
            };
            let texture = match &self.captcha_texture {
                Some((shown, texture)) if *shown == hash => Some(texture.clone()),
                _ => {
                    let texture = texture_of(ctx, &format!("catalogue-captcha-{hash}"), &captcha.image);
                    self.captcha_texture = texture.clone().map(|t| (hash, t));
                    texture
                }
            };
            if let Some(texture) = texture {
                ui.add(egui::Image::new(&texture).fit_to_exact_size(texture.resolution_vec2()));
            }
            let mut submit = false;
            ui.horizontal(|ui| {
                let answer = ui.add(egui::TextEdit::singleline(&mut self.captcha_answer).desired_width(160.0));
                if crate::ui::widgets::submitted(&answer) {
                    submit = true;
                }
                if ui.button("Send").clicked() {
                    submit = true;
                }
            });
            if submit && !self.captcha_answer.trim().is_empty() {
                next = Some(Next::Answer(captcha));
            }
        }
        match next {
            Some(Next::Link(link, action)) => self.run(ctx, link, action),
            Some(Next::Answer(captcha)) => self.answer(ctx, captcha),
            None => {}
        }
    }
}

/// One line of the list: the title and under it the authors, the kind and the date, on a fixed
/// height.
fn list_row(ui: &mut egui::Ui, height: f32, selected: bool, entry: &Entry) -> egui::Response {
    let (rect, response) =
        ui.allocate_exact_size(egui::vec2(ui.available_width(), height), egui::Sense::click());
    if !ui.is_rect_visible(rect) {
        return response;
    }
    let visuals = ui.visuals();
    if selected {
        ui.painter().rect_filled(rect, 3.0, visuals.selection.bg_fill);
    } else if response.hovered() {
        ui.painter().rect_filled(rect, 3.0, visuals.widgets.hovered.weak_bg_fill);
    }
    let detail = [entry.authors.as_str(), entry.kind.as_str(), entry.date.as_str()]
        .iter()
        .filter(|text| !text.is_empty())
        .copied()
        .collect::<Vec<_>>()
        .join(" · ");
    let area = rect.shrink2(egui::vec2(4.0, 3.0));
    let painter = ui.painter().clone();
    let moving = selected || response.hovered();
    let time = ui.input(|i| i.time);
    let body = egui::TextStyle::Body.resolve(ui.style());
    let small = egui::TextStyle::Small.resolve(ui.style());
    let (strong, weak) = (ui.visuals().strong_text_color(), ui.visuals().weak_text_color());
    // each line scrolls (or ends with an ellipsis) in the width of the row
    let (height, first) = marquee::paint_line(&painter, area, &entry.title, body, strong, moving, time);
    let below = egui::Rect::from_min_max(egui::pos2(area.left(), area.top() + height), area.max);
    let (_, second) = marquee::paint_line(&painter, below, &detail, small, weak, moving, time);
    if first || second {
        ui.ctx().request_repaint();
    }
    response
}

/// Keep a file opened from a catalogue in bemu's folder. `None`: it cannot be.
fn keep(name: &str, data: &[u8]) -> Option<std::path::PathBuf> {
    let dir = bemu_commands::session_store::config_dir()?.join("online");
    save_in(&dir, name, data, true)
        .inspect_err(|error| eprintln!("{error}"))
        .ok()
}

/// Save `data` as `name` in the user's Downloads folder (a name that does not exist yet).
fn save_in_downloads(name: &str, data: &[u8]) -> Result<std::path::PathBuf, String> {
    let home = std::env::var_os("HOME").or_else(|| std::env::var_os("USERPROFILE"));
    let dir = std::path::PathBuf::from(home.ok_or("no home folder to save in")?).join("Downloads");
    save_in(&dir, name, data, false)
}

/// Save `data` in `dir` as `name`, or another name where that file exists (`name (2)`); with
/// `same`, a file that has these bytes already is the one.
fn save_in(
    dir: &std::path::Path,
    name: &str,
    data: &[u8],
    same: bool,
) -> Result<std::path::PathBuf, String> {
    std::fs::create_dir_all(dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    let name = cpclib_amstrad_database::net::safe_file_name(name);
    let (stem, extension) = match name.rsplit_once('.') {
        Some((stem, extension)) => (stem.to_owned(), format!(".{extension}")),
        None => (name.clone(), String::new()),
    };
    let mut path = dir.join(&name);
    let mut copy = 1;
    while path.exists() {
        if same && std::fs::read(&path).is_ok_and(|there| there == data) {
            return Ok(path);
        }
        copy += 1;
        path = dir.join(format!("{stem} ({copy}){extension}"));
    }
    std::fs::write(&path, data).map_err(|e| format!("{}: {e}", path.display()))?;
    Ok(path)
}

/// A texture from the bytes of a picture (what the `image` crate reads).
fn texture_of(ctx: &egui::Context, name: &str, bytes: &[u8]) -> Option<egui::TextureHandle> {
    let rgba = image::load_from_memory(bytes).ok()?.to_rgba8();
    let size = [rgba.width() as usize, rgba.height() as usize];
    let picture = egui::ColorImage::from_rgba_unmultiplied(size, rgba.as_raw());
    Some(ctx.load_texture(name, picture, egui::TextureOptions::LINEAR))
}

/// What the download of a link gave, noted if it is still the one asked for.
fn finish(shared: &Mutex<Shared>, id: u64, result: Result<Resolved, String>) {
    let mut shared = shared.lock().unwrap_or_else(|e| e.into_inner());
    if shared.run_id != id {
        return;
    }
    shared.run = match result {
        Ok(Resolved::File { name, bytes }) => {
            let action = shared.action;
            shared.opened = Some((action, name, bytes));
            Run::Idle
        }
        Ok(Resolved::Captcha(captcha)) => {
            shared.captcha_action = shared.action;
            Run::Captcha(captcha)
        }
        Ok(Resolved::Page { url }) => Run::Page(url),
        Err(error) => Run::Failed(error),
    };
}

impl ViewWindow for CatalogueView {
    fn save(&self) -> serde_json::Value {
        serde_json::json!({ "text": self.query.text, "fields": self.query.fields })
    }
    fn load(&mut self, saved: &serde_json::Value) {
        if let Some(text) = saved["text"].as_str() {
            self.query.text = text.to_owned();
        }
        // (the fields the catalogue has now: a choice it no longer offers is left as it is)
        for field in &self.fields {
            let Some(value) = saved["fields"][field.key].as_str() else { continue };
            let offered = match &field.kind {
                FieldKind::Choice(values) => values.iter().any(|(known, _)| *known == value),
                _ => true,
            };
            if offered {
                self.query.fields.insert(field.key.to_owned(), value.to_owned());
            }
        }
    }
    fn ui(&mut self, ui: &mut egui::Ui, cx: &mut Cx) {
        let ctx = ui.ctx().clone();
        self.autorun = cx.target.settings().is_none_or(|settings| settings.autorun);
        // a file downloaded goes where it belongs, on this thread (the bus is not the threads')
        let opened = self.lock().opened.take();
        if let Some((action, name, data)) = opened {
            self.act_on(cx, action, name, data);
        }
        // the secret the catalogue needs and has not: its form first
        let needs_key = self.catalogue.secret().is_some_and(|need| cpclib_amstrad_database::secrets::get(need.name).is_none());
        let key_refused = matches!(&self.lock().search, Job::Failed(error) if error.starts_with("needs-key:"));
        if needs_key || key_refused {
            self.key_form(ui);
            return;
        }
        // nothing is asked of the network before the user asks: a window opened searches only
        // what its form already says
        if self.searched.is_none() && !self.form_is_empty() {
            self.search(&ctx, 0);
        }
        if self.form(ui) {
            self.search(&ctx, 0);
        }
        crate::ui::widgets::rule(ui);
        self.panes(ui, &ctx);
    }

    fn closed(&mut self, _input: &mut crate::ui::window::VirtualInput) {
        self.stop_waiting();
    }

    fn forget_textures(&mut self) {
        self.textures.clear();
        self.captcha_texture = None;
    }
}

#[cfg(test)]
mod tests {
    use std::time::{Duration, Instant};

    use super::*;

    /// A catalogue of three productions, two per page; the sheet of "slow" answers late.
    struct Fake;

    impl Catalogue for Fake {
        fn name(&self) -> &'static str {
            "Fake"
        }
        fn search(&self, query: &Query, page: usize) -> Result<Page, String> {
            if query.text == "boom" {
                return Err("the network is down".into());
            }
            if query.text == "slow" {
                std::thread::sleep(Duration::from_millis(300));
            }
            let all = ["one", "two", "slow"];
            let entries: Vec<Entry> = all
                .iter()
                .skip(page * 2)
                .take(2)
                .map(|id| Entry { id: (*id).into(), title: id.to_uppercase(), ..Default::default() })
                .collect();
            Ok(Page { entries, number: page, more: page == 0, total: Some(3) })
        }
        fn sheet(&self, id: &str) -> Result<Sheet, String> {
            if id == "slow" {
                std::thread::sleep(Duration::from_millis(300));
            }
            Ok(Sheet {
                title: id.to_uppercase(),
                links: vec![
                    Link { label: "disc".into(), url: format!("https://example.org/{id}.dsk") },
                    Link { label: "page".into(), url: "https://example.org/page".into() },
                ],
                ..Default::default()
            })
        }
        fn resolve(&self, link: &Link) -> Result<Resolved, String> {
            if link.url.ends_with("/page") {
                return Ok(Resolved::Page { url: link.url.clone() });
            }
            Ok(Resolved::File { name: "game.dsk".into(), bytes: b"MV - CPC".to_vec() })
        }
        fn image(&self, _: &str) -> Result<Vec<u8>, String> {
            Err("no picture".into())
        }
    }

    fn wait(what: &str, mut done: impl FnMut() -> bool) {
        let start = Instant::now();
        while !done() {
            assert!(start.elapsed() < Duration::from_secs(5), "{what}: too long");
            std::thread::sleep(Duration::from_millis(5));
        }
    }

    #[test]
    fn the_window_lays_the_list_and_the_sheet_out_in_columns() {
        let ctx = egui::Context::default();
        let mut view = CatalogueView::new(Arc::new(Fake));
        let entries: Vec<Entry> = (0..30)
            .map(|i| Entry { id: i.to_string(), title: format!("Production {i}"), ..Default::default() })
            .collect();
        {
            let mut shared = view.lock();
            shared.search = Job::Done(Page { entries, number: 0, more: true, total: Some(90) });
            shared.sheet = Job::Done((
                "1".into(),
                Sheet {
                    title: "A production with a title".into(),
                    authors: vec!["First".into(), "Second".into()],
                    description: "A long description. ".repeat(30),
                    links: vec![
                        Link { label: "disc a".into(), url: "https://example.org/a.dsk".into() },
                        Link { label: "disc b".into(), url: "https://example.org/b.dsk".into() },
                    ],
                    ..Default::default()
                },
            ));
        }
        view.selected = Some("1".into());
        // the window of the desktop: 1000 x 700
        for _ in 0..3 {
            let input = egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1000.0, 700.0))),
                ..Default::default()
            };
            ctx.run_ui(input, |root| {
                egui::CentralPanel::default().show(root, |ui| view.panes(ui, &ctx));
            })
            .textures_delta
            .clear();
        }
        assert!(view.rows_shown >= 8, "the list shows its rows, not one: {}", view.rows_shown);
        // one column: the sheet is as wide as its pane and as tall as its lines stacked, not a
        // row of widgets side by side
        assert!(view.sheet_content.y > 150.0, "{:?}", view.sheet_content);
        assert!(view.sheet_content.x <= 600.0, "{:?}", view.sheet_content);
    }

    #[test]
    fn a_row_keeps_its_height_whatever_its_title() {
        let ctx = egui::Context::default();
        let long = "A very long title that cannot fit in a list one third of a window wide ".repeat(6);
        let entries = [
            Entry { id: "1".into(), title: "Short".into(), ..Default::default() },
            Entry { id: "2".into(), title: long.clone(), authors: long.clone(), kind: "demo".into(), date: "2024".into() },
        ];
        let mut heights = Vec::new();
        // the second frame, with the pointer on the long row: it scrolls, still the same height
        for pointer in [None, Some(egui::pos2(60.0, 60.0))] {
            let mut input = egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(300.0, 300.0))),
                ..Default::default()
            };
            if let Some(pos) = pointer {
                input.events.push(egui::Event::PointerMoved(pos));
            }
            ctx.run_ui(input, |root| {
                egui::CentralPanel::default().show(root, |ui| {
                    for entry in &entries {
                        heights.push(list_row(ui, 36.0, false, entry).rect.height());
                    }
                });
            })
            .textures_delta
            .clear();
        }
        assert!(heights.iter().all(|h| *h == 36.0), "{heights:?}");
    }

    #[test]
    fn a_search_pages_and_a_failure_is_shown() {
        let ctx = egui::Context::default();
        let mut view = CatalogueView::new(Arc::new(Fake));
        view.search(&ctx, 0);
        wait("the first page", || matches!(view.lock().search, Job::Done(_)));
        {
            let shared = view.lock();
            match &shared.search {
                Job::Done(page) => assert_eq!((page.entries.len(), page.more), (2, true)),
                _ => unreachable!(),
            }
        }
        view.search(&ctx, 1);
        wait("the second page", || matches!(&view.lock().search, Job::Done(p) if p.number == 1));
        view.query.text = "boom".into();
        view.search(&ctx, 0);
        wait("the failure", || matches!(view.lock().search, Job::Failed(_)));
    }

    #[test]
    fn the_next_page_is_of_the_search_made_not_of_the_form_edited() {
        let ctx = egui::Context::default();
        let mut view = CatalogueView::new(Arc::new(Fake));
        view.query.text = "batman".into();
        view.search(&ctx, 0);
        wait("the first page", || matches!(view.lock().search, Job::Done(_)));
        // edited, not searched: a search of this text would fail
        view.query.text = "boom".into();
        view.search_page(&ctx, 1);
        wait("the second page", || matches!(&view.lock().search, Job::Done(p) if p.number == 1));
    }

    #[test]
    fn the_sheet_asked_last_is_the_one_shown() {
        let ctx = egui::Context::default();
        let mut view = CatalogueView::new(Arc::new(Fake));
        let entry = |id: &str| Entry { id: id.into(), ..Default::default() };
        // the slow one first, then a quick one: the slow answer must not replace the quick one
        view.select(&ctx, &entry("slow"));
        view.select(&ctx, &entry("two"));
        wait("the sheet", || matches!(view.lock().sheet, Job::Done(_)));
        std::thread::sleep(Duration::from_millis(500));
        let shared = view.lock();
        match &shared.sheet {
            Job::Done((id, sheet)) => assert_eq!((id.as_str(), sheet.title.as_str()), ("two", "TWO")),
            _ => unreachable!(),
        }
    }

    /// A window opened asks nothing of the network: its form says nothing yet.
    #[test]
    fn an_empty_form_is_not_searched_unasked() {
        let mut view = CatalogueView::new(Arc::new(Fake));
        assert!(view.form_is_empty());
        view.query.text = " batman ".into();
        assert!(!view.form_is_empty());
    }

    /// A window closed waits for nothing: the sheet that comes after is dropped.
    #[test]
    fn a_window_closed_drops_what_comes_after() {
        let ctx = egui::Context::default();
        let mut view = CatalogueView::new(Arc::new(Fake));
        view.select(&ctx, &Entry { id: "slow".into(), ..Default::default() });
        // slow too: an answer come before the window is closed is kept
        view.query.text = "slow".into();
        view.search(&ctx, 0);
        view.stop_waiting();
        std::thread::sleep(Duration::from_millis(500));
        let shared = view.lock();
        assert!(matches!(shared.sheet, Job::Idle));
        assert!(matches!(shared.search, Job::Idle));
    }

    #[test]
    fn run_hands_the_file_over_and_a_page_is_told() {
        let ctx = egui::Context::default();
        let mut view = CatalogueView::new(Arc::new(Fake));
        view.run(&ctx, Link { label: "disc".into(), url: "https://example.org/a.dsk".into() }, Action::InsertB);
        wait("the file", || view.lock().opened.is_some());
        let (action, name, bytes) = view.lock().opened.take().unwrap();
        assert_eq!(action, Action::InsertB);
        assert_eq!((name.as_str(), bytes.as_slice()), ("game.dsk", &b"MV - CPC"[..]));
        view.run(&ctx, Link { label: "page".into(), url: "https://example.org/page".into() }, Action::Run);
        wait("the page", || matches!(view.lock().run, Run::Page(_)));
    }
}

#[cfg(test)]
mod keep_test {
    /// A file opened twice is kept once; one that changed since (a game saved on its disc) stays.
    #[test]
    fn a_file_opened_is_kept_once_and_never_replaced() {
        let dir = std::env::temp_dir().join(format!("bemu-online-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let save = |data: &[u8]| super::save_in(&dir, "demo.dsk", data, true).unwrap();
        let first = save(b"disc");
        assert_eq!(
            (save(b"disc"), first.file_name().unwrap().to_str()),
            (first.clone(), Some("demo.dsk"))
        );
        std::fs::write(&first, b"saved").unwrap();
        let second = save(b"disc");
        assert_eq!(second.file_name().unwrap().to_str(), Some("demo (2).dsk"));
        assert_eq!(save(b"disc"), second);
        assert_eq!(std::fs::read(&first).unwrap(), b"saved");
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
