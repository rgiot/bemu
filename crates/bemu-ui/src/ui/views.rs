//! The debugger's windows (Debug > Code and memory, Debug > Chips): they show what the debug server's API shows (the
//! same data, see [`DebugServer::inspect`](bemu_debug_server::debug_server::DebugServer::inspect)), and
//! change things through the commands.

use serde_json::Value;

use super::code_views::Link;
use super::widgets;
use super::window::{Cx, ViewWindow, VirtualInput};
use bemu_commands::commands::{self, Arg, CommandBus, CommandTarget, View};
use bemu_input::joystick::{JoystickState, Joysticks};
use bemu_input::keyboard::CpcKey;

/// A JSON value as the windows print it: numbers in hexadecimal.
fn text_of(value: &Value) -> String {
    match value {
        Value::Number(n) => match n.as_u64() {
            Some(n) if n < 0x100 => widgets::fmt::value(n as u8),
            Some(n) if n < 0x10000 => widgets::fmt::value(n as u16),
            _ => n.to_string(),
        },
        Value::String(s) => s.clone(),
        Value::Bool(b) => b.to_string(),
        Value::Null => "-".into(),
        other => other.to_string(),
    }
}

/// An object as a grid of its fields; arrays and objects in it unfold.
pub(super) fn json_grid(ui: &mut egui::Ui, id: &str, value: &Value) {
    match value {
        Value::Object(fields) => {
            widgets::table(id)
                .num_columns(2)
                .show(ui, |ui| {
                    for (key, value) in fields {
                        match value {
                            Value::Object(_) => {
                                ui.label(key);
                                ui.vertical(|ui| json_grid(ui, &format!("{id}.{key}"), value));
                            }
                            Value::Array(items) if items.iter().all(|v| !v.is_object()) => {
                                ui.label(key);
                                let text: Vec<String> = items
                                    .iter()
                                    .map(|v| match v.as_u64() {
                                        Some(n) => format!("{n:02X}"),
                                        None => text_of(v),
                                    })
                                    .collect();
                                ui.add(
                                    egui::Label::new(
                                        egui::RichText::new(text.join(" ")).monospace(),
                                    )
                                    .wrap(),
                                );
                            }
                            Value::Array(items) => {
                                ui.label(key);
                                ui.vertical(|ui| {
                                    for (i, item) in items.iter().enumerate() {
                                        json_grid(ui, &format!("{id}.{key}.{i}"), item);
                                        super::widgets::rule(ui);
                                    }
                                });
                            }
                            _ => {
                                ui.label(key);
                                ui.monospace(text_of(value));
                            }
                        }
                        ui.end_row();
                    }
                });
        }
        Value::Array(items) => {
            for (i, item) in items.iter().enumerate() {
                json_grid(ui, &format!("{id}.{i}"), item);
            }
        }
        other => {
            ui.monospace(text_of(other));
        }
    }
}

/// The breakpoint column of the disassembly: a red dot, or a ring to click (drawn: the fonts
/// have no such glyphs).
pub(crate) fn breakpoint_dot(ui: &mut egui::Ui, marked: bool) -> egui::Response {
    let (rect, response) = ui.allocate_exact_size(egui::vec2(14.0, 14.0), egui::Sense::click());
    let center = rect.center();
    let painter = ui.painter();
    if marked {
        painter.circle_filled(center, 5.0, super::theme::breakpoint(ui.visuals()));
    } else {
        let color = if response.hovered() {
            super::theme::breakpoint(ui.visuals())
        } else {
            ui.visuals().weak_text_color()
        };
        painter.circle_stroke(center, 4.5, egui::Stroke::new(1.0_f32, color));
    }
    response
}

/// An address to click: the disassembly from it (a right click: the memory window there, or a
/// breakpoint on it).
fn address_link(
    ui: &mut egui::Ui,
    text: String,
    address: u16,
    links: &mut Vec<Link>,
    bus: &mut CommandBus,
) {
    address_link_to(ui, text, address, links, bus, false);
}

/// [`address_link`], its click disassembling in a new window (`new`) or the first one.
fn address_link_to(
    ui: &mut egui::Ui,
    text: String,
    address: u16,
    links: &mut Vec<Link>,
    bus: &mut CommandBus,
    new: bool,
) {
    let response = ui
        .add(egui::Link::new(egui::RichText::new(text).monospace()))
        .on_hover_text(if new {
            format!("0x{address:04X}: disassemble in a new window (right click: more)")
        } else {
            format!("0x{address:04X}: disassemble (right click: more)")
        });
    if response.clicked() {
        links.push(Link {
            view: View::Disassembly,
            address,
            new,
        });
    }
    response.context_menu(|ui| {
        if ui.button("Disassemble from here").clicked() {
            links.push(Link {
                view: View::Disassembly,
                address,
                new: false,
            });
            ui.close();
        }
        if ui
            .button("Disassemble from here, in another window")
            .clicked()
        {
            links.push(Link {
                view: View::Disassembly,
                address,
                new: true,
            });
            ui.close();
        }
        if ui.button("Show in the memory window").clicked() {
            links.push(Link {
                view: View::Memory,
                address,
                new: false,
            });
            ui.close();
        }
        if ui.button("Toggle a breakpoint").clicked() {
            bus.push_with(id!("breakpoint-toggle"), Some(Arg::Number(i64::from(address))));
            ui.close();
        }
        if ui.button("Run to here").clicked() {
            bus.push_with(id!("debug-run-to-address"), Some(Arg::Number(i64::from(address))));
            ui.close();
        }
    });
}

/// The CRTC's state as Caprice Forever's CRTC window shows it: the beam's position, VBL and
/// HBL, each counter against the register it counts to, the address it outputs (a button to see
/// it in the memory window), the Gate Array's interrupt counter, the sync counters.
fn crtc_status(
    ui: &mut egui::Ui,
    mb: &bemu_core::motherboard::Motherboard,
    beam: Option<bemu_debug_server::debug_server::Beam>,
    links: &mut Vec<Link>,
) {
    let r = mb.crtc_registers();
    let c = mb.crtc_counters();
    let ma = mb.crtc_vma();
    // the byte the CRTC addresses: its page, its offset, the raster line's 2K block
    let address = ((ma >> 12) & 3) * 0x4000 + ((ma & 0x3ff) << 1) + u16::from(c.vlc & 7) * 0x800;
    let pair = |count: u8, register: u8| format!("0x{count:02X} / 0x{register:02X}");
    widgets::table("crtc-status")
        .show(ui, |ui| {
            ui.label("Beam");
            match beam {
                Some(beam) => ui.monospace(format!(
                    "x {} (NOP {}), line {}",
                    beam.x,
                    beam.x / 16,
                    beam.line
                )),
                None => ui.weak("known while debugging (paused, stepping)"),
            };
            ui.end_row();
            ui.label("Syncs");
            ui.horizontal(|ui| {
                let mut vbl = c.vsync;
                let mut hbl = c.hsync;
                ui.add_enabled(false, egui::Checkbox::new(&mut vbl, "VBL"));
                ui.add_enabled(false, egui::Checkbox::new(&mut hbl, "HBL"));
                if c.in_vertical_adjust {
                    ui.weak("adjust");
                }
            });
            ui.end_row();
            ui.label("Char (C0 / R0)");
            ui.monospace(pair(c.hcc, r[0]));
            ui.end_row();
            ui.label("Line (C4 / R4)");
            ui.monospace(pair(c.vcc, r[4]));
            ui.end_row();
            ui.label("Raster (C9 / R9)");
            ui.monospace(pair(c.vlc, r[9]));
            ui.end_row();
            ui.label("Memory (VMA)");
            ui.horizontal(|ui| {
                ui.monospace(widgets::fmt::address(address))
                    .on_hover_text(format!("MA 0x{ma:04X}, RA {}", c.vlc & 7));
                if ui
                    .small_button("›MEM")
                    .on_hover_text("Show it in the memory window")
                    .clicked()
                {
                    links.push(Link {
                        view: View::Memory,
                        address,
                        new: false,
                    });
                }
            });
            ui.end_row();
            let r52 = mb.ga_r52();
            ui.label("IT (R52)");
            ui.monospace(format!("{r52} (0x{r52:02X})"));
            ui.end_row();
            ui.label("HSync (C3l)");
            ui.monospace(format!("{} (0x{:02X})", c.hsc, c.hsc));
            ui.end_row();
            ui.label("VSync (C3h)");
            ui.monospace(format!("{} (0x{:02X})", c.vsc, c.vsc));
            ui.end_row();
            ui.label("VTA");
            ui.monospace(format!("{} (0x{:02X})", c.vtac, c.vtac));
            ui.end_row();
        });
}

pub(super) fn inspect(target: &dyn CommandTarget, what: &str) -> Value {
    target.debugger().map_or(Value::Null, |debugger| {
        debugger.inspect(what, target.motherboard())
    })
}

/// The run controls at the top of the debugger's windows: run, pause, the steps; the past kept
/// (its switch, off until turned on), the steps back in it, and its timeline bar.
pub(super) fn controls(ui: &mut egui::Ui, target: &dyn CommandTarget, bus: &mut CommandBus) {
    use super::widgets::Icon;
    let run = |ui: &mut egui::Ui, bus: &mut CommandBus| {
        for (id, icon, label) in [
            (name!("debug-run"), Icon::Run, "Run"),
            (name!("debug-pause"), Icon::Pause, "Pause"),
            (name!("debug-step-in"), Icon::Step, "Step in"),
            (name!("debug-step-over"), Icon::StepOver, "Step over"),
            (name!("debug-step-out"), Icon::StepOut, "Step out"),
            (name!("debug-step-frame"), Icon::Frame, "Frame"),
        ] {
            super::widgets::command_icon_button(ui, target, bus, id, icon, label);
        }
    };
    #[cfg(feature = "rewind")]
    two_groups(ui, bus, "run-controls", run, |ui, bus| past_controls(ui, target, bus, PastGrains::Machine));
    #[cfg(not(feature = "rewind"))]
    ui.horizontal_wrapped(|ui| run(ui, bus));
    #[cfg(feature = "rewind")]
    if target.debugger().is_some_and(|d| d.rewind().is_some()) {
        past_bar(ui, target, bus);
    }
    super::widgets::rule(ui);
}

/// Two groups of controls: side by side, a rule between them, when the room allows both, else
/// one under the other. A group is never cut: its buttons stay on one row. Their widths are the
/// ones they had at the last frame (the second group's changes: its bookmarks, a run back's
/// progress), which is what tells whether both fit.
#[cfg(feature = "rewind")]
pub(super) fn two_groups(
    ui: &mut egui::Ui,
    bus: &mut CommandBus,
    salt: &str,
    first: impl FnOnce(&mut egui::Ui, &mut CommandBus),
    second: impl FnOnce(&mut egui::Ui, &mut CommandBus),
) {
    let id = ui.scope_id().with(salt);
    let widths: Option<(f32, f32)> = ui.data(|d| d.get_temp(id));
    let rule = ui.spacing().item_spacing.x * 2.0 + 6.0;
    let room = ui.available_width();
    let one_row = widths.is_none_or(|(a, b)| a + rule + b <= room);
    // a group wider than the window by itself has to wrap: its width is then not the one it
    // would like, the one known is kept
    let group = |ui: &mut egui::Ui,
                 bus: &mut CommandBus,
                 known: Option<f32>,
                 content: &mut dyn FnMut(&mut egui::Ui, &mut CommandBus)| {
        match known.filter(|&width| !one_row && width > room) {
            Some(width) => {
                ui.horizontal_wrapped(|ui| content(ui, bus));
                width
            }
            None => ui.horizontal(|ui| content(ui, bus)).response.rect.width(),
        }
    };
    let (mut first, mut second) = (Some(first), Some(second));
    let mut first = |ui: &mut egui::Ui, bus: &mut CommandBus| (first.take().expect("drawn once"))(ui, bus);
    let mut second = |ui: &mut egui::Ui, bus: &mut CommandBus| (second.take().expect("drawn once"))(ui, bus);
    let (known_a, known_b) = (widths.map(|w| w.0), widths.map(|w| w.1));
    let measured = if one_row {
        ui.horizontal(|ui| {
            let a = group(ui, bus, known_a, &mut first);
            ui.separator();
            (a, group(ui, bus, known_b, &mut second))
        })
        .inner
    } else {
        (group(ui, bus, known_a, &mut first), group(ui, bus, known_b, &mut second))
    };
    if widths != Some(measured) {
        ui.data_mut(|d| d.insert_temp(id, measured));
        // the layout chosen was for other widths: draw again with these
        ui.ctx().request_repaint();
    }
}

/// The steps back a window offers: the machine's (an instruction, a raster line, a frame, a
/// breakpoint) or the BASIC program's (a statement, a line, a BASIC breakpoint).
#[cfg(feature = "rewind")]
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum PastGrains {
    Machine,
    Basic,
}

