//! The Media browser: the discs, tapes, snapshots, cartridges and scripts of a folder, the files on
//! a disc, inserted or run by a click.

use std::path::{Path, PathBuf};

use bemu_commands::commands::Arg;
use bemu_media::amsdos::{self, Catalogue};

use super::widgets::{self, fmt};
use super::window::{Cx, ViewWindow};

const DISCS: &[&str] = &["dsk", "hfe", "zip", "7z", "rar", "gz"];
const TAPES: &[&str] = bemu_media::tape::EXTENSIONS;
const OTHERS: &[&str] = &["sna", "cpr", "xpr", "cro", "csl", "bas", "bin", "ym"];

#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
struct Entry {
    /// (the folders first)
    file: bool,
    name: String,
    size: u64,
}

#[derive(Default)]
pub(super) struct MediaWindow {
    folder: PathBuf,
    /// The folder's field: it is gone to when it names one.
    text: String,
    filter: String,
    entries: Vec<Entry>,
    /// The folder the entries are of.
    read: Option<Result<PathBuf, String>>,
    chosen: Option<PathBuf>,
    catalogue: Option<Result<Catalogue, String>>,
}

fn is(path: &Path, extensions: &[&str]) -> bool {
    path.extension()
        .and_then(|extension| extension.to_str())
        .is_some_and(|extension| extensions.iter().any(|known| extension.eq_ignore_ascii_case(known)))
}

fn read_folder(folder: &Path) -> Result<Vec<Entry>, String> {
    let mut entries: Vec<Entry> = std::fs::read_dir(folder)
        .map_err(|e| format!("{}: {e}", folder.display()))?
        .flatten()
        .filter_map(|entry| {
            let name = entry.file_name().to_str()?.to_owned();
            let data = std::fs::metadata(entry.path()).ok()?;
            let known = [DISCS, TAPES, OTHERS].iter().any(|kind| is(Path::new(&name), kind));
            let kept = !name.starts_with('.') && (data.is_dir() || known);
            kept.then(|| Entry { file: data.is_file(), name, size: data.len() })
        })
        .collect();
    entries.sort_by_key(|entry| (entry.file, entry.name.to_lowercase()));
    Ok(entries)
}

impl MediaWindow {
    fn go(&mut self, folder: PathBuf) {
        self.text = folder.display().to_string();
        self.folder = folder;
        self.read = None;
        self.filter.clear();
    }

    fn choose(&mut self, path: PathBuf) {
        self.catalogue = is(&path, DISCS).then(|| {
            bemu_media::disc_image::load_disc_file(&path.display().to_string())
                .and_then(|disc| amsdos::catalogue(&disc))
        });
        self.chosen = Some(path);
    }

    fn files(&mut self, ui: &mut egui::Ui, cx: &mut Cx) {
        let needle = widgets::filter_field(ui, &mut self.filter, "a part of a name");
        let shown: Vec<Entry> =
            self.entries.iter().filter(|entry| widgets::matches(&needle, &entry.name)).cloned().collect();
        if shown.is_empty() {
            ui.weak("No disc, tape, snapshot or cartridge here");
        }
        let height = ui.text_style_height(&egui::TextStyle::Button) + 2.0 * ui.spacing().button_padding.y;
        egui::ScrollArea::vertical().id_salt("media").auto_shrink([false, false]).show_rows(
            ui,
            height,
            shown.len(),
            |ui, rows| {
                for entry in &shown[rows] {
                    let path = self.folder.join(&entry.name);
                    let label = if entry.file { entry.name.clone() } else { format!("{}/", entry.name) };
                    let row = ui.selectable_label(self.chosen.as_ref() == Some(&path), label);
                    if entry.file {
                        let row = row.on_hover_text(format!("{} K\nDouble click: open it", entry.size.div_ceil(1024)));
                        if row.double_clicked() {
                            cx.bus.push_with(id!("file-open"), Some(Arg::Path(path)));
                        } else if row.clicked() {
                            self.choose(path);
                        }
                    } else if row.clicked() {
                        self.go(path);
                    }
                }
            },
        );
    }

