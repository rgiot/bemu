//! The disc the disc editor opened itself (see [`super::disc`]): in no drive, read from an image
//! and written back to it when asked. The CPC does not see it until it is put in a drive.

use std::path::Path;
use std::time::SystemTime;

use bemu_chips::fdc::FdcDrive;
use bemu_commands::commands::disc_editor;
use bemu_commands::commands::{Arg, CommandBus, CommandError, CommandTarget};
use bemu_media::disc_image::{split_disc_spec, DiscImage};
use serde_json::{json, Value};

use super::widgets::{command_button, drive_letter, warning};

/// Whether there are files to read and write (a page downloads them).
const HERE: bool = cfg!(not(target_arch = "wasm32"));

/// A disc the window has not taken yet: the changes of the one it has are not saved.
struct Waiting {
    image: DiscImage,
    file: Option<String>,
}

pub(super) struct Desk {
    pub image: DiscImage,
    /// The file it is of (`archive.zip#entry` too); none for a new one, nor on a page.
    file: Option<String>,
    name: String,
    /// The discs of the archive it is in, when there are several.
    entries: Vec<String>,
    pub changed: bool,
    /// Its number and those of its changes: what was read of it is read again when they move.
    pub version: (u64, u64),
    modified: Option<SystemTime>,
    /// What the last change did, or why it did not.
    said: Option<Result<String, String>>,
    waiting: Option<Box<Waiting>>,
}

/// When the file of `spec` was written.
fn modified(spec: &str) -> Option<SystemTime> {
    std::fs::metadata(split_disc_spec(spec).0).ok()?.modified().ok()
}

fn message(error: CommandError) -> String {
    error.to_string()
}

/// `archive.zip#side b.dsk`, `/discs/game.dsk`: their file's name, and the entry.
fn name_of(file: &str) -> String {
    file.rsplit(['/', '\\']).next().unwrap_or(file).to_owned()
}

impl Desk {
    /// `image`, read from `file` (on a page, only its name: the file is not there).
    pub fn new(image: DiscImage, file: Option<String>) -> Self {
        let name = file.as_deref().map_or("New disc".into(), name_of);
        let file = file.filter(|_| HERE);
        let entries = file
            .as_deref()
            .map(|file| bemu_media::disc_image::archive_disc_entries_of_file(split_disc_spec(file).0))
            .filter(|entries| entries.len() > 1)
            .unwrap_or_default();
        Self {
            image,
            name,
            entries,
            changed: false,
            version: (0, 0),
            modified: file.as_deref().and_then(modified),
            said: None,
            waiting: None,
            file,
        }
    }

    /// Another disc in place of the one of `desk`: at once, or once the changes of that one are
    /// saved or given up.
    pub fn open(desk: &mut Option<Self>, image: DiscImage, file: Option<String>) {
        match desk {
            Some(desk) if desk.changed => desk.waiting = Some(Box::new(Waiting { image, file })),
            _ => {
                let number = desk.as_ref().map_or(0, |desk| desk.version.0) + 1;
                *desk = Some(Self { version: (number, 0), ..Self::new(image, file) });
            }
        }
    }

    pub fn name(&self) -> &str {
        &self.name
    }

    /// Why the last change, or writing its file, was not done.
    pub fn trouble(&self) -> Option<&str> {
        self.said.as_ref()?.as_ref().err().map(String::as_str)
    }

    pub fn has_file(&self) -> bool {
        self.file.is_some()
    }

    fn change(&mut self, change: impl FnOnce(&mut DiscImage) -> Result<String, CommandError>) {
        let before = self.image.clone();
        let done = change(&mut self.image);
        if done.is_ok() {
            self.changed = true;
            self.version.1 += 1;
        } else {
            // (it may have stopped halfway)
            self.image = before;
        }
        self.said = match done {
            Ok(what) if what.is_empty() => None,
            other => Some(other.map_err(message)),
        };
    }