/// The past kept, after the run controls of a debugger's window: its switch (off until turned
/// on: here, Debug > History > Keep the past, or a configuration saved with it on), then the steps
/// back in the window's own terms, greyed out while the past is not kept.
#[cfg(feature = "rewind")]
pub(super) fn past_controls(
    ui: &mut egui::Ui,
    target: &dyn CommandTarget,
    bus: &mut CommandBus,
    grains: PastGrains,
) {
    use super::widgets::Icon;
    let keeping = target.debugger().is_some_and(|d| d.rewind().is_some());
    {
        // (the rule before the group is `two_groups`')
        let switch = commands::state(id!("history-rewind-toggle"), target);
        let tip = if keeping {
            "The machine's past is kept, to step back in it (a checkpoint each frame and each \
             step). A click forgets it."
        } else {
            "Keep the machine's past from now on, to step back in it (Debug > History > Keep the \
             past). Off until turned on."
        };
        if super::widgets::icon_toggle(ui, Icon::Past, "Keep the past", switch.enabled, keeping)
            .on_hover_text(super::widgets::with_chord(ui.ctx(), name!("history-rewind-toggle"), tip))
            .clicked()
        {
            bus.push_id(id!("history-rewind-toggle"));
        }
        let steps: &[(&str, Icon, &str, &str)] = match grains {
            PastGrains::Machine => &[
                (
                    name!("debug-back-instruction"),
                    Icon::Back,
                    "Back",
                    "Back to the instruction before",
                ),
                (name!("debug-back-line"), Icon::BackLine, "Raster line", "Back a raster line (64 NOPs)"),
                (name!("debug-back-frame"), Icon::BackFrame, "Frame", "Back a frame (19968 NOPs)"),
                (
                    name!("debug-back-breakpoint"),
                    Icon::BackBreakpoint,
                    "Run back",
                    "Run backwards, to where a breakpoint last stopped the machine",
                ),
            ],
            PastGrains::Basic => &[
                (name!("basic-back-statement"), Icon::Back, "Back", "Back to the statement run before"),
                (
                    name!("basic-back-line"),
                    Icon::BackLine,
                    "Line",
                    "Back to the start of the line run before (the start of this one, when in \
                     its middle)",
                ),
                (
                    name!("basic-back-breakpoint"),
                    Icon::BackBreakpoint,
                    "Run back",
                    "Run the program backwards, to where a BASIC breakpoint last stopped it",
                ),
            ],
        };
        for &(id, icon, label, tip) in steps {
            let enabled = commands::state(id, target).enabled;
            // the shortcut of its command, as every button says it
            let tip = super::widgets::with_chord(ui.ctx(), id, tip);
            let tip = if keeping {
                tip
            } else {
                format!("{tip}: the past must be kept first (Keep the past)")
            };
            if super::widgets::icon_button(ui, icon, label, enabled)
                .on_hover_text(tip)
                .clicked()
            {
                bus.push_id(id);
            }
        }
        past_bookmarks(ui, target, bus, keeping);
        // a run back under way: how far it searched, and a way out
        if let Some(progress) = target.debugger().and_then(|d| d.back_progress()) {
            ui.add(
                egui::ProgressBar::new(progress)
                    .desired_width(110.0)
                    .text(format!("running back {:.0} %", progress * 100.0)),
            )
            .on_hover_text(
                "The past is searched for the last stop, the newest first; the stretches where no \
                 breakpoint's address was used are left out",
            );
            super::widgets::command_button(ui, target, bus, name!("debug-back-cancel"), "Give up");
        }
    }
}

/// Pin where the machine is in its past, and the bookmarks pinned: a click on one goes there (on
/// whichever branch it is), its cross forgets it.
#[cfg(feature = "rewind")]
fn past_bookmarks(ui: &mut egui::Ui, target: &dyn CommandTarget, bus: &mut CommandBus, keeping: bool) {
    let pin = commands::state(id!("history-bookmark-add"), target).enabled;
    if ui
        .add_enabled(pin, egui::Button::new("Pin"))
        .on_hover_text(super::widgets::with_chord(ui.ctx(), 
            name!("history-bookmark-add"),
            "Pin where the machine is, to come back to it (a flag on the timeline bar)",
        ))
        .on_disabled_hover_text(if keeping {
            "Pin where the machine is: from its first checkpoint on"
        } else {
            "Pin where the machine is: the past must be kept first (Keep the past)"
        })
        .clicked()
    {
        bus.push_id(id!("history-bookmark-add"));
    }
    let bookmarks = target
        .debugger()
        .and_then(|d| d.rewind())
        .map(|timeline| timeline.bookmarks())
        .unwrap_or_default();
    if bookmarks.is_empty() {
        return;
    }
    let now = target.motherboard().t_state_counter().value();
    ui.menu_button(format!("Bookmarks ({})", bookmarks.len()), |ui| {
        for bookmark in &bookmarks {
            ui.horizontal(|ui| {
                let place = match bookmark.branch {
                    Some(branch) => format!("on branch {branch}"),
                    None if bookmark.t_state <= now => format!("{} back", span_text(now - bookmark.t_state)),
                    None => format!("{} on", span_text(bookmark.t_state - now)),
                };
                if ui
                    .button(&bookmark.name)
                    .on_hover_text(format!("Go there: {place}"))
                    .clicked()
                {
                    bus.push_with(id!("history-bookmark-go"), Some(Arg::Number(bookmark.index as i64)));
                    ui.close();
                }
                ui.weak(place);
                if ui.small_button("×").on_hover_text("Remove the bookmark").clicked() {
                    bus.push_with(id!("history-bookmark-forget"), Some(Arg::Number(bookmark.index as i64)));
                }
            });
        }
    });
}

/// T-states of a second (a 4 MHz Z80).
#[cfg(feature = "rewind")]
const SECOND_T_STATES: usize = 4_000_000;

/// `t_states` as seconds and frames, for the timeline bar.
#[cfg(feature = "rewind")]
fn span_text(t_states: usize) -> String {
    let frames = t_states as f64 / bemu_commands::frame::FRAME_T_STATES as f64;
    format!(
        "{:.2} s, {frames:.1} frames",
        t_states as f64 / SECOND_T_STATES as f64
    )
}

/// The past kept as a bar, the oldest checkpoint on the left, the furthest the machine went on
/// the right (the future a step back left, lighter), the machine marked where it is: a click
/// (or a drag, at its release) goes there. When the past has branches (a change made in the past
/// keeps the future it left), the tree is drawn under it on the same time scale.
#[cfg(feature = "rewind")]
pub(super) fn past_bar(ui: &mut egui::Ui, target: &dyn CommandTarget, bus: &mut CommandBus) {
    let Some(timeline) = target.debugger().and_then(|d| d.rewind()) else { return };
    let now = target.motherboard().t_state_counter().value();
    let (oldest, newest) = match timeline.oldest_t_state().zip(timeline.newest_t_state()) {
        Some((oldest, newest)) => (oldest, newest.max(now)),
        None => {
            ui.weak("The past is kept from the next run on.");
            return;
        }
    };
    let branches = timeline.branches();
    // the time scale: the path kept, and every branch
    let low = branches.iter().map(|b| b.start).chain([oldest]).min().unwrap_or(oldest);
    let high = branches.iter().map(|b| b.end).chain([newest]).max().unwrap_or(newest);
    let span = (high - low).max(1);
    let mut scale = None;
    ui.horizontal(|ui| {
        ui.weak(format!("{:.1} s", (now.saturating_sub(oldest)) as f64 / SECOND_T_STATES as f64))
            .on_hover_text(format!("How far back the machine can go: {}", span_text(now.saturating_sub(oldest))));
        let info = format!(
            "{:.1} MB, {} checkpoints",
            (timeline.bytes() + timeline.branch_bytes()) as f64 / (1 << 20) as f64,
            timeline.len()
        );
        // the room the text after the bar takes
        let info_width = ui
            .painter()
            .layout_no_wrap(info.clone(), egui::TextStyle::Body.resolve(ui.style()), egui::Color32::WHITE)
            .size()
            .x
            + 2.0 * ui.spacing().item_spacing.x;
        let width = (ui.available_width() - info_width).max(80.0);
        let (rect, response) =
            ui.allocate_exact_size(egui::vec2(width, 14.0), egui::Sense::click_and_drag());
        let x_of = |t: usize| rect.left() + rect.width() * ((t.saturating_sub(low)) as f32 / span as f32);
        let t_of = |x: f32| {
            let fraction = ((x - rect.left()) / rect.width()).clamp(0.0, 1.0);
            (low + (fraction as f64 * span as f64).round() as usize).clamp(oldest, newest)
        };
        let visuals = ui.visuals();
        let painter = ui.painter();
        painter.rect_filled(rect, 3.0, visuals.extreme_bg_color);
        let past = egui::Rect::from_x_y_ranges(x_of(oldest)..=x_of(now), rect.y_range());
        painter.rect_filled(past, 3.0, visuals.selection.bg_fill.gamma_multiply(0.55));
        if newest > now {
            // the future left by a step back: replayed by a run, until the machine is changed
            let future = egui::Rect::from_x_y_ranges(x_of(now)..=x_of(newest), rect.y_range());
            painter.rect_filled(future, 3.0, visuals.selection.bg_fill.gamma_multiply(0.2));
        }
        painter.rect_stroke(rect, 3.0, visuals.widgets.noninteractive.bg_stroke, egui::StrokeKind::Inside);
        let marker = x_of(now);
        painter.line_segment(
            [egui::pos2(marker, rect.top() - 2.0), egui::pos2(marker, rect.bottom() + 2.0)],
            egui::Stroke::new(2.5, visuals.strong_text_color()),
        );
        // what happened, and the bookmarks of the path
        let marks = timeline.marks();
        let bookmarks: Vec<_> = timeline.bookmarks().into_iter().filter(|b| b.branch.is_none()).collect();
        let mut drawn = (f32::NAN, 0);
        for mark in &marks {
            let x = x_of(mark.t_state).round();
            if (x, mark.kinds) == drawn {
                continue;
            }
            drawn = (x, mark.kinds);
            draw_mark(painter, ui.visuals(), rect, x, mark.kinds);
        }
        for bookmark in &bookmarks {
            let x = x_of(bookmark.t_state);
            painter.add(egui::Shape::convex_polygon(
                vec![egui::pos2(x, rect.top()), egui::pos2(x + 6.0, rect.top() + 3.0), egui::pos2(x, rect.top() + 6.0)],
                super::theme::bookmark(ui.visuals()),
                egui::Stroke::NONE,
            ));
            painter.line_segment(
                [egui::pos2(x, rect.top()), egui::pos2(x, rect.bottom())],
                egui::Stroke::new(1.0, super::theme::bookmark(ui.visuals())),
            );
        }
        let pointer = response.hover_pos().or(response.interact_pointer_pos());
        if let Some(pos) = pointer {
            let t = t_of(pos.x);
            let x = x_of(t);
            painter.line_segment(
                [egui::pos2(x, rect.top()), egui::pos2(x, rect.bottom())],
                egui::Stroke::new(1.0, visuals.text_color()),
            );
            let mut text = if t <= now {
                format!("Back {}", span_text(now - t))
            } else {
                format!("Forward {} (the future left: a run replays it)", span_text(t - now))
            };
            // what is under the pointer, 3 pixels around
            let near = |at: usize| (x_of(at) - pos.x).abs() <= 3.0;
            for bookmark in bookmarks.iter().filter(|b| near(b.t_state)) {
                text.push_str(&format!("\nBookmark {}", bookmark.name));
            }
            let kinds = marks.iter().filter(|m| near(m.t_state)).fold(0, |kinds, m| kinds | m.kinds);
            for (bit, what) in MARK_TEXTS {
                if kinds & bit != 0 {
                    text.push('\n');
                    text.push_str(what);
                }
            }
            // what the monitor showed then
            let picture = timeline.picture_at(t).map(|(at, pixels)| picture_texture(ui.ctx(), at, pixels));
            response.clone().on_hover_ui(|ui| {
                if let Some(texture) = &picture {
                    ui.add(egui::Image::new(texture).fit_to_exact_size(egui::vec2(
                        2.0 * PICTURE_WIDTH as f32,
                        2.0 * PICTURE_HEIGHT as f32,
                    )));
                }
                ui.label(text);
            });
        }
        if response.clicked() || response.drag_stopped() {
            if let Some(pos) = response.interact_pointer_pos() {
                bus.push_with(id!("debug-back-to"), Some(Arg::Number(t_of(pos.x) as i64)));
            }
        }
        ui.weak(info).on_hover_text(format!(
            "{} of them keep the RAM: beyond the last 10 s, the RAM is kept once a second (the \
             chips' state every time). {} branches. At most {} MB, the branches visited least \
             recently forgotten first beyond, then the oldest past.",
            timeline.whole_len(),
            branches.iter().filter(|b| !b.on_path).count(),
            timeline.budget() >> 20
        ));
        scale = Some((rect.left(), rect.width()));
    });
    if let Some((left, width)) = scale.filter(|_| branches.len() > 1) {
        past_tree(ui, bus, &branches, now, (left, width), (low, span));
    }
    if let Some(scale) = scale {
        past_values(ui, target, bus, timeline, now, scale, (low, span));
    }
}

