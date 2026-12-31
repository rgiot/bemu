//! The menu bar: the command registry's menu paths, as nested menus, in the order of the
//! specification.

use super::menu_keys;
use bemu_commands::commands::{self, state, Arg, CommandBus, CommandSpec, CommandTarget, Kind};

/// The menu of the windows open, and of the commands that arrange them.
const WINDOW: &str = "Window";

/// What the Window menu asks.
#[derive(Clone, Debug, PartialEq)]
pub enum WindowAction {
    Focus(super::window::WindowKey),
    CloseAll,
}

const NO_WINDOW: &str = "No window open";
const CLOSE_ALL: &str = "Close all windows";

/// What an item of a menu of the system does: [`super::Gui::run_menu`].
#[derive(Clone, Debug, PartialEq)]
pub enum MenuAction {
    Command(&'static str, Option<String>),
    Window(WindowAction),
}

/// The menus as data, for the menu bar of a system that has one (macOS): the same as [`bar`]'s.
#[derive(Clone, Debug, PartialEq)]
pub enum SystemItem {
    Line,
    /// `action`: `None` for a text (always greyed out).
    Item { label: String, shortcut: Option<String>, checked: bool, enabled: bool, action: Option<MenuAction> },
    Menu { label: String, enabled: bool, items: Vec<SystemItem> },
}

/// A line of a menu of the registry.
enum Entry {
    Line,
    Command(&'static CommandSpec),
    /// A submenu: its path.
    Menu(&'static [&'static str]),
}

/// The names of the bar's menus.
fn tops() -> Vec<&'static [&'static str]> {
    let mut tops: Vec<&'static [&'static str]> = Vec::new();
    for spec in commands::all().iter().filter(|spec| !commands::absent(spec.id)) {
        // (some commands are only in the palette)
        if !spec.path.is_empty() && !tops.contains(&&spec.path[..1]) {
            tops.push(&spec.path[..1]);
        }
    }
    tops
}

/// The menus of the bar, for a system's own: `windows` as [`bar`]'s.
pub(super) fn system(
    ctx: &egui::Context,
    target: &dyn CommandTarget,
    windows: &[(super::window::WindowKey, String)],
) -> Vec<SystemItem> {
    tops()
        .into_iter()
        .map(|top| {
            let mut items = Vec::new();
            let plain = |label: &str, action| SystemItem::Item {
                label: label.to_owned(),
                shortcut: None,
                checked: false,
                enabled: true,
                action,
            };
            if top[0] == WINDOW {
                if windows.is_empty() {
                    items.push(plain(NO_WINDOW, None));
                }
                for (key, title) in windows {
                    items.push(plain(title, Some(MenuAction::Window(WindowAction::Focus(*key)))));
                }
                items.push(SystemItem::Line);
                items.extend(system_level(ctx, top, target));
                let close = (!windows.is_empty()).then_some(MenuAction::Window(WindowAction::CloseAll));
                items.push(plain(CLOSE_ALL, close));
            } else {
                items = system_level(ctx, top, target);
            }
            SystemItem::Menu { label: top[0].to_owned(), enabled: true, items }
        })
        .collect()
}

