//! The status bar: the machine, its speed, the drives' LEDs. A click on a part of it (the
//! model, the CRTC, the Gate Array, the memory, the expansions, the tape, the cartridge, a
//! drive) opens a menu of its choices: the menus' own items, the recent files first for a
//! medium.

use super::*;
use bemu_commands::commands::{Arg, Command, CommandBus, CommandTarget};

/// A part of the bar that opens a menu: `text`, scrolling under the pointer beyond `max_width`.
fn part(ui: &mut egui::Ui, text: impl Into<String>, strong: bool, max_width: f32) -> egui::Response {
    let marquee = crate::ui::marquee::Marquee::new(text).button().max_width(max_width);
    if strong { marquee.strong() } else { marquee }.show(ui)
}

/// The menu of a part of the bar, opened by a click on it.
fn part_menu(response: &egui::Response, content: impl FnOnce(&mut egui::Ui)) {
    egui::Popup::menu(response)
        .close_behavior(egui::PopupCloseBehavior::CloseOnClickOutside)
        .show(content);
}

/// The recent `files` (the last first): a click runs `id` on the one chosen.
fn recent_files(ui: &mut egui::Ui, bus: &mut CommandBus, id: &str, files: &[String], what: &str) {
    if files.is_empty() {
        ui.weak(format!("No recent {what}"));
    }
    for file in files {
        let clicked = crate::ui::marquee::Marquee::new(short_name(file))
            .button()
            .max_width(380.0)
            .show(ui)
            .on_hover_text(file.as_str())
            .clicked();
        if clicked {
            if let Ok(command) = Command::with_arg(id, Arg::Path(file.into())) {
                bus.push(command);
            }
            ui.close();
        }
    }
    ui.separator();
}

/// The items of the menu at `path` (`["Machine", "CRTC"]`), as the menu bar shows them.
fn items(ui: &mut egui::Ui, path: &[&str], target: &dyn CommandTarget, bus: &mut CommandBus) {
    crate::ui::menu::items(ui, path, target, bus);
}

/// The file name of a path or a name given (`games.zip#side b.dsk` → `side b.dsk`).
fn short_name(name: &str) -> &str {
    let name = name.rsplit(['/', '\\']).next().unwrap_or(name);
    name.rsplit('#').next().unwrap_or(name)
}

