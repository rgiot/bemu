//! A small file browser drawn by egui, for the commands that open or save a file on the
//! desktop: no dialog library, the same on every system.

use std::path::{Path, PathBuf};

#[derive(Clone, Copy, PartialEq, Eq)]
enum Mode {
    Open,
    Save,
    Folder,
}

pub(crate) struct FileBrowser {
    mode: Mode,
    extensions: &'static [&'static str],
    folder: PathBuf,
    /// The folder's field: `folder` follows it while it names a folder.
    folder_text: String,
    name: String,
    entries: Vec<(String, bool)>,
    error: Option<String>,
    all_files: bool,
    /// The File field takes the keyboard at the first drawing: a name typed, Enter opens it.
    focus_file_field: bool,
    /// The file to save over one that exists, until Replace or Cancel answers.
    replace: Option<PathBuf>,
}

/// The folder last browsed, where the next browser (or the system's file dialog) opens.
static LAST_FOLDER: std::sync::Mutex<Option<PathBuf>> = std::sync::Mutex::new(None);

/// The folder last browsed, if any.
pub fn last_folder() -> Option<PathBuf> {
    LAST_FOLDER.lock().ok().and_then(|last| last.clone())
}

/// The folder the next browser opens in (as a workspace kept it), if it is still there.
pub fn set_last_folder(folder: &Path) {
    if let (true, Ok(mut last)) = (folder.is_dir(), LAST_FOLDER.lock()) {
        *last = Some(folder.to_path_buf());
    }
}

/// Note the folder of `file` as the one last browsed.
#[cfg(feature = "native-dialogs")]
pub(super) fn remember_folder_of(file: &Path) {
    if let (Ok(mut last), Some(folder)) = (LAST_FOLDER.lock(), file.parent()) {
        *last = Some(folder.to_path_buf());
    }
}