fn system_level(ctx: &egui::Context, prefix: &[&str], target: &dyn CommandTarget) -> Vec<SystemItem> {
    entries(prefix)
        .into_iter()
        .map(|entry| match entry {
            Entry::Line => SystemItem::Line,
            Entry::Menu(path) => SystemItem::Menu {
                label: path[path.len() - 1].to_owned(),
                enabled: true,
                items: system_level(ctx, path, target),
            },
            Entry::Command(spec) => {
                let state = state(spec.id, target);
                if spec.kind == Kind::Submenu {
                    let choices = choices(spec, target);
                    let mut items: Vec<SystemItem> = Vec::new();
                    if choices.is_empty() {
                        items.push(SystemItem::Item {
                            label: none_of(spec).to_owned(),
                            shortcut: None,
                            checked: false,
                            enabled: false,
                            action: None,
                        });
                    }
                    items.extend(choices.into_iter().map(|(label, arg, checked)| SystemItem::Item {
                        label,
                        shortcut: None,
                        checked,
                        enabled: true,
                        action: Some(MenuAction::Command(spec.id, Some(arg))),
                    }));
                    return SystemItem::Menu { label: label(spec), enabled: state.enabled, items };
                }
                SystemItem::Item {
                    label: label(spec),
                    shortcut: super::widgets::chord(ctx, spec.id),
                    checked: state.checked && matches!(spec.kind, Kind::Toggle | Kind::StartStop | Kind::Radio),
                    enabled: state.enabled,
                    action: Some(MenuAction::Command(run(spec, state.checked), None)),
                }
            }
        })
        .collect()
}

/// The menu bar: the registry's menus, then Window (the windows open, `windows`: their key and
/// title).
pub fn bar(
    ui: &mut egui::Ui,
    target: &dyn CommandTarget,
    bus: &mut CommandBus,
    windows: &[(super::window::WindowKey, String)],
) -> Option<WindowAction> {
    let mut action = None;
    menu_keys::begin(ui.ctx());
    egui::MenuBar::new().ui(ui, |ui| {
        let mut buttons = Vec::new();
        for top in tops() {
            let name = top[0];
            let menu = ui.menu_button((indent(ui), menu_keys::label(ui, 0, name)), |ui| {
                if name == WINDOW {
                    action = window_menu(ui, target, bus, windows);
                } else {
                    level(ui, top, target, bus);
                }
            });
            menu_keys::note(&menu.response, 0, name, true);
            buttons.push(menu.response);
        }
        switch_on_hover(ui.ctx(), &buttons);
    });
    menu_keys::end(ui.ctx());
    action
}

/// The Window menu: the windows open, then the commands that arrange them.
fn window_menu(
    ui: &mut egui::Ui,
    target: &dyn CommandTarget,
    bus: &mut CommandBus,
    windows: &[(super::window::WindowKey, String)],
) -> Option<WindowAction> {
    let mut action = None;
    if windows.is_empty() {
        ui.weak(NO_WINDOW);
    }
    for (key, title) in windows {
        let window = ui
            .add(egui::Button::new((indent(ui), menu_keys::label(ui, 1, title))))
            .on_hover_text("Bring it to the front (shown again if minimised)");
        menu_keys::note(&window, 1, title, false);
        if window.clicked() {
            action = Some(WindowAction::Focus(*key));
            ui.close();
        }
    }
    ui.separator();
    level(ui, &[WINDOW], target, bus);
    let close = CLOSE_ALL;
    let button = egui::Button::new((indent(ui), menu_keys::label(ui, 1, close)));
    let button = ui.add_enabled(!windows.is_empty(), button);
    menu_keys::note(&button, 1, close, false);
    if button.clicked() {
        action = Some(WindowAction::CloseAll);
        ui.close();
    }
    action
}

/// One menu of the bar open, the pointer on another's title opens that one (as menu bars do):
/// egui's opens only on a click.
fn switch_on_hover(ctx: &egui::Context, tops: &[egui::Response]) {
    let popup = |response: &egui::Response| egui::Popup::default_response_id(response);
    let any_open = tops
        .iter()
        .any(|top| egui::Popup::is_id_open(ctx, popup(top)));
    if let Some(hovered) = tops.iter().find(|top| top.hovered()) {
        if any_open && !egui::Popup::is_id_open(ctx, popup(hovered)) {
            egui::Popup::open_id(ctx, popup(hovered));
            ctx.request_repaint();
        }
    }
}

