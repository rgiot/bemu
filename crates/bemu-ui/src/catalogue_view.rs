//! The window of the online catalogues (Demozoo, Pouet, NVG, CPCRulez, CPC Power): one search asked to
//! the sites that are ticked, their answers in one list as they come, with their pictures; the sheet of
//! the production selected on the right (title, authors, screenshot, links) and a Run button that
//! downloads the file and hands it to `file-open`, which puts it where it belongs.
//!
//! The network is the catalogues' ([`cpclib_amstrad_database::catalogue::Catalogue`]): every call runs on a
//! thread of its own and the window only keeps the answers it still waits for.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};

use cpclib_amstrad_database::catalogue::{
    Captcha, Catalogue, Entry, Field, FieldKind, Link, Query, Resolved, Sheet,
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

/// What the sites are asked for most.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Shelf {
    Demos,
    Games,
}

/// The sites, the best of each shelf first.
fn sources() -> Vec<Source> {
    use cpclib_amstrad_database::{demozoo_api, nvg, pouet_api, power, rulez};
    vec![
        Source::new(
            Shelf::Demos,
            Arc::new(demozoo_api::DemozooApi::new(client())),
        ),
        Source::new(Shelf::Demos, Arc::new(pouet_api::PouetApi::new(client()))),
        Source::new(Shelf::Games, Arc::new(nvg::Nvg::new(client()))),
        Source::new(Shelf::Games, Arc::new(rulez::CpcRulez::new(client()))),
        Source::new(Shelf::Games, Arc::new(power::CpcPower::new(client()))),
    ]
}

/// A site, and what its own form says.
struct Source {
    catalogue: Arc<dyn Catalogue>,
    shelf: Shelf,
    fields: Vec<Field>,
    /// Its fields' values (the text is the window's).
    values: BTreeMap<String, String>,
    /// It is asked.
    on: bool,
    /// It needs a key the user has not given (looked for in a file: not at each frame).
    needs_key: bool,
}

impl Source {
    fn new(shelf: Shelf, catalogue: Arc<dyn Catalogue>) -> Self {
        let fields = catalogue.fields();
        let mut source = Self {
            catalogue,
            shelf,
            values: BTreeMap::new(),
            fields,
            on: true,
            needs_key: false,
        };
        source.values = source.defaults();
        // (a site whose key the user never gave is not asked until it is ticked)
        source.look_for_key();
        source.on = !source.needs_key;
        source
    }

    fn defaults(&self) -> BTreeMap<String, String> {
        let first = |field: &Field| match &field.kind {
            FieldKind::Choice(values) => Some((field.key.to_owned(), values.first()?.0.to_owned())),
            FieldKind::Text => None,
        };
        self.fields.iter().filter_map(first).collect()
    }

    fn look_for_key(&mut self) {
        let secret = self.catalogue.secret();
        self.needs_key =
            secret.is_some_and(|need| cpclib_amstrad_database::secrets::get(need.name).is_none());
    }
}

/// A production: the site it is of (its place in [`CatalogueView::sources`]), and its name there.
type Key = (usize, String);

/// A line of the list.
#[derive(Clone, Debug)]
struct Row {
    source: usize,
    entry: Entry,
}

impl Row {
    fn key(&self) -> Key {
        (self.source, self.entry.id.clone())
    }
}

/// What a site has answered to the search.
#[derive(Default)]
struct Found {
    /// Which request it waits for: an older answer is dropped.
    asked: u64,
    pages: Vec<Vec<Entry>>,
    loading: bool,
    /// Another page follows.
    more: bool,
    total: Option<usize>,
    error: Option<String>,
}

/// The answers as one list: the first page of each site, then the second of each... In each, the titles
/// nearest to `text` first; without a text, the first of every site (their latest), then the second.
fn merged(found: &[Found], text: &str) -> Vec<Row> {
    let plain = |title: &str| title.replace('_', " ").trim().to_lowercase();
    let text = plain(text);
    let rounds = found
        .iter()
        .map(|found| found.pages.len())
        .max()
        .unwrap_or(0);
    let mut rows = Vec::new();
    for round in 0..rounds {
        let mut page = Vec::new();
        for (source, found) in found.iter().enumerate() {
            for (place, entry) in found.pages.get(round).into_iter().flatten().enumerate() {
                let title = plain(&entry.title);
                let far = [
                    title == text,
                    title.starts_with(&text),
                    title.contains(&text),
                    true,
                ];
                let far = far.iter().position(|is| *is);
                let title = if text.is_empty() {
                    String::new()
                } else {
                    title
                };
                // (the same title of several sites together)
                page.push((
                    (far.filter(|_| !text.is_empty()), title, place, source),
                    entry,
                ));
            }
        }
        page.sort_by(|(a, _), (b, _)| a.cmp(b));
        rows.extend(page.into_iter().map(|((.., source), entry)| Row {
            source,
            entry: entry.clone(),
        }));
    }
    rows
}

/// How long a line is on the screen before its picture is asked for: a list that flies by asks nothing.
const SEEN: Duration = Duration::from_millis(350);
/// The pictures asked for at once: hobbyists' sites answer.
const TURNS: usize = 2;
/// A picture that could not be had is asked for again after that.
const AGAIN: Duration = Duration::from_secs(60);
/// The pictures kept: beyond, those out of sight are let go (the files are on the disk).
const KEPT: usize = 200;
/// A picture of the list: as wide and as high as that at most.
const THUMBNAIL: u32 = 160;

/// The picture of a line of the list (its sheet's: the lists have none).
enum Thumbnail {
    /// On the screen since then.
    Waiting(Instant),
    Asked,
    /// There is none.
    None,
    /// It could not be had, then.
    Failed(Instant),
    Here(egui::TextureHandle),
}

