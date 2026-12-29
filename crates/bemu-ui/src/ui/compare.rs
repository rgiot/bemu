//! Compare states: two states of the machine side by side, what differs between them.
//!
//! Each side is the machine now, a bookmark of its past (the machine as it was pinned there), or
//! a snapshot file. The chips' fields that differ are listed by chip; the RAM banks that differ
//! are drawn as maps, a pixel a byte (128 × 128 for a bank), the bytes that differ lit: the one
//! under the pointer is told, a click shows its row in both states.

use bemu_commands::commands::{CommandBus, CommandTarget};
use bemu_core::motherboard::Motherboard;
use bemu_snapshot::compare::{compare, machine_of_sna, Comparison, BANK};

use super::window::{Cx, ViewWindow};

/// Where a side's state comes from.
#[derive(Clone, Debug, PartialEq, Eq)]
enum Source {
    /// Nothing chosen yet.
    None,
    /// The machine as it is.
    Now,
    /// A bookmark of the past: its name and T-state (they find it again).
    Bookmark(String, usize),
    /// A snapshot file, by its name.
    File(String),
}

/// One side of the comparison.
struct Side {
    source: Source,
    /// The state, made from its snapshot (none for [`Source::Now`]: the machine itself).
    machine: Option<Motherboard>,
    error: Option<String>,
}

impl Side {
    fn new(source: Source) -> Self {
        Self {
            source,
            machine: None,
            error: None,
        }
    }

    fn of_sna(source: Source, sna: &[u8]) -> Self {
        match machine_of_sna(sna) {
            Ok(machine) => Self {
                source,
                machine: Some(machine),
                error: None,
            },
            Err(error) => Self {
                source,
                machine: None,
                error: Some(error),
            },
        }
    }

    fn label(&self) -> String {
        match &self.source {
            Source::None => "(choose)".to_owned(),
            Source::Now => "Now".to_owned(),
            Source::Bookmark(name, _) => format!("Bookmark {name}"),
            Source::File(name) => name.clone(),
        }
    }

    /// Its state: the machine now, or the one made from its snapshot.
    fn state<'a>(&'a self, now: &'a Motherboard) -> Option<&'a Motherboard> {
        match self.source {
            Source::Now => Some(now),
            _ => self.machine.as_ref(),
        }
    }
}

/// While a side is the machine running, the comparison is made again this often at most.
const AGAIN_EVERY: f64 = 0.25;

/// The Compare states window.
pub struct CompareWindow {
    sides: [Side; 2],
    comparison: Option<Comparison>,
    /// The machine's T-state and the time when the comparison was made.
    made_at: Option<(usize, f64)>,
    /// The sides changed: the comparison is made again.
    stale: bool,
    /// The chips' fields shown: those whose path holds this.
    filter: String,
    /// The bank maps drawn, by bank (made again with the comparison).
    textures: Vec<(usize, egui::TextureHandle)>,
    /// When both sides are on the machine's path: how many stretches between them wrote each
    /// offset of a bank (the maps' heat).
    writes: Option<Vec<u32>>,
    /// The byte clicked: its bank and offset.
    picked: Option<(usize, usize)>,
}

impl Default for CompareWindow {
    fn default() -> Self {
        Self {
            sides: [Side::new(Source::None), Side::new(Source::Now)],
            comparison: None,
            made_at: None,
            stale: true,
            filter: String::new(),
            textures: Vec::new(),
            writes: None,
            picked: None,
        }
    }
}

impl CompareWindow {
    /// A snapshot file as side `side` (0: A, 1: B).
    pub fn set_file(&mut self, side: u8, name: &str, sna: &[u8]) {
        self.sides[usize::from(side.min(1))] = Side::of_sna(Source::File(name.to_owned()), sna);
        self.stale = true;
    }

    /// The bookmarks there are (name, T-state, snapshot), when the past is kept.
    #[cfg(feature = "rewind")]
    fn bookmarks(target: &dyn CommandTarget) -> Vec<(String, usize, Option<std::sync::Arc<Vec<u8>>>)> {
        target
            .debugger()
            .and_then(|d| d.rewind())
            .map(|timeline| {
                timeline
                    .bookmarks()
                    .into_iter()
                    .map(|bookmark| (bookmark.name, bookmark.t_state, bookmark.state))
                    .collect()
            })
            .unwrap_or_default()
    }

    #[cfg(not(feature = "rewind"))]
    fn bookmarks(_: &dyn CommandTarget) -> Vec<(String, usize, Option<std::sync::Arc<Vec<u8>>>)> {
        Vec::new()
    }