/// The items and submenus under `prefix`, as they first come in the registry, a line between
/// their groups (the specification's `sep` rows, and after a radio group).
fn entries(prefix: &[&str]) -> Vec<Entry> {
    let mut entries: Vec<Entry> = Vec::new();
    let depth = prefix.len();
    let mut previous_group: Option<&[&str]> = None;
    // no line at the top, nor two in a row
    let line = |entries: &mut Vec<Entry>| {
        if !matches!(entries.last(), None | Some(Entry::Line)) {
            entries.push(Entry::Line);
        }
    };
    for spec in commands::all() {
        if spec.path.len() <= depth || spec.path[..depth] != *prefix || commands::absent(spec.id) {
            continue;
        }
        if commands::SEPARATORS.contains(&(spec.id, depth)) {
            line(&mut entries);
        }
        if spec.path.len() == depth + 1 {
            // a line between a radio group and what follows
            if previous_group.is_some_and(|g| g != spec.group()) {
                line(&mut entries);
            }
            previous_group = (spec.kind == Kind::Radio).then(|| spec.group());
            entries.push(Entry::Command(spec));
        } else {
            let path = &spec.path[..=depth];
            if entries.iter().any(|entry| matches!(entry, Entry::Menu(menu) if *menu == path)) {
                continue;
            }
            if previous_group.is_some() {
                line(&mut entries);
            }
            previous_group = None;
            entries.push(Entry::Menu(path));
        }
    }
    entries
}

/// The menu at `prefix`.
fn level(ui: &mut egui::Ui, prefix: &[&str], target: &dyn CommandTarget, bus: &mut CommandBus) {
    let depth = prefix.len();
    for entry in entries(prefix) {
        match entry {
            Entry::Line => {
                ui.separator();
            }
            Entry::Command(spec) => item(ui, spec, target, bus),
            Entry::Menu(path) => {
                let name = path[depth];
                let menu = ui.menu_button((indent(ui), menu_keys::label(ui, depth, name)), |ui| {
                    level(ui, path, target, bus);
                });
                menu_keys::note(&menu.response, depth, name, true);
            }
        }
    }
}

/// What the item of `spec` says.
fn label(spec: &CommandSpec) -> String {
    match spec.kind {
        Kind::Input => format!("{}…", spec.label().trim_end_matches('…')),
        _ => spec.label().to_owned(),
    }
}

/// The command a click on the item of `spec` runs, `checked` as it is.
fn run(spec: &CommandSpec, checked: bool) -> &'static str {
    match (spec.kind, spec.stop_id) {
        (Kind::StartStop, Some(stop)) if checked => stop,
        _ => spec.id,
    }
}

/// Whether the submenu of `spec` lists the disc images of an archive.
fn of_archive(spec: &CommandSpec) -> bool {
    spec.id.ends_with("insert-from-archive") || spec.id == name!("open-archive-entry")
}

/// Whether one of the entries of the submenu of `spec` is the one in the machine.
fn has_current(spec: &CommandSpec) -> bool {
    of_archive(spec) || spec.id == name!("cro-group")
}

/// What the submenu of `spec` says when it has nothing.
fn none_of(spec: &CommandSpec) -> &'static str {
    if of_archive(spec) {
        "No disc image in the archive"
    } else if spec.id == name!("cro-group") {
        "No CRO opened"
    } else {
        "No recent disc"
    }
}

/// The recent discs of a drive, or the disc images of the archive its disc came from: what the
/// entry shows, its argument, whether it is the disc in the drive.
fn choices(spec: &CommandSpec, target: &dyn CommandTarget) -> Vec<(String, String, bool)> {
    let Some(s) = target.settings() else { return Vec::new() };
    let drive = usize::from(spec.id.starts_with("drive-b"));
    if spec.id == name!("cro-group") {
        let groups = s.media.cro.as_ref().map(|cro| cro.groups(target.motherboard()));
        groups.unwrap_or_default().into_iter().map(|(number, what, current)| (what, number, current)).collect()
    } else if spec.id == name!("open-archive-entry") {
        // the files of the archive `file-open` opened last, and the one open now
        let Some(archive) = &s.media.archive else { return Vec::new() };
        let entries = archive.entries.iter().enumerate();
        entries
            .map(|(index, e)| (format!("{} ({})", e.path, e.kind.name()), e.path.clone(), index == archive.current))
            .collect()
    } else if of_archive(spec) {
        let current = s.media.archive_disc(drive);
        s.media.archive_discs[drive].iter().map(|e| (e.clone(), e.clone(), current == Some(e.as_str()))).collect()
    } else {
        s.media.recent_discs[drive].iter().map(|p| (p.clone(), p.clone(), false)).collect()
    }
}