/// A byte followed over the past ([`past_values`]): what was asked, and its values as last
/// found (made again once a second at most while the past grows).
#[cfg(feature = "rewind")]
#[derive(Clone, Default)]
pub(super) struct Followed {
    pub(super) text: String,
    pub(super) word: bool,
    /// What the values are of: the bank, offset, word, the checkpoints then, and when.
    pub(super) of: Option<(usize, usize, bool, usize, f64)>,
    pub(super) values: std::sync::Arc<Vec<(usize, u16)>>,
}

/// The RAM byte `text` names: Bnn:hhhh (hexadecimal, as [`fmt::bank_address`] writes it), or a
/// CPU address as every field reads one, a symbol too (where a write to it goes now).
#[cfg(feature = "rewind")]
fn ram_byte(
    text: &str,
    machine: &bemu_core::motherboard::Motherboard,
    symbols: Option<&bemu_base::symbols::SymbolTable>,
) -> Option<(usize, usize)> {
    use super::widgets::{parse_number, resolve_address};
    let hex = |text: &str| parse_number(text, 16).and_then(|n| u16::try_from(n).ok()).map(usize::from);
    let text = text.trim();
    if let Some((bank, offset)) = text.strip_prefix(['B', 'b']).and_then(|rest| rest.split_once(':')) {
        return Some((hex(bank)?, hex(offset)?.min(0x3fff)));
    }
    match machine.physical_address_for_write(resolve_address(text, symbols)?) {
        bemu_chips::memory::PhysicalAddress::Ram { bank, offset } => Some((usize::from(bank), usize::from(offset))),
        _ => None,
    }
}

/// A RAM byte (or word) followed over the past, under the bar on its time scale (`x`: its left
/// and width; `t`: the T-state at its left and the span): its value as each checkpoint keeping
/// its bank saw it, as steps. The pointer tells the value; a click goes there.
#[cfg(feature = "rewind")]
fn past_values(
    ui: &mut egui::Ui,
    target: &dyn CommandTarget,
    bus: &mut CommandBus,
    timeline: &bemu_commands::debugger::rewind::Timeline,
    now: usize,
    x: (f32, f32),
    t: (usize, usize),
) {
    let id = egui::Id::unique("past-values");
    let mut followed: Followed = ui.ctx().data(|data| data.get_temp(id)).unwrap_or_default();
    let machine = target.motherboard();
    let symbols = target.debugger().map(|d| d.symbols());
    ui.horizontal(|ui| {
        ui.weak("Follow");
        let valid = followed.text.trim().is_empty() || ram_byte(&followed.text, machine, symbols).is_some();
        super::widgets::checked_field(
            ui,
            &mut followed.text,
            "0xC000, a symbol, B01:0010",
            90.0,
            valid,
            "Not a RAM byte: nothing is followed",
        )
        .on_hover_text(
            "A RAM byte to follow over the past: an address or a symbol (the RAM a write there \
             reaches now) or Bnn:hhhh",
        );
        ui.checkbox(&mut followed.word, "word").on_hover_text("The word there (little-endian)");
    });
    let Some((bank, offset)) = ram_byte(&followed.text, machine, symbols) else {
        ui.ctx().data_mut(|data| data.insert_temp(id, followed));
        return;
    };
    let time = ui.input(|input| input.time);
    let stale = followed.of.is_none_or(|(b, o, w, len, when)| {
        (b, o, w) != (bank, offset, followed.word) || (len != timeline.len() && time - when >= 1.0)
    });
    if stale {
        followed.values = std::sync::Arc::new(timeline.values_over_time(bank, offset, followed.word));
        followed.of = Some((bank, offset, followed.word, timeline.len(), time));
    }
    let values = followed.values.clone();
    ui.ctx().data_mut(|data| data.insert_temp(id, followed.clone()));
    // the value now, from the machine itself
    let banks = machine.ram_banks();
    let present = banks.get(bank).map(|bytes| {
        let low = bytes[offset];
        match bytes.get(offset + 1) {
            Some(&high) if followed.word => u16::from_le_bytes([low, high]),
            _ => u16::from(low),
        }
    });
    let (rect, response) =
        ui.allocate_exact_size(egui::vec2(ui.available_width(), 36.0), egui::Sense::click());
    let x_of = |at: usize| x.0 + x.1 * (at.saturating_sub(t.0) as f32 / t.1 as f32);
    let t_of = |px: f32| t.0 + (((px - x.0) / x.1).clamp(0.0, 1.0) as f64 * t.1 as f64).round() as usize;
    let most = values.iter().map(|&(_, v)| v).chain(present).max().unwrap_or(0).max(1);
    let least = values.iter().map(|&(_, v)| v).chain(present).min().unwrap_or(0).min(most - 1);
    let y_of = |value: u16| {
        rect.bottom() - 3.0 - (rect.height() - 6.0) * f32::from(value - least) / f32::from(most - least)
    };
    let visuals = ui.visuals();
    let painter = ui.painter();
    painter.rect_filled(
        egui::Rect::from_x_y_ranges(x.0..=x.0 + x.1, rect.y_range()),
        2.0,
        visuals.extreme_bg_color,
    );
    let stroke = egui::Stroke::new(1.5, visuals.selection.bg_fill);
    let end = x_of(now);
    for (index, &(at, value)) in values.iter().enumerate() {
        let to = values.get(index + 1).map_or(end, |&(next, _)| x_of(next));
        let from = x_of(at);
        painter.line_segment([egui::pos2(from, y_of(value)), egui::pos2(to, y_of(value))], stroke);
        if let Some(&(_, next)) = values.get(index + 1) {
            painter.line_segment([egui::pos2(to, y_of(value)), egui::pos2(to, y_of(next))], stroke);
        }
    }
    let format = |value: u16| {
        if followed.word {
            format!("0x{value:04X} ({value})")
        } else {
            format!("0x{value:02X} ({value})")
        }
    };
    painter.text(
        egui::pos2(x.0 + 3.0, rect.top() + 1.0),
        egui::Align2::LEFT_TOP,
        format!("max {}", format(most)),
        egui::FontId::monospace(9.0),
        visuals.weak_text_color(),
    );
    let response = match response.hover_pos() {
        Some(pos) => {
            let at = t_of(pos.x);
            let value = values.iter().take_while(|&&(when, _)| when <= at).last().map(|&(_, v)| v);
            let text = match value {
                Some(value) => format!(
                    "B{bank:02X}:{offset:04X}: {} {}. A click goes there.",
                    format(value),
                    if at <= now { format!("{} back", span_text(now - at)) } else { format!("{} on", span_text(at - now)) }
                ),
                None => "Before the past kept".to_owned(),
            };
            response.on_hover_text(format!(
                "{text}\n{} changes kept (a frame apart at most, a second apart in the past thinned){}",
                values.len(),
                present.map_or(String::new(), |v| format!("; now {}", format(v)))
            ))
        }
        None => response,
    };
    if response.clicked() {
        if let Some(pos) = response.interact_pointer_pos() {
            bus.push_with(id!("debug-back-to"), Some(Arg::Number(t_of(pos.x) as i64)));
        }
    }
}

#[cfg(feature = "rewind")]
use bemu_commands::debugger::rewind::{PICTURE_HEIGHT, PICTURE_WIDTH};

/// The texture of the picture kept at `at` (the last one made, kept while it is the one shown).
#[cfg(feature = "rewind")]
fn picture_texture(ctx: &egui::Context, at: usize, pixels: Vec<u8>) -> egui::TextureHandle {
    let id = egui::Id::unique("past-picture");
    if let Some((kept, texture)) = ctx.data(|data| data.get_temp::<(usize, egui::TextureHandle)>(id)) {
        if kept == at {
            return texture;
        }
    }
    let image = egui::ColorImage::from_rgb([PICTURE_WIDTH, PICTURE_HEIGHT], &pixels);
    let texture = ctx.load_texture("past-picture", image, egui::TextureOptions::LINEAR);
    ctx.data_mut(|data| data.insert_temp(id, (at, texture.clone())));
    texture
}

/// A disc written, on the timeline bar.
#[cfg(feature = "rewind")]
const DISC_MARK: egui::Color32 = egui::Color32::from_rgb(0x40, 0x90, 0xf0);

/// The marks, as the timeline bar's tooltip tells them.
#[cfg(feature = "rewind")]
const MARK_TEXTS: [(u8, &str); 3] = {
    use bemu_commands::debugger::rewind::marks::{DISC, EDIT, STOP};
    [
        (STOP, "A breakpoint stopped the machine (red)"),
        (EDIT, "The machine was changed: a key, a poke, a register (orange)"),
        (DISC, "A disc was written (blue)"),
    ]
};

/// A mark on the timeline bar at `x`: a red line for a stop, an orange tick under for a change,
/// a blue one over for a disc written.
#[cfg(feature = "rewind")]
fn draw_mark(painter: &egui::Painter, visuals: &egui::Visuals, rect: egui::Rect, x: f32, kinds: u8) {
    use bemu_commands::debugger::rewind::marks::{DISC, EDIT, STOP};
    if kinds & STOP != 0 {
        painter.line_segment(
            [egui::pos2(x, rect.top()), egui::pos2(x, rect.bottom())],
            egui::Stroke::new(1.5, super::theme::breakpoint(visuals)),
        );
    }
    if kinds & EDIT != 0 {
        painter.line_segment(
            [egui::pos2(x, rect.bottom() - 4.0), egui::pos2(x, rect.bottom())],
            egui::Stroke::new(2.0, super::theme::changed(visuals)),
        );
    }
    if kinds & DISC != 0 {
        painter.line_segment(
            [egui::pos2(x, rect.top()), egui::pos2(x, rect.top() + 4.0)],
            egui::Stroke::new(2.0, DISC_MARK),
        );
    }
}

/// The lanes of the tree of the past: the path the machine is on first, then each branch off it
/// on a lane of its own (one going on from a branch off the path keeps its lane).
#[cfg(feature = "rewind")]
fn tree_lanes(branches: &[bemu_commands::debugger::rewind::Branch]) -> Vec<usize> {
    let mut lanes = vec![0; branches.len()];
    let mut continued = std::collections::HashSet::new();
    let mut next = 1;
    for (index, branch) in branches.iter().enumerate() {
        if branch.on_path {
            continue;
        }
        let parent = branch
            .parent
            .and_then(|parent| branches.iter().position(|b| b.id == parent))
            .filter(|&parent| !branches[parent].on_path);
        lanes[index] = match parent {
            Some(parent) if continued.insert(parent) => lanes[parent],
            _ => {
                next += 1;
                next - 1
            }
        };
    }
    lanes
}