    /// Do `change` (as the `disc-edit` command takes it), asked while this disc is shown.
    pub fn edit(&mut self, bus: &mut CommandBus, change: &Value) {
        match change["op"].as_str() {
            Some("copy") => {
                let list: Vec<String> = serde_json::from_value(change["files"].clone()).unwrap_or_default();
                match disc_editor::read_files(&self.image, &list, true) {
                    Ok(contents) => bus.push_with(
                        id!("disc-edit"),
                        Some(Arg::Text(json!({ "op": "put", "drive": change["to"], "contents": contents }).to_string())),
                    ),
                    Err(error) => self.said = Some(Err(error)),
                }
            }
            Some("export") => match disc_editor::exported(&self.image, change) {
                Ok(contents) => match change["folder"].as_str() {
                    Some(folder) => {
                        self.said = Some(disc_editor::write_files(folder, &contents).map_err(message));
                    }
                    None => {
                        for (name, data) in contents {
                            bus.push_with(id!("file-write"), Some(Arg::Bytes { name, data }));
                        }
                    }
                },
                Err(error) => self.said = Some(Err(message(error))),
            },
            _ => self.change(|disc| disc_editor::change(disc, change)),
        }
    }

    /// Put files of `source`, the disc of a drive, on it.
    pub fn copy_from(&mut self, source: &DiscImage, change: &Value) {
        let list: Vec<String> = serde_json::from_value(change["files"].clone()).unwrap_or_default();
        match disc_editor::read_files(source, &list, true) {
            Ok(contents) => self.change(|disc| {
                disc_editor::put_files(disc, &contents).map_err(CommandError::Failed)?;
                Ok(format!("{} copied", list.join(", ")))
            }),
            Err(error) => self.said = Some(Err(error)),
        }
    }

    /// Put a file of the host on it.
    pub fn import(&mut self, arg: &Arg) {
        self.change(|disc| disc_editor::import_into(disc, arg).map(|name| format!("{name} written")));
    }

    /// Its file written. `false`: it has none, it could not be, or another program (a drive that
    /// has the disc too) wrote it since.
    #[cfg(not(target_arch = "wasm32"))]
    pub fn save(&mut self) -> bool {
        let Some(file) = self.file.clone() else { return false };
        if self.modified.is_some() && modified(&file).is_some_and(|now| Some(now) != self.modified) {
            // (asked again, it is written)
            self.modified = None;
            self.said = Some(Err("Another program, or a drive, wrote the file since: Save again writes over it".into()));
            return false;
        }
        let written = bemu_media::disc_image::save_disc_file(&file, &self.image);
        self.written(&file, written).is_ok()
    }

    #[cfg(target_arch = "wasm32")]
    pub fn save(&mut self) -> bool {
        false
    }

    /// Written to another file, which is its own from now on.
    #[cfg(not(target_arch = "wasm32"))]
    pub fn save_as(&mut self, file: &Path) -> Result<(), String> {
        let file = file.display().to_string();
        let written = bemu_media::disc_image::save_disc_file_as(&file, &self.image)
            .and_then(|()| bemu_media::disc_image::load_disc_file(&file));
        // (a DSK written as an HFE is an HFE: read again)
        let written = written.map(|image| {
            self.image = image;
            self.version.1 += 1;
            self.name = name_of(&file);
            self.entries.clear();
            self.file = Some(file.clone());
        });
        self.written(&file, written)
    }

    #[cfg(not(target_arch = "wasm32"))]
    fn written(&mut self, file: &str, written: Result<(), String>) -> Result<(), String> {
        if written.is_ok() {
            self.changed = false;
            self.modified = modified(file);
        }
        self.said = Some(written.clone().map(|()| format!("{file} written")));
        written
    }

    /// Its bytes, for a page that downloads them.
    pub fn download(&mut self, file: &Path) -> Option<Vec<u8>> {
        let hfe = match file.extension().and_then(|extension| extension.to_str()) {
            Some(extension) if extension.eq_ignore_ascii_case("hfe") => true,
            Some(extension) if extension.eq_ignore_ascii_case("dsk") => false,
            _ => self.image.is_hfe(),
        };
        match self.image.encoded(hfe) {
            Ok(bytes) => {
                self.changed = false;
                Some(bytes)
            }
            Err(error) => {
                self.said = Some(Err(error));
                None
            }
        }
    }