    /// The choice of side `index`: now, a bookmark, a snapshot file.
    fn side_choice(&mut self, ui: &mut egui::Ui, target: &dyn CommandTarget, bus: &mut CommandBus, index: usize) {
        let bookmarks = Self::bookmarks(target);
        let label = self.sides[index].label();
        egui::ComboBox::from_id_salt(("compare-side", index))
            .selected_text(label)
            .width(180.0)
            .show_ui(ui, |ui| {
                if ui.selectable_label(self.sides[index].source == Source::Now, "Now").clicked() {
                    self.sides[index] = Side::new(Source::Now);
                    self.stale = true;
                }
                for (name, t_state, state) in &bookmarks {
                    let source = Source::Bookmark(name.clone(), *t_state);
                    let chosen = self.sides[index].source == source;
                    let response = ui
                        .add_enabled(state.is_some(), egui::Button::selectable(chosen, format!("Bookmark {name}")))
                        .on_disabled_hover_text("Pinned without the machine's state");
                    if response.clicked() {
                        if let Some(sna) = state {
                            self.sides[index] = Side::of_sna(source, sna);
                            self.stale = true;
                        }
                    }
                }
                if ui.button("Snapshot file…").clicked() {
                    bus.push_id(if index == 0 { name!("compare-file-a") } else { name!("compare-file-b") });
                    ui.close();
                }
            });
        if let Some(error) = &self.sides[index].error {
            super::widgets::error(ui, error);
        }
    }

    /// Make the comparison again when it is stale, or when a side is the machine and it ran on.
    fn update(&mut self, ui: &egui::Ui, target: &dyn CommandTarget) {
        let now = target.motherboard();
        let t_state = now.t_state_counter().value();
        let time = ui.input(|input| input.time);
        let follows_now = self.sides.iter().any(|side| side.source == Source::Now);
        let moved = self.made_at.is_some_and(|(at, when)| at != t_state && time - when >= AGAIN_EVERY);
        if !self.stale && !(follows_now && moved) {
            if follows_now && self.made_at.is_some_and(|(at, _)| at != t_state) {
                ui.ctx().request_repaint_after(std::time::Duration::from_secs_f64(AGAIN_EVERY));
            }
            return;
        }
        self.stale = false;
        self.made_at = Some((t_state, time));
        self.textures.clear();
        self.comparison = match (self.sides[0].state(now), self.sides[1].state(now)) {
            (Some(a), Some(b)) => Some(compare(a, b)),
            _ => None,
        };
        self.writes = Self::writes(&self.sides, target);
    }

    /// How many stretches of the path between the sides wrote each offset, when both are on it.
    #[cfg(feature = "rewind")]
    fn writes(sides: &[Side; 2], target: &dyn CommandTarget) -> Option<Vec<u32>> {
        let timeline = target.debugger()?.rewind()?;
        let now = target.motherboard().t_state_counter().value();
        let bookmarks = timeline.bookmarks();
        let when = |side: &Side| match &side.source {
            Source::Now => Some(now),
            Source::Bookmark(name, t_state) => bookmarks
                .iter()
                .any(|b| &b.name == name && b.t_state == *t_state && b.branch.is_none())
                .then_some(*t_state),
            _ => None,
        };
        timeline.writes_between(when(&sides[0])?, when(&sides[1])?)
    }

    #[cfg(not(feature = "rewind"))]
    fn writes(_: &[Side; 2], _: &dyn CommandTarget) -> Option<Vec<u32>> {
        None
    }

}

/// The bank map of `bank` (kept in `textures`), in the heat colours: the bytes that differ lit,
/// the more the more often they were written between the sides (`writes`, when known); those
/// written but the same again dim; the others grey, shaded by their value in B.
fn texture(
    textures: &mut Vec<(usize, egui::TextureHandle)>,
    difference: &bemu_snapshot::compare::BankDifference,
    ctx: &egui::Context,
    b: &Motherboard,
    writes: Option<&[u32]>,
) -> Option<egui::TextureHandle> {
    let bank = difference.bank;
    if let Some((_, texture)) = textures.iter().find(|(kept, _)| *kept == bank) {
        return Some(texture.clone());
    }
    let banks = b.ram_banks();
    let bytes = banks.get(bank)?;
    // the heat scale: log, the most written byte the hottest
    let most = writes.and_then(|w| w.iter().max().copied()).unwrap_or(0).max(1);
    let heat = |offset: usize| {
        writes.map(|w| ((1 + w[offset]) as f32).ln() / ((1 + most) as f32).ln())
    };
    let visuals = ctx.global_style().visuals.clone();
    let pixels: Vec<egui::Color32> = (0..BANK)
        .map(|offset| {
            let written = writes.is_some_and(|w| w[offset] > 0);
            if difference.differs(offset) {
                super::heat::fill(&visuals, heat(offset).map_or(1.0, |h| 0.5 + 0.5 * h))
            } else if written {
                super::heat::fill(&visuals, 0.0).gamma_multiply(0.6)
            } else {
                let shade = 24 + bytes[offset] / 6;
                egui::Color32::from_gray(shade)
            }
        })
        .collect();
    let image = egui::ColorImage::new([128, 128], pixels);
    let texture = ctx.load_texture(format!("compare-bank-{bank}"), image, egui::TextureOptions::NEAREST);
    textures.push((bank, texture.clone()));
    Some(texture)
}