/// The menu item of the command `id`, as its menu shows it (nothing for a command this build
/// has not): for the status bar's menus.
pub(crate) fn one(ui: &mut egui::Ui, id: &str, target: &dyn CommandTarget, bus: &mut CommandBus) {
    if let Some(spec) = commands::spec(id).filter(|spec| !commands::absent(spec.id)) {
        item(ui, spec, target, bus);
    }
}

/// The items and submenus of the menu at `path` (`["Machine", "CRTC"]`), as the bar shows
/// them: for the status bar's menus.
pub(crate) fn items(ui: &mut egui::Ui, path: &[&str], target: &dyn CommandTarget, bus: &mut CommandBus) {
    level(ui, path, target, bus);
}

/// A blank as wide as a check box less the button's padding: a plain item's text starts where a
/// check box's or a radio button's does.
fn indent(ui: &egui::Ui) -> egui::Atom<'static> {
    let spacing = ui.spacing();
    let width = (spacing.icon_width - spacing.button_padding.x).max(0.0);
    egui::Atom::custom(egui::IdSalt::new("menu-indent"), egui::vec2(width, 0.0))
}

fn hover(spec: &CommandSpec) -> String {
    let mut text = spec.aim.to_owned();
    if !spec.note.is_empty() {
        text.push_str("\n\n");
        text.push_str(spec.note);
    }
    text.push_str(&format!("\n\n{}", spec.id));
    text
}

/// The label of a check box or a radio button of a menu, its shortcut at the right as a plain
/// item's is.
fn with_shortcut(label: egui::WidgetText, shortcut: Option<String>) -> egui::Atoms<'static> {
    let mut atoms = egui::Atoms::new(label);
    if let Some(shortcut) = shortcut {
        atoms.push_right(egui::Atom::grow());
        atoms.push_right(egui::RichText::new(shortcut).weak());
    }
    atoms
}