/// The status bar of the main window: the machine's configuration, then on the right the drives with their LED,
/// the tape, and whether it runs.
pub(crate) fn status_bar(ui: &mut egui::Ui, target: &dyn CommandTarget, bus: &mut CommandBus) {
    let mb = target.motherboard();
    let settings = target.settings();
    const GREEN: egui::Color32 = egui::Color32::from_rgb(60, 220, 90);
    const RED: egui::Color32 = egui::Color32::from_rgb(230, 60, 60);
    let no_files: &[String] = &[];
    ui.horizontal(|ui| {
        // the machine: each part its menu
        let ram = mb.total_ram_kb();
        let ga = match (mb.ga_plus(), mb.gate_array_type()) {
            (Some(_), _) => "ASIC",
            (None, bemu_chips::ga::GateArrayType::Ga40010) => "GA 40010",
            _ => "GA 40007/8",
        };
        let dot = |ui: &mut egui::Ui| {
            ui.weak("·");
        };
        let model = part(ui, format!("CPC {}", mb.model().name()), false, 160.0)
            .on_hover_text("The machine: a click for the platforms");
        part_menu(&model, |ui| {
            items(ui, &["Machine", "Platform"], target, bus);
            ui.separator();
            ui.menu_button("ROM language", |ui| items(ui, &["Machine", "ROM language"], target, bus));
        });
        dot(ui);
        let crtc_part = part(ui, format!("CRTC {}", mb.crtc_type()), false, 80.0)
            .on_hover_text(format!("{}: a click for the CRTC types", mb.crtc_chip_name()));
        part_menu(&crtc_part, |ui| items(ui, &["Machine", "CRTC"], target, bus));
        dot(ui);
        let ga_part = part(ui, ga, false, 100.0).on_hover_text("The Gate Array: a click for its versions");
        part_menu(&ga_part, |ui| items(ui, &["Machine", "Gate Array"], target, bus));
        dot(ui);
        let ram_part = part(ui, format!("{ram}K"), false, 80.0)
            .on_hover_text(format!("{ram}K of RAM: a click for the memory expansions"));
        part_menu(&ram_part, |ui| items(ui, &["Machine", "Memory expansion"], target, bus));
        dot(ui);
        let mut cards: Vec<&str> = Vec::new();
        #[cfg(feature = "ext-playcity")]
        if mb.has_expansion::<bemu_core::sound_cards::PlayCity>() {
            cards.push("PlayCity");
        }
        if mb.has_expansion::<bemu_core::mice::KempstonMouse>() {
            cards.push("Kempston mouse");
        }
        if let Some(device) = mb.joystick_port() {
            cards.push(device.name());
        }
        #[cfg(feature = "ext-m4")]
        if mb.has_expansion::<bemu_ext_m4::m4::M4Board>() {
            cards.push("M4");
        }
        #[cfg(feature = "ext-albireo")]
        if mb.has_expansion::<bemu_ext_albireo::ch376::Albireo>() {
            cards.push("Albireo");
        }
        #[cfg(feature = "ext-multiface")]
        if mb.has_expansion::<bemu_ext_multiface::multiface::Multiface2>() {
            cards.push("Multiface II");
        }
        #[cfg(feature = "ext-nova")]
        if mb.has_expansion::<bemu_ext_nova::nova::Nova>() {
            cards.push("Nova");
        }
        #[cfg(feature = "ext-dandanator")]
        if mb.has_expansion::<bemu_ext_dandanator::dandanator::Dandanator>() {
            cards.push("Dandanator");
        }
        #[cfg(feature = "ext-booster")]
        if mb.has_expansion::<bemu_ext_booster::booster::Booster>() {
            cards.push("Booster");
        }
        #[cfg(feature = "ext-willy")]
        if mb.has_expansion::<bemu_ext_willy::willy::Opl3Lpt>() {
            cards.push("Willy");
        }
        if mb
            .printer_port()
            .and_then(|port| port.device_as::<bemu_ext_dmp2000::dmp2000::Dmp2000>())
            .is_some()
        {
            cards.push("DMP2000");
        }
        #[cfg(feature = "ext-digiblaster")]
        if mb
            .printer_port()
            .and_then(|port| port.device_as::<bemu_core::sound_cards::Digiblaster>())
            .is_some()
        {
            cards.push("Digiblaster");
        }
        let cards_text = if cards.is_empty() { "no expansion".to_owned() } else { cards.join(", ") };
        let cards_part = part(ui, cards_text, false, (ui.available_width() * 0.3).max(80.0))
            .on_hover_text("The expansions and the joystick port: a click for their menus");
        part_menu(&cards_part, |ui| {
            items(ui, &["Machine", "Expansions"], target, bus);
            ui.separator();
            ui.menu_button("Joystick", |ui| items(ui, &["Machine", "Joystick"], target, bus));
        });
        // a CPC+: its cartridge
        if mb.model().is_plus() {
            crate::ui::widgets::rule(ui);
            let name = settings
                .and_then(|s| s.media.cartridge.as_deref())
                .map(short_name)
                .unwrap_or("system cartridge");
            let cartridge = part(ui, format!("cart: {name}"), false, 200.0)
                .on_hover_text("The cartridge: a click for its menu");
            part_menu(&cartridge, |ui| {
                let recent = settings.map_or(no_files, |s| &s.media.recent_cartridges);
                recent_files(ui, bus, "cartridge-insert", recent, "cartridge");
                items(ui, &["File", "Cartridge"], target, bus);
            });
        }
        // on the right, from the right edge: the recorder, the tape, the drives, then how it runs
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            let motor = mb.ppi().get_data_c_from_pins() & 0x10 != 0;
            if let Some(recorder) = mb.tape_recorder() {
                ui.label(format!("REC {:.1} s", recorder.seconds()));
                led(ui, motor, RED);
            }
            let deck = mb.tape_deck();
            let text = match deck {
                Some(deck) => {
                    let name = settings
                        .and_then(|s| s.media.tape.as_deref())
                        .map(short_name)
                        .unwrap_or("tape");
                    format!(
                        "{name} {:.0}/{:.0} s",
                        deck.position_seconds(),
                        deck.tape().duration_seconds()
                    )
                }
                None => "tape: none".to_owned(),
            };
            let tape = part(ui, text, false, 240.0).on_hover_text("The cassette deck: a click for its menu");
            part_menu(&tape, |ui| {
                let recent = settings.map_or(no_files, |s| &s.media.recent_tapes);
                recent_files(ui, bus, "tape-insert", recent, "tape");
                items(ui, &["File", "Tape"], target, bus);
            });
            led(ui, motor && deck.is_some_and(|deck| deck.playing()), GREEN);
            crate::ui::widgets::rule(ui);
            drive_leds(ui, target, bus);
            crate::ui::widgets::rule(ui);
            let paused = target
                .debugger()
                .map_or(settings.is_some_and(|s| s.paused), |d| d.paused());
            let measured = measured_speed(ui, mb, !paused);
            let state = if target.csl_running() {
                "CSL script".to_owned()
            } else if paused {
                format!("paused at &{:04X}", mb.pc())
            } else {
                let mode = match settings.map(|s| s.speed) {
                    Some(bemu_commands::commands::Speed::Max) => "full speed".to_owned(),
                    Some(bemu_commands::commands::Speed::Factor(f)) if (f - 1.0).abs() > 1e-3 => {
                        format!("target {:.0} %", f * 100.0)
                    }
                    _ => "running".to_owned(),
                };
                match measured {
                    Some(speed) => format!("{mode} · {speed:.0} %"),
                    None => mode,
                }
            };
            let label = ui.label(state);
            if measured.is_some() && !paused {
                label.on_hover_text(
                    "How fast the machine runs: the share of a real CPC's time (4 MHz Z80) it \
                     emulates each second. Under 100 % the emulation does not keep up.",
                );
            }
            // the past kept: said, never kept without the user knowing
            #[cfg(feature = "rewind")]
            if target.debugger().is_some_and(|d| d.rewind().is_some()) {
                crate::ui::widgets::rule(ui);
                past_indicator(ui, target, bus);
            }
            // what draws the CRT: said, so that nobody has to guess whether the GPU is used
            if let Some(renderer) = settings.map(|s| s.crt_renderer.as_str()).filter(|r| !r.is_empty()) {
                crate::ui::widgets::rule(ui);
                ui.label(format!("CRT: {renderer}")).on_hover_text(
                    "What draws the picture: the GPU, or the CPU when Video > GPU acceleration is \
                     off (slower, the same picture on every machine).",
                );
            }
            if let Some(port) = target.debugger().and_then(|d| d.listening_port()) {
                crate::ui::widgets::rule(ui);
                ui.label(format!("debug server :{port}"));
            }
        });
    });
}

