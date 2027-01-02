//! The bndbuild window: a bndbuild project ([`bemu_commands::builder`]) edited, its targets built, what
//! one makes opened in the machine. A click on a line that names a place of a source goes to it: in
//! the Assembler window, or here for the project's own file. The margin has what cpclib-lsp knows to run:
//! a rule, or one of its commands.

use std::path::{Path, PathBuf};
use std::time::SystemTime;

use bemu_commands::builder::{place, Bndbuild, Job, List, Said, Target, Wanted};
use bemu_commands::commands::{Arg, CommandBus, CommandTarget};
use bemu_commands::cpclib_tools::Tool;
use bemu_commands::language_server::{Language, Rule};

use super::source_editor::{self, SourceEditor};
use super::tabs::Document;
use super::widgets;
use super::window::{Cx, ViewWindow, VirtualInput};

const EXAMPLE: &str = "- tgt: main.o
  dep: main.asm
  help: The program, an AMSDOS binary
  cmd: basm main.asm --header -o $@
";

/// The part of the window the source takes; what bndbuild says has the rest.
const SOURCE: f32 = 0.55;

/// A build asked, or running.
struct Building {
    job: Job,
    wanted: Wanted,
    /// Open what it makes once it is made.
    open: bool,
}

pub(super) struct BuildWindow {
    pub(super) source: SourceEditor,
    targets: Vec<Target>,
    list: Option<List>,
    /// The project whose targets were asked last.
    listed: Option<(PathBuf, Option<SystemTime>)>,
    /// The target chosen (empty: the project's default one).
    target: String,
    building: Option<Building>,
    said: Vec<Said>,
    /// Something was said since it was last shown.
    new: bool,
    /// No bndbuild is on the `PATH`: one is downloaded.
    ours: bool,
    result: Option<Result<String, String>>,
    /// The project as it is built, its rules as cpclib-lsp knows them (their names made by the
    /// template, their lines those of the project), and what is made of it.
    built: String,
    rules: Vec<Rule>,
    progress: Progress,
}

impl Default for BuildWindow {
    fn default() -> Self {
        Self {
            source: SourceEditor::new(Language::Bndbuild, EXAMPLE),
            targets: Vec::new(),
            list: None,
            listed: None,
            target: String::new(),
            building: None,
            said: Vec::new(),
            new: false,
            ours: !Bndbuild::on_path(),
            result: None,
            built: String::new(),
            rules: Vec::new(),
            progress: Progress::default(),
        }
    }
}

/// The rules a build is at, from what bndbuild says.
#[derive(Default)]
struct Progress {
    running: Vec<String>,
    failed: Vec<String>,
    /// The commands started, not ended.
    commands: usize,
    /// The rules running have ended: the next one is alone.
    ended: bool,
}

impl Progress {
    fn line(&mut self, line: &str) {
        if let Some(rule) = line.strip_prefix('[').and_then(|line| Some(line.split_once("] Handle ")?.1)) {
            if std::mem::take(&mut self.ended) {
                self.running.clear();
            }
            self.running.push(rule.trim().to_owned());
        } else if let Some(rule) = line.strip_prefix("[FAIL] ") {
            self.failed.push(rule.trim().to_owned());
        } else if line.starts_with("\t$ ") {
            self.commands += 1;
        } else if line.starts_with("\tElapsed time: ") {
            self.commands = self.commands.saturating_sub(1);
            self.ended = self.commands == 0;
        } else if line.starts_with("> Done") {
            self.running.clear();
        }
    }
}

/// The lines of `rule` in the project `text`, with those of its last key's list, which cpclib-lsp
/// leaves out.
fn whole(text: &str, rule: &Rule) -> std::ops::RangeInclusive<usize> {
    let indent = |line: &str| line.len() - line.trim_start().len();
    let lines: Vec<&str> = text.lines().collect();
    let under = lines.get(rule.first - 1).map_or(0, |line| indent(line));
    let more = lines.iter().skip(rule.last).take_while(|line| !line.trim().is_empty() && indent(line) > under);
    rule.first..=rule.last + more.count()
}

