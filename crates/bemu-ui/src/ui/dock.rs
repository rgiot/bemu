//! The windows docked in the main one, around the CPC's picture: a tree of tabs, rows and
//! columns ([`egui_tiles`]) the user arranges by dragging the tabs. The picture is a pane as the
//! others, which draws nothing: the host draws the CPC's picture there ([`Dock::picture`]).
//!
//! A window stays in the tree when it closes, hidden: it opens again docked, where it was.

use bemu_commands::commands::{CommandBus, CommandTarget, View};
use egui_tiles::{Container, Linear, LinearDir, SimplificationOptions, Tabs, Tile, TileId, Tiles, Tree, UiResponse};
use serde::{Deserialize, Serialize};

use super::window::{ViewKey, Windows, COPIES};

/// The part of the width the picture keeps when the first window docks beside it.
const PICTURE_SHARE: f32 = 0.6;

/// What a tile shows. Saved by the command that opens the view (`view-memory#1`: Memory 2),
/// stable from a version to the next, which a [`ViewKey`] is not.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(into = "String", from = "String")]
pub enum Pane {
    /// The CPC's picture.
    Picture,
    View(ViewKey),
    /// A window of another version of bemu, which this one has not: dropped.
    Unknown,
}

const PICTURE: &str = "picture";

impl From<Pane> for String {
    fn from(pane: Pane) -> Self {
        match pane {
            Pane::Picture => PICTURE.to_owned(),
            Pane::View(key) => format!("{}#{}", key.view().info().command, key.copy_number()),
            Pane::Unknown => String::new(),
        }
    }
}

impl From<String> for Pane {
    fn from(name: String) -> Self {
        if name == PICTURE {
            return Pane::Picture;
        }
        let (command, copy) = name.split_once('#').unwrap_or((&name, "0"));
        match (View::opened_by(command), copy.parse::<u8>()) {
            (Some(view), Ok(copy))
                if view != View::Palette && copy < COPIES && (copy == 0 || view.info().copies) =>
            {
                Pane::View(ViewKey::copy(view, copy))
            }
            _ => Pane::Unknown,
        }
    }
}

/// What the user asked of a docked window, by its tab.
#[derive(Default)]
pub(crate) struct Asked {
    pub close: Vec<ViewKey>,
    pub undock: Vec<ViewKey>,
}

/// The docked windows and how they are arranged.
pub(crate) struct Dock {
    tree: Tree<Pane>,
}

fn options() -> SimplificationOptions {
    SimplificationOptions {
        all_panes_must_have_tabs: true,
        ..Default::default()
    }
}

impl Default for Dock {
    fn default() -> Self {
        let mut tiles = Tiles::default();
        let picture = tiles.insert_pane(Pane::Picture);
        let root = tiles.insert_tab_tile(vec![picture]);
        Self {
            tree: Tree::new(egui::Id::unique("dock"), root, tiles),
        }
    }
}

impl Dock {
    /// The arrangement, for a workspace (null: nothing is docked).
    pub fn save(&self) -> serde_json::Value {
        if self.keys().next().is_none() {
            return serde_json::Value::Null;
        }
        serde_json::to_value(&self.tree).unwrap_or_default()
    }

    /// [`Self::save`], without the windows `left_out` (those docked for a time only).
    pub fn save_without(&self, left_out: impl Fn(ViewKey) -> bool) -> serde_json::Value {
        let mut kept = Dock { tree: self.tree.clone() };
        for key in self.keys().filter(|key| left_out(*key)) {
            kept.remove(key);
        }
        kept.save()
    }

    /// The arrangement of a workspace. One that cannot be read, or without the picture, is
    /// not taken.
    pub fn load(saved: &serde_json::Value) -> Self {
        let Ok(tree) = serde_json::from_value::<Tree<Pane>>(saved.clone()) else {
            return Self::default();
        };
        let mut dock = Self { tree };
        let unknown: Vec<TileId> = dock.tiles_of(|pane| pane == Pane::Unknown);
        for tile in unknown {
            dock.tree.remove_recursively(tile);
        }
        // exactly one picture, in the arrangement
        let picture = dock.tiles_of(|pane| pane == Pane::Picture);
        let reached = |tile: TileId| {
            let mut at = tile;
            // (a file written by hand could loop)
            for _ in 0..=dock.tree.tiles.len() {
                match dock.tree.tiles.parent_of(at) {
                    Some(parent) => at = parent,
                    None => return dock.tree.is_root(at),
                }
            }
            false
        };
        if picture.len() != 1 || !reached(picture[0]) {
            return Self::default();
        }
        dock
    }

    fn tiles_of(&self, wanted: impl Fn(Pane) -> bool) -> Vec<TileId> {
        self.tree
            .tiles
            .iter()
            .filter(|(_, tile)| matches!(tile, Tile::Pane(pane) if wanted(*pane)))
            .map(|(id, _)| *id)
            .collect()
    }