/// A bank's name: `B03`, and where the base 64K's banks are at power on.
fn bank_name(bank: usize) -> String {
    if bank < 4 {
        format!("Bank {bank:02X} (0x{:04X}-0x{:04X} in C0)", bank * BANK, bank * BANK + BANK - 1)
    } else {
        format!("Bank {bank:02X}")
    }
}

impl ViewWindow for CompareWindow {
    fn save(&self) -> serde_json::Value {
        serde_json::Value::String(self.filter.clone())
    }
    fn load(&mut self, saved: &serde_json::Value) {
        if let Some(filter) = saved.as_str() {
            self.filter = filter.to_owned();
        }
    }
    fn forget_textures(&mut self) {
        self.textures.clear();
    }
    fn ui(&mut self, ui: &mut egui::Ui, cx: &mut Cx) {
        let (target, bus, _) = cx.parts();
        let now = target.motherboard();
        ui.horizontal(|ui| {
            ui.strong("A");
            self.side_choice(ui, target, bus, 0);
            if ui.button("Swap").on_hover_text("Swap A and B").clicked() {
                self.sides.swap(0, 1);
                self.stale = true;
            }
            ui.strong("B");
            self.side_choice(ui, target, bus, 1);
        });
        self.update(ui, target);
        super::widgets::rule(ui);
        let Some(comparison) = &self.comparison else {
            ui.weak(
                "Choose the two states: the machine now, a bookmark of its past (Pin, in the \
                 debugger's past controls), or a snapshot file.",
            );
            return;
        };
        if comparison.is_same() {
            ui.label("The two states are the same.");
            return;
        }
        ui.label(format!(
            "{} of the chips, {} of RAM in {} differ{}.",
            super::widgets::fmt::plural(comparison.chip_differences(), "field"),
            super::widgets::fmt::plural(comparison.ram_differences(), "byte"),
            super::widgets::fmt::plural(comparison.banks.len(), "bank"),
            if comparison.bank_counts.0 == comparison.bank_counts.1 {
                String::new()
            } else {
                format!(" (A has {} banks, B {})", comparison.bank_counts.0, comparison.bank_counts.1)
            }
        ));
        let comparison = comparison.clone();
        egui::ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| {
            egui::CollapsingHeader::new(format!("Chips ({})", comparison.chip_differences()))
                .id_salt("compare-chips")
                .default_open(true)
                .show(ui, |ui| {
                    let mut filter = String::new();
                    ui.horizontal(|ui| {
                        ui.label("Filter");
                        filter = super::widgets::filter_field(ui, &mut self.filter, "a part of a field's name");
                    });
                    let mut any = false;
                    for (chip, differences) in &comparison.chips {
                        let shown: Vec<_> = differences
                            .iter()
                            .filter(|d| super::widgets::matches(&filter, &d.path))
                            .collect();
                        if shown.is_empty() {
                            continue;
                        }
                        any = true;
                        egui::CollapsingHeader::new(format!("{chip} ({})", shown.len()))
                            .id_salt(("compare-chip", chip))
                            .default_open(shown.len() <= 24)
                            .show(ui, |ui| {
                                super::widgets::table(("compare-grid", chip)).show(ui, |ui| {
                                    super::widgets::table_header(ui, &["field", "A", "B"]);
                                    for difference in shown {
                                        let path = difference.path.strip_prefix(chip.as_str()).unwrap_or(&difference.path);
                                        ui.monospace(path.trim_start_matches('.'));
                                        ui.monospace(&difference.a);
                                        ui.monospace(&difference.b);
                                        ui.end_row();
                                    }
                                });
                            });
                    }
                    if !any && comparison.chip_differences() > 0 {
                        super::widgets::nothing_matches(ui);
                    }
                });
            egui::CollapsingHeader::new(format!("RAM ({})", super::widgets::fmt::plural(comparison.ram_differences(), "byte")))
                .id_salt("compare-ram")
                .default_open(true)
                .show(ui, |ui| {
                    let (Some(a), Some(b)) = (self.sides[0].state(now), self.sides[1].state(now)) else {
                        return;
                    };
                    ui.horizontal_wrapped(|ui| {
                        for difference in &comparison.banks {
                            let Some(texture) = texture(&mut self.textures, difference, ui.ctx(), b, self.writes.as_deref()) else { continue };
                            ui.vertical(|ui| {
                                ui.label(format!("{}: {}", bank_name(difference.bank), super::widgets::fmt::plural(difference.changed, "byte")));
                                let response = ui.add(
                                    egui::Image::new(&texture)
                                        .fit_to_exact_size(egui::vec2(256.0, 256.0))
                                        .sense(egui::Sense::click()),
                                );
                                let at = |pos: egui::Pos2| {
                                    let x = ((pos.x - response.rect.left()) / 2.0).clamp(0.0, 127.0) as usize;
                                    let y = ((pos.y - response.rect.top()) / 2.0).clamp(0.0, 127.0) as usize;
                                    y * 128 + x
                                };
                                if let Some(pos) = response.hover_pos() {
                                    let offset = at(pos);
                                    let byte = |m: &Motherboard| m.ram_banks().get(difference.bank).map(|bank| bank[offset]);
                                    let text = format!(
                                        "B{:02X}:{offset:04X}: A {}, B {}",
                                        difference.bank,
                                        byte(a).map_or("—".to_owned(), |v| format!("0x{v:02X}")),
                                        byte(b).map_or("—".to_owned(), |v| format!("0x{v:02X}")),
                                    );
                                    response.clone().on_hover_text(text);
                                }
                                if response.clicked() {
                                    if let Some(pos) = response.interact_pointer_pos() {
                                        self.picked = Some((difference.bank, at(pos)));
                                    }
                                }
                            });
                        }
                    });
                    if let Some((bank, offset)) = self.picked {
                        picked_rows(ui, a, b, bank, offset, comparison.banks.iter().find(|d| d.bank == bank));
                        let b_is_now = self.sides[1].source == Source::Now;
                        who_wrote(ui, target, bus, bank, offset, b_is_now);
                    }
                });
        });
    }
}

