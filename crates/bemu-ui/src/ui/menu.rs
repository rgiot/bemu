//! The menu bar: the command registry's menu paths, as nested menus, in the order of the
//! specification.

use super::menu_keys;
use bemu_commands::commands::{self, state, Arg, CommandBus, CommandSpec, CommandTarget, Kind};

/// The menu of the windows open, and of the commands that arrange them.
const WINDOW: &str = "Window";

/// What the Window menu asks.
pub(crate) enum WindowAction {
    Focus(super::window::WindowKey),
    CloseAll,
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
        let mut tops = Vec::new();
        let mut names: Vec<&str> = Vec::new();
        for spec in commands::all().iter().filter(|spec| !commands::absent(spec.id)) {
            // (some commands are only in the palette)
            let Some(&name) = spec.path.first() else { continue };
            if names.contains(&name) {
                continue;
            }
            names.push(name);
            let menu = ui.menu_button((indent(ui), menu_keys::label(ui, 0, name)), |ui| {
                if name == WINDOW {
                    action = window_menu(ui, target, bus, windows);
                } else {
                    level(ui, &spec.path[..1], target, bus);
                }
            });
            menu_keys::note(&menu.response, 0, name, true);
            tops.push(menu.response);
        }
        switch_on_hover(ui.ctx(), &tops);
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
        ui.weak("No window open");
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
    let close = "Close all windows";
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
/// their groups (the specification's `sep` rows, and after a radio group). Returns the
/// buttons of its submenus.
fn level(
    ui: &mut egui::Ui,
    prefix: &[&str],
    target: &dyn CommandTarget,
    bus: &mut CommandBus,
) -> Vec<egui::Response> {
    let mut buttons = Vec::new();
    let depth = prefix.len();
    let mut submenus: Vec<&str> = Vec::new();
    let mut previous_group: Option<&[&str]> = None;
    // no line at the top, nor two in a row
    let mut after_line = true;
    let line = |ui: &mut egui::Ui, after_line: &mut bool| {
        if !*after_line {
            ui.separator();
            *after_line = true;
        }
    };
    for spec in commands::all() {
        if spec.path.len() <= depth || spec.path[..depth] != *prefix || commands::absent(spec.id) {
            continue;
        }
        if commands::SEPARATORS.contains(&(spec.id, depth)) {
            line(ui, &mut after_line);
        }
        if spec.path.len() == depth + 1 {
            // a line between a radio group and what follows
            if previous_group.is_some_and(|g| g != spec.group()) {
                line(ui, &mut after_line);
            }
            previous_group = (spec.kind == Kind::Radio).then(|| spec.group());
            item(ui, spec, target, bus);
            after_line = false;
        } else {
            let name = spec.path[depth];
            if submenus.contains(&name) {
                continue;
            }
            if previous_group.is_some() {
                line(ui, &mut after_line);
            }
            submenus.push(name);
            previous_group = None;
            let menu = ui.menu_button((indent(ui), menu_keys::label(ui, depth, name)), |ui| {
                level(ui, &spec.path[..=depth], target, bus);
            });
            menu_keys::note(&menu.response, depth, name, true);
            buttons.push(menu.response);
            after_line = false;
        }
    }
    buttons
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
    let label = match spec.kind {
        Kind::Input => format!("{}…", spec.label().trim_end_matches('…')),
        _ => spec.label().to_owned(),
    };
    let depth = spec.path.len().saturating_sub(1);
    let text = menu_keys::label(ui, depth, &label);
    let why_not = format!("Not available now\n\n{}", spec.note);
    if spec.kind == Kind::Submenu {
        // the recent discs of a drive, or the disc images of the archive its disc came from:
        // (what the entry shows, its argument, whether it is the disc in the drive)
        let drive = usize::from(spec.id.starts_with("drive-b"));
        let opened_archive = spec.id == name!("open-archive-entry");
        let of_archive = spec.id.ends_with("insert-from-archive") || opened_archive;
        let entries: Vec<(String, String, bool)> = target
            .settings()
            .map(|s| {
                if opened_archive {
                    // the files of the archive `file-open` opened last, and the one open now
                    let held = s.media.archive.as_ref();
                    held.map(|archive| {
                        archive
                            .entries
                            .iter()
                            .enumerate()
                            .map(|(index, e)| {
                                (
                                    format!("{} ({})", e.path, e.kind.name()),
                                    e.path.clone(),
                                    index == archive.current,
                                )
                            })
                            .collect()
                    })
                    .unwrap_or_default()
                } else if of_archive {
                    let current = s.media.archive_disc(drive);
                    s.media.archive_discs[drive]
                        .iter()
                        .map(|e| (e.clone(), e.clone(), current == Some(e.as_str())))
                        .collect()
                } else {
                    s.media.recent_discs[drive]
                        .iter()
                        .map(|p| (p.clone(), p.clone(), false))
                        .collect()
                }
            })
            .unwrap_or_default();
        let response = ui.add_enabled_ui(state.enabled, |ui| {
            ui.menu_button((indent(ui), text), |ui| {
                if entries.is_empty() {
                    ui.weak(if of_archive {
                        "No disc image in the archive"
                    } else {
                        "No recent disc"
                    });
                }
                for (shown, arg, current) in entries {
                    // a long path scrolls under the pointer instead of widening the menu
                    let shown = if of_archive {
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
        let id = match (spec.kind, spec.stop_id) {
            (Kind::StartStop, Some(stop)) if state.checked => stop,
            _ => spec.id,
        };
        bus.push_id(id);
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