/// The tree of the past, on the bar's time scale (`x`: its left and width; `t`: the T-state at
/// its left and the span): the path the machine is on (lit), the branches below it, each joined
/// to the one it forks from. A click on a branch goes there, at that time; a right click forgets
/// it.
#[cfg(feature = "rewind")]
fn past_tree(
    ui: &mut egui::Ui,
    bus: &mut CommandBus,
    branches: &[bemu_commands::debugger::rewind::Branch],
    now: usize,
    x: (f32, f32),
    t: (usize, usize),
) {
    const ROW: f32 = 8.0;
    const MOST: usize = 12;
    let lanes = tree_lanes(branches);
    let rows = lanes.iter().max().map_or(1, |&most| most + 1).min(MOST);
    let (rect, response) = ui.allocate_exact_size(
        egui::vec2(ui.available_width(), rows as f32 * ROW + 4.0),
        egui::Sense::click(),
    );
    let x_of = |at: usize| x.0 + x.1 * (at.saturating_sub(t.0) as f32 / t.1 as f32);
    let t_of = |px: f32| t.0 + (((px - x.0) / x.1).clamp(0.0, 1.0) as f64 * t.1 as f64).round() as usize;
    let y_of = |lane: usize| rect.top() + 2.0 + lane as f32 * ROW + ROW / 2.0;
    let visuals = ui.visuals();
    let painter = ui.painter();
    let lit = visuals.selection.bg_fill;
    let weak = visuals.weak_text_color();
    for (index, branch) in branches.iter().enumerate() {
        let lane = lanes[index];
        if lane >= MOST {
            continue;
        }
        let (from, to) = (x_of(branch.start), x_of(branch.end).max(x_of(branch.start) + 2.0));
        let colour = if branch.on_path { lit } else { weak };
        painter.line_segment(
            [egui::pos2(from, y_of(lane)), egui::pos2(to, y_of(lane))],
            egui::Stroke::new(if branch.on_path { 3.0 } else { 2.0 }, colour),
        );
        // joined to the branch it forks from
        if let Some(parent) = branch.parent.and_then(|p| branches.iter().position(|b| b.id == p)) {
            let parent_lane = lanes[parent].min(MOST - 1);
            if parent_lane != lane {
                painter.line_segment(
                    [egui::pos2(from, y_of(parent_lane)), egui::pos2(from, y_of(lane))],
                    egui::Stroke::new(1.0, colour),
                );
            }
            painter.circle_filled(egui::pos2(from, y_of(parent_lane)), 2.5, colour);
        }
    }
    let marker = x_of(now);
    painter.line_segment(
        [egui::pos2(marker, rect.top()), egui::pos2(marker, rect.top() + ROW + 2.0)],
        egui::Stroke::new(2.0, visuals.strong_text_color()),
    );
    // the branch under the pointer
    let under = |pos: egui::Pos2| {
        let lane = ((pos.y - rect.top() - 2.0) / ROW).floor().max(0.0) as usize;
        let at = t_of(pos.x);
        branches
            .iter()
            .enumerate()
            .find(|&(index, branch)| lanes[index] == lane && branch.start <= at && at <= branch.end.max(branch.start))
            .map(|(_, branch)| (branch, at))
    };
    let hovered = response.hover_pos().and_then(under);
    let response = match hovered {
        Some((branch, _)) => response.on_hover_text(format!(
            "Branch {}: from {:.2} s to {:.2} s{}. A click goes there, at that time; a right click \
             to forget it.",
            branch.id,
            branch.start as f64 / SECOND_T_STATES as f64,
            branch.end as f64 / SECOND_T_STATES as f64,
            if branch.on_path {
                ", the machine is on it".to_owned()
            } else {
                format!(", {:.1} MB", branch.bytes as f64 / (1 << 20) as f64)
            }
        )),
        None => response.on_hover_text(
            "The tree of the past: a change made in the past (a key, a poke) keeps the future it \
             left as a branch. The machine's path is lit.",
        ),
    };
    if response.clicked() {
        if let Some((branch, at)) = response.interact_pointer_pos().and_then(under) {
            bus.push_with(id!("history-branch-go"), Some(Arg::Text(format!("{}@{at}", branch.id))));
        }
    }
    let menu_id = response.id.with("branch");
    if response.secondary_clicked() {
        let branch = response.interact_pointer_pos().and_then(under).map(|(branch, _)| branch.id);
        ui.ctx().data_mut(|data| data.insert_temp(menu_id, branch));
    }
    response.context_menu(|ui| {
        let branch = ui.ctx().data(|data| data.get_temp::<Option<u32>>(menu_id)).flatten();
        match branch.and_then(|id| branches.iter().find(|b| b.id == id)) {
            Some(branch) if !branch.on_path => {
                if ui.button(format!("Forget branch {}", branch.id)).clicked() {
                    bus.push_with(id!("history-branch-forget"), Some(Arg::Number(i64::from(branch.id))));
                    ui.close();
                }
            }
            Some(_) => {
                ui.weak("The machine is on this branch");
            }
            None => {
                ui.weak("No branch here");
            }
        }
    });
}

/// The Z80's registers, those changed lately lit.
#[derive(Default)]
pub(super) struct Z80 {
    heat: super::chips::RegisterHeat,
}

impl ViewWindow for Z80 {
    fn ui(&mut self, ui: &mut egui::Ui, cx: &mut Cx) {
        let (target, bus, _) = cx.parts();
        let mb = target.motherboard();
        controls(ui, target, bus);
        // the same values as /api/z80
        let z80 = bemu_core::state::z80(mb);
        super::chips::registers(ui, mb, bus, &mut self.heat);
        ui.weak(format!(
            "{}: IM {}, IFF1 {}, IFF2 {}",
            cpclib_dap::inspect::describe_flags(z80.F),
            z80.IM,
            z80.IFF1,
            z80.IFF2
        ));
        super::widgets::rule(ui);
        super::chips::z80(ui, mb, &z80);
        super::widgets::raw_section(ui, target, &["z80"]);
    }
}

pub(super) fn stack(ui: &mut egui::Ui, cx: &mut Cx) {
    let (target, bus, links) = cx.parts();
    let mb = target.motherboard();
    let sp = mb.sp();
    let symbols = target.debugger().map(|d| d.symbols());
    let name = |address: u16| {
        symbols
            .and_then(|s| s.describe(address))
            .unwrap_or_else(|| widgets::fmt::address(address))
    };
    // the calls the stack holds (cpclib-dap's walk: the return addresses after a CALL)
    let stack: Vec<u8> = (0..256u16)
        .map(|i| mb.read_byte(sp.wrapping_add(i)))
        .collect();
    let frames = cpclib_dap::callstack::walk(&stack, |address| Some(mb.read_byte(address)));
    ui.strong(format!("Calls (SP = 0x{sp:04X})"));
    if frames.is_empty() {
        ui.weak("no CALL found on the stack");
    }
    widgets::table("calls").show(ui, |ui| {
        for frame in &frames {
            address_link(ui, name(frame.called), frame.called, links, bus);
            ui.horizontal(|ui| {
                ui.weak("called at");
                address_link(
                    ui,
                    widgets::fmt::address(frame.call_site),
                    frame.call_site,
                    links,
                    bus,
                );
                ui.weak("returns to");
                address_link(
                    ui,
                    widgets::fmt::address(frame.return_address),
                    frame.return_address,
                    links,
                    bus,
                );
            });
            ui.end_row();
        }
    });
    super::widgets::rule(ui);
    ui.strong("Words");
    // the words changed lately (under the same SP), their address lit
    let values: Vec<u32> = (0..16u16)
        .map(|i| u32::from(mb.read_word(sp.wrapping_add(i * 2))))
        .collect();
    let heat = super::heat::watch(ui, "stack-words", u64::from(sp), mb, &values);
    widgets::table("stack").show(ui, |ui| {
        for i in 0..16u16 {
            let at = sp.wrapping_add(i * 2);
            let word = mb.read_word(at);
            ui.label(super::heat::text(
                ui.visuals(),
                egui::RichText::new(widgets::fmt::address(at)).monospace(),
                heat.heat(usize::from(i)),
            ));
            address_link(ui, widgets::fmt::address(word), word, links, bus);
            ui.weak(symbols.and_then(|s| s.describe(word)).unwrap_or_default());
            ui.end_row();
        }
    });
}

/// The width of the CRTC's registers and status side by side.
const CRTC_BESIDE: f32 = 640.0;

/// The CRTC as its window draws it (and the monitor's `io crtc`): its registers, its status
/// with the `beam` given, what the registers make.
pub(super) fn crtc_body(
    ui: &mut egui::Ui,
    mb: &bemu_core::motherboard::Motherboard,
    beam: Option<bemu_debug_server::debug_server::Beam>,
    links: &mut Vec<Link>,
) {
    // side by side, or the status under the registers in a pane too narrow for both
    let beside = !widgets::in_pane(ui) || ui.available_width() >= CRTC_BESIDE;
    let layout = if beside {
        egui::Layout::left_to_right(egui::Align::Min)
    } else {
        egui::Layout::top_down(egui::Align::Min)
    };
    ui.with_layout(layout, |ui| {
        ui.vertical(|ui| {
            ui.strong("Registers");
            super::chips::crtc_registers(ui, mb);
        });
        ui.add_space(if beside { 16.0 } else { 8.0 });
        ui.vertical(|ui| {
            ui.strong("Status");
            crtc_status(ui, mb, beam, links);
        });
    });
    super::widgets::rule(ui);
    ui.scope(|ui| {
        // (a pane has the width it has: the long lines fold)
        if widgets::in_pane(ui) {
            ui.style_mut().wrap_mode = Some(egui::TextWrapMode::Wrap);
        }
        super::chips::crtc(ui, mb);
    });
}

pub(super) fn crtc(ui: &mut egui::Ui, cx: &mut Cx) {
    let (target, _, links) = cx.parts();
    let mb = target.motherboard();
    ui.label(format!(
        "{} ({})",
        mb.crtc_chip_name(),
        mb.crtc_type()
    ));
    crtc_body(ui, mb, target.debugger().and_then(|d| d.beam()), links);
    super::widgets::raw_section(ui, target, &["crtc"]);
}

pub(super) fn gate_array(ui: &mut egui::Ui, cx: &mut Cx) {
    let (target, bus, _) = cx.parts();
    let mb = target.motherboard();
    // a CPC+ has the ASIC (a window left open across a change of model)
    if mb.model().is_plus() {
        super::chips::asic(ui, mb, bus);
    } else {
        super::chips::gate_array(ui, mb, bus);
    }
    super::widgets::raw_section(ui, target, &["ga"]);
}

pub(super) fn psg(ui: &mut egui::Ui, cx: &mut Cx) {
    let target = cx.target;
    let mb = target.motherboard();
    super::psg::show(ui, mb);
    super::widgets::raw_section(ui, target, &["psg"]);
}

/// The FDC, and its drives' discs turning.
#[derive(Default)]
pub(super) struct Fdc {
    discs: [super::chips::DiscView; 2],
}

impl ViewWindow for Fdc {
    fn forget_textures(&mut self) {
        for disc in &mut self.discs {
            disc.forget_textures();
        }
    }
    fn ui(&mut self, ui: &mut egui::Ui, cx: &mut Cx) {
        let target = cx.target;
        super::chips::fdc(ui, target.motherboard(), &mut self.discs);
        super::widgets::raw_section(ui, target, &["fdc"]);
    }
}

pub(super) fn memory_map(ui: &mut egui::Ui, cx: &mut Cx) {
    let target = cx.target;
    let mb = target.motherboard();
    super::chips::memory_map(ui, mb);
    super::widgets::raw_section(ui, target, &["memmap"]);
}

pub(super) fn beam(ui: &mut egui::Ui, cx: &mut Cx) {
    let target = cx.target;
    let mb = target.motherboard();
    super::chips::beam_map(ui, mb);
    super::widgets::raw_section(ui, target, &["beam", "state"]);
}

/// The instructions run: the loops opened by a click (by their first T-state), and where the
/// machine was when "the machine is here" was last brought into view.
#[derive(Default)]
pub(super) struct History {
    opened: std::collections::BTreeSet<usize>,
    here: Option<usize>,
}

impl ViewWindow for History {
    fn save(&self) -> serde_json::Value {
        serde_json::json!({ "opened": self.opened })
    }
    fn load(&mut self, saved: &serde_json::Value) {
        if let Some(opened) = saved["opened"].as_array() {
            self.opened = opened.iter().filter_map(|t| t.as_u64()).map(|t| t as usize).collect();
        }
    }
    fn ui(&mut self, ui: &mut egui::Ui, cx: &mut Cx) {
        history(ui, cx, &mut self.opened, &mut self.here);
    }
}