/// The lines, from 1, of the rule of the project `text` that makes `target`, read without the
/// language server (none: its name is made by the template).
fn rule_lines(text: &str, target: &str) -> Option<std::ops::RangeInclusive<usize>> {
    let lines: Vec<&str> = text.lines().collect();
    let starts: Vec<usize> = (0..lines.len()).filter(|at| lines[*at].starts_with('-')).collect();
    starts.iter().enumerate().find_map(|(number, &start)| {
        let mut end = starts.get(number + 1).copied().unwrap_or(lines.len());
        // what is under it may be the next one's comment
        while end > start + 1 && (lines[end - 1].trim().is_empty() || lines[end - 1].starts_with('#')) {
            end -= 1;
        }
        let mut in_targets = false;
        let found = lines[start..end].iter().any(|line| {
            let line = line.strip_prefix('-').unwrap_or(line).trim();
            let values = match line.split_once(':').filter(|(key, _)| !key.contains([' ', '/', '"'])) {
                Some((key, values)) => {
                    in_targets = matches!(key, "tgt" | "target" | "targets" | "build");
                    values
                }
                None => line,
            };
            let separator = |c: char| c.is_whitespace() || matches!(c, '"' | '\'' | ',' | '[' | ']');
            in_targets && values.split(separator).any(|name| name == target)
        });
        found.then_some(start + 1..=end)
    })
}

impl BuildWindow {
    /// Build `wanted` (the default one: that chosen in the window).
    pub(super) fn build(&mut self, ctx: &egui::Context, wanted: Wanted, open: bool) {
        if self.building.is_some() {
            return;
        }
        self.said.clear();
        self.result = None;
        let wanted = match wanted {
            Wanted::Default => Wanted::of(&self.target, None),
            wanted => wanted,
        };
        if let Wanted::Target(target) = &wanted {
            target.clone_into(&mut self.target);
        }
        let Some(file) = self.source.file.clone() else {
            self.result = Some(Err("Save the project first: it is built in its folder".into()));
            return;
        };
        if !self.source.save_now() {
            return;
        }
        let ctx = ctx.clone();
        let started = Bndbuild::find(self.source.server_program()).and_then(|bndbuild| {
            Job::start(&bndbuild, &file, &wanted, move || ctx.request_repaint())
        });
        self.progress = Progress::default();
        self.built.clone_from(&self.source.text);
        self.rules.clear();
        match started {
            Ok(job) => self.building = Some(Building { job, wanted, open }),
            Err(e) => self.result = Some(Err(e)),
        }
    }

    /// Ask the project's targets again when it changed.
    fn list(&mut self, ctx: &egui::Context) {
        if let Some(listed) = self.list.as_ref().and_then(List::poll) {
            self.list = None;
            match listed {
                Ok(targets) => self.targets = targets,
                Err(e) => {
                    self.targets.clear();
                    self.said = e.lines().map(Said::error).collect();
                    self.new = true;
                    self.result = Some(Err("The project's targets are not known".into()));
                }
            }
        }
        let version = self.source.version();
        if version == self.listed || self.list.is_some() || self.building.is_some() {
            return;
        }
        self.listed = version;
        if let Some(file) = &self.source.file {
            let ctx = ctx.clone();
            self.list = Bndbuild::find(self.source.server_program())
                .and_then(|bndbuild| List::start(&bndbuild, file, move || ctx.request_repaint()))
                .ok();
        }
    }