    /// The docked windows, those closed too.
    pub fn keys(&self) -> impl Iterator<Item = ViewKey> + '_ {
        self.tree.tiles.tiles().filter_map(|tile| match tile {
            Tile::Pane(Pane::View(key)) => Some(*key),
            _ => None,
        })
    }

    fn tile(&self, key: ViewKey) -> Option<TileId> {
        self.tree.tiles.find_pane(&Pane::View(key))
    }

    pub fn has(&self, key: ViewKey) -> bool {
        self.tile(key).is_some()
    }

    /// The tabs `tile` is in, and whether the picture is one of them.
    fn tabs_of(&self, tile: TileId) -> Option<(TileId, bool)> {
        let parent = self.tree.tiles.parent_of(tile)?;
        let Some(Container::Tabs(tabs)) = self.tree.tiles.get_container(parent) else {
            return None;
        };
        let picture = tabs
            .children
            .iter()
            .any(|child| self.tree.tiles.get_pane(child) == Some(&Pane::Picture));
        Some((parent, picture))
    }

    /// Dock the window: a tab beside the last one docked, the first at the right of the picture.
    pub fn add(&mut self, key: ViewKey) {
        if self.has(key) {
            return self.activate(key);
        }
        self.tree.simplify(&options());
        let group = self
            .tiles_of(|pane| matches!(pane, Pane::View(_)))
            .into_iter()
            .filter(|&tile| self.tree.is_visible(tile))
            .filter_map(|tile| Some((tile, self.tabs_of(tile)?)))
            .filter(|(_, (_, picture))| !picture)
            .max_by_key(|(tile, _)| tile.0)
            .map(|(_, (tabs, _))| tabs);
        let tile = self.tree.tiles.insert_pane(Pane::View(key));
        match (group, self.tree.root()) {
            (Some(group), _) => {
                if let Some(Tile::Container(container)) = self.tree.tiles.get_mut(group) {
                    container.add_child(tile);
                }
            }
            (None, Some(root)) => {
                let tabs = self.tree.tiles.insert_tab_tile(vec![tile]);
                let split = Linear::new_binary(LinearDir::Horizontal, [root, tabs], PICTURE_SHARE);
                self.tree.root = Some(self.tree.tiles.insert_container(split));
            }
            (None, None) => unreachable!("the picture is always there"),
        }
        self.activate(key);
    }

    pub fn remove(&mut self, key: ViewKey) {
        if let Some(tile) = self.tile(key) {
            self.tree.remove_recursively(tile);
            self.tree.simplify(&options());
        }
    }

    /// Show the window docked: its tab is the one shown.
    pub fn activate(&mut self, key: ViewKey) {
        if let Some(tile) = self.tile(key) {
            self.tree.set_visible(tile, true);
            self.tree.make_active(|id, _| id == tile);
        }
    }

    /// Lay out the panes in `rect`: the open windows (`open`), the others hidden. The place of
    /// the picture (`None`: behind another tab).
    pub fn show(
        &mut self,
        ui: &mut egui::Ui,
        rect: egui::Rect,
        open: impl Fn(ViewKey) -> bool,
        windows: &mut Windows,
        target: &dyn CommandTarget,
        bus: &mut CommandBus,
        asked: &mut Asked,
    ) -> Option<egui::Rect> {
        let views: Vec<(TileId, ViewKey)> = self
            .tree
            .tiles
            .iter()
            .filter_map(|(id, tile)| match tile {
                Tile::Pane(Pane::View(key)) => Some((*id, *key)),
                _ => None,
            })
            .collect();
        if !views.iter().any(|(_, key)| open(*key)) {
            return Some(rect);
        }
        for (tile, key) in views {
            self.tree.set_visible(tile, open(key));
        }
        self.tree.simplify(&options());
        let alone = self.picture_alone();
        let mut behavior = Behavior {
            windows,
            target,
            bus,
            asked,
            alone,
            picture: None,
        };
        // not a panel: the rest of the interface (what is over the picture, the pointer) goes by
        // the place left by the bars
        let mut ui = ui.new_child(egui::UiBuilder::new().max_rect(rect).id_salt("dock"));
        ui.set_clip_rect(rect);
        self.tree.ui(&mut behavior, &mut ui);
        behavior.picture
    }

    /// The tabs of the picture when it is the only one shown there: without a tab bar.
    fn picture_alone(&self) -> Option<TileId> {
        let picture = self.tree.tiles.find_pane(&Pane::Picture)?;
        let parent = self.tree.tiles.parent_of(picture)?;
        let container = self.tree.tiles.get_container(parent)?;
        let shown = container
            .children()
            .filter(|child| self.tree.is_visible_in_layout(**child))
            .count();
        (shown == 1).then_some(parent)
    }
}

struct Behavior<'a> {
    windows: &'a mut Windows,
    target: &'a dyn CommandTarget,
    bus: &'a mut CommandBus,
    asked: &'a mut Asked,
    alone: Option<TileId>,
    picture: Option<egui::Rect>,
}

fn view_of(tiles: &Tiles<Pane>, tile: TileId) -> Option<ViewKey> {
    match tiles.get_pane(&tile) {
        Some(Pane::View(key)) => Some(*key),
        _ => None,
    }
}