/// The machine's past is kept (Debug > History > Keep the past): its icon, lit, and how far
/// back the machine can go; a click for the steps back, and to stop keeping it.
#[cfg(feature = "rewind")]
fn past_indicator(ui: &mut egui::Ui, target: &dyn CommandTarget, bus: &mut CommandBus) {
    const AMBER: egui::Color32 = egui::Color32::from_rgb(240, 170, 40);
    let Some(timeline) = target.debugger().and_then(|d| d.rewind()) else { return };
    let now = target.motherboard().t_state_counter().value();
    let back = timeline.oldest_t_state().map_or(0, |oldest| now.saturating_sub(oldest));
    let seconds = back as f64 / 4_000_000.0;
    let debugger = target.debugger();
    let state = match debugger.and_then(|d| d.back_progress()) {
        Some(progress) => format!("running back {:.0} %", progress * 100.0),
        None if timeline.replays() => format!("replaying, past {seconds:.0} s"),
        None => format!("past {seconds:.0} s"),
    };
    // right to left: the text, then the icon before it
    let text = part(ui, state, false, 160.0);
    let side = ui.text_style_height(&egui::TextStyle::Body);
    let (rect, icon) = ui.allocate_exact_size(egui::vec2(side, side), egui::Sense::click());
    crate::ui::widgets::paint_icon(ui.painter(), rect.shrink(1.0), crate::ui::widgets::Icon::Past, AMBER);
    let replaying = if timeline.replays() {
        " The machine is in its past: a run replays the future kept (the keys as they were \
         pressed), until it reaches the present; a change made to the machine starts another \
         future."
    } else {
        ""
    };
    let tip = format!(
        "The machine's past is kept (Debug > History > Keep the past): the machine can go back \
         {seconds:.1} s. {:.1} MB in {} checkpoints.{replaying} A click for the steps back.",
        timeline.bytes() as f64 / (1 << 20) as f64,
        timeline.len()
    );
    let text = text.on_hover_text(tip.as_str());
    let icon = icon.on_hover_text(tip);
    if icon.clicked() {
        egui::Popup::toggle_id(ui.ctx(), text.id.with("menu"));
    }
    egui::Popup::menu(&text)
        .id(text.id.with("menu"))
        .close_behavior(egui::PopupCloseBehavior::CloseOnClickOutside)
        .show(|ui| {
            items(ui, &["Debug", "Step back"], target, bus);
            ui.separator();
            if ui
                .button("Stop keeping the past")
                .on_hover_text("Forget the machine's past (Debug > History > Keep the past)")
                .clicked()
            {
                if let Ok(command) = Command::new("history-rewind-toggle") {
                    bus.push(command);
                }
                ui.close();
            }
        });
}