/// The 16 bytes around the byte picked, in A and in B, those that differ lit.
fn picked_rows(
    ui: &mut egui::Ui,
    a: &Motherboard,
    b: &Motherboard,
    bank: usize,
    offset: usize,
    difference: Option<&bemu_snapshot::compare::BankDifference>,
) {
    let row = offset & !0xf;
    super::widgets::rule(ui);
    ui.label(format!("B{bank:02X}:{offset:04X}"));
    egui::Grid::new("compare-picked").show(ui, |ui| {
        for (name, machine) in [("A", a), ("B", b)] {
            ui.strong(name);
            ui.monospace(format!("B{bank:02X}:{row:04X}"));
            let banks = machine.ram_banks();
            for column in 0..16 {
                let at = row + column;
                let text = banks.get(bank).map_or("--".to_owned(), |bytes| format!("{:02X}", bytes[at]));
                let mut text = egui::RichText::new(text).monospace();
                if difference.is_some_and(|d| d.differs(at)) {
                    text = text.color(super::theme::differs(ui.visuals()));
                }
                if at == offset {
                    text = text.underline();
                }
                ui.label(text);
            }
            ui.end_row();
        }
    });
}

/// "Who wrote it?": when B is the machine now and its past is kept, run back to the last write
/// to the byte picked.
#[cfg(feature = "rewind")]
fn who_wrote(ui: &mut egui::Ui, target: &dyn CommandTarget, bus: &mut CommandBus, bank: usize, offset: usize, b_is_now: bool) {
    let enabled = b_is_now && bemu_commands::commands::state(id!("history-who-wrote"), target).enabled;
    if ui
        .add_enabled(enabled, egui::Button::new("Who wrote it?"))
        .on_hover_text(super::widgets::with_chord(ui.ctx(), 
            name!("history-who-wrote"),
            "Run back to the last write to this byte (the machine stops on the instruction after it)",
        ))
        .on_disabled_hover_text("B must be the machine now, its past kept")
        .clicked()
    {
        bus.push_with(id!("history-who-wrote"), Some(bemu_commands::commands::Arg::Text(super::widgets::fmt::bank_address(bank, offset))));
    }
}

#[cfg(not(feature = "rewind"))]
fn who_wrote(_: &mut egui::Ui, _: &dyn CommandTarget, _: &mut CommandBus, _: usize, _: usize, _: bool) {}