fn history(
    ui: &mut egui::Ui,
    cx: &mut Cx,
    opened: &mut std::collections::BTreeSet<usize>,
    here_seen: &mut Option<usize>,
) {
    let (target, bus, links) = cx.parts();
    let Some(debugger) = target.debugger() else {
        ui.label("No debugger");
        return;
    };
    let now = target.motherboard().t_state_counter().value();
    let history: Vec<_> = debugger.history_entries().collect();
    // the future a step back left: what a run replays
    let future: Vec<_> = debugger.future().filter(|entry| entry.start >= now).copied().collect();
    let keeps_past = debugger.rewind().is_some_and(|timeline| !timeline.is_empty());
    let symbols = debugger.symbols();
    let name_at = |address: u16| symbols.name_at(address).map(str::to_owned);
    let total: usize = history
        .iter()
        .filter_map(|entry| {
            cpclib_dap::disassemble::decode(entry.pc, &entry.bytes, 1)
                .first()
                .and_then(|i| i.cost)
        })
        .sum();
    // what each instruction did on the bus, where it was traced (by when it started)
    let traced: std::collections::HashMap<usize, &[bemu_core::motherboard::BusAccess]> = history
        .iter()
        .zip(debugger.history_bus())
        .filter(|(_, accesses)| !accesses.is_empty())
        .map(|(entry, accesses)| (entry.start, accesses))
        .collect();
    let mut recording = debugger.records_history();
    let mut tracing = debugger.traces_bus();
    ui.horizontal(|ui| {
        if ui
            .checkbox(&mut recording, "Record")
            .on_hover_text(widgets::with_chord(ui.ctx(), 
                name!("history-record-toggle"),
                "Keep the instructions run even with no breakpoint (Debug > History > Record the history)",
            ))
            .changed()
        {
            bus.push_id(id!("history-record-toggle"));
        }
        if ui
            .checkbox(&mut tracing, "Bus")
            .on_hover_text(widgets::with_chord(ui.ctx(), 
                name!("history-bus-toggle"),
                "Keep what each instruction reads (r), writes (w, and the byte replaced) and its I/O (in, out); int: an interrupt taken after it. Slower (Debug > History > Trace the bus)",
            ))
            .changed()
        {
            bus.push_id(id!("history-bus-toggle"));
        }
    });
    ui.label(format!(
        "The last {} instructions, the newest at the bottom: {total} NOPs (Debug > History > Set history size){}",
        history.len(),
        if future.is_empty() {
            String::new()
        } else {
            format!(", then the {} of the future left (greyed: a run replays them)", future.len())
        }
    ));
    let row = |ui: &mut egui::Ui, entry: &bemu_commands::debugger::RanInstruction, ahead: bool, links: &mut Vec<_>, bus: &mut CommandBus| {
        if let Some(label) = name_at(entry.pc) {
            ui.label(
                egui::RichText::new(format!("{label}:"))
                    .monospace()
                    .color(ui.visuals().warn_fg_color),
            );
            ui.end_row();
        }
        let decoded = cpclib_dap::disassemble::decode(entry.pc, &entry.bytes, 1);
        let (code, cost) = decoded.first().map_or_else(
            || (String::from("?"), String::new()),
            |i| {
                (
                    super::chips::with_labels(&i.text, entry.pc, &entry.bytes, name_at),
                    i.cost.map_or(String::new(), |n| format!("{n}")),
                )
            },
        );
        // when, from the machine: a click goes there (the past kept)
        let nops = (entry.start as i64 - now as i64) / 4;
        let when = egui::RichText::new(format!("{nops:+}")).monospace();
        let when = if ahead { when.weak() } else { when };
        let response = ui.add_enabled(keeps_past, egui::Button::new(when).frame(false).small());
        if response
            .on_hover_text("NOPs from where the machine is: a click goes there")
            .on_disabled_hover_text("NOPs from where the machine is (the past kept, a click goes there)")
            .clicked()
        {
            bus.push_with(id!("debug-back-to"), Some(Arg::Number(entry.start as i64)));
        }
        // each address in a disassembly window of its own
        address_link_to(ui, format!("{:04X}", entry.pc), entry.pc, links, bus, true);
        if ahead {
            ui.label(egui::RichText::new(code).monospace().weak());
        } else {
            let font = egui::TextStyle::Monospace.resolve(ui.style());
            let pieces = super::listing::instruction(ui.visuals(), &code);
            ui.label(super::listing::job(&code, font, ui.visuals().text_color(), &pieces));
        }
        ui.weak(egui::RichText::new(cost).monospace())
            .on_hover_text("NOPs");
        if let Some(accesses) = traced.get(&entry.start) {
            let length = decoded.first().map_or(1, |i| i.bytes.len());
            let told: Vec<String> = bemu_commands::bus_trace::of(entry.pc, &entry.bytes[..length.clamp(1, 4)], accesses)
                .into_iter()
                .map(|(what, access)| what.text(access))
                .collect();
            ui.weak(egui::RichText::new(told.join("  ")).monospace());
        }
        ui.end_row();
    };
    // at least 20 rows tall when there are more: the window sizes to it
    egui::ScrollArea::vertical()
        .max_height(480.0)
        .min_scrolled_height(400.0)
        .stick_to_bottom(future.is_empty())
        .show(ui, |ui| {
            // the loops folded, those opened by a click kept open (by their first T-state)
            let mut rows = |ui: &mut egui::Ui, entries: &[bemu_commands::debugger::RanInstruction], ahead: bool, links: &mut Vec<_>, bus: &mut CommandBus| {
                let pcs: Vec<u16> = entries.iter().map(|entry| entry.pc).collect();
                let mut loops = super::loops::find(&pcs).into_iter().peekable();
                let mut at = 0;
                while at < entries.len() {
                    let Some(found) = loops.next_if(|found| found.start == at) else {
                        row(ui, &entries[at], ahead, links, bus);
                        at += 1;
                        continue;
                    };
                    let end = found.start + found.period * found.passes;
                    let key = entries[at].start;
                    // the first pass, then the others folded (or all, opened)
                    let shown = if opened.contains(&key) { end } else { at + found.period };
                    for entry in &entries[at..shown] {
                        row(ui, entry, ahead, links, bus);
                    }
                    let again = &entries[at + found.period..end];
                    let nops: usize = again.iter().map(|entry| (entry.end - entry.start) / 4).sum();
                    let (low, high) = pcs[at..at + found.period]
                        .iter()
                        .fold((u16::MAX, 0), |(low, high), &pc| (low.min(pc), high.max(pc)));
                    let text = if opened.contains(&key) {
                        format!("fold the loop 0x{low:04X}-0x{high:04X}")
                    } else {
                        format!(
                            "loop 0x{low:04X}-0x{high:04X} again × {} ({} instructions, {nops} NOPs)",
                            found.passes - 1,
                            again.len()
                        )
                    };
                    // under the code
                    ui.label("");
                    ui.label("");
                    let text = egui::RichText::new(text).italics().color(ui.visuals().warn_fg_color);
                    if ui
                        .add(egui::Button::new(text).frame(false).small())
                        .on_hover_text("A loop run again and again: a click shows or folds its passes")
                        .clicked()
                        && !opened.remove(&key)
                    {
                        opened.insert(key);
                    }
                    ui.end_row();
                    at = end;
                }
            };
            widgets::table("history").show(ui, |ui| {
                rows(ui, &history, false, links, bus);
                if !future.is_empty() {
                    let here = ui.strong("— the machine is here —");
                    // brought into view when the machine moved, not each frame (it scrolls)
                    if *here_seen != Some(now) {
                        here.scroll_to_me(Some(egui::Align::Center));
                        *here_seen = Some(now);
                    }
                    ui.end_row();
                    rows(ui, &future, true, links, bus);
                }
            });
            // (a loop that left the history is forgotten)
            let oldest = history.first().or(future.first()).map_or(usize::MAX, |entry| entry.start);
            opened.retain(|start| *start >= oldest);
        });
}

/// bemu's logo, in a texture of the context it is drawn in (made by tools/icons.py).
fn logo(ctx: &egui::Context) -> Option<egui::TextureHandle> {
    let kept = egui::Id::unique("logo");
    if let Some(texture) = ctx.data(|data| data.get_temp(kept)) {
        return Some(texture);
    }
    let picture = image::load_from_memory(include_bytes!("logo.png")).ok()?.to_rgba8();
    let size = [picture.width() as usize, picture.height() as usize];
    let pixels = egui::ColorImage::from_rgba_unmultiplied(size, picture.as_raw());
    let texture = ctx.load_texture("logo", pixels, egui::TextureOptions::LINEAR);
    ctx.data_mut(|data| data.insert_temp(kept, texture.clone()));
    Some(texture)
}

pub(super) fn about(ui: &mut egui::Ui, cx: &mut Cx) {
    if let Some(logo) = logo(ui.ctx()) {
        ui.image(&logo);
    }
    ui.heading(format!("bemu {}", env!("CARGO_PKG_VERSION")));
    ui.label("An Amstrad CPC, CPC+ and GX4000 emulator.");
    ui.label(env!("CARGO_PKG_AUTHORS"));
    ui.label(super::licences::BUILD_LICENCE);
    widgets::command_button(ui, cx.target, cx.bus, name!("help-licences"), "Third-party licences");
}

/// The symbols, filtered by name.
#[derive(Default)]
pub(super) struct Symbols {
    filter: String,
}

impl ViewWindow for Symbols {
    fn save(&self) -> serde_json::Value {
        serde_json::Value::String(self.filter.clone())
    }
    fn load(&mut self, saved: &serde_json::Value) {
        if let Some(text) = saved.as_str() {
            self.filter = text.to_owned();
        }
    }
    fn ui(&mut self, ui: &mut egui::Ui, cx: &mut Cx) {
        let (target, bus, links) = cx.parts();
        let Some(debugger) = target.debugger() else {
            ui.label("No debugger");
            return;
        };
        let mut needle = String::new();
        ui.horizontal(|ui| {
            ui.label("Filter");
            needle = widgets::filter_field(ui, &mut self.filter, "a part of a name");
            widgets::command_button(ui, target, bus, name!("symbols-load"), "Load…");
        });
        let mut any = false;
        widgets::table("symbols").show(ui, |ui| {
            for (name, address) in debugger
                .symbols()
                .iter()
                .filter(|(name, _)| widgets::matches(&needle, name))
                .take(500)
            {
                any = true;
                address_link(ui, widgets::fmt::address(address), address, links, bus);
                ui.label(name);
                ui.end_row();
            }
        });
        if !any && !debugger.symbols().is_empty() {
            widgets::nothing_matches(ui);
        }
    }
}

/// The NOP counters, and a name for a new one.
#[derive(Default)]
pub(super) struct Counters {
    name: String,
    /// The two places timed.
    from: String,
    to: String,
}

impl ViewWindow for Counters {
    fn save(&self) -> serde_json::Value {
        serde_json::json!([self.name, self.from, self.to])
    }
    fn load(&mut self, saved: &serde_json::Value) {
        // (the name alone: as an older bemu kept it)
        let text = |saved: &serde_json::Value| saved.as_str().unwrap_or_default().to_owned();
        self.name = text(if saved.is_string() { saved } else { &saved[0] });
        (self.from, self.to) = (text(&saved[1]), text(&saved[2]));
    }
    fn ui(&mut self, ui: &mut egui::Ui, cx: &mut Cx) {
        let (target, bus, _) = cx.parts();
        let Some(debugger) = target.debugger() else {
            ui.label("No debugger");
            return;
        };
        ui.horizontal(|ui| {
            // Enter in the field, or the button
            ui.label("Name");
            let field = egui::TextEdit::singleline(&mut self.name).desired_width(120.0);
            let entered = widgets::submitted(&ui.add(field));
            let new = ui
                .button("New")
                .on_hover_text(widgets::command_hover(ui.ctx(), name!("counter-new")))
                .clicked();
            if (new || entered) && !self.name.is_empty() {
                bus.push_with(id!("counter-new"), Some(Arg::Text(self.name.clone())));
            }
        });
        ui.horizontal(|ui| {
            ui.label("Time from");
            let place = |text| egui::TextEdit::singleline(text).hint_text("0x4000 or a label").desired_width(110.0);
            let mut entered = widgets::submitted(&ui.add(place(&mut self.from)));
            ui.label("to");
            entered |= widgets::submitted(&ui.add(place(&mut self.to)));
            let hover = widgets::command_hover(ui.ctx(), name!("counter-between"));
            let add = ui.button("Add").on_hover_text(hover).clicked();
            if (add || entered) && !self.from.trim().is_empty() && !self.to.trim().is_empty() {
                let text = format!("{} {} {}", self.from.trim(), self.to.trim(), self.name.trim());
                bus.push_with(id!("counter-between"), Some(Arg::Text(text)));
            }
        });
        widgets::command_checkbox(
            ui,
            target,
            bus,
            name!("vsync-counters-toggle"),
            "Count between VSYNCs",
        );
        if debugger.counts_vsyncs() {
            vsync_counters(ui, debugger);
            widgets::rule(ui);
        }
        let counters = debugger.counters();
        if counters.is_empty() {
            ui.weak("none: name one, or give two places of the program to time the way from one to the other");
            return;
        }
        widgets::table("counters").show(ui, |ui| {
            for title in ["", "NOPs", "times", "last", "least", "most", "mean"] {
                ui.weak(title);
            }
            ui.end_row();
            for (name, nops, running) in counters {
                ui.label(&name);
                ui.monospace(nops.to_string());
                let laps = debugger.laps(&name);
                let shown = [laps.last.to_string(), laps.least.to_string(), laps.most.to_string(), format!("{:.1}", laps.mean())];
                ui.monospace(laps.count.to_string()).on_hover_text("How many times it was started then stopped");
                for text in shown {
                    ui.monospace(if laps.count == 0 { "—".to_owned() } else { text })
                        .on_hover_text("In NOPs: a microsecond each, 64 a line");
                }
                if ui.button(if running { "Stop" } else { "Start" }).clicked() {
                    bus.push_with(id!("counter-toggle"), Some(Arg::Text(name.clone())));
                }
                if ui.button("Reset").clicked() {
                    bus.push_with(id!("counter-reset"), Some(Arg::Text(name.clone())));
                }
                if ui.button("Remove").clicked() {
                    bus.push_with(id!("counter-delete"), Some(Arg::Text(name)));
                }
                ui.end_row();
            }
        });
    }
}

/// The counters reset at each VSYNC, and the last frames, those alike in a row on one line.
fn vsync_counters(ui: &mut egui::Ui, debugger: &bemu_commands::debugger::DebugServer) {
    const FRAMES_SHOWN: usize = 256;
    let (now, frames) = (
        debugger.vsync_elapsed().unwrap_or_default(),
        debugger.vsync_frames(),
    );
    widgets::table("vsync-counters").show(ui, |ui| {
        for (name, value) in [
            ("VSYNC_NOPS_ELAPSED", now.nops),
            ("VSYNC_LINES_ELAPSED", now.lines),
        ] {
            ui.monospace(name);
            ui.monospace(value.to_string());
            ui.end_row();
        }
    });
    if frames.is_empty() {
        ui.weak("no whole frame yet");
        return;
    }
    let mut runs: Vec<(usize, _)> = Vec::new();
    for frame in frames.iter().rev().take(FRAMES_SHOWN) {
        match runs.last_mut() {
            Some((times, last)) if last == frame => *times += 1,
            _ => runs.push((1, *frame)),
        }
    }
    ui.weak("The last frames, the latest first");
    egui::ScrollArea::vertical()
        .id_salt("vsync-frames")
        .max_height(160.0)
        .show(ui, |ui| {
            for (times, frame) in runs {
                ui.monospace(format!("{times:>4} x {}", frame.told()));
            }
        });
}

