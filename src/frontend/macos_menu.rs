//! The Mac's menu bar: the application's menu, then the menus of the interface
//! (`Gui::system_menus`), looked at again a few times a second.

use std::time::{Duration, Instant};

use bemu::ui::{MenuAction, SystemItem};
use muda::accelerator::{Accelerator, Code, Modifiers};
use muda::{CheckMenuItem, Menu, MenuEvent, MenuItem, PredefinedMenuItem, Submenu};

/// How often what the menus show is compared with what they are to show.
const LOOKED_AT_EVERY: Duration = Duration::from_millis(250);

/// The commands with a shortcut every Mac program has.
const SHORTCUTS: &[(&str, Code)] = &[("file-open", Code::KeyO), ("preferences-open", Code::Comma)];

pub struct SystemMenu {
    bar: Menu,
    /// The commands of the application's menu.
    own: Vec<MenuAction>,
    /// The menus after it, each with what it shows and what its items do.
    menus: Vec<(Submenu, SystemItem, Vec<MenuAction>)>,
    looked_at: Option<Instant>,
}

fn accelerator(id: &str) -> Option<Accelerator> {
    let (_, code) = SHORTCUTS.iter().find(|(command, _)| *command == id)?;
    Some(Accelerator::new(Modifiers::META, *code))
}

/// `text` as muda takes it: a `&` alone would be a mnemonic.
fn plain(text: &str) -> String {
    text.replace('&', "&&")
}

/// Adds `items` to `menu`, the number `menu_number` of the bar; what they do is added to `actions`.
fn fill(menu: &Submenu, menu_number: usize, items: &[SystemItem], actions: &mut Vec<MenuAction>) -> muda::Result<()> {
    for item in items {
        match item {
            SystemItem::Line => menu.append(&PredefinedMenuItem::separator())?,
            SystemItem::Menu { label, enabled, items } => {
                let submenu = Submenu::new(plain(label), *enabled);
                fill(&submenu, menu_number, items, actions)?;
                menu.append(&submenu)?;
            }
            SystemItem::Item { label, shortcut, checked, enabled, action } => {
                let id = format!("{menu_number} {}", actions.len());
                let key = match action {
                    Some(MenuAction::Command(id, None)) => accelerator(id),
                    _ => None,
                };
                // (right Alt is not the key of a Mac's shortcut: it is said in the text)
                let text = match shortcut {
                    Some(shortcut) if key.is_none() => format!("{}   {shortcut}", plain(label)),
                    _ => plain(label),
                };
                let enabled = *enabled && action.is_some();
                if *checked {
                    menu.append(&CheckMenuItem::with_id(id, text, enabled, true, key))?;
                } else {
                    menu.append(&MenuItem::with_id(id, text, enabled, key))?;
                }
                if let Some(action) = action {
                    actions.push(action.clone());
                }
            }
        }
    }
    Ok(())
}

impl SystemMenu {
    /// The application's menu, in the menu bar. On the main thread, once the event loop is there.
    pub fn new() -> muda::Result<Self> {
        let own = ["help-about", "preferences-open"].map(|id| MenuAction::Command(id, None)).to_vec();
        let line = PredefinedMenuItem::separator;
        let menu = Submenu::with_items(
            "bemu",
            true,
            &[
                &MenuItem::with_id("0 0", "About bemu", true, None),
                &line(),
                &MenuItem::with_id("0 1", "Preferences…", true, accelerator("preferences-open")),
                &line(),
                &PredefinedMenuItem::services(None),
                &line(),
                &PredefinedMenuItem::hide(Some("Hide bemu")),
                &PredefinedMenuItem::hide_others(None),
                &PredefinedMenuItem::show_all(None),
                &line(),
                &PredefinedMenuItem::quit(Some("Quit bemu")),
            ],
        )?;
        let bar = Menu::with_items(&[&menu])?;
        bar.init_for_nsapp();
        Ok(Self { bar, own, menus: Vec::new(), looked_at: None })
    }

    /// The items chosen since the last call.
    pub fn take_actions(&mut self) -> Vec<MenuAction> {
        MenuEvent::receiver()
            .try_iter()
            .filter_map(|event| {
                let (menu, item) = event.id().as_ref().split_once(' ')?;
                let (menu, item): (usize, usize) = (menu.parse().ok()?, item.parse().ok()?);
                let Some(menu) = menu.checked_sub(1) else { return self.own.get(item).cloned() };
                let (_, shown, actions) = self.menus.get_mut(menu)?;
                // (a click changes the tick of its item, whatever the command does: made again)
                *shown = SystemItem::Line;
                self.looked_at = None;
                actions.get(item).cloned()
            })
            .collect()
    }

    /// Show `menus` after the application's, those that changed made again.
    pub fn show(&mut self, menus: &mut dyn FnMut() -> Vec<SystemItem>) {
        if self.looked_at.is_some_and(|at| at.elapsed() < LOOKED_AT_EVERY) {
            return;
        }
        self.looked_at = Some(Instant::now());
        if let Err(e) = self.change(menus()) {
            eprintln!("the menu bar: {e}");
        }
    }

    fn change(&mut self, wanted: Vec<SystemItem>) -> muda::Result<()> {
        while self.menus.len() > wanted.len() {
            if let Some((menu, ..)) = self.menus.pop() {
                self.bar.remove(&menu)?;
            }
        }
        for (index, item) in wanted.into_iter().enumerate() {
            if self.menus.get(index).is_some_and(|(_, shown, _)| *shown == item) {
                continue;
            }
            let SystemItem::Menu { label, enabled, items } = &item else { continue };
            let (menu, mut actions) = (Submenu::new(plain(label), *enabled), Vec::new());
            fill(&menu, index + 1, items, &mut actions)?;
            if index < self.menus.len() {
                self.bar.remove(&self.menus[index].0)?;
            }
            // (the application's menu is the first)
            self.bar.insert(&menu, index + 1)?;
            let shown = (menu, item, actions);
            if index < self.menus.len() {
                self.menus[index] = shown;
            } else {
                self.menus.push(shown);
            }
        }
        Ok(())
    }
}