impl FileBrowser {
    fn new(mode: Mode, extensions: &'static [&'static str], name: &str) -> Self {
        let folder = LAST_FOLDER
            .lock()
            .ok()
            .and_then(|last| last.clone())
            .or_else(|| std::env::current_dir().ok())
            .unwrap_or_else(|| PathBuf::from("."));
        let mut browser = Self {
            mode,
            extensions,
            folder_text: folder.display().to_string(),
            folder,
            name: name.to_owned(),
            entries: Vec::new(),
            error: None,
            all_files: extensions.is_empty(),
            focus_file_field: true,
            replace: None,
        };
        browser.read();
        browser
    }

    pub fn open(extensions: &'static [&'static str]) -> Self {
        Self::new(Mode::Open, extensions, "")
    }

    pub fn save(extensions: &'static [&'static str], name: &str) -> Self {
        Self::new(Mode::Save, extensions, name)
    }

    pub fn folder() -> Self {
        Self::new(Mode::Folder, &[], "")
    }

    fn shown(&self, name: &str) -> bool {
        self.all_files
            || self.extensions.iter().any(|ext| {
                name.to_lowercase()
                    .rsplit_once('.')
                    .is_some_and(|(_, e)| e == *ext)
            })
    }

    fn read(&mut self) {
        self.entries.clear();
        self.error = None;
        match std::fs::read_dir(&self.folder) {
            Ok(dir) => {
                for entry in dir.flatten() {
                    let name = entry.file_name().to_string_lossy().into_owned();
                    if name.starts_with('.') {
                        continue;
                    }
                    // (the metadata follows a link: a link to a folder is a folder)
                    let is_dir = std::fs::metadata(entry.path()).is_ok_and(|m| m.is_dir());
                    if is_dir || self.mode == Mode::Folder || self.shown(&name) {
                        self.entries.push((name, is_dir));
                    }
                }
                self.entries.sort_by(|a, b| {
                    b.1.cmp(&a.1)
                        .then(a.0.to_lowercase().cmp(&b.0.to_lowercase()))
                });
            }
            Err(e) => self.error = Some(format!("{}: {e}", self.folder.display())),
        }
    }

    fn enter(&mut self, folder: &Path) {
        self.folder_text = folder.display().to_string();
        self.list(folder);
    }

    /// List `folder`, the folder's field left as it is (as it is typed).
    fn list(&mut self, folder: &Path) {
        self.folder = folder.to_path_buf();
        self.replace = None;
        if let Ok(mut last) = LAST_FOLDER.lock() {
            *last = Some(self.folder.clone());
        }
        self.read();
    }

    /// The file named in the File field: in a save, with the first extension when it has none.
    fn named(&self) -> PathBuf {
        let mut name = self.name.trim().to_owned();
        if self.mode == Mode::Save && Path::new(&name).extension().is_none() {
            if let Some(extension) = self.extensions.first() {
                name = format!("{}.{extension}", name.trim_end_matches('.'));
            }
        }
        self.folder.join(name)
    }

    /// `path` chosen: given, or in a save over a file that exists, asked first.
    fn choose(&mut self, path: PathBuf) -> Option<PathBuf> {
        if self.mode == Mode::Save && path.exists() {
            self.replace = Some(path);
            return None;
        }
        Some(path)
    }

    /// The browser; the path chosen, once it is.
    pub fn show(&mut self, ui: &mut egui::Ui) -> Option<PathBuf> {
        let mut chosen = None;
        ui.horizontal(|ui| {
            if ui.button("⬆").on_hover_text("Parent folder").clicked() {
                if let Some(parent) = self.folder.parent().map(Path::to_path_buf) {
                    self.enter(&parent);
                }
            }
            // what is typed is the folder once it names one: till then the list, and the files
            // chosen in it, stay those of the last one (the field in the error colour)
            let is_folder = Path::new(&self.folder_text) == self.folder;
            let mut field = egui::TextEdit::singleline(&mut self.folder_text)
                .desired_width(f32::INFINITY);
            if !is_folder {
                field = field.text_color(ui.visuals().error_fg_color);
            }
            let field = ui.add(field);
            if field.changed() {
                let path = PathBuf::from(&self.folder_text);
                if path.is_dir() {
                    self.list(&path);
                }
            }
            if !is_folder {
                field.on_hover_text(format!(
                    "Not a folder: the files listed are those of {}",
                    self.folder.display()
                ));
            }
        });
        if let Some(error) = &self.error {
            super::widgets::error(ui, error);
        }
        let mut enter = None;
        let mut picked = None;
        egui::ScrollArea::vertical()
            .max_height(280.0)
            .auto_shrink([false, true])
            .show(ui, |ui| {
                for (name, is_dir) in &self.entries {
                    let label = if *is_dir {
                        format!("📁 {name}")
                    } else {
                        name.clone()
                    };
                    // a long name scrolls instead of wrapping onto more lines
                    let response = crate::ui::marquee::Marquee::new(label)
                        .button()
                        .selected(!is_dir && *name == self.name)
                        .max_width(ui.available_width())
                        .show(ui);
                    if response.clicked() {
                        if *is_dir {
                            enter = Some(self.folder.join(name));
                        } else {
                            self.name = name.clone();
                        }
                    }
                    if response.double_clicked() && !is_dir {
                        picked = Some(self.folder.join(name));
                    }
                }
            });
        if let Some(folder) = enter {
            self.enter(&folder);
        }
        if let Some(path) = picked {
            chosen = self.choose(path);
        }
        ui.horizontal(|ui| {
            // Enter in the file's field is a click on its button
            let mut submitted = false;
            if self.mode != Mode::Folder {
                ui.label("File:");
                // (read before the field, which may take the key)
                let enter = ui.input(|i| i.key_pressed(egui::Key::Enter));
                let field = ui.add(egui::TextEdit::singleline(&mut self.name).desired_width(260.0));
                if std::mem::take(&mut self.focus_file_field) {
                    field.request_focus();
                }
                submitted = field.lost_focus() && enter;
                if field.changed() {
                    self.replace = None;
                }
            }
            let verb = match self.mode {
                Mode::Open => "Open",
                Mode::Save => "Save",
                Mode::Folder => "Choose this folder",
            };
            if ui.button(verb).clicked() || submitted {
                chosen = match self.mode {
                    Mode::Folder => Some(self.folder.clone()),
                    _ if self.name.trim().is_empty() => None,
                    _ => self.choose(self.named()),
                };
            }
            if self.mode == Mode::Folder {
                // a FAT image is chosen as a file (the Albireo)
                if !self.name.is_empty() && ui.button("This file").clicked() {
                    chosen = Some(self.folder.join(&self.name));
                }
            } else if !self.extensions.is_empty()
                && ui.checkbox(&mut self.all_files, "All files").changed()
            {
                self.read();
            }
        });
        // a save over a file that exists: asked here
        if let Some(path) = self.replace.clone() {
            ui.horizontal(|ui| {
                let name = path.file_name().unwrap_or_default().to_string_lossy();
                super::widgets::warning(ui, format!("Replace {name}?"));
                if ui.button("Replace").clicked() {
                    chosen = Some(path.clone());
                    self.replace = None;
                }
                if ui.button("Cancel").clicked() {
                    self.replace = None;
                }
            });
        }
        chosen
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// One frame of the browser with `events`; the path it chose, if it did.
    fn frame(
        ctx: &egui::Context,
        browser: &mut FileBrowser,
        events: Vec<egui::Event>,
    ) -> Option<PathBuf> {
        let raw = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(
                egui::Pos2::ZERO,
                egui::vec2(700.0, 500.0),
            )),
            events,
            focused: true,
            ..Default::default()
        };
        let mut chosen = None;
        ctx.run_ui(raw, |root| {
            egui::CentralPanel::default().show(root, |ui| chosen = browser.show(ui));
        })
        .textures_delta
        .clear();
        chosen
    }

    /// A folder of the system's temporary one, emptied, for a test.
    fn scratch(name: &str) -> PathBuf {
        let folder = std::env::temp_dir().join(format!("bemu-files-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&folder);
        std::fs::create_dir_all(&folder).unwrap();
        folder
    }

    /// A click at `at`, over two frames; the path the browser chose, if it did.
    fn click(ctx: &egui::Context, browser: &mut FileBrowser, at: egui::Pos2) -> Option<PathBuf> {
        let button = |pressed| egui::Event::PointerButton {
            pos: at,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: egui::Modifiers::NONE,
        };
        let first = frame(ctx, browser, vec![egui::Event::PointerMoved(at), button(true)]);
        first.or(frame(ctx, browser, vec![button(false)]))
    }

    /// Where the button named `text` was drawn in the last frame.
    fn button_at(ctx: &egui::Context, browser: &mut FileBrowser, text: &str) -> egui::Pos2 {
        let raw = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(
                egui::Pos2::ZERO,
                egui::vec2(700.0, 500.0),
            )),
            focused: true,
            ..Default::default()
        };
        let mut output = ctx.run_ui(raw, |root| {
            egui::CentralPanel::default().show(root, |ui| {
                browser.show(ui);
            });
        });
        output.textures_delta.clear();
        fn find(shape: &egui::Shape, text: &str) -> Option<egui::Pos2> {
            match shape {
                egui::Shape::Text(t) if t.galley.text() == text => {
                    Some(t.pos + t.galley.size() / 2.0)
                }
                egui::Shape::Vec(shapes) => shapes.iter().find_map(|s| find(s, text)),
                _ => None,
            }
        }
        output
            .shapes
            .iter()
            .find_map(|clipped| find(&clipped.shape, text))
            .unwrap_or_else(|| panic!("no {text} drawn"))
    }

    /// A folder half typed in the folder's field is not the folder: the list and the file
    /// chosen stay those of the last folder, till what is typed names one.
    #[test]
    fn a_folder_half_typed_is_not_the_folder() {
        let folder = scratch("typed");
        std::fs::create_dir(folder.join("inside")).unwrap();
        let mut browser = FileBrowser::open(&[]);
        browser.enter(&folder);
        browser.folder_text = folder.join("ins").display().to_string();
        assert_eq!(browser.folder, folder);
        browser.name = "a.dsk".to_owned();
        assert_eq!(browser.named(), folder.join("a.dsk"));
        // typed whole: listed
        browser.list(&folder.join("inside"));
        assert_eq!(browser.folder, folder.join("inside"));
        let _ = std::fs::remove_dir_all(&folder);
    }

    /// A link to a folder is listed as a folder (in a browser of folders too).
    #[cfg(unix)]
    #[test]
    fn a_link_to_a_folder_is_a_folder() {
        let folder = scratch("link");
        std::fs::create_dir(folder.join("real")).unwrap();
        std::os::unix::fs::symlink(folder.join("real"), folder.join("link")).unwrap();
        std::fs::write(folder.join("file.dsk"), b"").unwrap();
        let mut browser = FileBrowser::open(&["sna"]);
        browser.enter(&folder);
        assert_eq!(
            browser.entries,
            vec![("link".to_owned(), true), ("real".to_owned(), true)]
        );
        let _ = std::fs::remove_dir_all(&folder);
    }

    /// A save takes the first extension when the name has none, and asks before it replaces a
    /// file: Cancel keeps the browser, Replace gives the path.
    #[test]
    fn a_save_over_a_file_asks_first() {
        let folder = scratch("save");
        std::fs::write(folder.join("game.sna"), b"").unwrap();
        let ctx = egui::Context::default();
        let mut browser = FileBrowser::save(&["sna", "dsk"], "new");
        browser.enter(&folder);
        assert_eq!(browser.named(), folder.join("new.sna"));
        browser.name = "new.dsk".to_owned();
        assert_eq!(browser.named(), folder.join("new.dsk"));
        // a new file: saved without a question
        let save = button_at(&ctx, &mut browser, "Save");
        assert_eq!(click(&ctx, &mut browser, save), Some(folder.join("new.dsk")));
        // one that exists: asked
        browser.name = "game".to_owned();
        assert_eq!(click(&ctx, &mut browser, save), None);
        assert_eq!(browser.replace, Some(folder.join("game.sna")));
        let cancel = button_at(&ctx, &mut browser, "Cancel");
        assert_eq!(click(&ctx, &mut browser, cancel), None);
        assert_eq!(browser.replace, None);
        assert_eq!(click(&ctx, &mut browser, save), None);
        let replace = button_at(&ctx, &mut browser, "Replace");
        assert_eq!(click(&ctx, &mut browser, replace), Some(folder.join("game.sna")));
        let _ = std::fs::remove_dir_all(&folder);
    }

    /// Enter in the File field opens the file, as the Open button does.
    #[test]
    fn enter_in_the_file_field_opens_the_file() {
        let ctx = egui::Context::default();
        let mut browser = FileBrowser::open(&["csl"]);
        browser.name = "script.csl".to_owned();
        assert_eq!(frame(&ctx, &mut browser, Vec::new()), None);
        // the field has the keyboard from the start, Enter is typed
        assert_eq!(frame(&ctx, &mut browser, Vec::new()), None);
        let key = |pressed| egui::Event::Key {
            key: egui::Key::Enter,
            physical_key: Some(egui::Key::Enter),
            pressed,
            repeat: false,
            modifiers: egui::Modifiers::NONE,
        };
        let chosen = frame(&ctx, &mut browser, vec![key(true), key(false)]);
        assert_eq!(chosen, Some(browser.folder.join("script.csl")));
        // with nothing in the field, Enter chooses nothing
        browser.name.clear();
        browser.focus_file_field = true;
        frame(&ctx, &mut browser, Vec::new());
        frame(&ctx, &mut browser, Vec::new());
        assert_eq!(frame(&ctx, &mut browser, vec![key(true), key(false)]), None);
    }
}