impl egui_tiles::Behavior<Pane> for Behavior<'_> {
    fn pane_ui(&mut self, ui: &mut egui::Ui, _tile: TileId, pane: &mut Pane) -> UiResponse {
        match pane {
            Pane::Picture => self.picture = Some(ui.max_rect()),
            Pane::View(key) => {
                ui.painter().rect_filled(ui.max_rect(), 0.0, ui.visuals().panel_fill);
                egui::Frame::new().inner_margin(6).show(ui, |ui| {
                    let docked = egui::UiBuilder::new()
                        .id_salt(key.0)
                        .ui_stack_info(egui::UiStackInfo::default().with_tag(super::widgets::PANE));
                    ui.scope_builder(docked, |ui| {
                        egui::ScrollArea::both().auto_shrink([false, false]).show(ui, |ui| {
                            // a window sized to its content keeps its lines whole (scrolled);
                            // one the user sizes has the pane's width
                            if key.view().info().resizable.is_none() {
                                ui.style_mut().wrap_mode = Some(egui::TextWrapMode::Extend);
                            }
                            self.windows.contents(*key, ui, self.target, self.bus);
                        });
                    });
                });
            }
            Pane::Unknown => {}
        }
        UiResponse::None
    }

    fn tab_title_for_pane(&mut self, pane: &Pane) -> egui::WidgetText {
        match pane {
            Pane::Picture => "CPC".into(),
            Pane::View(key) => self.windows.title(*key).into(),
            Pane::Unknown => "".into(),
        }
    }

    fn is_tab_closable(&self, tiles: &Tiles<Pane>, tile: TileId) -> bool {
        view_of(tiles, tile).is_some()
    }

    fn on_tab_close(&mut self, tiles: &mut Tiles<Pane>, tile: TileId) -> bool {
        self.asked.close.extend(view_of(tiles, tile));
        // the tile stays, hidden: the window opens again there
        false
    }

    fn on_tab_button(&mut self, tiles: &mut Tiles<Pane>, tile: TileId, response: egui::Response) -> egui::Response {
        if let Some(key) = view_of(tiles, tile) {
            response.context_menu(|ui| {
                if ui.button("Undock").clicked() {
                    self.asked.undock.push(key);
                }
                if ui.button("Close").clicked() {
                    self.asked.close.push(key);
                }
            });
        }
        response
    }

    fn top_bar_right_ui(
        &mut self,
        tiles: &Tiles<Pane>,
        ui: &mut egui::Ui,
        _tile: TileId,
        tabs: &Tabs,
        _scroll: &mut f32,
    ) {
        if let Some(key) = tabs.active.and_then(|tile| view_of(tiles, tile)) {
            ui.add_space(4.0);
            if ui
                .small_button("Undock")
                .on_hover_text(format!("Put {} in a window of its own", key.title()))
                .clicked()
            {
                self.asked.undock.push(key);
            }
        }
    }

    fn is_tab_bar_visible(&self, tile: TileId, _tabs: &Tabs) -> bool {
        self.alone != Some(tile)
    }

    fn min_size(&self) -> f32 {
        80.0
    }

    fn gap_width(&self, _style: &egui::Style) -> f32 {
        4.0
    }

    fn simplification_options(&self) -> SimplificationOptions {
        options()
    }
}

#[cfg(test)]
mod test {
    use super::*;

    #[test]
    fn a_pane_is_saved_by_its_command() {
        for pane in [
            Pane::Picture,
            Pane::View(ViewKey::of(View::Z80)),
            Pane::View(ViewKey::copy(View::Memory, 3)),
        ] {
            assert_eq!(Pane::from(String::from(pane)), pane);
        }
        // another version's, or written by hand
        for name in ["", "view-nothing#0", "view-z80#1", "view-memory#200", "view-memory#x", "palette-open#0"] {
            assert_eq!(Pane::from(name.to_owned()), Pane::Unknown, "{name}");
        }
    }

    /// An arrangement that cannot be used gives the picture alone, not a window without it.
    #[test]
    fn a_broken_arrangement_is_not_taken() {
        let mut dock = Dock::default();
        assert!(dock.save().is_null());
        dock.add(ViewKey::of(View::Z80));
        dock.add(ViewKey::of(View::Crtc));
        let saved = dock.save();
        assert_eq!(Dock::load(&saved).tree, dock.tree);
        let text = saved.to_string();
        // a window this version has not: the others stay
        let less = Dock::load(&serde_json::from_str(&text.replace(name!("view-crtc"), "view-gone")).unwrap());
        assert_eq!(less.keys().collect::<Vec<_>>(), [ViewKey::of(View::Z80)]);
        for broken in [text.replace("picture#", "x").replace("\"picture\"", "\"gone\""), "{}".into(), "null".into(), "[3]".into()] {
            let dock = Dock::load(&serde_json::from_str(&broken).unwrap());
            assert_eq!(dock.keys().count(), 0, "{broken}");
            assert_eq!(dock.tiles_of(|pane| pane == Pane::Picture).len(), 1);
        }
    }
}
