//! The sources of a window, a tab each: as many files as a project has. One tab goes in a window
//! of its own when it is to be seen beside another.

use std::path::Path;

use bemu_commands::commands::{CommandBus, CommandTarget};

use super::source_editor::SourceEditor;
use super::widgets;
use super::window::{Cx, ViewWindow, VirtualInput};

/// The tabs that keep their language server when another is shown: a program each.
const SERVERS: usize = 4;

/// What a tab has: a source and what is done with it.
pub(super) trait Document: ViewWindow + Default {
    /// What goes on while another tab is shown.
    fn hidden(&mut self, _target: &dyn CommandTarget, _bus: &mut CommandBus) {}
}

struct Tab<T> {
    window: T,
    /// Its egui ids are its own.
    id: u64,
    /// When it was shown last, in changes of tab.
    shown: u64,
}

pub(super) struct Tabs<T> {
    tabs: Vec<Tab<T>>,
    current: usize,
    ids: u64,
    changes: u64,
    /// The tab shown has changes not saved, and is asked to close.
    closing: bool,
    /// The tab shown is asked to go in a window of its own.
    leaving: bool,
}

impl<T: Document> Default for Tabs<T> {
    fn default() -> Self {
        Self::of(T::default())
    }
}

impl<T: Document> Tabs<T> {
    fn of(window: T) -> Self {
        let tab = Tab { window, id: 0, shown: 0 };
        Self { tabs: vec![tab], current: 0, ids: 1, changes: 0, closing: false, leaving: false }
    }

    pub fn shown(&mut self) -> &mut T {
        &mut self.tabs[self.current].window
    }

    fn show(&mut self, at: usize) {
        if at != self.current {
            self.closing = false;
        }
        self.current = at;
        self.changes += 1;
        self.tabs[at].shown = self.changes;
        let mut latest: Vec<u64> = self.tabs.iter().map(|tab| tab.shown).collect();
        latest.sort_unstable_by(|a, b| b.cmp(a));
        if let Some(oldest) = latest.get(SERVERS) {
            for tab in self.tabs.iter_mut().filter(|tab| tab.shown <= *oldest) {
                tab.window.source().into_iter().for_each(SourceEditor::closed);
            }
        }
    }

    /// Another tab, with the example of its language, shown.
    fn add(&mut self) {
        let mut window = T::default();
        let server = self.shown().source().and_then(|source| source.server_program().map(Path::to_owned));
        if let (Some(server), Some(source)) = (server, window.source()) {
            source.set_server(&server);
        }
        self.tabs.push(Tab { window, id: self.ids, shown: 0 });
        self.ids += 1;
        self.show(self.tabs.len() - 1);
    }

    fn remove(&mut self) -> T {
        let tab = self.tabs.remove(self.current);
        if self.tabs.is_empty() {
            self.tabs.push(Tab { window: T::default(), id: self.ids, shown: 0 });
            self.ids += 1;
        }
        self.closing = false;
        // the one seen before it
        let last = (0..self.tabs.len()).max_by_key(|at| self.tabs[*at].shown).unwrap_or(0);
        self.show(last);
        tab.window
    }

    fn find(&mut self, is: impl Fn(&SourceEditor) -> bool) -> Option<usize> {
        self.tabs.iter_mut().position(|tab| tab.window.source().is_some_and(|source| is(source)))
    }

    fn bar(&mut self, ui: &mut egui::Ui) {
        if self.tabs.len() > 1 {
            let (mut show, mut close) = (None, false);
            ui.horizontal_wrapped(|ui| {
                for (at, tab) in self.tabs.iter_mut().enumerate() {
                    let Some(source) = tab.window.source() else { continue };
                    let name = source.name().unwrap_or_else(|| "No file".into());
                    let shown = at == self.current;
                    let label = ui.selectable_label(shown, name);
                    if let Some(file) = &source.file {
                        label.clone().on_hover_text(file.display().to_string());
                    }
                    if label.clicked() {
                        show = Some(at);
                    }
                    if shown {
                        close = ui.small_button("×").on_hover_text("Close this tab").clicked();
                    }
                }
                ui.separator();
                self.leaving = ui.small_button("Own window").on_hover_text("Put this tab in a window of its own").clicked();
            });
            if close {
                self.closing = true;
            } else if let Some(at) = show {
                self.show(at);
            }
        }
        if self.closing {
            let source = self.shown().source().expect("a source");
            let mut close = !source.changed;
            let mut keep = false;
            if !close {
                let name = source.name().unwrap_or_else(|| "this source".into());
                let name = name.trim_end_matches('*');
                ui.horizontal_wrapped(|ui| {
                    widgets::warning(ui, format!("Close {name}? The changes made here are not saved"));
                    if source.file.is_some() && ui.button("Save and close").clicked() {
                        close = source.save_now();
                    }
                    close |= ui.button("Close without saving").clicked();
                    keep = ui.button("Cancel").clicked();
                });
            }
            if close {
                self.remove();
            } else if keep {
                self.closing = false;
            }
        }
    }
}

impl<T: Document> ViewWindow for Tabs<T> {
    fn ui(&mut self, ui: &mut egui::Ui, cx: &mut Cx) {
        for (at, tab) in self.tabs.iter_mut().enumerate() {
            if at != self.current {
                tab.window.hidden(cx.target, cx.bus);
            }
        }
        self.bar(ui);
        let current = self.current;
        let tab = &mut self.tabs[current];
        ui.push_id(tab.id, |ui| tab.window.ui(ui, cx));
        let Some(source) = tab.window.source() else { return };
        let another = std::mem::take(&mut source.another);
        if source.saving {
            // the file being asked is for this tab
            for (_, tab) in self.tabs.iter_mut().enumerate().filter(|(at, _)| *at != current) {
                tab.window.source().into_iter().for_each(|source| source.saving = false);
            }
        }
        if another {
            self.add();
            ui.ctx().request_repaint();
        }
    }