fn item(
    ui: &mut egui::Ui,
    spec: &'static CommandSpec,
    target: &dyn CommandTarget,
    bus: &mut CommandBus,
) {
    let state = state(spec.id, target);
    let label = label(spec);
    let depth = spec.path.len().saturating_sub(1);
    let text = menu_keys::label(ui, depth, &label);
    let why_not = format!("Not available now\n\n{}", spec.note);
    if spec.kind == Kind::Submenu {
        let (entries, has_current) = (choices(spec, target), has_current(spec));
        let response = ui.add_enabled_ui(state.enabled, |ui| {
            ui.menu_button((indent(ui), text), |ui| {
                if entries.is_empty() {
                    ui.weak(none_of(spec));
                }
                for (shown, arg, current) in entries {
                    // a long path scrolls under the pointer instead of widening the menu
                    let shown = if has_current {
                        format!("{} {shown}", if current { "[x]" } else { "[ ]" })
                    } else {
                        shown
                    };
                    let clicked = crate::ui::marquee::Marquee::new(shown)
                        .button()
                        .max_width(380.0)
                        .show(ui)
                        .clicked();
                    if clicked {
                        bus.push_with(spec.id, Some(Arg::Text(arg)));
                        ui.close();
                    }
                }
            })
            .response
        });
        menu_keys::note(&response.inner, depth, &label, true);
        response
            .response
            .on_hover_text(hover(spec))
            .on_disabled_hover_text(why_not);
        return;
    }
    let shortcut = super::widgets::chord(ui.ctx(), spec.id);
    let response = match spec.kind {
        Kind::Toggle | Kind::StartStop => {
            let mut checked = state.checked;
            ui.add_enabled(
                state.enabled,
                egui::Checkbox::new(&mut checked, with_shortcut(text, shortcut)),
            )
        }
        Kind::Radio => ui.add_enabled(
            state.enabled,
            egui::RadioButton::new(state.checked, with_shortcut(text, shortcut)),
        ),
        _ => {
            let mut button = egui::Button::new((indent(ui), text));
            if let Some(shortcut) = shortcut {
                button = button.shortcut_text(shortcut);
            }
            ui.add_enabled(state.enabled, button)
        }
    };
    menu_keys::note(&response, depth, &label, false);
    let clicked = response.clicked();
    if spec.kind == Kind::Input && state.enabled && response.hovered() {
        if let Some(extensions) = commands::file_picker(spec.id) {
            super::hover_file(ui.ctx(), spec.id, extensions, response.rect);
        }
    }
    response
        .on_hover_text(hover(spec))
        .on_disabled_hover_text(why_not);
    if clicked {
        bus.push_id(run(spec, state.checked));
        ui.close();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// One frame of a bar of two menus, the pointer's events given: the menus' buttons.
    fn bar_frame(ctx: &egui::Context, events: Vec<egui::Event>) -> Vec<egui::Response> {
        let raw = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(
                egui::Pos2::ZERO,
                egui::vec2(400.0, 300.0),
            )),
            events,
            ..Default::default()
        };
        let mut tops = Vec::new();
        ctx.run_ui(raw, |root| {
            egui::Panel::top("bar").show(root, |ui| {
                egui::MenuBar::new().ui(ui, |ui| {
                    for name in ["File", "Machine"] {
                        tops.push(ui.menu_button(name, |ui| ui.label(name)).response);
                    }
                    switch_on_hover(ui.ctx(), &tops);
                });
            });
        })
        .textures_delta
        .clear();
        tops
    }

    /// A check box and a radio button of a menu show their shortcut, as a plain item does.
    #[test]
    fn a_toggle_and_a_radio_show_their_shortcut() {
        let text = with_shortcut("Fullscreen".into(), Some("F5".to_owned()));
        assert_eq!(text.text().unwrap_or_default(), "Fullscreen F5");
        assert_eq!(with_shortcut("Fullscreen".into(), None).text().unwrap_or_default(), "Fullscreen");
    }

    #[test]
    fn a_menu_open_the_pointer_on_another_opens_it() {
        let ctx = egui::Context::default();
        let tops = bar_frame(&ctx, Vec::new());
        let (file, machine) = (tops[0].rect.center(), tops[1].rect.center());
        let popup = |top: &egui::Response| egui::Popup::default_response_id(top);
        let (file_menu, machine_menu) = (popup(&tops[0]), popup(&tops[1]));

        // the pointer alone opens nothing
        bar_frame(&ctx, vec![egui::Event::PointerMoved(machine)]);
        bar_frame(&ctx, Vec::new());
        assert!(!egui::Popup::is_id_open(&ctx, machine_menu));

        let press = |pressed| egui::Event::PointerButton {
            pos: file,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: egui::Modifiers::NONE,
        };
        bar_frame(&ctx, vec![egui::Event::PointerMoved(file), press(true)]);
        bar_frame(&ctx, vec![press(false)]);
        assert!(egui::Popup::is_id_open(&ctx, file_menu));

        bar_frame(&ctx, vec![egui::Event::PointerMoved(machine)]);
        bar_frame(&ctx, Vec::new());
        assert!(egui::Popup::is_id_open(&ctx, machine_menu));
        assert!(!egui::Popup::is_id_open(&ctx, file_menu));
    }
}