/// The breakpoints: cpclib's manager, then the list.
#[derive(Default)]
pub(super) struct Breakpoints {
    manager: super::breakpoints::Manager,
    /// The condition of a breakpoint on the VSYNC.
    vsync: String,
}

impl ViewWindow for Breakpoints {
    fn save(&self) -> serde_json::Value {
        self.manager.save()
    }
    fn load(&mut self, saved: &serde_json::Value) {
        self.manager.load(saved);
    }
    fn ui(&mut self, ui: &mut egui::Ui, cx: &mut Cx) {
        let (target, bus, _) = cx.parts();
        let mb = target.motherboard();
        controls(ui, target, bus);
        // the manager (cpclib's VS Code one): its tabs, presets and form
        let symbols = target.debugger().map(|d| d.symbols());
        let resolve = |name: &str| symbols.and_then(|s| s.resolve(name));
        super::breakpoints::show(ui, &mut self.manager, bus, &resolve);
        super::widgets::rule(ui);
        // ACE's BadVBL and BadHBL
        for (id, label) in [
            (name!("breakpoint-bad-vsync-toggle"), "Stop on a bad VSYNC"),
            (name!("breakpoint-bad-hsync-toggle"), "Stop on a bad HSYNC"),
            // (cpcxray's breakpoint on an interrupt)
            (name!("breakpoint-interrupt-toggle"), "Stop on an interrupt"),
        ] {
            super::widgets::command_checkbox(ui, target, bus, id, label);
        }
        // a breakpoint on each VSYNC, or those a condition chooses
        ui.horizontal(|ui| {
            ui.label("At a VSYNC, if");
            ui.add(egui::TextEdit::singleline(&mut self.vsync).hint_text("VSYNC_LINES_LAST <> 312").desired_width(200.0))
                .on_hover_text("Empty: every VSYNC. VSYNC_NOPS_LAST and VSYNC_LINES_LAST: the length of the frame that ends");
            for (command, label, hover) in [
                ("break", "Stop", "Stop there"),
                ("trace", "Trace", "Write each frame's length in the Monitor window, without stopping"),
            ] {
                if ui.button(label).on_hover_text(hover).clicked() {
                    let condition = self.vsync.trim();
                    let line = if condition.is_empty() {
                        format!("{command} vsync")
                    } else {
                        format!("{command} vsync if {condition}")
                    };
                    bus.push_with(id!("monitor-run"), Some(Arg::Text(line)));
                }
            }
        });
        super::widgets::rule(ui);
        if let Some(debugger) = target.debugger() {
            for (index, line) in debugger.vsync_breakpoints() {
                ui.horizontal(|ui| {
                    ui.monospace(line);
                    if ui.small_button("Remove").clicked() {
                        bus.push_with(
                            id!("breakpoint-remove"),
                            Some(Arg::Text(format!("#{index}"))),
                        );
                    }
                });
            }
            let symbols = debugger.symbols();
            ui.strong("Execution");
            let mapped = debugger.exec_breakpoints_mapped(mb);
            widgets::table("exec-bp").show(ui, |ui| {
                for address in &mapped {
                    ui.monospace(widgets::fmt::address(*address));
                    ui.weak(symbols.describe(*address).unwrap_or_default());
                    if ui.small_button("Remove").clicked() {
                        bus.push_with(id!("breakpoint-remove"), Some(Arg::Number(i64::from(*address))));
                    }
                    ui.end_row();
                }
            });
            let hidden = debugger.exec_breakpoint_count().saturating_sub(mapped.len());
            if hidden > 0 {
                ui.weak(format!("{hidden} more in banks or ROMs not paged in now"));
            }
            if debugger.exec_breakpoint_count() == 0 {
                ui.weak("none: click the disassembly's dot column, or Add above");
            }
            let advanced = inspect(target, "breakpoints");
            if let Some(list) = advanced["advanced"].as_array().filter(|l| !l.is_empty()) {
                ui.strong("Memory / I/O");
                widgets::table("advanced-bp").show(ui, |ui| {
                    for breakpoint in list {
                        let index = breakpoint["index"].as_u64().unwrap_or(0);
                        ui.monospace(format!("#{index}"));
                        ui.monospace(super::breakpoints::summary(breakpoint))
                            .on_hover_text(breakpoint.to_string());
                        if ui.small_button("Remove").clicked() {
                            bus.push_with(id!("breakpoint-remove"), Some(Arg::Text(format!("#{index}"))));
                        }
                        ui.end_row();
                    }
                });
            }
        }
        super::widgets::command_button(ui, target, bus, name!("breakpoints-clear"), "Remove all");
        super::widgets::raw_section(ui, target, &["breakpoints", "raster_bp"]);
    }
}

pub(super) fn preferences(ui: &mut egui::Ui, target: &dyn CommandTarget, bus: &mut CommandBus) {
    let Some(settings) = target.settings() else {
        ui.label("No preferences here");
        return;
    };
    egui::Grid::new("preferences")
        .num_columns(2)
        .show(ui, |ui| {
            ui.label("Rendering");
            let renderings = [
                (name!("video-rendering-raw"), "Raw"),
                (name!("video-rendering-lcd"), "LCD"),
                (name!("video-rendering-ctm"), "CTM"),
                (name!("video-rendering-krusty"), "CTM Krusty"),
                (name!("video-rendering-cm14"), "CM14 Krusty"),
                (name!("video-rendering-gt65"), "GT64/65"),
                (name!("video-rendering-mm12"), "MM12"),
                (name!("video-rendering-trinitron"), "Trinitron"),
                (name!("video-rendering-atari"), "Atari"),
                (name!("video-rendering-raw-ctm"), "Raw CTM"),
                (name!("video-rendering-raw-cm14"), "Raw CM14"),
                (name!("video-rendering-raw-gt65"), "Raw GT65"),
                (name!("video-rendering-raw-mm12"), "Raw MM12"),
                (name!("video-rendering-raw-trinitron"), "Raw Trinitron"),
                (name!("video-rendering-raw-atari"), "Raw Atari"),
            ];
            ui.vertical(|ui| {
                for row in renderings.chunks(3) {
                    ui.horizontal(|ui| {
                        for (id, label) in row {
                            super::widgets::command_radio(ui, target, bus, id, label);
                        }
                    });
                }
            });
            ui.end_row();
            ui.label("Curvature");
            let mut curvature = settings.curvature;
            if ui
                .add(egui::Slider::new(&mut curvature, 0.0..=4.0))
                .changed()
            {
                bus.push_with(id!("video-curvature-set"), Some(Arg::Text(curvature.to_string())));
            }
            ui.end_row();
            ui.label("Afterglow");
            let mut afterglow = settings.afterglow;
            if ui
                .add(egui::Slider::new(&mut afterglow, 0.0..=4.0))
                .on_hover_text("How long the phosphors glow once the beam has gone: 0 none, 1 the tube's")
                .changed()
            {
                bus.push_with(id!("video-afterglow-set"), Some(Arg::Text(afterglow.to_string())));
            }
            ui.end_row();
            ui.label("Brightness");
            let mut level = settings.brightness;
            if ui.add(egui::Slider::new(&mut level, -100..=100)).changed() {
                bus.push_with(id!("video-brightness-set"), Some(Arg::Number(i64::from(level))));
            }
            ui.end_row();
            for (label, id, hold) in [
                ("H-hold", name!("video-hhold-set"), settings.hhold),
                ("V-hold", name!("video-vhold-set"), settings.vhold),
            ] {
                ui.label(label);
                let mut hold = hold;
                if ui.add(egui::Slider::new(&mut hold, -100..=100)).changed() {
                    bus.push_with(id, Some(Arg::Number(i64::from(hold))));
                }
                ui.end_row();
            }
            ui.label("Volume");
            let mut volume = settings.volume;
            if ui
                .add(egui::Slider::new(&mut volume, 0..=100).suffix(" %"))
                .changed()
            {
                bus.push_with(id!("audio-volume-set"), Some(Arg::Number(i64::from(volume))));
            }
            ui.end_row();
            ui.label("Keyboard");
            ui.horizontal(|ui| {
                for (id, label) in [
                    (name!("keyboard-mapping-symbolic"), "Symbolic"),
                    (name!("keyboard-mapping-positional"), "Positional"),
                ] {
                    super::widgets::command_radio(ui, target, bus, id, label);
                }
            });
            ui.end_row();
            for (id, label) in [
                (name!("ui-menu-toggle"), "Menu bar"),
                (name!("ui-menu-system-toggle"), "Menus in the Mac's menu bar"),
                (name!("audio-mute-toggle"), "Mute"),
                (name!("discs-save-automatically-toggle"), "Write discs back"),
                (name!("overlay-toggle"), "CRTC / GA overlay"),
                (name!("overlay-interrupts-toggle"), "Interrupts overlay"),
            ]
            .into_iter()
            .filter(|(id, _)| !commands::absent(id))
            {
                ui.label("");
                super::widgets::command_checkbox(ui, target, bus, id, label);
                ui.end_row();
            }
        });
}

/// The drawn joystick's colours: its own (it pictures an object), whatever the visuals.
mod stick_colours {
    use egui::Color32;

    pub(super) const CASE: Color32 = Color32::from_rgb(39, 38, 45);
    pub(super) const RIM: Color32 = Color32::from_rgb(94, 92, 102);
    /// A direction held, the knob while it is moved, a fire button down.
    pub(super) const ACCENT: Color32 = Color32::from_rgb(255, 202, 79);
    pub(super) const KNOB: Color32 = Color32::from_gray(180);
    pub(super) const SHADOW: Color32 = Color32::BLACK;
    pub(super) const FIRE: Color32 = Color32::from_rgb(135, 49, 48);
    pub(super) const FIRE_HOVERED: Color32 = Color32::from_rgb(170, 72, 67);
    pub(super) const FIRE_TEXT: Color32 = Color32::WHITE;
}

/// The drawn keyboard's colours, the website's: a dark case, pale keys with a raised edge, a
/// key held lit.
mod key_colours {
    use egui::Color32;

    pub(super) const CASE: Color32 = Color32::from_rgb(32, 22, 36);
    pub(super) const KEY: Color32 = Color32::from_rgb(207, 205, 199);
    pub(super) const EDGE: Color32 = Color32::from_rgb(141, 139, 134);
    pub(super) const RIM: Color32 = Color32::from_rgb(242, 240, 234);
    pub(super) const TEXT: Color32 = Color32::from_rgb(38, 38, 38);
    pub(super) const LIT: Color32 = Color32::from_rgb(255, 242, 122);
    pub(super) const HOVERED: Color32 = Color32::from_rgb(224, 222, 216);
}

fn joystick_direction(offset: egui::Vec2, dead_zone: f32) -> (i8, i8) {
    if offset.length() <= dead_zone {
        return (0, 0);
    }
    let horizontal = offset.x.abs();
    let vertical = offset.y.abs();
    let x = if horizontal > vertical * 0.414_213_57 {
        if offset.x < 0.0 {
            -1
        } else {
            1
        }
    } else {
        0
    };
    let y = if vertical > horizontal * 0.414_213_57 {
        if offset.y < 0.0 {
            -1
        } else {
            1
        }
    } else {
        0
    };
    (x, y)
}