/// What `ask` answers, a panic in it too (the pages and the pictures of the sites are not ours): the
/// window would wait for ever.
fn answer_of<T>(ask: impl FnOnce() -> Result<T, String>) -> Result<T, String> {
    std::panic::catch_unwind(std::panic::AssertUnwindSafe(ask))
        .unwrap_or_else(|_| Err("the answer could not be read".to_owned()))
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
    /// How many searches were made, and requests of them.
    search_id: u64,
    asked: u64,
    /// Which sheet and which download the window waits for: an older answer is dropped.
    sheet_id: u64,
    run_id: u64,
    /// The answers, a site each, and the list they make.
    found: Vec<Found>,
    rows: Arc<Vec<Row>>,
    sheet: Job<(Key, Sheet)>,
    /// The sheets read, for their pictures in the list too.
    sheets: HashMap<Key, Sheet>,
    /// The pictures of the list that came, and how many are being asked for.
    thumbnails: Vec<(Key, Result<Option<egui::ColorImage>, String>)>,
    asking: usize,
    /// The pictures of the sheet that came (address, bytes), the first first.
    screens: Vec<(String, Arc<[u8]>)>,
    /// What the download running is for, and what the captcha waiting was asked for.
    action: Action,
    captcha_action: Action,
    run: Run,
    /// A file downloaded, to act on on the main thread.
    opened: Option<(Action, String, Vec<u8>)>,
}

/// The window.
pub(crate) struct CatalogueView {
    sources: Vec<Source>,
    shared: Arc<Mutex<Shared>>,
    /// The form, being edited, and what each site was last asked.
    text: String,
    searched: Option<Vec<Query>>,
    /// The form was filled by the session before: what it says is searched.
    restored: bool,
    selected: Option<Key>,
    thumbnails: HashMap<Key, Thumbnail>,
    /// The textures of the sheet's pictures, by address (`None`: not a picture).
    textures: HashMap<String, Option<egui::TextureHandle>>,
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
    /// (the rows, the sheet's lines) would flow side by side.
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

    pub fn online() -> Self {
        Self::new(sources())
    }