    fn source(&mut self) -> Option<&mut SourceEditor> {
        self.shown().source()
    }

    fn sources(&mut self) -> Vec<&mut SourceEditor> {
        self.tabs.iter_mut().filter_map(|tab| tab.window.source()).collect()
    }

    /// In the tab that has `file`, else one with no source of its own, else a new one.
    fn open_file(&mut self, file: &Path, text: String, line: Option<usize>) {
        let known = self.find(|source| source.is_of(file));
        match known.or_else(|| self.find(SourceEditor::is_blank)) {
            Some(at) => self.show(at),
            None => self.add(),
        }
        self.shown().open_file(file, text, line);
    }

    fn seek(&mut self, is: &dyn Fn(&SourceEditor) -> bool, symbol: &str, line: Option<usize>) {
        // (the one shown, if it is one)
        let at = if self.source().is_some_and(|source| is(source)) {
            Some(self.current)
        } else {
            self.find(is)
        };
        if let Some(at) = at {
            self.show(at);
            self.shown().seek(is, symbol, line);
        }
    }

    fn file(&mut self, id: &str, file: &Path) -> Option<Vec<u8>> {
        let asked = self.find(|source| source.saving).unwrap_or(self.current);
        self.sources().into_iter().for_each(|source| source.saving = false);
        self.tabs[asked].window.file(id, file)
    }

    fn leaving(&mut self) -> Option<Box<dyn ViewWindow>> {
        std::mem::take(&mut self.leaving).then(|| Box::new(Self::of(self.remove())) as Box<dyn ViewWindow>)
    }

    fn closed(&mut self, input: &mut VirtualInput) {
        self.tabs.iter_mut().for_each(|tab| tab.window.closed(input));
    }

    fn save(&self) -> serde_json::Value {
        let tabs: Vec<_> = self.tabs.iter().map(|tab| tab.window.save()).collect();
        serde_json::json!({ "tabs": tabs, "shown": self.current })
    }

    fn load(&mut self, saved: &serde_json::Value) {
        // (one source, before the tabs)
        let alone = [saved.clone()];
        let tabs = saved["tabs"].as_array().map_or(&alone[..], Vec::as_slice);
        *self = Self::default();
        for (at, saved) in tabs.iter().enumerate() {
            if at > 0 {
                self.add();
            }
            self.shown().load(saved);
        }
        let shown = saved["shown"].as_u64().unwrap_or(0) as usize;
        self.show(shown.min(self.tabs.len() - 1));
    }
}

#[cfg(test)]
mod test {
    use super::super::script::ScriptWindow;
    use super::*;

    fn names(tabs: &mut Tabs<ScriptWindow>) -> Vec<String> {
        tabs.sources().iter().map(|source| source.name().unwrap_or_default()).collect()
    }

    #[test]
    fn as_many_files_as_wanted() {
        let mut tabs = Tabs::<ScriptWindow>::default();
        for n in 0..40 {
            tabs.open_file(Path::new(&format!("{n}.csl")), format!("wait {n}"), None);
        }
        assert_eq!((names(&mut tabs).len(), tabs.current), (40, 39));
        // one opened again has its tab, and the question when it has changes
        tabs.open_file(Path::new("3.csl"), "wait 3".into(), None);
        assert_eq!((tabs.sources().len(), tabs.current), (40, 3));
        tabs.source().unwrap().changed = true;
        tabs.source().unwrap().text = "mine".into();
        tabs.open_file(Path::new("3.csl"), "wait 3".into(), None);
        assert_eq!(tabs.source().unwrap().text, "mine");
        // closed, the one seen before is shown
        tabs.remove();
        assert_eq!((tabs.sources().len(), tabs.source().unwrap().name()), (39, Some("39.csl".into())));
    }

    /// The file asked by "Save as…" is for the tab it was asked in, whatever is shown by then.
    #[test]
    fn a_tab_is_saved_not_another() {
        let mut tabs = Tabs::<ScriptWindow>::default();
        tabs.open_file(Path::new("a.csl"), "wait 1".into(), None);
        tabs.source().unwrap().saving = true;
        tabs.open_file(Path::new("b.csl"), "wait 2".into(), None);
        assert_eq!(tabs.file(name!("csl-save"), Path::new("c.csl")).unwrap(), b"wait 1");
        // (changed until it is written)
        assert_eq!(names(&mut tabs), ["c.csl*", "b.csl"]);
        assert_eq!(tabs.file(name!("csl-save"), Path::new("d.csl")).unwrap(), b"wait 2");
    }

    #[test]
    fn the_tabs_come_back() {
        let mut tabs = Tabs::<ScriptWindow>::default();
        for n in ["one", "two", "three"] {
            tabs.add();
            let source = tabs.source().unwrap();
            source.text = n.into();
            source.changed = true;
        }
        tabs.show(2);
        let saved = tabs.save();
        let mut again = Tabs::<ScriptWindow>::default();
        again.load(&saved);
        assert_eq!((again.sources().len(), again.source().unwrap().text.as_str()), (4, "two"));
        // as they were saved before there were tabs
        again.load(&saved["tabs"][3]);
        assert_eq!((again.sources().len(), again.source().unwrap().text.as_str()), (1, "three"));
        // one goes in a window of its own
        tabs.leaving = true;
        let mut own = tabs.leaving().unwrap();
        assert_eq!((own.source().unwrap().text.as_str(), tabs.sources().len()), ("two", 3));
        assert!(tabs.leaving().is_none());
    }
}