    /// Take what the build said, and what it made once it is over.
    fn follow(&mut self, bus: &mut CommandBus) {
        let Some(building) = &mut self.building else { return };
        let end = building.job.poll();
        for start in building.job.starts() {
            if let Ok(start) = serde_json::to_string(&start) {
                bus.push_with(id!("build-start"), Some(Arg::Text(start)));
            }
        }
        for line in &building.job.lines {
            self.progress.line(line.text());
        }
        self.new |= !building.job.lines.is_empty();
        self.said.append(&mut building.job.lines);
        let Some(end) = end else { return };
        self.progress.running.clear();
        let Building { wanted, open, .. } = self.building.take().expect("building");
        let name = wanted.told();
        self.result = Some(match end {
            Ok(()) if matches!(wanted, Wanted::Command(..)) => Ok(format!("{name} is done")),
            Err(why) if matches!(wanted, Wanted::Command(..)) => {
                Err(format!("{name} failed ({why})"))
            }
            Ok(()) => Ok(format!("{name} is built")),
            Err(why) => Err(format!("{name} is not built ({why})")),
        });
        if open && matches!(self.result, Some(Ok(_))) {
            let target = match &wanted {
                Wanted::Target(target) => Some(target),
                _ => None,
            };
            let made = self
                .folder()
                .zip(target)
                .map(|(folder, target)| folder.join(target));
            match made.filter(|made| made.is_file()) {
                // played, not edited
                Some(made) if made.extension().is_some_and(|e| e.eq_ignore_ascii_case("csl")) => {
                    bus.push_with(id!("csl-load"), Some(Arg::Path(made)));
                }
                Some(made) => bus.push_with(id!("file-open"), Some(Arg::Text(made.display().to_string()))),
                None => self.result = Some(Err(format!("{name} is built, but is not a file to open: choose one that is"))),
            }
        }
    }

    fn folder(&self) -> Option<&Path> {
        self.source.file.as_deref()?.parent()
    }

    fn bar(&mut self, ui: &mut egui::Ui, target: &dyn CommandTarget, bus: &mut CommandBus) {
        ui.horizontal_wrapped(|ui| {
            self.source.new_button(ui);
            widgets::command_button(ui, target, bus, name!("build-project-open"), "Open…");
            if ui
                .add_enabled(self.source.file.is_some() && self.source.changed, egui::Button::new("Save"))
                .on_hover_text("Write the project to its file")
                .clicked()
            {
                self.source.write();
            }
            self.source.saving |= widgets::command_button(ui, target, bus, name!("build-project-save"), "Save as…").clicked();
            ui.separator();
            ui.label("Target");
            let shown = if self.target.is_empty() { "Default" } else { &self.target };
            egui::ComboBox::from_id_salt("build-target").selected_text(shown).show_ui(ui, |ui| {
                ui.selectable_value(&mut self.target, String::new(), "Default")
                    .on_hover_text("The project's own choice: its first target");
                for target in &self.targets {
                    let mut told = target.help.clone();
                    if !target.from.is_empty() {
                        told.push_str(&format!("{}From {}", if told.is_empty() { "" } else { "\n" }, target.from));
                    }
                    let choice = ui.selectable_value(&mut self.target, target.name.clone(), &target.name);
                    if !told.is_empty() {
                        choice.on_hover_text(told);
                    }
                }
            });
            let ready = self.building.is_none() && self.source.file.is_some();
            for (id, label, ready) in [
                (name!("build-target"), "Build", ready),
                (name!("build-target-open"), "Build and open", ready && !self.target.is_empty()),
            ] {
                let button = ui
                    .add_enabled(ready, egui::Button::new(label))
                    .on_hover_text(widgets::command_hover(ui.ctx(), id));
                let button = if self.source.file.is_none() {
                    button.on_disabled_hover_text("Save the project first: it is built in its folder")
                } else {
                    button.on_disabled_hover_text("Choose the target to open")
                };
                if button.clicked() {
                    bus.push_with(id, Some(Arg::Text(self.target.clone())));
                }
            }
            if let Some(building) = &self.building {
                if ui.button("Stop").on_hover_text("Stop the build, and what it started").clicked() {
                    building.job.stop();
                }
                ui.spinner();
            }
        });
    }