/// How fast the machine runs, as the share of real time (a CPC's Z80 does 4 000 000 T-states a
/// second) the T-states it emulated since the last measure stand for, over the last half second or
/// more; `None` until the first measure, and while paused. A check that the emulation (and the
/// rendering that comes with it) keeps up.
fn measured_speed(ui: &egui::Ui, mb: &bemu_core::motherboard::Motherboard, running: bool) -> Option<f64> {
    const WINDOW_S: f64 = 0.5;
    const T_STATES_PER_S: f64 = 4_000_000.0;
    let now = ui.input(|i| i.time);
    let ticks = mb.t_state_counter().value();
    let id = egui::Id::unique("status-measured-speed");
    // when it was last measured, the T-states then, and the speed found
    let (mut t0, mut k0, mut speed): (f64, usize, Option<f64>) =
        ui.data(|d| d.get_temp(id)).unwrap_or((now, ticks, None));
    if ticks < k0 || !running {
        // a reset, or a pause: start again
        (t0, k0, speed) = (now, ticks, None);
    } else if now - t0 >= WINDOW_S {
        speed = Some((ticks - k0) as f64 / ((now - t0) * T_STATES_PER_S) * 100.0);
        (t0, k0) = (now, ticks);
    }
    ui.data_mut(|d| d.insert_temp(id, (t0, k0, speed)));
    if running {
        ui.ctx()
            .request_repaint_after(std::time::Duration::from_secs_f64(WINDOW_S));
    }
    speed
}

/// The drives, right to left (B at the edge): the LED lit while the motor turns for the drive
/// addressed, blinking a moment when its head changes track; the disc's name (bold and `*` once
/// written to).
fn drive_leds(ui: &mut egui::Ui, target: &dyn CommandTarget, bus: &mut CommandBus) {
    use bemu_chips::fdc::FdcDrive;
    const GREEN: egui::Color32 = egui::Color32::from_rgb(60, 220, 90);
    /// How long the LED blinks after a step.
    const BLINK_S: f64 = 0.25;
    let mb = target.motherboard();
    let settings = target.settings();
    let fdc = mb.fdc();
    let now = ui.input(|i| i.time);
    // each drive's track and when it last changed
    let id = egui::Id::unique("status-drive-tracks");
    let mut tracks: [(u8, f64); 2] = ui.data(|d| d.get_temp(id)).unwrap_or([
        (fdc.track(0), f64::NEG_INFINITY),
        (fdc.track(1), f64::NEG_INFINITY),
    ]);
    for (unit, drive) in [(1usize, FdcDrive::B), (0, FdcDrive::A)] {
        let track = fdc.track(unit);
        if track != tracks[unit].0 {
            tracks[unit] = (track, now);
        }
        let stepping = now - tracks[unit].1 < BLINK_S;
        let motor = fdc.motor() && fdc.selected_drive() == unit;
        // blinking: 20 half-periods a second
        let lit = if stepping {
            (now * 20.0) as i64 % 2 == 0
        } else {
            motor
        };
        if stepping {
            ui.ctx().request_repaint();
        }
        let disc = settings
            .and_then(|s| s.media.discs[unit].as_deref())
            .map(short_name);
        let text = match (fdc.has_disk(drive), disc) {
            (true, Some(name)) => name.to_owned(),
            (true, None) => "disc".to_owned(),
            (false, _) => "empty".to_owned(),
        };
        let label = format!("{}: {text}", ["A", "B"][unit]);
        // a long name scrolls under the pointer instead of pushing the bar's other items off
        let response = if fdc.is_modified(drive) {
            part(ui, format!("{label} *"), true, 260.0)
        } else {
            part(ui, label, false, 260.0)
        };
        let letter = ["A", "B"][unit];
        part_menu(&response, |ui| {
            let recent = settings.map_or(&[][..], |s| &s.media.recent_discs[unit][..]);
            let id = format!("drive-{}-insert-recent", letter.to_ascii_lowercase());
            recent_files(ui, bus, &id, recent, "disc");
            items(ui, &["File", &format!("Drive {letter}")], target, bus);
        });
        response.on_hover_text(format!(
            "drive {}: {}, track {}{}",
            ["A", "B"][unit],
            fdc.drive_kind(drive).name(),
            track,
            if fdc.is_modified(drive) {
                ", written to (not saved)"
            } else {
                ""
            }
        ));
        led(ui, lit, GREEN).on_hover_text(if stepping {
            "the head changes track"
        } else if motor {
            "the motor turns"
        } else {
            "idle"
        });
        if unit == 1 {
            ui.add_space(6.0);
        }
    }
    ui.data_mut(|d| d.insert_temp(id, tracks));
}