    /// Put it in drive `index`: nothing starts.
    fn insert(&mut self, bus: &mut CommandBus, index: usize) {
        let arg = match &self.file {
            Some(file) => Arg::Text(file.clone()),
            // (a page)
            None => match self.image.encoded(self.image.is_hfe()) {
                Ok(data) => Arg::Bytes { name: self.name.clone(), data },
                Err(error) => return self.said = Some(Err(error)),
            },
        };
        let id = [id!("drive-a-insert-no-autorun"), id!("drive-b-select-disc")][index];
        bus.push_with(id, Some(arg));
    }

    /// Its buttons, its name, and what is asked of its changes.
    pub fn bar(desk: &mut Option<Self>, ui: &mut egui::Ui, target: &dyn CommandTarget, bus: &mut CommandBus) {
        ui.horizontal_wrapped(|ui| {
            command_button(ui, target, bus, name!("disc-editor-open"), "Open…");
            if ui.button("New").on_hover_text("A formatted disc with no file (DATA, 178K)").clicked() {
                Self::open(desk, DiscImage::formatted_data(), None);
            }
            let Some(desk) = desk else { return };
            if HERE {
                let save = ui.add_enabled(desk.changed && desk.has_file(), egui::Button::new("Save"));
                if save.on_hover_text("Write the changes in the file").clicked() {
                    desk.save();
                }
            }
            command_button(ui, target, bus, name!("disc-editor-save"), "Save as…");
            ui.separator();
            // a drive reads the file: what is not in it would not be there
            let ready = !HERE || (desk.has_file() && !desk.changed);
            for (index, drive) in [FdcDrive::A, FdcDrive::B].into_iter().enumerate() {
                let hover = match target.motherboard().fdc().has_disk(drive) {
                    true => "Put this disc in the drive, in place of the one there. Nothing starts",
                    false => "Put this disc in the drive. Nothing starts",
                };
                let button = egui::Button::new(format!("Insert in {}", drive_letter(index)));
                if ui.add_enabled(ready, button).on_hover_text(hover).on_disabled_hover_text("Save the disc first").clicked() {
                    desk.insert(bus, index);
                }
            }
        });
        let Some(this) = desk else { return };
        ui.horizontal_wrapped(|ui| {
            let label = ui.weak(format!("{}{}", this.name, if this.changed { " (changed)" } else { "" }));
            if let Some(file) = &this.file {
                label.on_hover_text(file);
            }
            let archive = this.file.as_deref().map(|file| split_disc_spec(file).0.to_owned());
            if let Some(archive) = archive.filter(|_| !this.entries.is_empty()) {
                egui::ComboBox::from_id_salt("disc-desk-entry").selected_text("Disc of the archive").show_ui(ui, |ui| {
                    for entry in &this.entries {
                        if ui.button(entry).clicked() {
                            bus.push_with(id!("disc-editor-open"), Some(Arg::Text(format!("{archive}#{entry}"))));
                            ui.close();
                        }
                    }
                });
            }
        });
        match &this.said {
            Some(Ok(what)) => drop(ui.weak(what)),
            Some(Err(why)) => drop(warning(ui, why)),
            None => {}
        }
        if let Some(waiting) = &this.waiting {
            let next = waiting.file.as_deref().map_or("a new disc".into(), name_of);
            let mut open = false;
            let mut cancelled = false;
            ui.horizontal_wrapped(|ui| {
                warning(ui, format!("Open {next}? The changes made here are not saved"));
                if this.has_file() && ui.button("Save and open").clicked() {
                    open = this.save();
                }
                open |= ui.button("Open without saving").clicked();
                cancelled = ui.button("Cancel").clicked();
            });
            if open {
                this.changed = false;
                if let Some(waiting) = this.waiting.take() {
                    Self::open(desk, waiting.image, waiting.file);
                }
            } else if cancelled {
                this.waiting = None;
            }
        }
    }
}