    fn output(&mut self, ui: &mut egui::Ui, target: &dyn CommandTarget, bus: &mut CommandBus) {
        // built meanwhile by cpclib-lsp, or by bemu
        let missing = Tool::Bndbuild.downloaded().is_none();
        source_editor::follow(ui, target, Tool::Bndbuild, self.ours, self.ours && missing);
        ui.horizontal_wrapped(|ui| {
            let clear = ui.add_enabled(!self.said.is_empty(), egui::Button::new("Clear"));
            if clear.on_hover_text("Empty what bndbuild said").clicked() {
                self.said.clear();
                self.result = None;
            }
            self.told(ui);
        });
        let lines = self.said.iter().map(|said| {
            let place = place(said.text()).map(|(file, line)| {
                let name = format!("{}, line {line}", file.display());
                ((file, line), name)
            });
            let line = source_editor::Line {
                text: said.text(),
                styles: &said.line.styles,
                error: said.error,
            };
            (line, place)
        });
        let Some((file, line)) = source_editor::said(ui, lines, std::mem::take(&mut self.new))
        else {
            return;
        };
        let file = self
            .folder()
            .map_or(file.clone(), |folder| folder.join(&file));
        self.go_to(&file, line, bus);
    }

    /// Show line `line` of `file` in the window of its kind.
    fn go_to(&mut self, file: &Path, line: usize, bus: &mut CommandBus) {
        if self.source.is_of(file) {
            self.source.go = Some(line);
            return;
        }
        let id = match std::fs::read(file) {
            Err(_) => {
                return self
                    .source
                    .warn(format!("{}: there is no such file (yet)", file.display()))
            }
            // (a program, a disc...)
            Ok(bytes) if bytes.contains(&0) => {
                return self
                    .source
                    .warn(format!("{}: not a source", file.display()))
            }
            Ok(_) => match file
                .extension()
                .and_then(|extension| extension.to_str())
                .unwrap_or_default()
            {
                "yml" | "yaml" | "bnd" | "build" => id!("build-project-open"),
                "csl" => id!("csl-open"),
                _ => id!("assembler-open"),
            },
        };
        bus.push_with(id, Some(Arg::Text(format!("{}:{line}", file.display()))));
    }

    /// How the last build ended.
    fn told(&self, ui: &mut egui::Ui) {
        match &self.result {
            Some(Ok(told)) => {
                ui.label(told);
            }
            Some(Err(why)) => {
                widgets::error(ui, why);
            }
            None => {
                let bndbuild = Bndbuild::find(self.source.server_program());
                ui.weak(bndbuild.map_or_else(|e| e, |bndbuild| format!("Built by {}", bndbuild.told())));
            }
        }
    }
}

impl Document for BuildWindow {
    fn hidden(&mut self, _target: &dyn CommandTarget, bus: &mut CommandBus) {
        self.follow(bus);
    }
}

impl ViewWindow for BuildWindow {
    fn ui(&mut self, ui: &mut egui::Ui, cx: &mut Cx) {
        let (target, bus, _) = cx.parts();
        if let Some((file, text, line)) = self.source.opened() {
            self.set_file(&file, text, line);
        }
        self.follow(bus);
        self.list(ui.ctx());
        self.bar(ui, target, bus);
        self.source.file_row(ui, target, bus);
        let height = (ui.available_height() * SOURCE).max(80.0);
        if self.rules.is_empty() && (self.building.is_some() || !self.progress.failed.is_empty()) {
            if let Some(rules) = self.source.rules(&self.built) {
                self.rules = rules.to_vec();
            }
        }
        let rule = |target: &String| {
            let known: Vec<_> =
                self.rules.iter().filter(|rule| rule.target == *target).map(|rule| whole(&self.built, rule)).collect();
            let read = if known.is_empty() { rule_lines(&self.built, target) } else { None };
            let lines = known.into_iter().chain(read).flatten();
            lines.filter_map(|line| source_editor::moved(&self.built, &self.source.text, line)).collect::<Vec<_>>()
        };
        self.source.at = self.progress.running.iter().flat_map(rule).collect();
        self.source.follow = !self.source.focused;
        self.source.runnable = self.building.is_none() && self.source.file.is_some();
        let failed: Vec<usize> = self.progress.failed.iter().flat_map(rule).collect();
        let file = self.source.file.as_deref().and_then(Path::file_name);
        let lit = self
            .said
            .iter()
            .filter(|_| matches!(self.result, Some(Err(_))))
            .filter_map(|said| place(said.text()))
            .filter(|(at, _)| file.is_some() && at.file_name() == file)
            .map(|(_, line)| line)
            .chain(failed)
            .collect();
        ui.allocate_ui(egui::vec2(ui.available_width(), height), |ui| self.source.show(ui, &lit));
        self.source.count_menu(target, bus);
        if let Some((file, line)) = self.source.followed_to() {
            self.go_to(&file, line, bus);
        }
        if let Some(run) = self.source.run_clicked.take() {
            // (by the bus: the sources being edited are saved first)
            match run.command {
                Some(command) => {
                    bus.push_with(
                        id!("build-command"),
                        Some(Arg::Text(format!("{}:{}", run.target, command + 1))),
                    );
                }
                None => bus.push_with(id!("build-target"), Some(Arg::Text(run.target))),
            }
        }
        widgets::rule(ui);
        self.output(ui, target, bus);
    }