    fn new(sources: Vec<Source>) -> Self {
        Self {
            shared: Arc::new(Mutex::new(Shared {
                search_id: 0,
                asked: 0,
                sheet_id: 0,
                run_id: 0,
                found: sources.iter().map(|_| Found::default()).collect(),
                rows: Arc::default(),
                sheet: Job::Idle,
                sheets: HashMap::new(),
                thumbnails: Vec::new(),
                asking: 0,
                screens: Vec::new(),
                action: Action::Run,
                captcha_action: Action::Run,
                run: Run::Idle,
                opened: None,
            })),
            sources,
            text: String::new(),
            searched: None,
            restored: false,
            selected: None,
            thumbnails: HashMap::new(),
            textures: HashMap::new(),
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

    /// The site whose own fields are shown, and asked: the only one ticked.
    fn alone(&self) -> Option<usize> {
        let mut on = (0..self.sources.len()).filter(|at| self.sources[*at].on);
        on.next().filter(|_| on.next().is_none())
    }

    /// Whether the form asks nothing: no text, no field typed (a choice always has a value).
    fn form_is_empty(&self) -> bool {
        let typed = |source: &Source| {
            source.fields.iter().any(|field| {
                matches!(field.kind, FieldKind::Text)
                    && source
                        .values
                        .get(field.key)
                        .is_some_and(|value| !value.trim().is_empty())
            })
        };
        self.text.trim().is_empty() && !self.alone().is_some_and(|at| typed(&self.sources[at]))
    }

    /// What is asked of the network and not answered yet is no more waited for: its answer is
    /// dropped when it comes (the request itself cannot be stopped).
    fn stop_waiting(&mut self) {
        let mut shared = self.lock();
        for found in shared.found.iter_mut().filter(|found| found.loading) {
            // (asked again if the window comes back)
            (found.loading, found.more, found.asked) = (false, true, 0);
        }
        let sheet = shared.sheet.is_loading();
        if sheet {
            shared.sheet_id += 1;
            shared.sheet = Job::Idle;
        }
        shared.run_id += 1;
        if matches!(shared.run, Run::Downloading(_)) {
            shared.run = Run::Idle;
        }
        shared.opened = None;
        drop(shared);
        if sheet {
            self.selected = None;
        }
    }

    /// Whether to search what the form says without being asked: once, in a window that comes back
    /// with the session.
    fn comes_back(&mut self) -> bool {
        std::mem::take(&mut self.restored) && !self.form_is_empty()
    }

    /// What the form says, asked to the sites ticked. Unless all is to be asked `again`, a site that
    /// has answered the same is not: a site ticked or not changes nothing to the others.
    fn search(&mut self, ctx: &egui::Context, again: bool) {
        self.sources.iter_mut().for_each(Source::look_for_key);
        let alone = self.alone();
        let query = |(at, source): (usize, &Source)| {
            // (a site's own fields are out of sight when other sites are asked too)
            let fields = if alone == Some(at) {
                source.values.clone()
            } else {
                source.defaults()
            };
            // (an empty one says nothing)
            let fields = fields.into_iter().filter(|(_, value)| !value.is_empty());
            Query {
                text: self.text.clone(),
                fields: fields.collect(),
            }
        };
        let queries: Vec<Query> = self.sources.iter().enumerate().map(query).collect();
        let before = self.searched.replace(queries.clone());
        let same = |at: usize| {
            before
                .as_ref()
                .is_some_and(|before| before[at] == queries[at])
        };
        let mut ask = Vec::new();
        {
            let mut shared = self.lock();
            if again
                || before
                    .as_ref()
                    .is_none_or(|before| before[0].text != self.text)
            {
                shared.search_id += 1;
            }
            for (at, source) in self.sources.iter().enumerate() {
                let wanted = source.on && !source.needs_key;
                let found = &mut shared.found[at];
                let answers = (found.loading || !found.pages.is_empty()) && found.error.is_none();
                if !(wanted && !again && same(at) && answers) {
                    *found = Found::default();
                    if wanted {
                        ask.push(at);
                    }
                }
            }
            shared.rows = merged(&shared.found, &self.text).into();
        }
        ask.into_iter().for_each(|at| self.ask(ctx, at));
    }

    /// The next page of every site that has one.
    fn more(&mut self, ctx: &egui::Context) {
        let next: Vec<usize> = {
            let shared = self.lock();
            let has = |found: &Found| found.more && !found.loading;
            shared
                .found
                .iter()
                .enumerate()
                .filter(|(_, found)| has(found))
                .map(|(at, _)| at)
                .collect()
        };
        next.into_iter().for_each(|at| self.ask(ctx, at));
    }

    /// The next page of the site `at`, of the search made (the form may have been edited since).
    fn ask(&mut self, ctx: &egui::Context, at: usize) {
        let Some(query) = self.searched.as_ref().map(|queries| queries[at].clone()) else {
            return;
        };
        let (id, page) = {
            let mut shared = self.lock();
            shared.asked += 1;
            let id = shared.asked;
            let found = &mut shared.found[at];
            (found.loading, found.asked) = (true, id);
            (id, found.pages.len())
        };
        let (catalogue, shared, ctx) = (
            self.sources[at].catalogue.clone(),
            self.shared.clone(),
            ctx.clone(),
        );
        std::thread::spawn(move || {
            let result = answer_of(|| catalogue.search(&query, page));
            let mut shared = shared.lock().unwrap_or_else(|e| e.into_inner());
            if shared.found[at].asked == id {
                let found = &mut shared.found[at];
                found.loading = false;
                match result {
                    Ok(mut page) => {
                        let mut known: HashSet<String> = found
                            .pages
                            .iter()
                            .flatten()
                            .map(|entry| entry.id.clone())
                            .collect();
                        page.entries.retain(|entry| known.insert(entry.id.clone()));
                        found.more = page.more && !page.entries.is_empty();
                        found.total = page.total;
                        found.pages.push(page.entries);
                    }
                    // (not asked again and again by a list at its end)
                    Err(error) => (found.more, found.error) = (false, Some(error)),
                }
                shared.rows = merged(&shared.found, &query.text).into();
            }
            ctx.request_repaint();
        });
    }

    /// The window, on `catalogue` in the place of the site of the same name.
    #[cfg(test)]
    pub(crate) fn set_catalogue(&mut self, catalogue: Arc<dyn Catalogue>) {
        let source = self
            .sources
            .iter_mut()
            .find(|source| source.catalogue.name() == catalogue.name());
        source.expect("one of the sites").catalogue = catalogue;
    }

    /// Search `text` and open the production titled `title` (else the first one), the pictures come:
    /// for a picture of the window. What each site that failed said.
    #[cfg(test)]
    pub(crate) fn prepare(&mut self, text: &str, title: &str) -> Result<Vec<String>, String> {
        let ctx = egui::Context::default();
        let start = Instant::now();
        let wait = || {
            std::thread::sleep(Duration::from_millis(50));
            start.elapsed() < Duration::from_secs(60)
        };
        self.text = text.to_owned();
        self.search(&ctx, true);
        while self.lock().found.iter().any(|found| found.loading) && wait() {}
        let (rows, errors) = {
            let shared = self.lock();
            let errors = shared
                .found
                .iter()
                .filter_map(|found| found.error.clone())
                .collect::<Vec<_>>();
            (shared.rows.clone(), errors)
        };
        let named = rows
            .iter()
            .find(|row| row.entry.title.eq_ignore_ascii_case(title));
        let row = named
            .or(rows.first())
            .cloned()
            .ok_or_else(|| format!("nothing found {errors:?}"))?;
        self.select(&ctx, row.key());
        while self.lock().sheet.is_loading() && wait() {}
        for row in rows.iter().take(12) {
            while self.lock().asking >= TURNS && wait() {}
            self.ask_thumbnail(&ctx, row.key());
        }
        while self.lock().asking > 0 && wait() {}
        let pictures = match &self.lock().sheet {
            Job::Done((_, sheet)) => sheet.screenshot.is_some(),
            Job::Failed(error) => return Err(error.clone()),
            _ => return Err("no answer".into()),
        };
        while pictures && self.lock().screens.is_empty() && wait() {}
        Ok(errors)
    }

    /// The picture of a line of the list, asked for (its sheet says where it is).
    fn ask_thumbnail(&mut self, ctx: &egui::Context, key: Key) {
        self.thumbnails.insert(key.clone(), Thumbnail::Asked);
        let sheet = {
            let mut shared = self.lock();
            shared.asking += 1;
            shared.sheets.get(&key).cloned()
        };
        let (catalogue, shared, ctx) = (
            self.sources[key.0].catalogue.clone(),
            self.shared.clone(),
            ctx.clone(),
        );
        std::thread::spawn(move || {
            let sheet = answer_of(|| sheet.map_or_else(|| catalogue.sheet(&key.1), Ok));
            let picture = answer_of(|| {
                let url = sheet.as_ref().map_err(String::clone)?.screenshot.as_ref();
                let bytes = url.map(|url| catalogue.image(url)).transpose()?;
                Ok(bytes.and_then(|bytes| thumbnail_of(&bytes)))
            });
            let mut shared = shared.lock().unwrap_or_else(|e| e.into_inner());
            shared.asking -= 1;
            if let Ok(sheet) = sheet {
                shared.sheets.insert(key.clone(), sheet);
            }
            shared.thumbnails.push((key, picture));
            ctx.request_repaint();
        });
    }

    /// The pictures of the lines `seen`, asked for when they stay on the screen.
    fn thumbnails_of(&mut self, ctx: &egui::Context, seen: &[Key]) {
        let (come, asking) = {
            let mut shared = self.lock();
            (std::mem::take(&mut shared.thumbnails), shared.asking)
        };
        for (key, picture) in come {
            let name = format!("catalogue-thumbnail-{}-{}", key.0, key.1);
            let shown = match picture {
                Ok(Some(picture)) => {
                    Thumbnail::Here(ctx.load_texture(name, picture, egui::TextureOptions::LINEAR))
                }
                Ok(None) => Thumbnail::None,
                Err(_) => Thumbnail::Failed(Instant::now()),
            };
            self.thumbnails.insert(key, shown);
        }
        let now = Instant::now();
        if self.thumbnails.len() > KEPT {
            self.thumbnails.retain(|key, thumbnail| {
                matches!(thumbnail, Thumbnail::Asked) || seen.contains(key)
            });
        }
        self.thumbnails.retain(|key, thumbnail| {
            !matches!(thumbnail, Thumbnail::Waiting(_)) || seen.contains(key)
        });
        let mut free = TURNS.saturating_sub(asking);
        for key in seen {
            let since = match self
                .thumbnails
                .entry(key.clone())
                .or_insert(Thumbnail::Waiting(now))
            {
                Thumbnail::Waiting(since) => *since,
                Thumbnail::Failed(then) if now.duration_since(*then) >= AGAIN => *then,
                _ => continue,
            };
            if free > 0 && now.duration_since(since) >= SEEN {
                free -= 1;
                self.ask_thumbnail(ctx, key.clone());
            } else if free > 0 {
                ctx.request_repaint_after(SEEN);
            }
        }
    }

    /// The site of the production selected.
    fn of_selected(&self) -> Arc<dyn Catalogue> {
        let at = self.selected.as_ref().map_or(0, |(at, _)| *at);
        self.sources[at].catalogue.clone()
    }

    /// Show the sheet of `key`.
    fn select(&mut self, ctx: &egui::Context, key: Key) {
        self.selected = Some(key.clone());
        let (id, known) = {
            let mut shared = self.lock();
            shared.sheet_id += 1;
            shared.sheet = Job::Loading;
            shared.screens.clear();
            // a download or a captcha of the production left is not this one's
            shared.run_id += 1;
            shared.run = Run::Idle;
            (shared.sheet_id, shared.sheets.get(&key).cloned())
        };
        self.textures.clear();
        self.captcha_texture = None;
        self.captcha_answer.clear();
        let (catalogue, shared, ctx) = (self.of_selected(), self.shared.clone(), ctx.clone());
        std::thread::spawn(move || {
            let result = answer_of(|| known.map_or_else(|| catalogue.sheet(&key.1), Ok));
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
                    Ok(sheet) => Job::Done((key, sheet)),
                    Err(error) => Job::Failed(error),
                };
            }
            ctx.request_repaint();
            for url in urls {
                if let Ok(bytes) = answer_of(|| catalogue.image(&url)) {
                    let mut shared = shared.lock().unwrap_or_else(|e| e.into_inner());
                    if shared.sheet_id != id {
                        return;
                    }
                    shared.screens.push((url, bytes.into()));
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
        let (catalogue, shared, ctx) = (self.of_selected(), self.shared.clone(), ctx.clone());
        std::thread::spawn(move || {
            let result = answer_of(|| catalogue.resolve(&link));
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
        let (catalogue, shared, ctx) = (self.of_selected(), self.shared.clone(), ctx.clone());
        std::thread::spawn(move || {
            let result = answer_of(|| catalogue.answer(&captcha, &answer));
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

    /// The form: the text, the sites, the fields of the one that is alone. Whether to search, and
    /// whether only the sites changed.
    fn form(&mut self, ui: &mut egui::Ui) -> (bool, bool) {
        let (mut go, mut sites) = (false, false);
        ui.horizontal_wrapped(|ui| {
            let text = ui.add(
                egui::TextEdit::singleline(&mut self.text)
                    .hint_text("title, group…")
                    .desired_width(220.0),
            );
            go |= crate::ui::widgets::submitted(&text);
            go |= ui
                .button("Search")
                .on_hover_text("With no text: the first of each site's own list")
                .clicked();
            ui.separator();
            for (label, shelf) in [
                ("Demos", Some(Shelf::Demos)),
                ("Games", Some(Shelf::Games)),
                ("All", None),
            ] {
                let wanted = |source: &Source| {
                    shelf.is_none_or(|shelf| source.shelf == shelf) && !source.needs_key
                };
                let chosen = self
                    .sources
                    .iter()
                    .all(|source| source.on == wanted(source));
                if ui
                    .selectable_label(chosen, label)
                    .on_hover_text("The sites that have them")
                    .clicked()
                    && !chosen
                {
                    self.sources
                        .iter_mut()
                        .for_each(|source| source.on = wanted(source));
                    sites |= self.searched.is_some();
                }
            }
        });
        let found: Vec<(bool, String)> = {
            let shared = self.lock();
            let count = |found: &Found| match (
                found.total,
                found.pages.iter().map(Vec::len).sum::<usize>(),
            ) {
                _ if found.pages.is_empty() => String::new(),
                (Some(total), _) => format!(" ({total})"),
                (None, here) => format!(" ({here}{})", if found.more { "+" } else { "" }),
            };
            shared
                .found
                .iter()
                .map(|found| (found.loading, count(found)))
                .collect()
        };
        ui.horizontal_wrapped(|ui| {
            for (at, (loading, count)) in found.into_iter().enumerate() {
                let source = &mut self.sources[at];
                let label = egui::RichText::new(format!("{}{count}", source.catalogue.name()))
                    .color(tag(ui, at));
                if ui.checkbox(&mut source.on, label).changed() {
                    sites |= self.searched.is_some();
                }
                if loading {
                    ui.add(egui::Spinner::new().size(12.0));
                }
            }
            if let Some(at) = self.alone() {
                let source = &mut self.sources[at];
                for field in &source.fields {
                    go |= field_ui(
                        ui,
                        field,
                        source.values.entry(field.key.to_owned()).or_default(),
                    );
                }
            }
        });
        (go, sites)
    }

    /// The form of the secret (an API key) that a site ticked needs and does not have, or refused.
    /// Whether it was given.
    fn key_form(&mut self, ui: &mut egui::Ui) -> bool {
        let refused: Vec<bool> = {
            let shared = self.lock();
            shared
                .found
                .iter()
                .map(|found| {
                    found
                        .error
                        .as_ref()
                        .is_some_and(|error| error.starts_with(NEEDS_KEY))
                })
                .collect()
        };
        let source = self
            .sources
            .iter()
            .zip(refused)
            .find(|(source, refused)| source.on && (*refused || source.needs_key));
        let Some((name, need)) = source
            .and_then(|(source, _)| Some((source.catalogue.name(), source.catalogue.secret()?)))
        else {
            return false;
        };
        let mut given = false;
        ui.horizontal_wrapped(|ui| {
            ui.strong(format!("{name} needs {}:", need.what));
            ui.label("create one on");
            ui.hyperlink(need.help_url);
            ui.label("and paste it here; it is kept in your configuration folder, for you only.");
        });
        ui.horizontal(|ui| {
            ui.add(egui::TextEdit::singleline(&mut self.key_input).password(true).desired_width(320.0));
            if ui.button("Save").clicked() && !self.key_input.trim().is_empty() {
                let secret = cpclib_amstrad_database::secrets::Secret::new(std::mem::take(&mut self.key_input));
                match cpclib_amstrad_database::secrets::set(need.name, &secret) {
                    Ok(()) => {
                        self.sources.iter_mut().for_each(Source::look_for_key);
                        self.key_error.clear();
                        given = true;
                    }
                    Err(error) => self.key_error = error,
                }
            }
        });
        if !self.key_error.is_empty() {
            crate::ui::widgets::error(ui, &self.key_error);
        }
        given
    }

    /// The list of productions: the next pages come as its end does.
    fn list(&mut self, ui: &mut egui::Ui, ctx: &egui::Context) {
        let (rows, loading, errors) = {
            let shared = self.lock();
            let errors = shared
                .found
                .iter()
                .enumerate()
                .filter_map(|(at, found)| Some((at, found.error.clone()?)));
            (
                shared.rows.clone(),
                shared.found.iter().any(|found| found.loading),
                errors.collect::<Vec<_>>(),
            )
        };
        for (at, error) in errors
            .iter()
            .filter(|(_, error)| !error.starts_with(NEEDS_KEY))
        {
            crate::ui::widgets::error(
                ui,
                format!("{}: {error}", self.sources[*at].catalogue.name()),
            );
        }
        if rows.is_empty() {
            if loading {
                ui.spinner();
            } else if !self.sources.iter().any(|source| source.on) {
                ui.weak("No site is ticked.");
            } else if self.searched.is_none() {
                ui.weak("Type a title or a group, or Search for the first of each site.");
            } else if errors.is_empty()
                && self
                    .sources
                    .iter()
                    .any(|source| source.on && !source.needs_key)
            {
                ui.weak("Nothing found.");
            }
        }
        let mut clicked = None;
        let mut drawn = 0..0;
        // (from the top again for another search)
        let search = self.lock().search_id;
        egui::ScrollArea::vertical()
            .id_salt(("catalogue-list", search))
            .auto_shrink([false, false])
            .show_rows(ui, ROW, rows.len(), |ui, range| {
                drawn = range.clone();
                for row in &rows[range] {
                    let key = row.key();
                    let selected = self.selected.as_ref() == Some(&key);
                    let picture = match self.thumbnails.get(&key) {
                        Some(Thumbnail::Here(texture)) => Some(texture),
                        _ => None,
                    };
                    let site = (
                        self.sources[row.source].catalogue.name(),
                        tag(ui, row.source),
                    );
                    if list_row(ui, ROW, selected, &row.entry, picture, site).clicked() {
                        clicked = Some(key);
                    }
                }
            },
        );
        self.rows_shown = drawn.len();
        let seen: Vec<Key> = rows[drawn.clone()].iter().map(Row::key).collect();
        self.thumbnails_of(ctx, &seen);
        // (with no line yet, there is more of a site whose answer was not waited for)
        if drawn.end + 5 >= rows.len() {
            self.more(ctx);
        }
        if let Some(key) = clicked {
            self.select(ctx, key);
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
    fn screenshot_texture(
        &mut self,
        ctx: &egui::Context,
        screens: &[(String, Arc<[u8]>)],
    ) -> Option<egui::TextureHandle> {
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
        let texture = || texture_of(ctx, &format!("catalogue-screenshot-{url}"), bytes);
        self.textures
            .entry(url.clone())
            .or_insert_with(texture)
            .clone()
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

/// A catalogue's error that asks for its key.
const NEEDS_KEY: &str = "needs-key:";

/// The height of a line of the list, its picture's too.
const ROW: f32 = 46.0;

/// The colour of the site `at`, in the form and in the list.
fn tag(ui: &egui::Ui, at: usize) -> egui::Color32 {
    let hue = [0.0, 0.1, 0.35, 0.55, 0.8][at % 5];
    let (saturation, value) = if ui.visuals().dark_mode {
        (0.45, 0.95)
    } else {
        (0.9, 0.55)
    };
    egui::ecolor::Hsva::new(hue, saturation, value, 1.0).into()
}

/// A field of a site's own form. Whether to search.
fn field_ui(ui: &mut egui::Ui, field: &Field, value: &mut String) -> bool {
    let FieldKind::Choice(choices) = &field.kind else {
        ui.label(field.label);
        let edit = ui.add(egui::TextEdit::singleline(value).desired_width(120.0));
        return crate::ui::widgets::submitted(&edit);
    };
    let shown = choices
        .iter()
        .find(|(choice, _)| choice == value)
        .map_or("", |(_, label)| *label);
    let mut go = false;
    egui::ComboBox::from_label(field.label)
        .selected_text(shown)
        .show_ui(ui, |ui| {
            for (choice, label) in choices {
                go |= ui
                    .selectable_value(value, (*choice).to_owned(), *label)
                    .changed();
            }
        });
    go
}

/// One line of the list: the picture, the title and under it the site, the authors, the kind and the
/// date, on a fixed height: a text too long scrolls (the hovered and the selected row) or ends with an
/// ellipsis.
fn list_row(
    ui: &mut egui::Ui,
    height: f32,
    selected: bool,
    entry: &Entry,
    picture: Option<&egui::TextureHandle>,
    (site, colour): (&str, egui::Color32),
) -> egui::Response {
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
    let painter = ui.painter().clone();
    // (a CPC's screen; the blue of an empty one before its picture is there, or if there is none)
    let screen = egui::Rect::from_min_size(
        rect.min + egui::vec2(3.0, 3.0),
        egui::vec2((height - 6.0) * 4.0 / 3.0, height - 6.0),
    );
    painter.rect_filled(screen, 2.0, egui::Color32::from_rgb(0x12, 0x12, 0x4A));
    if let Some(picture) = picture {
        let size = picture.resolution_vec2();
        let size = size * (screen.width() / size.x).min(screen.height() / size.y);
        let whole = egui::Rect::from_min_max(egui::Pos2::ZERO, egui::pos2(1.0, 1.0));
        painter.image(
            picture.id(),
            egui::Rect::from_center_size(screen.center(), size),
            whole,
            egui::Color32::WHITE,
        );
    }
    let area = egui::Rect::from_min_max(
        egui::pos2(screen.right() + 6.0, rect.top() + 5.0),
        rect.max - egui::vec2(4.0, 3.0),
    );
    let moving = selected || response.hovered();
    let time = ui.input(|i| i.time);
    let body = egui::TextStyle::Body.resolve(ui.style());
    let small = egui::TextStyle::Small.resolve(ui.style());
    let strong = ui.visuals().strong_text_color();
    // (the weak colour is not read on the selection's)
    let weak = if selected {
        ui.visuals().selection.stroke.color
    } else {
        ui.visuals().weak_text_color()
    };
    // each line scrolls (or ends with an ellipsis) in the width of the row
    let (height, first) = marquee::paint_line(&painter, area, &entry.title, body, strong, moving, time);
    let below = egui::Rect::from_min_max(egui::pos2(area.left(), area.top() + height), area.max);
    let site = painter.text(
        below.min,
        egui::Align2::LEFT_TOP,
        site,
        small.clone(),
        colour,
    );
    let below = below.with_min_x(site.right() + 6.0);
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

/// The small picture of a line of the list. `None`: the bytes are not a picture.
fn thumbnail_of(bytes: &[u8]) -> Option<egui::ColorImage> {
    let picture = image::load_from_memory(bytes).ok()?.to_rgba8();
    let (wide, high) = picture.dimensions();
    let most = wide.max(high);
    let small = if most > THUMBNAIL {
        let side =
            |side: u32| (u64::from(side) * u64::from(THUMBNAIL) / u64::from(most)).max(1) as u32;
        image::imageops::thumbnail(&picture, side(wide), side(high))
    } else {
        picture
    };
    let size = [small.width() as usize, small.height() as usize];
    Some(egui::ColorImage::from_rgba_unmultiplied(
        size,
        small.as_raw(),
    ))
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
        let sources = self.sources.iter().map(|source| {
            let saved = serde_json::json!({ "on": source.on, "fields": source.values });
            (source.catalogue.name().to_owned(), saved)
        });
        serde_json::json!({ "text": self.text, "sources": sources.collect::<serde_json::Map<_, _>>() })
    }
    fn load(&mut self, saved: &serde_json::Value) {
        if let Some(text) = saved["text"].as_str() {
            self.text = text.to_owned();
        }
        self.restored = self.searched.is_none();
        for source in &mut self.sources {
            let saved = &saved["sources"][source.catalogue.name()];
            source.on = saved["on"].as_bool().unwrap_or(source.on);
            // (the fields the catalogue has now: a choice it no longer offers is left as it is)
            for field in &source.fields {
                let Some(value) = saved["fields"][field.key].as_str() else {
                    continue;
                };
                let offered = match &field.kind {
                    FieldKind::Choice(values) => values.iter().any(|(known, _)| *known == value),
                    FieldKind::Text => true,
                };
                if offered {
                    source.values.insert(field.key.to_owned(), value.to_owned());
                }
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
        // nothing is asked of the network before the user asks: a window opened searches only
        // what its form already says
        let back = self.comes_back();
        let (go, mut sites) = self.form(ui);
        // (the site whose key was given joins the search made)
        sites |= self.key_form(ui) && self.searched.is_some();
        if back || go || sites {
            self.search(&ctx, go);
        }
        crate::ui::widgets::rule(ui);
        self.panes(ui, &ctx);
    }

    fn closed(&mut self, _input: &mut crate::ui::window::VirtualInput) {
        self.stop_waiting();
    }

    fn forget_textures(&mut self) {
        self.textures.clear();
        self.thumbnails.clear();
        self.captcha_texture = None;
    }
}

#[cfg(test)]
mod tests {
    use cpclib_amstrad_database::catalogue::Page;

    use super::*;

    /// A catalogue of three productions, two per page; the sheet of "slow" answers late.
    struct Fake;

    impl Catalogue for Fake {
        fn name(&self) -> &'static str {
            "Fake"
        }
        fn fields(&self) -> Vec<Field> {
            vec![
                Field {
                    key: "type",
                    label: "Type",
                    kind: FieldKind::Choice(vec![("", "all"), ("1", "demo")]),
                },
                Field {
                    key: "year",
                    label: "Year",
                    kind: FieldKind::Text,
                },
            ]
        }
        fn search(&self, query: &Query, page: usize) -> Result<Page, String> {
            if query.field("type") == "1" {
                let entry = Entry {
                    id: "demo".into(),
                    title: "Demo".into(),
                    ..Default::default()
                };
                return Ok(Page {
                    entries: vec![entry],
                    number: page,
                    more: false,
                    total: None,
                });
            }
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

    /// Another site, with one production: how many searches it was asked.
    #[derive(Default)]
    struct Other(std::sync::atomic::AtomicUsize);

    impl Catalogue for Other {
        fn name(&self) -> &'static str {
            "Other"
        }
        fn search(&self, query: &Query, page: usize) -> Result<Page, String> {
            self.0.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
            let entry = Entry {
                id: "one".into(),
                title: "One more".into(),
                ..Default::default()
            };
            let entries = if query.text == "none" {
                Vec::new()
            } else {
                vec![entry]
            };
            Ok(Page {
                entries,
                number: page,
                more: false,
                total: Some(1),
            })
        }
        fn sheet(&self, _: &str) -> Result<Sheet, String> {
            Ok(Sheet {
                title: "the other's".into(),
                screenshot: Some("picture".into()),
                ..Default::default()
            })
        }
        fn resolve(&self, _: &Link) -> Result<Resolved, String> {
            Err("no file".into())
        }
        fn image(&self, _: &str) -> Result<Vec<u8>, String> {
            let mut bytes = std::io::Cursor::new(Vec::new());
            image::DynamicImage::new_rgba8(320, 200)
                .write_to(&mut bytes, image::ImageFormat::Png)
                .unwrap();
            Ok(bytes.into_inner())
        }
    }

    fn view() -> CatalogueView {
        CatalogueView::new(vec![
            Source::new(Shelf::Demos, Arc::new(Fake)),
            Source::new(Shelf::Games, Arc::<Other>::default()),
        ])
    }

    fn answered(view: &CatalogueView) {
        wait("the answers", || {
            !view.lock().found.iter().any(|found| found.loading)
        });
    }

    fn titles(view: &CatalogueView) -> Vec<(usize, String)> {
        view.lock()
            .rows
            .iter()
            .map(|row| (row.source, row.entry.title.clone()))
            .collect()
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
        let mut view = view();
        let entries: Vec<Entry> = (0..30)
            .map(|i| Entry { id: i.to_string(), title: format!("Production {i}"), ..Default::default() })
            .collect();
        {
            let mut shared = view.lock();
            let rows = entries
                .into_iter()
                .map(|entry| Row { source: 0, entry })
                .collect::<Vec<_>>();
            shared.rows = rows.into();
            shared.sheet = Job::Done((
                (0, "1".into()),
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
        view.selected = Some((0, "1".into()));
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
                        heights.push(
                            list_row(ui, 36.0, false, entry, None, ("NVG", egui::Color32::RED))
                                .rect
                                .height(),
                        );
                    }
                });
            })
            .textures_delta
            .clear();
        }
        assert!(heights.iter().all(|h| *h == 36.0), "{heights:?}");
    }

    /// The sites' answers are one list: the titles nearest to the text first, a page after the other.
    #[test]
    fn the_answers_are_one_list() {
        let ctx = egui::Context::default();
        let mut view = view();
        view.text = "one".into();
        view.search(&ctx, true);
        answered(&view);
        let row = |source: usize, title: &str| (source, title.to_owned());
        assert_eq!(
            titles(&view),
            [row(0, "ONE"), row(1, "One more"), row(0, "TWO")]
        );
        // edited, not searched: the next page is of the search made, and of the site that has one
        view.text = "boom".into();
        view.more(&ctx);
        answered(&view);
        assert_eq!(
            titles(&view),
            [
                row(0, "ONE"),
                row(1, "One more"),
                row(0, "TWO"),
                row(0, "SLOW")
            ]
        );
        // no text: the first of each site, then the second
        view.text.clear();
        view.search(&ctx, true);
        answered(&view);
        assert_eq!(
            titles(&view),
            [row(0, "ONE"), row(1, "One more"), row(0, "TWO")]
        );
    }

    #[test]
    fn a_site_that_fails_or_is_not_ticked_leaves_the_others() {
        let ctx = egui::Context::default();
        let mut view = view();
        view.text = "boom".into();
        view.search(&ctx, true);
        answered(&view);
        assert_eq!(titles(&view), [(1, "One more".into())]);
        assert!(view.lock().found[0]
            .error
            .as_ref()
            .unwrap()
            .contains("network"));
        view.sources[1].on = false;
        view.text = "slow".into();
        view.search(&ctx, true);
        answered(&view);
        assert_eq!(titles(&view).len(), 2);
    }

    /// A site ticked or not asks nothing of the others, and a letter typed asks nothing at all.
    #[test]
    fn a_site_is_asked_once() {
        let ctx = egui::Context::default();
        let other = Arc::<Other>::default();
        let asked = || other.0.load(std::sync::atomic::Ordering::Relaxed);
        let mut view = view();
        view.sources[1].catalogue = other.clone();
        view.text = "o".into();
        assert!(!view.comes_back(), "typed, not searched");
        let saved = view.save();
        view.search(&ctx, true);
        answered(&view);
        for on in [false, true] {
            view.sources[0].on = on;
            view.search(&ctx, false);
            answered(&view);
            assert_eq!((titles(&view).len(), asked()), (if on { 3 } else { 1 }, 1));
        }
        view.search(&ctx, true);
        answered(&view);
        assert_eq!(asked(), 2, "Search asks again");
        // the window of the session before searches what it says, once
        let mut again = self::view();
        again.load(&saved);
        assert!(again.comes_back() && !again.comes_back());
    }

    /// A window closed before the answer, then opened again, still has them to come.
    #[test]
    fn a_search_left_goes_on_when_the_window_comes_back() {
        let ctx = egui::Context::default();
        let mut view = view();
        view.text = "slow".into();
        view.search(&ctx, true);
        wait("the other site", || !view.lock().found[1].loading);
        view.stop_waiting();
        assert_eq!(titles(&view).len(), 1);
        view.more(&ctx);
        answered(&view);
        assert_eq!(titles(&view).len(), 3);
    }

    #[test]
    fn a_site_that_cannot_be_read_is_an_error() {
        let answer: Result<(), _> = answer_of(|| panic!("a page that changed"));
        assert!(answer.is_err());
    }

    /// The fields of a site are those of a search of it alone.
    #[test]
    fn a_sites_own_fields_are_for_it_alone() {
        let ctx = egui::Context::default();
        let mut view = view();
        view.sources[0].values.insert("type".into(), "1".into());
        view.search(&ctx, true);
        answered(&view);
        assert_eq!(titles(&view).len(), 3);
        view.sources[1].on = false;
        view.search(&ctx, true);
        answered(&view);
        assert_eq!(titles(&view), [(0, "Demo".into())]);
        // kept with the window
        let mut again = self::view();
        again.load(&view.save());
        assert_eq!(
            (again.alone(), again.sources[0].values["type"].as_str()),
            (Some(0), "1")
        );
    }

    /// The same name in two sites is two productions, each with its sheet and its picture.
    #[test]
    fn a_production_is_of_its_site() {
        let ctx = egui::Context::default();
        let mut view = view();
        let title = |view: &CatalogueView| match &view.lock().sheet {
            Job::Done((_, sheet)) => sheet.title.clone(),
            _ => String::new(),
        };
        for (source, expected) in [(0, "ONE"), (1, "the other's")] {
            view.select(&ctx, (source, "one".into()));
            wait("the sheet", || title(&view) == expected);
        }
        let seen = [(0, "one".to_owned()), (1, "one".to_owned())];
        view.thumbnails_of(&ctx, &seen);
        assert_eq!(view.lock().asking, 0, "a list that flies by asks nothing");
        std::thread::sleep(SEEN);
        view.thumbnails_of(&ctx, &seen);
        wait("the pictures", || view.lock().asking == 0);
        view.thumbnails_of(&ctx, &seen);
        assert!(matches!(view.thumbnails[&seen[0]], Thumbnail::None));
        // as small as the list's whatever its shape, and what is not a picture is none
        let mut tall = std::io::Cursor::new(Vec::new());
        let picture = image::DynamicImage::new_rgba8(200, 20_000);
        picture
            .write_to(&mut tall, image::ImageFormat::Png)
            .unwrap();
        assert_eq!(thumbnail_of(&tall.into_inner()).unwrap().size(), [1, 160]);
        assert!(thumbnail_of(b"<html>").is_none());
        let Thumbnail::Here(picture) = &view.thumbnails[&seen[1]] else {
            panic!("a picture")
        };
        assert_eq!(picture.resolution(), [160, 100]);
    }

    #[test]
    fn the_sheet_asked_last_is_the_one_shown() {
        let ctx = egui::Context::default();
        let mut view = view();
        let entry = |id: &str| (0, id.to_owned());
        // the slow one first, then a quick one: the slow answer must not replace the quick one
        view.select(&ctx, entry("slow"));
        view.select(&ctx, entry("two"));
        wait("the sheet", || matches!(view.lock().sheet, Job::Done(_)));
        std::thread::sleep(Duration::from_millis(500));
        let shared = view.lock();
        match &shared.sheet {
            Job::Done(((_, id), sheet)) => {
                assert_eq!((id.as_str(), sheet.title.as_str()), ("two", "TWO"))
            }
            _ => unreachable!(),
        }
    }

    /// A window opened asks nothing of the network: its form says nothing yet.
    #[test]
    fn an_empty_form_is_not_searched_unasked() {
        let mut view = view();
        assert!(view.form_is_empty());
        view.text = " batman ".into();
        assert!(!view.form_is_empty());
    }

    /// A window closed waits for nothing: the sheet that comes after is dropped.
    #[test]
    fn a_window_closed_drops_what_comes_after() {
        let ctx = egui::Context::default();
        let mut view = view();
        view.select(&ctx, (0, "slow".into()));
        // slow too: an answer come before the window is closed is kept
        view.sources[1].on = false;
        view.text = "slow".into();
        view.search(&ctx, true);
        view.stop_waiting();
        std::thread::sleep(Duration::from_millis(500));
        let shared = view.lock();
        assert!(matches!(shared.sheet, Job::Idle));
        assert!(shared.rows.is_empty() && !shared.found[0].loading);
    }

    #[test]
    fn run_hands_the_file_over_and_a_page_is_told() {
        let ctx = egui::Context::default();
        let mut view = view();
        view.selected = Some((0, "one".into()));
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