    fn details(&self, ui: &mut egui::Ui, cx: &mut Cx) {
        let Some(path) = &self.chosen else {
            ui.weak("Choose a file");
            return;
        };
        let (target, bus, _) = cx.parts();
        let given = || Some(Arg::Path(path.clone()));
        ui.strong(path.file_name().unwrap_or_default().to_string_lossy());
        ui.horizontal(|ui| {
            widgets::command_button_with(ui, target, bus, name!("file-open"), "Open", given());
            if is(path, DISCS) {
                widgets::command_button_with(ui, target, bus, name!("drive-a-select-disc"), "Drive A", given());
                widgets::command_button_with(ui, target, bus, name!("drive-b-select-disc"), "Drive B", given());
            }
            if is(path, TAPES) {
                widgets::command_button_with(ui, target, bus, name!("tape-insert"), "Insert the tape", given());
            }
        });
        match &self.catalogue {
            None => {}
            Some(Err(why)) => {
                ui.weak(format!("No catalogue: {why}"));
            }
            Some(Ok(catalogue)) => {
                ui.weak(format!(
                    "{}, {}, {} K free",
                    catalogue.format,
                    fmt::plural(catalogue.files.len(), "file"),
                    catalogue.free_kilobytes
                ));
                egui::ScrollArea::vertical().id_salt("catalogue").auto_shrink([false, false]).show(ui, |ui| {
                    for file in &catalogue.files {
                        ui.monospace(&file.printed);
                    }
                });
            }
        }
    }
}

impl ViewWindow for MediaWindow {
    fn ui(&mut self, ui: &mut egui::Ui, cx: &mut Cx) {
        if self.folder.as_os_str().is_empty() {
            let folder = cx
                .target
                .settings()
                .and_then(|settings| settings.media.recent_discs[0].first().map(PathBuf::from))
                .and_then(|disc| disc.parent().map(Path::to_owned))
                .filter(|folder| folder.is_dir())
                .or_else(|| std::env::current_dir().ok())
                .unwrap_or_else(|| PathBuf::from("."));
            self.go(folder);
        }
        ui.horizontal(|ui| {
            let parent = self.folder.parent().map(Path::to_owned);
            if ui.add_enabled(parent.is_some(), egui::Button::new("Up")).on_hover_text("The folder above").clicked() {
                self.go(parent.unwrap_or_default());
            }
            let width = (ui.available_width() - 90.0).clamp(120.0, 600.0);
            let field = ui.add(egui::TextEdit::singleline(&mut self.text).desired_width(width));
            if field.changed() && Path::new(&self.text).is_dir() {
                self.folder = PathBuf::from(&self.text);
                self.read = None;
            }
            if ui.button("Read again").clicked() {
                self.read = None;
            }
        });
        if self.read.is_none() {
            let entries = read_folder(&self.folder);
            self.read = Some(entries.as_ref().map(|_| self.folder.clone()).map_err(Clone::clone));
            self.entries = entries.unwrap_or_default();
        }
        if let Some(Err(why)) = &self.read {
            widgets::error(ui, why);
        }
        widgets::rule(ui);
        ui.columns(2, |columns| {
            self.files(&mut columns[0], cx);
            self.details(&mut columns[1], cx);
        });
    }

    fn save(&self) -> serde_json::Value {
        serde_json::json!({ "folder": self.folder, "chosen": self.chosen })
    }

    fn load(&mut self, saved: &serde_json::Value) {
        if let Some(folder) = saved["folder"].as_str().map(PathBuf::from).filter(|folder| folder.is_dir()) {
            self.go(folder);
        }
        if let Some(file) = saved["chosen"].as_str().map(PathBuf::from).filter(|file| file.is_file()) {
            self.choose(file);
        }
    }
}

#[cfg(test)]
mod test {
    use super::*;

    #[test]
    fn a_folder_shows_what_can_be_played() {
        let folder = std::env::temp_dir().join(format!("bemu-media-{}", std::process::id()));
        std::fs::create_dir_all(folder.join("games")).unwrap();
        for name in ["b.DSK", "a.cdt", "notes.txt", ".hidden.dsk"] {
            std::fs::write(folder.join(name), b"x").unwrap();
        }
        let names: Vec<String> = read_folder(&folder).unwrap().into_iter().map(|entry| entry.name).collect();
        std::fs::remove_dir_all(&folder).unwrap();
        assert_eq!(names, ["games", "a.cdt", "b.DSK"]);
        assert!(read_folder(&folder).is_err());
    }
}