    fn source(&mut self) -> Option<&mut SourceEditor> {
        Some(&mut self.source)
    }

    fn set_file(&mut self, file: &Path, text: String, line: Option<usize>) {
        self.source.set_file(file, text);
        self.source.go = line;
        self.targets.clear();
        self.listed = None;
        self.said.clear();
        self.result = None;
        self.progress = Progress::default();
    }

    fn file(&mut self, _id: &str, file: &Path) -> Option<Vec<u8>> {
        Some(self.source.save_as(file))
    }

    fn closed(&mut self, _input: &mut VirtualInput) {
        self.source.closed();
        // a build whose window is closed is over
        self.building = None;
    }

    fn save(&self) -> serde_json::Value {
        let mut saved = serde_json::json!({ "target": self.target });
        self.source.save(&mut saved);
        saved
    }

    fn load(&mut self, saved: &serde_json::Value) {
        self.source.load(saved);
        self.target = saved["target"].as_str().unwrap_or_default().to_owned();
    }
}

#[cfg(test)]
mod test {
    use super::*;

    const PROJECT: &str = "# a demo\n- tgt: all\n  dep: a.bin b.bin\n\n# the parts\n- targets: [\"a.bin\", 'a.sym']\n  cmd: basm a.asm -o a.bin\n\n- build:\n    - b.bin\n  cmd:\n    - basm b.asm -o b.bin\n";

    #[test]
    fn a_rule_is_found_by_what_it_makes() {
        assert_eq!(rule_lines(PROJECT, "all"), Some(2..=3));
        // not where it is a dependency, nor in a command
        assert_eq!(rule_lines(PROJECT, "a.bin"), Some(6..=7));
        assert_eq!(rule_lines(PROJECT, "a.sym"), Some(6..=7));
        assert_eq!(rule_lines(PROJECT, "b.bin"), Some(9..=12));
        assert_eq!(rule_lines(PROJECT, "a.asm"), None);
    }

    #[test]
    fn a_rule_has_its_list_of_commands() {
        let text = "- tgt: a{{n}}\n  cmd:\n    - one\n    - two\n{% endfor %}\n- tgt: b\n  cmd: c\n";
        let rule = |first, last| Rule { target: String::new(), first, last };
        assert_eq!(whole(text, &rule(1, 2)), 1..=4);
        assert_eq!(whole(text, &rule(6, 7)), 6..=7);
    }

    /// Rules are built side by side.
    #[test]
    fn a_build_says_its_rules() {
        let mut progress = Progress::default();
        let mut say = |lines: &[&str]| {
            lines.iter().for_each(|line| progress.line(line));
            (progress.running.join(" "), progress.failed.join(" "))
        };
        let (none, one) = (String::new, |name: &str| name.to_owned());
        assert_eq!(say(&["> Execute tasks", "[1/3] Handle a.bin", "[2/3] Handle b.bin"]), (one("a.bin b.bin"), none()));
        assert_eq!(say(&["\t$ basm a.asm", "\t$ basm b.asm", "\tElapsed time: 5ms"]).0, "a.bin b.bin");
        assert_eq!(say(&["\tElapsed time: 6ms", "[3/3] Handle all"]).0, "all");
        assert_eq!(say(&["[FAIL] all"]).1, "all");
        assert_eq!(say(&["> Done."]).0, "");
    }
}