fn joystick_controls(ui: &mut egui::Ui, capture_id: egui::Id) -> JoystickState {
    let mut stick = JoystickState::default();
    let focused = ui.input(|input| input.focused);
    let (primary_down, primary_pressed, secondary_down) = ui.input(|input| {
        (
            input.pointer.primary_down(),
            input.pointer.button_pressed(egui::PointerButton::Primary),
            input.pointer.secondary_down(),
        )
    });
    ui.horizontal(|ui| {
        let size = egui::vec2(210.0, 210.0);
        let (rect, response) = ui.allocate_exact_size(size, egui::Sense::click_and_drag());
        let center = rect.center();
        let radius = 95.0;
        let dead_zone = 18.0;
        let captured = ui.ctx().data_mut(|data| {
            let captured = focused
                && primary_down
                && (data.get_temp::<bool>(capture_id).unwrap_or(false)
                    || (primary_pressed && response.is_pointer_button_down_on()));
            data.insert_temp(capture_id, captured);
            captured
        });
        let pointer = if captured {
            ui.input(|input| input.pointer.hover_pos())
        } else {
            response.interact_pointer_pos()
        };
        let active = focused && (captured || response.clicked()) && pointer.is_some();
        let offset = if active {
            pointer.map_or(egui::Vec2::ZERO, |pos| pos - center)
        } else {
            egui::Vec2::ZERO
        };
        (stick.x, stick.y) = joystick_direction(offset, dead_zone);
        // Fire 2 (bit 4): the button of a one-button joystick
        stick.fire[1] = active && secondary_down;

        let painter = ui.painter();
        let (case, rim, accent) = (stick_colours::CASE, stick_colours::RIM, stick_colours::ACCENT);
        painter.circle_filled(center, radius, case);
        painter.circle_stroke(center, radius, egui::Stroke::new(3.0_f32, rim));
        painter.circle_stroke(center, dead_zone, egui::Stroke::new(1.0_f32, rim));
        for (dir, selected) in [
            (egui::vec2(0.0, -1.0), stick.y < 0),
            (egui::vec2(1.0, 0.0), stick.x > 0),
            (egui::vec2(0.0, 1.0), stick.y > 0),
            (egui::vec2(-1.0, 0.0), stick.x < 0),
        ] {
            let tip = center + dir * 82.0;
            let base = center + dir * 66.0;
            let side = egui::vec2(-dir.y, dir.x) * 8.0;
            painter.add(egui::Shape::convex_polygon(
                vec![tip, base + side, base - side],
                if selected { accent } else { rim },
                egui::Stroke::NONE,
            ));
        }
        let knob_offset = if offset.length() > radius - 30.0 {
            offset.normalized() * (radius - 30.0)
        } else {
            offset
        };
        let knob = center + knob_offset;
        painter.circle_filled(knob + egui::vec2(0.0, 3.0), 24.0, stick_colours::SHADOW);
        painter.circle_filled(
            knob,
            24.0,
            if active {
                accent
            } else {
                stick_colours::KNOB
            },
        );
        painter.circle_stroke(knob, 24.0, egui::Stroke::new(2.0_f32, rim));

        ui.add_space(16.0);
        ui.vertical(|ui| {
            ui.add_space(10.0);
            ui.label("FIRE");
            ui.add_space(8.0);
            for (index, pressed) in stick.fire.iter_mut().enumerate() {
                let (rect, response) =
                    ui.allocate_exact_size(egui::vec2(150.0, 46.0), egui::Sense::click_and_drag());
                *pressed |= focused
                    && (response.clicked()
                        || (primary_down
                            && response.is_pointer_button_down_on()
                            && response
                                .interact_pointer_pos()
                                .is_some_and(|p| rect.contains(p))));
                let painter = ui.painter();
                painter.rect_filled(
                    rect,
                    egui::CornerRadius::same(18),
                    if *pressed {
                        accent
                    } else if response.hovered() {
                        stick_colours::FIRE_HOVERED
                    } else {
                        stick_colours::FIRE
                    },
                );
                painter.text(
                    rect.center(),
                    egui::Align2::CENTER_CENTER,
                    format!("FIRE {}", index + 1),
                    egui::FontId::proportional(15.0),
                    if *pressed { case } else { stick_colours::FIRE_TEXT },
                );
            }
        });
    });
    stick
}

fn simulated_joystick_controls(ui: &mut egui::Ui, enabled: [bool; 2]) -> Joysticks {
    let mut sticks = [JoystickState::default(); 2];
    ui.horizontal_top(|ui| {
        for (index, enabled) in enabled.into_iter().enumerate() {
            ui.push_id(index, |ui| {
                let capture_id = ui.make_persistent_id("joystick-stick-capture");
                ui.vertical(|ui| {
                    if enabled {
                        ui.strong(format!("Joystick {}", index + 1));
                        sticks[index] = joystick_controls(ui, capture_id);
                    } else {
                        ui.ctx().data_mut(|data| data.remove::<bool>(capture_id));
                    }
                });
            });
        }
    });
    Joysticks {
        joy0: sticks[0],
        joy1: sticks[1],
        more: Default::default(),
    }
}

/// The simulated joystick window: mouse-controlled stick and three fire buttons.
fn simulated_joystick(ui: &mut egui::Ui, target: &dyn CommandTarget, input: &mut VirtualInput) {
    use bemu_input::joystick::JoystickSource;
    let settings = match target.settings() {
        Some(s) => s,
        None => {
            input.joysticks = simulated_joystick_controls(ui, [false, false]);
            ui.label("No settings");
            return;
        }
    };
    let joy1_sim = settings.joystick_2 == JoystickSource::Simulated;
    // with no joystick set to Simulated the window drives joystick 1 (Machine > Joystick changes it)
    let joy0_sim = settings.joystick_1 == JoystickSource::Simulated || !joy1_sim;

    ui.heading("Simulated joystick");
    ui.label("Click or drag the stick. Right-click while holding it for Fire 2.");
    super::widgets::rule(ui);

    input.joysticks = simulated_joystick_controls(ui, [joy0_sim, joy1_sim]);
}

/// The virtual keyboard, scaled to the window while retaining the website keyboard's proportions.
fn keyboard_view(
    ui: &mut egui::Ui,
    target: &dyn CommandTarget,
    input: &mut VirtualInput,
    shift_latched: &mut bool,
) {
    // Reset the virtual keys held this frame; rebuilt below from mouse-over + button down.
    input.keys_held.clear();
    input.ctrl_click = false;

    let mb = target.motherboard();
    let matrix = mb.keyboard();

    ui.heading("Keyboard");
    ui.label("Click a key to press it. Ctrl-click Shift to latch it for the next key.");
    super::widgets::rule(ui);

    // Key widths use quarter-key units so the CPC's uneven modifier widths line up.
    struct K {
        label: &'static str,
        key: CpcKey,
        width: u32,
        rows: u32,
    }

    // Main block from the CPC 6128 layout in bnd_website/emulator/emulator.js.
    macro_rules! key {
        ($label:literal, $key:ident, $width:literal) => {
            Some(K {
                label: $label,
                key: CpcKey::$key,
                width: $width,
                rows: 1,
            })
        };
        ($label:literal, $key:ident, $width:literal, $rows:literal) => {
            Some(K {
                label: $label,
                key: CpcKey::$key,
                width: $width,
                rows: $rows,
            })
        };
    }

    // Each row spans 15 key widths (60 quarter units).
    let rows: [Vec<Option<K>>; 5] = [
        // ESC, digits and editing keys.
        vec![
            key!("ESC", Esc, 4),
            key!("!\n1", Digit1, 4),
            key!("\"\n2", Digit2, 4),
            key!("#\n3", Digit3, 4),
            key!("$\n4", Digit4, 4),
            key!("%\n5", Digit5, 4),
            key!("&\n6", Digit6, 4),
            key!("'\n7", Digit7, 4),
            key!("(\n8", Digit8, 4),
            key!(")\n9", Digit9, 4),
            key!("_\n0", Digit0, 4),
            key!("=\n-", Minus, 4),
            key!("£\n^", Caret, 4),
            key!("CLR", Clr, 4),
            key!("DEL", Del, 4),
        ],
        // Typing row; return occupies two rows.
        vec![
            key!("TAB", Tab, 6),
            key!("Q", Q, 4),
            key!("W", W, 4),
            key!("E", E, 4),
            key!("R", R, 4),
            key!("T", T, 4),
            key!("Y", Y, 4),
            key!("U", U, 4),
            key!("I", I, 4),
            key!("O", O, 4),
            key!("P", P, 4),
            key!("|\n@", At, 4),
            key!("{\n[", OpenBracket, 4),
            key!("RETURN", Return, 6, 2),
        ],
        // Home row.
        vec![
            key!("CAPS\nLOCK", CapsLock, 7),
            key!("A", A, 4),
            key!("S", S, 4),
            key!("D", D, 4),
            key!("F", F, 4),
            key!("G", G, 4),
            key!("H", H, 4),
            key!("J", J, 4),
            key!("K", K, 4),
            key!("L", L, 4),
            key!("*\n:", Colon, 4),
            key!("+\n;", Semicolon, 4),
            key!("}\n]", CloseBracket, 4),
        ],
        // Bottom letter row.
        vec![
            key!("SHIFT", Shift, 9),
            key!("Z", Z, 4),
            key!("X", X, 4),
            key!("C", C, 4),
            key!("V", V, 4),
            key!("B", B, 4),
            key!("N", N, 4),
            key!("M", M, 4),
            key!("<\n,", Comma, 4),
            key!(">\n.", Dot, 4),
            key!("?\n/", Slash, 4),
            key!("`\n\\", Backslash, 4),
            key!("SHIFT", Shift, 7),
        ],
        // Modifiers and space bar.
        vec![
            key!("CONTROL", Control, 9),
            key!("COPY", Copy, 7),
            key!("SPACE", Space, 32),
            key!("ENTER", Return, 12),
        ],
    ];

    let primary_pressed = ui.input(|i| i.pointer.button_pressed(egui::PointerButton::Primary));
    let control_down = ui.input(|i| i.modifiers.ctrl);
    let board_padding = 8.0;
    let blocks_gap = 12.0;
    let row_gap = 3.0;
    let key_height_ratio = 0.74;
    // 18 keys wide: smaller ones in a pane too narrow for them
    let key_width = if widgets::in_pane(ui) {
        ((ui.available_width() - 2.0 * board_padding - blocks_gap) / 18.0).clamp(18.0, 40.0)
    } else {
        40.0
    };
    let key_height = key_width * key_height_ratio;
    let quarter_width = key_width / 4.0;
    let board_size = egui::vec2(
        board_padding * 2.0 + key_width * 18.0 + blocks_gap,
        board_padding * 2.0 + key_height * 5.0 + row_gap * 4.0,
    );
    let (rect, _response) = ui.allocate_exact_size(board_size, egui::Sense::hover());
    let painter = ui.painter();

    use key_colours::{CASE as case, EDGE as key_edge, HOVERED as key_hover, KEY as key_bg, LIT as key_lit, TEXT as key_text};
    painter.rect_filled(rect, egui::CornerRadius::same(8), case);

    if *shift_latched {
        input.keys_held.push(CpcKey::Shift);
    }
    let mut paint_key =
        |key_rect: egui::Rect, key: CpcKey, key_id: u32, label: &str, tall: bool| {
            let response = ui.interact(
                key_rect,
                egui::Id::unique(("virtual-key", key_id)),
                egui::Sense::click_and_drag(),
            );
            let lit = matrix.is_pressed(key) || input.keys_held.contains(&key);
            let hovered = response.hovered();
            let fill = if lit {
                key_lit
            } else if hovered {
                key_hover
            } else {
                key_bg
            };
            painter.rect_filled(
                key_rect.translate(egui::vec2(0.0, 2.0)),
                egui::CornerRadius::same(3),
                key_edge,
            );
            painter.rect_filled(key_rect, egui::CornerRadius::same(3), fill);
            painter.rect_stroke(
                key_rect,
                egui::CornerRadius::same(3),
                egui::Stroke::new(1.0_f32, key_colours::RIM),
                egui::epaint::StrokeKind::Inside,
            );

            let font_size = (key_height * if tall { 0.24 } else { 0.30 }).clamp(7.0, 13.0);
            let text_color = key_text;
            if let Some((dx, dy)) = match label {
                "up" => Some((0.0, -1.0)),
                "down" => Some((0.0, 1.0)),
                "left" => Some((-1.0, 0.0)),
                "right" => Some((1.0, 0.0)),
                _ => None,
            } {
                let center = key_rect.center();
                let scale = key_height * 0.25;
                let tip = egui::pos2(center.x + dx * scale, center.y + dy * scale);
                let shaft_start = egui::pos2(center.x - dx * scale, center.y - dy * scale);
                let wing_a = egui::pos2(
                    tip.x - dx * scale * 0.7 - dy * scale * 0.7,
                    tip.y - dy * scale * 0.7 + dx * scale * 0.7,
                );
                let wing_b = egui::pos2(
                    tip.x - dx * scale * 0.7 + dy * scale * 0.7,
                    tip.y - dy * scale * 0.7 - dx * scale * 0.7,
                );
                let arrow_stroke = egui::Stroke::new(2.0_f32, text_color);
                painter.line_segment([shaft_start, tip], arrow_stroke);
                painter.line_segment([tip, wing_a], arrow_stroke);
                painter.line_segment([tip, wing_b], arrow_stroke);
            } else if let Some((top, bottom)) = label.split_once('\n') {
                let offset = key_height * 0.20;
                painter.text(
                    egui::pos2(key_rect.center().x, key_rect.center().y - offset),
                    egui::Align2::CENTER_CENTER,
                    top,
                    egui::FontId::proportional(font_size),
                    text_color,
                );
                painter.text(
                    egui::pos2(key_rect.center().x, key_rect.center().y + offset),
                    egui::Align2::CENTER_CENTER,
                    bottom,
                    egui::FontId::proportional(font_size),
                    text_color,
                );
            } else {
                painter.text(
                    key_rect.center(),
                    egui::Align2::CENTER_CENTER,
                    label,
                    egui::FontId::proportional(font_size),
                    text_color,
                );
            }

            if primary_pressed && hovered && key == CpcKey::Shift && control_down {
                *shift_latched = !*shift_latched;
                if !*shift_latched {
                    input.keys_held.retain(|held| *held != CpcKey::Shift);
                }
            } else if primary_pressed && hovered && !control_down && *shift_latched {
                *shift_latched = false;
            }

            if response.is_pointer_button_down_on() && key == CpcKey::Shift && control_down {
                input.ctrl_click = true;
            }

            if response.is_pointer_button_down_on() && !(key == CpcKey::Shift && control_down)
                && !input.keys_held.contains(&key) {
                    input.keys_held.push(key);
                }
        };

    let main_left = rect.left() + board_padding;
    let main_top = rect.top() + board_padding;
    let mut key_id = 0;
    for (row_index, row) in rows.iter().enumerate() {
        let mut quarter_column = 0u32;
        for key in row.iter() {
            let Some(k) = key else {
                quarter_column += 4;
                continue;
            };
            let key_rect = egui::Rect::from_min_size(
                egui::pos2(
                    main_left + quarter_column as f32 * quarter_width,
                    main_top + row_index as f32 * (key_height + row_gap),
                ),
                egui::vec2(
                    k.width as f32 * quarter_width - 2.0,
                    k.rows as f32 * key_height + (k.rows - 1) as f32 * row_gap - 2.0,
                ),
            );
            paint_key(key_rect, k.key, key_id, k.label, k.rows > 1);
            key_id += 1;

            quarter_column += k.width;
        }
    }

    let keypad_labels = [
        [
            ("f7", CpcKey::Keypad7),
            ("f8", CpcKey::Keypad8),
            ("f9", CpcKey::Keypad9),
        ],
        [
            ("f4", CpcKey::Keypad4),
            ("f5", CpcKey::Keypad5),
            ("f6", CpcKey::Keypad6),
        ],
        [
            ("f1", CpcKey::Keypad1),
            ("f2", CpcKey::Keypad2),
            ("f3", CpcKey::Keypad3),
        ],
        [
            ("f0", CpcKey::Keypad0),
            ("up", CpcKey::CursorUp),
            (".", CpcKey::KeypadDot),
        ],
        [
            ("left", CpcKey::CursorLeft),
            ("down", CpcKey::CursorDown),
            ("right", CpcKey::CursorRight),
        ],
    ];
    let keypad_left = main_left + key_width * 15.0 + blocks_gap;
    for (row, keys) in keypad_labels.iter().enumerate() {
        for (column, (label, key)) in keys.iter().enumerate() {
            let key_rect = egui::Rect::from_min_size(
                egui::pos2(
                    keypad_left + column as f32 * key_width,
                    main_top + row as f32 * (key_height + row_gap),
                ),
                egui::vec2(key_width - 2.0, key_height - 2.0),
            );
            paint_key(key_rect, *key, key_id, label, false);
            key_id += 1;
        }
    }
    if *shift_latched && !input.keys_held.contains(&CpcKey::Shift) {
        input.keys_held.push(CpcKey::Shift);
    }
}

