//! A browser of the memory card of a cartridge (a C4CPC, a PicoGX) or of a Gotek's USB key: its
//! folders to enter, its cartridges to start, its discs to show.

use bemu_media::card_folder::{components, has_extension, Entry};
use std::path::Path;
use std::sync::Arc;

pub struct Browser<'a> {
    /// The host's folder (or image) that is the card.
    pub card: &'a Path,
    /// What one of its folders holds.
    pub list: &'a dyn Fn(&[String]) -> Vec<Entry>,
    /// The folder shown first, from the card's root, and again when it is another one.
    pub home: String,
    /// The cartridge in the machine.
    pub started: Option<&'a Path>,
    /// The extensions of the files it can start.
    pub cartridges: &'a [&'a str],
    /// What a click on one does.
    pub does: &'a str,
}

impl Browser<'_> {
    /// The path, from the card's root, of the cartridge clicked.
    pub fn show(&self, ui: &mut egui::Ui) -> Option<String> {
        let shown = egui::Id::unique(("card shown", self.card));
        let mut folder = match ui.data(|data| data.get_temp::<(String, String)>(shown)) {
            Some((home, folder)) if home == self.home => folder,
            _ => self.home.clone(),
        };
        ui.horizontal(|ui| {
            let up = ui.add_enabled(folder != "/", egui::Button::new("Up"));
            if up.on_hover_text("The folder above").clicked() {
                let above = folder.rfind('/').unwrap_or(0);
                folder.truncate(above.max(1));
            }
            ui.monospace(&folder);
        });
        let entries = entries(ui, self.card, self.list, &folder);
        let (mut enter, mut start) = (None, None);
        egui::ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| {
            if entries.is_empty() {
                ui.weak("Empty folder");
            }
            let base = if folder == "/" { "" } else { folder.as_str() };
            for entry in entries.iter() {
                let path = format!("{base}/{}", entry.name);
                if entry.folder {
                    let line = egui::RichText::new(format!("{}/", entry.name)).strong();
                    if ui.selectable_label(false, line).clicked() {
                        enter = Some(path);
                    }
                } else if has_extension(&entry.name, self.cartridges) {
                    let started = self.started.is_some_and(|file| {
                        file.strip_prefix(self.card).is_ok_and(|file| file == Path::new(&path[1..]))
                    });
                    let line = ui
                        .selectable_label(started, &entry.name)
                        .on_hover_text(self.does);
                    if line.clicked() {
                        start = Some(path);
                    }
                } else {
                    ui.weak(&entry.name);
                }
            }
        });
        if let Some(entered) = enter {
            folder = entered;
        }
        ui.data_mut(|data| data.insert_temp(shown, (self.home.clone(), folder)));
        start
    }
}

/// What a folder of the card holds, read again from the host every two seconds only.
fn entries(ui: &egui::Ui, card: &Path, list: &dyn Fn(&[String]) -> Vec<Entry>, folder: &str) -> Arc<Vec<Entry>> {
    type Read = (f64, Arc<Vec<Entry>>);
    let id = egui::Id::unique(("card read", card, folder));
    let now = ui.input(|input| input.time);
    if let Some((at, entries)) = ui.data(|data| data.get_temp::<Read>(id)) {
        if now - at < 2.0 {
            return entries;
        }
    }
    let entries = Arc::new(list(&components(folder)));
    ui.data_mut(|data| data.insert_temp(id, (now, entries.clone())));
    entries
}