/// The simulated joysticks: what the window's sticks say goes to the machine (see
/// [`VirtualInput::joysticks`]), released when it closes.
#[derive(Default)]
pub(super) struct Joystick;

impl ViewWindow for Joystick {
    fn ui(&mut self, ui: &mut egui::Ui, cx: &mut Cx) {
        simulated_joystick(ui, cx.target, cx.input);
    }
    fn closed(&mut self, input: &mut VirtualInput) {
        input.joysticks = Joysticks::default();
    }
}

/// The virtual keyboard, and its Shift latched by a Ctrl-click.
#[derive(Default)]
pub(super) struct Keyboard {
    shift_latched: bool,
}

impl ViewWindow for Keyboard {
    fn ui(&mut self, ui: &mut egui::Ui, cx: &mut Cx) {
        keyboard_view(ui, cx.target, cx.input, &mut self.shift_latched);
    }
    /// Its keys are let go (a Shift latched would stay held on the CPC).
    fn closed(&mut self, input: &mut VirtualInput) {
        input.keys_held.clear();
        input.ctrl_click = false;
        self.shift_latched = false;
    }
}

#[cfg(test)]
mod joystick_tests {
    use super::*;

    fn frame(ctx: &egui::Context, events: Vec<egui::Event>, focused: bool) -> JoystickState {
        let input = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(
                egui::Pos2::ZERO,
                egui::vec2(500.0, 300.0),
            )),
            focused,
            events,
            ..Default::default()
        };
        let mut stick = JoystickState::default();
        ctx.run_ui(input, |root| {
            egui::CentralPanel::default()
                .frame(egui::Frame::NONE)
                .show(root, |ui| {
                    stick = joystick_controls(ui, egui::Id::unique("test-stick"))
                });
        })
        .textures_delta
        .clear();
        stick
    }

    fn button(pos: egui::Pos2, pressed: bool) -> egui::Event {
        egui::Event::PointerButton {
            pos,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: egui::Modifiers::NONE,
        }
    }

    fn two_stick_frame(
        ctx: &egui::Context,
        events: Vec<egui::Event>,
        enabled: [bool; 2],
    ) -> (Joysticks, Vec<egui::Pos2>, Vec<egui::Rect>) {
        let input = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(
                egui::Pos2::ZERO,
                egui::vec2(840.0, 340.0),
            )),
            focused: true,
            events,
            ..Default::default()
        };
        let mut sticks = Joysticks::default();
        let mut output = ctx.run_ui(input, |root| {
            egui::CentralPanel::default().show(root, |ui| {
                egui::ScrollArea::both()
                    .auto_shrink([true, true])
                    .show(ui, |ui| {
                        ui.heading("Simulated joystick");
                        ui.label(
                            "Click or drag the stick. Right-click while holding it for Fire 2.",
                        );
                        crate::ui::widgets::rule(ui);
                        sticks = simulated_joystick_controls(ui, enabled);
                    });
            });
        });
        output.textures_delta.clear();
        let centers = output
            .shapes
            .iter()
            .filter_map(|shape| match &shape.shape {
                egui::Shape::Circle(circle)
                    if circle.radius == 95.0 && circle.fill != egui::Color32::TRANSPARENT =>
                {
                    Some(circle.center)
                }
                _ => None,
            })
            .collect();
        let buttons = output
            .shapes
            .iter()
            .filter_map(|shape| match &shape.shape {
                egui::Shape::Rect(rect)
                    if rect.fill == stick_colours::FIRE
                        || rect.fill == stick_colours::FIRE_HOVERED
                        || rect.fill == stick_colours::ACCENT =>
                {
                    assert!(shape.clip_rect.contains(rect.rect.min));
                    assert!(shape.clip_rect.contains(rect.rect.max));
                    Some(rect.rect)
                }
                _ => None,
            })
            .collect();
        (sticks, centers, buttons)
    }

    #[test]
    fn simulated_joysticks_are_visible_and_controlled_independently() {
        let ctx = egui::Context::default();
        let (_, centers, buttons) = two_stick_frame(&ctx, vec![], [true, true]);
        assert_eq!(centers.len(), 2);
        assert_eq!(buttons.len(), 6);
        for center in &centers {
            assert!(center.x >= 95.0 && center.x + 95.0 < 840.0);
            assert!(center.y >= 95.0 && center.y + 95.0 < 340.0);
        }
        assert!(centers[1].x - centers[0].x > 210.0);

        let left = centers[0] + egui::vec2(-70.0, 0.0);
        let (sticks, _, _) = two_stick_frame(
            &ctx,
            vec![egui::Event::PointerMoved(left), button(left, true)],
            [true, true],
        );
        assert_eq!(sticks.joy0.direction(), Some((-1, 0)));
        assert_eq!(sticks.joy1, JoystickState::default());
        two_stick_frame(&ctx, vec![button(left, false)], [true, true]);
        two_stick_frame(&ctx, vec![], [true, true]);

        let right = centers[1] + egui::vec2(70.0, 0.0);
        let (sticks, _, _) = two_stick_frame(
            &ctx,
            vec![egui::Event::PointerMoved(right), button(right, true)],
            [true, true],
        );
        assert_eq!(sticks.joy0, JoystickState::default());
        assert_eq!(sticks.joy1.direction(), Some((1, 0)));
        let (sticks, _, _) = two_stick_frame(&ctx, vec![], [true, false]);
        assert_eq!(sticks, Joysticks::default());
        let (sticks, _, _) = two_stick_frame(&ctx, vec![], [true, true]);
        assert_eq!(sticks, Joysticks::default());
        two_stick_frame(&ctx, vec![button(right, false)], [true, true]);
        two_stick_frame(&ctx, vec![], [true, true]);
        let fire = buttons[4].center();
        let (sticks, _, _) = two_stick_frame(
            &ctx,
            vec![egui::Event::PointerMoved(fire), button(fire, true)],
            [true, true],
        );
        assert_eq!(sticks.joy0, JoystickState::default());
        assert_eq!(sticks.joy1.fire, [false, true, false]);
    }

    #[test]
    fn second_simulated_joystick_works_when_first_is_disabled() {
        let ctx = egui::Context::default();
        let (_, centers, _) = two_stick_frame(&ctx, vec![], [false, true]);
        assert_eq!(centers.len(), 1);
        let up = centers[0] + egui::vec2(0.0, -70.0);
        let (sticks, _, _) = two_stick_frame(
            &ctx,
            vec![egui::Event::PointerMoved(up), button(up, true)],
            [false, true],
        );
        assert_eq!(sticks.joy0, JoystickState::default());
        assert_eq!(sticks.joy1.direction(), Some((0, -1)));
    }

    #[test]
    fn joystick_drag_tracks_direction_and_releases() {
        let ctx = egui::Context::default();
        let center = egui::pos2(105.0, 105.0);
        frame(&ctx, vec![], true);
        let stick = frame(
            &ctx,
            vec![egui::Event::PointerMoved(center), button(center, true)],
            true,
        );
        assert_eq!((stick.x, stick.y), (0, 0));
        let diagonal = egui::pos2(175.0, 35.0);
        let stick = frame(&ctx, vec![egui::Event::PointerMoved(diagonal)], true);
        assert_eq!((stick.x, stick.y), (1, -1));
        let stick = frame(
            &ctx,
            vec![egui::Event::PointerButton {
                pos: diagonal,
                button: egui::PointerButton::Secondary,
                pressed: true,
                modifiers: egui::Modifiers::NONE,
            }],
            true,
        );
        assert_eq!((stick.x, stick.y), (1, -1));
        assert!(stick.fire[1]);
        let stick = frame(
            &ctx,
            vec![egui::Event::PointerButton {
                pos: diagonal,
                button: egui::PointerButton::Secondary,
                pressed: false,
                modifiers: egui::Modifiers::NONE,
            }],
            true,
        );
        assert!(!stick.fire[1]);
        let outside = egui::pos2(300.0, 105.0);
        let stick = frame(&ctx, vec![egui::Event::PointerMoved(outside)], true);
        assert_eq!((stick.x, stick.y), (1, 0));
        let stick = frame(&ctx, vec![button(outside, false)], true);
        assert_eq!((stick.x, stick.y), (0, 0));
    }

    #[test]
    fn joystick_direction_has_dead_zone_and_eight_sectors() {
        assert_eq!(joystick_direction(egui::vec2(4.0, -4.0), 18.0), (0, 0));
        for (offset, direction) in [
            ((0.0, -70.0), (0, -1)),
            ((70.0, -70.0), (1, -1)),
            ((70.0, 0.0), (1, 0)),
            ((70.0, 70.0), (1, 1)),
            ((0.0, 70.0), (0, 1)),
            ((-70.0, 70.0), (-1, 1)),
            ((-70.0, 0.0), (-1, 0)),
            ((-70.0, -70.0), (-1, -1)),
        ] {
            assert_eq!(
                joystick_direction(egui::vec2(offset.0, offset.1), 18.0),
                direction
            );
        }
    }

    #[test]
    fn joystick_quick_click_and_focus_loss_are_momentary() {
        let ctx = egui::Context::default();
        let up = egui::pos2(105.0, 35.0);
        frame(&ctx, vec![], true);
        let stick = frame(
            &ctx,
            vec![
                egui::Event::PointerMoved(up),
                button(up, true),
                button(up, false),
            ],
            true,
        );
        assert_eq!((stick.x, stick.y), (0, -1));
        assert_eq!(frame(&ctx, vec![], true).direction(), None);
        let stick = frame(&ctx, vec![button(up, true)], true);
        assert_eq!((stick.x, stick.y), (0, -1));
        assert_eq!(frame(&ctx, vec![], false), JoystickState::default());
    }

    #[test]
    fn joystick_fire_button_is_momentary() {
        let ctx = egui::Context::default();
        let fire = egui::pos2(315.0, 60.0);
        frame(&ctx, vec![], true);
        let stick = frame(
            &ctx,
            vec![egui::Event::PointerMoved(fire), button(fire, true)],
            true,
        );
        assert_eq!(stick.fire, [true, false, false]);
        let stick = frame(&ctx, vec![button(fire, false)], true);
        assert_eq!(stick.fire, [true, false, false]);
        assert_eq!(frame(&ctx, vec![], true).fire, [false; 3]);
    }
}
