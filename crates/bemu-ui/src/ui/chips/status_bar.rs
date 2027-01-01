//! The status bar: the machine, its speed, the drives' LEDs, the tape and its keys, the monitor,
//! the sound, the joysticks, what is recorded. A click on a part of it (the model, the CRTC, the
//! Gate Array, the memory, the expansions, the tape, the cartridge, a drive, the speed, the
//! monitor, the sound, the joysticks) opens a menu of its choices: the menus' own items, the recent files first for a
//! medium.

use super::step_share::StepShare;
use super::*;
use bemu_commands::commands::{Arg, CommandBus, CommandTarget};

/// A part of the bar that opens a menu: `text`, scrolling all the time beyond `max_width` (a
/// name longer than its place is read without the pointer on it).
fn part(ui: &mut egui::Ui, text: impl Into<String>, strong: bool, max_width: f32) -> egui::Response {
    let marquee = crate::ui::marquee::Marquee::new(text).button().max_width(max_width).always(true);
    if strong { marquee.strong() } else { marquee }.show(ui)
}

/// The share of the bar each medium has (the drives A and B, the tape, the cartridge), whatever
/// is in it: a name longer than its slot scrolls there.
const SLOT: f32 = 0.08;
/// A slot is never narrower (a small window), in points: some of the name is seen.
const SLOT_LEAST: f32 = 80.0;

/// The slot of a medium, `width` wide whatever `content` shows.
fn slot<R>(ui: &mut egui::Ui, width: f32, content: impl FnOnce(&mut egui::Ui) -> R) -> R {
    let (rect, _) = ui.allocate_exact_size(
        egui::vec2(width, ui.available_height()),
        egui::Sense::hover(),
    );
    let mut inside = ui.new_child(
        egui::UiBuilder::new()
            .max_rect(rect)
            .layout(egui::Layout::left_to_right(egui::Align::Center)),
    );
    inside.shrink_clip_rect(rect);
    inside.spacing_mut().item_spacing.x = 4.0;
    content(&mut inside)
}

/// The name of what is in a slot, in the room left there: a part of the bar that opens a menu.
fn slot_name(ui: &mut egui::Ui, text: impl Into<String>, strong: bool) -> egui::Response {
    let width = ui.available_width().max(0.0);
    let marquee = crate::ui::marquee::Marquee::new(text)
        .button()
        .width(width)
        .always(true);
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
            bus.push_with(id, Some(Arg::Path(file.into())));
            ui.close();
        }
    }
    ui.separator();
}

/// The menu item of the command `id`, as its menu shows it.
fn one(ui: &mut egui::Ui, id: &str, target: &dyn CommandTarget, bus: &mut CommandBus) {
    crate::ui::menu::one(ui, id, target, bus);
}

/// The width of the widest of `samples`: a part that shows figures keeps it, so that it does not
/// push its neighbours about when they change.
fn widest(ui: &egui::Ui, samples: &[&str]) -> f32 {
    let font = egui::TextStyle::Body.resolve(ui.style());
    samples
        .iter()
        .map(|sample| {
            ui.painter()
                .layout_no_wrap((*sample).to_owned(), font.clone(), egui::Color32::PLACEHOLDER)
                .size()
                .x
        })
        .fold(0.0, f32::max)
        // the padding of a part (a Marquee as a button), and a point for the rounding
        + 2.0 * 6.0
        + 1.0
}

/// How many notches the wheel turned over `response` this frame (up: positive). A trackpad's
/// fine movement is added up until it makes a notch.
fn wheel(ui: &egui::Ui, response: &egui::Response) -> i32 {
    if !response.hovered() {
        return 0;
    }
    let moved: f32 = ui.input(|i| {
        i.events
            .iter()
            .map(|event| match event {
                egui::Event::MouseWheel { unit: egui::MouseWheelUnit::Point, delta, .. } => delta.y / 40.0,
                egui::Event::MouseWheel { delta, .. } => delta.y,
                _ => 0.0,
            })
            .sum()
    });
    if moved == 0.0 {
        return 0;
    }
    let id = response.id.with("wheel");
    let turned = ui.data(|d| d.get_temp::<f32>(id)).unwrap_or(0.0) + moved;
    let notches = turned.trunc();
    ui.data_mut(|d| d.insert_temp(id, turned - notches));
    (notches as i32).clamp(-5, 5)
}

/// Minutes and seconds: `03:07`.
fn clock(seconds: f64) -> String {
    let seconds = seconds.max(0.0) as u64;
    format!("{:02}:{:02}", seconds / 60, seconds % 60)
}

/// The items of the menu at `path` (`["Machine", "CRTC"]`), as the menu bar shows them.
fn items(ui: &mut egui::Ui, path: &[&str], target: &dyn CommandTarget, bus: &mut CommandBus) {
    crate::ui::menu::items(ui, path, target, bus);
}

/// The file name of a path or a name given, without its folders; a file of an archive keeps the
/// archive's name before it (`/discs/games.zip#sides/side b.dsk` → `games.zip#side b.dsk`), so
/// that two discs of the same name in two archives are told apart.
fn short_name(name: &str) -> String {
    let file = |path: &str| path.rsplit(['/', '\\']).next().unwrap_or(path).to_owned();
    match name.split_once('#') {
        Some((archive, entry)) => format!("{}#{}", file(archive), file(entry)),
        None => file(name),
    }
}

/// Where the interface is told whether the host's pointer is captured for the CPC's mouse.
pub(crate) fn pointer_captured_id() -> egui::Id {
    egui::Id::unique("pointer captured")
}

/// The status bar of the main window: the machine's configuration, then on the right the drives with their LED,
/// the tape, and whether it runs.
pub(crate) fn status_bar(ui: &mut egui::Ui, target: &dyn CommandTarget, bus: &mut CommandBus) {
    let mb = target.motherboard();
    let settings = target.settings();
    ui.horizontal(|ui| {
        // The right side first (the media, the speed, the monitor: what changes while the machine
        // runs), in the room it needs; the machine's description then takes what is left and is
        // cut there, so that neither is ever drawn over the other.
        let full = ui.available_rect_before_wrap();
        // a window too narrow for everything: shorter names
        let narrow = full.width() < 1500.0;
        let mut right_ui = ui.new_child(
            egui::UiBuilder::new()
                .max_rect(full)
                .layout(egui::Layout::right_to_left(egui::Align::Center)),
        );
        {
            let ui = &mut right_ui;
            let width = (full.width() * SLOT).max(SLOT_LEAST);
            slot(ui, width, |ui| cartridge_slot(ui, target, bus));
            crate::ui::widgets::rule(ui);
            slot(ui, width, |ui| tape_slot(ui, target, bus));
            crate::ui::widgets::rule(ui);
            drive_slots(ui, target, bus, width);
            crate::ui::widgets::rule(ui);
            speed_part(ui, target, bus);
            crate::ui::widgets::rule(ui);
            precision_part(ui, target, bus);
            // the past kept: said, never kept without the user knowing
            #[cfg(feature = "rewind")]
            if target.debugger().is_some_and(|d| d.rewind().is_some()) {
                crate::ui::widgets::rule(ui);
                past_indicator(ui, target, bus);
            }
            if let Some(settings) = settings {
                crate::ui::widgets::rule(ui);
                monitor_part(ui, settings, target, bus, narrow);
                crate::ui::widgets::rule(ui);
                sound_part(ui, settings, target, bus);
                crate::ui::widgets::rule(ui);
                joystick_part(ui, settings, target, bus, narrow);
                skipped_part(ui, settings, target, bus);
            }
            recordings(ui, target, bus);
            typing_part(ui, target, bus);
            if let Some(port) = target.debugger().and_then(|d| d.listening_port()) {
                crate::ui::widgets::rule(ui);
                ui.label(format!("debug server :{port}"));
            }
        }
        let right = right_ui.min_rect();
        let left = egui::Rect::from_min_max(
            full.min,
            egui::pos2((right.left() - 8.0).max(full.left()), full.max.y),
        );
        let mut left_ui = ui.new_child(
            egui::UiBuilder::new()
                .max_rect(left)
                .layout(egui::Layout::left_to_right(egui::Align::Center)),
        );
        left_ui.shrink_clip_rect(left);
        {
            let ui = &mut left_ui;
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
        let language = mb.keyboard_layout().code();
        let model = part(ui, format!("CPC {} {language}", mb.model().name()), false, 180.0)
            .on_hover_text(
                "The machine and the language of its ROMs: a click for the platforms, the languages and how \
                 the host's keyboard is mapped to the CPC's",
            );
        part_menu(&model, |ui| {
            items(ui, &["Machine", "Platform"], target, bus);
            ui.separator();
            ui.menu_button("ROM language", |ui| items(ui, &["Machine", "ROM language"], target, bus));
            // how the host's keys are given to that keyboard
            ui.menu_button("Keyboard", |ui| items(ui, &["Machine", "Keyboard"], target, bus));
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
        if mb.wants_relative_pointer() {
            let captured = ui.data(|data| data.get_temp(pointer_captured_id())).unwrap_or(false);
            let text = if captured { "mouse: Ctrl+Alt frees it" } else { "mouse: click the screen" };
            part(ui, text.to_owned(), captured, 170.0).on_hover_text(
                "The CPC's mouse follows this computer's while its pointer is captured: a click on the CPC's screen \
                 captures it, Ctrl+left Alt gives it back",
            );
            dot(ui);
        }
        // (each card says its name: Willy's two are one)
        let mut cards: Vec<&str> = mb.expansion_port().map(|port| port.names()).unwrap_or_default();
        if let Some(device) = mb.joystick_port() {
            cards.push(device.name());
        }
        #[cfg(feature = "ext-c4cpc")]
        if mb.cartridge_device::<bemu_ext_c4cpc::c4cpc::C4Cpc>().is_some() {
            cards.push("C4CPC");
        }
        #[cfg(feature = "ext-picogx")]
        if mb.cartridge_device::<bemu_ext_picogx::picogx::PicoGx>().is_some() {
            cards.push("PicoGX");
        }
        #[cfg(feature = "ext-gotek")]
        if mb.fdc().device_names().next().is_some() {
            cards.push("Gotek");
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
        let cards_part = part(ui, cards_text, false, ui.available_width().max(40.0))
            .on_hover_text("The expansions: a click for their menu (the joysticks have their own part, on the right)");
        part_menu(&cards_part, |ui| items(ui, &["Machine", "Expansions"], target, bus));
        }
        ui.allocate_rect(full, egui::Sense::hover());
    });
}

/// The cassette deck: its light, its keys, the tape's name with its block and its counter; what is
/// recorded, while it is.
fn tape_slot(ui: &mut egui::Ui, target: &dyn CommandTarget, bus: &mut CommandBus) {
    let mb = target.motherboard();
    let settings = target.settings();
    let (green, red) = (theme::led_on(ui.visuals()), theme::led_rec(ui.visuals()));
    let motor = mb.ppi().get_data_c_from_pins() & 0x10 != 0;
    let (deck, recorder) = (mb.tape_deck(), mb.tape_recorder());
    if recorder.is_some() {
        led(ui, motor, red).on_hover_text("lit while the tape is recorded: the motor is on");
    } else {
        led(ui, motor && deck.is_some_and(|deck| deck.playing()), green)
            .on_hover_text("lit while the tape runs: PLAY down and the motor on");
    }
    if let Some(deck) = deck {
        // the deck's keys: rewind, and PLAY or STOP
        let (icon, id, tip) = if deck.playing() {
            (
                crate::ui::widgets::Icon::Pause,
                name!("tape-stop"),
                "STOP: the tape stops",
            )
        } else {
            (
                crate::ui::widgets::Icon::Run,
                name!("tape-play"),
                "PLAY: the tape runs when the CPC starts the motor",
            )
        };
        for (icon, id, tip) in [
            (
                crate::ui::widgets::Icon::BackBreakpoint,
                name!("tape-rewind"),
                "Rewind the tape to its start",
            ),
            (icon, id, tip),
        ] {
            if key(ui, icon)
                .on_hover_text(crate::ui::widgets::with_chord(ui.ctx(), id, tip))
                .clicked()
            {
                bus.push_id(id);
            }
        }
    }
    let text = match (recorder, deck) {
        (Some(recorder), _) => format!("REC {:.1} s", recorder.seconds()),
        (None, Some(deck)) => {
            let name = settings
                .and_then(|s| s.media.tape.as_deref())
                .map(short_name)
                .unwrap_or_else(|| "tape".to_owned());
            // the block under the head, among the tape's
            let blocks = deck.tape().blocks().len();
            let block = match deck.block() {
                Some(block) => format!(" [{}/{blocks}]", block + 1),
                None if blocks > 0 => format!(" [–/{blocks}]"),
                None => String::new(),
            };
            // the counter, of a fixed width
            format!(
                "{name}{block} {}/{}",
                clock(deck.position_seconds()),
                clock(deck.tape().duration_seconds())
            )
        }
        (None, None) => "tape: empty".to_owned(),
    };
    let tape = slot_name(ui, text, false);
    if let Some(deck) = deck {
        // the wheel winds the tape, 5 s a notch; the right button is PLAY or STOP
        let notches = wheel(ui, &tape);
        if notches != 0 {
            let to = (deck.position_seconds() - 5.0 * f64::from(notches)).max(0.0);
            bus.push_with(id!("tape-seek"), Some(Arg::Text(format!("{to:.1}"))));
        }
        if tape.secondary_clicked() {
            bus.push_id(if deck.playing() {
                name!("tape-stop")
            } else {
                name!("tape-play")
            });
        }
    }
    let block = deck
        .and_then(|deck| Some(&deck.tape().blocks()[deck.block()?].label))
        .map(|label| format!(" Under the head: {label}."))
        .unwrap_or_default();
    let tape = tape.on_hover_text(format!(
        "The cassette deck: the block under the head among the tape's, and its counter.{block} A click \
         for its menu (the blocks, winding), the wheel winds the tape, the right button is PLAY or STOP."
    ));
    part_menu(&tape, |ui| {
        if let Some(deck) = deck {
            // the counter: drag it to wind the tape
            let duration = deck.tape().duration_seconds();
            let mut position = deck.position_seconds();
            ui.spacing_mut().slider_width = 220.0;
            let slider = egui::Slider::new(&mut position, 0.0..=duration.max(0.1))
                .custom_formatter(|seconds, _| clock(seconds))
                .clamping(egui::SliderClamping::Always);
            if ui
                .add(slider)
                .on_hover_text("Where the tape is: drag to wind it")
                .changed()
            {
                bus.push_with(id!("tape-seek"), Some(Arg::Text(format!("{position:.1}"))));
            }
            ui.separator();
        }
        let recent = settings.map_or(&[][..], |s| &s.media.recent_tapes[..]);
        recent_files(ui, bus, name!("tape-insert"), recent, "tape");
        items(ui, &["File", "Tape"], target, bus);
    });
}

/// The cartridge: a CPC+'s, or the one in the Play2CPC of a CPC. A CPC without one has the slot
/// too, empty: a cartridge put there makes it a CPC+.
fn cartridge_slot(ui: &mut egui::Ui, target: &dyn CommandTarget, bus: &mut CommandBus) {
    let mb = target.motherboard();
    let settings = target.settings();
    let plus = mb.model().is_plus();
    #[cfg(feature = "ext-play2cpc")]
    let play2cpc = !plus && mb.has_expansion::<bemu_core::sound_cards::Play2Cpc>();
    #[cfg(not(feature = "ext-play2cpc"))]
    let play2cpc = false;
    let file = if play2cpc {
        settings.and_then(|s| s.devices.play2cpc.as_deref())
    } else {
        settings
            .filter(|_| plus)
            .and_then(|s| s.media.cartridge.as_deref())
    };
    let card = match () {
        #[cfg(feature = "ext-c4cpc")]
        () if mb
            .cartridge_device::<bemu_ext_c4cpc::c4cpc::C4Cpc>()
            .is_some() =>
        {
            "C4CPC"
        }
        #[cfg(feature = "ext-picogx")]
        () if mb
            .cartridge_device::<bemu_ext_picogx::picogx::PicoGx>()
            .is_some() =>
        {
            "PicoGX"
        }
        () if plus => "system",
        () => "empty",
    };
    let name = file.map_or_else(|| card.to_owned(), short_name);
    let tip = if play2cpc {
        "The cartridge in the Play2CPC: a click for its menu"
    } else if plus {
        "The cartridge (system: the firmware and BASIC, of the CPC+ itself): a click for its menu"
    } else {
        "A CPC has no cartridge port: one put here makes it a CPC+, which restarts. A click for the menu"
    };
    let cartridge =
        slot_name(ui, format!("cart: {name}"), false).on_hover_text(format!("{tip}\n\n{name}"));
    part_menu(&cartridge, |ui| {
        let recent = settings.map_or(&[][..], |s| &s.media.recent_cartridges[..]);
        let insert = if play2cpc {
            name!("play2cpc-select-cartridge")
        } else {
            name!("cartridge-insert")
        };
        recent_files(ui, bus, insert, recent, "cartridge");
        if play2cpc {
            one(ui, insert, target, bus);
            one(ui, name!("play2cpc-eject"), target, bus);
        } else {
            items(ui, &["File", "Cartridge"], target, bus);
        }
    });
}

/// How finely the machine is stepped (Machine > Precision), in a place of a fixed width: `auto`,
/// `ga` or `nop` as chosen, `auto, too slow` in the warning colour while this computer does not
/// keep up with the detail of the picture, `ga (device)` and the like where
/// something forces the ticks. An
/// auto says how much of the machine the short cuts step (`auto, 94 % nop`, the last second),
/// with a sparkline of the rest, on the ticks ([`StepShare`]). A click for the precisions, the
/// wheel for the next one.
fn precision_part(ui: &mut egui::Ui, target: &dyn CommandTarget, bus: &mut CommandBus) {
    use bemu_core::motherboard::{Fallback, Precision};
    let mb = target.motherboard();
    let shown = mb.precision_shown();
    let forced = mb.ticks_forced_by().is_some();
    let too_slow = !forced && mb.precision() == Precision::Auto && mb.fallback() == Fallback::TooSlow;
    let share = StepShare::follow(ui, mb);
    let mixed = !forced && mb.precision() == Precision::Auto;
    let short_cuts = share.short_cuts_percent().filter(|_| mixed);
    // (right to left: the sparkline is on the right of the text)
    let line = mixed.then(|| share.sparkline(ui));
    let text = match short_cuts {
        Some(percent) if !too_slow => format!("{shown}, {percent} % nop"),
        _ => shown.to_owned(),
    };
    let width = widest(ui, &["auto, too slow", "auto, 100 % nop", "ga (device)"]);
    let mut marquee = crate::ui::marquee::Marquee::new(text).button().width(width).always(true);
    if too_slow {
        marquee = marquee.color(ui.visuals().warn_fg_color);
    }
    let mut response = marquee.show(ui);
    if let Some(line) = line {
        response = response.union(line);
    }
    // (the wheel: up for more of the picture)
    const PRECISIONS: [(&str, Precision); 3] = [
        (name!("machine-precision-nop"), Precision::Nop),
        (name!("machine-precision-auto"), Precision::Auto),
        (name!("machine-precision-ga"), Precision::Ga),
    ];
    let notches = wheel(ui, &response);
    if notches != 0 {
        let at = PRECISIONS.iter().position(|(_, precision)| *precision == mb.precision()).unwrap_or(0);
        let to = (at as i32 + notches).clamp(0, PRECISIONS.len() as i32 - 1) as usize;
        if to != at {
            bus.push_id(PRECISIONS[to].0);
        }
    }
    let detail = match (mb.precision(), mb.fallback()) {
        _ if forced && mb.precision() != Precision::Ga => {
            "A card on the expansion port is clocked on every tick of the Gate Array: so is the \
             machine, whatever is chosen."
        }
        (Precision::Ga, _) => "Every tick of the Gate Array (16 MHz): the reference.",
        (Precision::Nop, _) => {
            "By short cuts, the picture made a character of the CRTC at a time: the same \
             program, a picture late by a character where the CRTC moves inside one."
        }
        (Precision::Auto, Fallback::TooSlow) => {
            "This computer does not keep up with the ticks' picture: it is made a character of \
             the CRTC at a time (as nop) until it does. The program and the sound are the same."
        }
        (Precision::Auto, Fallback::Accelerated) => {
            "Faster than a CPC: the picture is made a character of the CRTC at a time (as nop)."
        }
        (Precision::Auto, _) => {
            "The picture of ga, by the short cuts of nop and 16 MHz pixels where they are \
             needed; as nop above 100 % and while this computer does not keep up."
        }
    };
    let shares = short_cuts.map_or(String::new(), |percent| {
        format!(
            "\nOver the last second, {percent} % of the machine's time by the short cuts (nop), {} % \
             on the 16 MHz ticks (ga). The curve: the ticks' share in each frame, a column a \
             frame; its top is {} %.",
            100 - percent,
            share.top_percent()
        )
    });
    let response = response.on_hover_text(format!(
        "How finely the machine is stepped. {detail}{shares}\nA click for the precisions, the wheel for \
         the next one."
    ));
    part_menu(&response, |ui| items(ui, &["Machine", "Precision"], target, bus));
}

/// Whether the machine runs and how fast, in a place of a fixed width (it must not push its
/// neighbours about when the figures change): the speed measured, and the one asked for when it
/// is not real time. A click for the speeds (Machine > Speed) and to pause or run.
fn speed_part(ui: &mut egui::Ui, target: &dyn CommandTarget, bus: &mut CommandBus) {
    use bemu_commands::commands::Speed;
    let mb = target.motherboard();
    let settings = target.settings();
    let paused = target
        .debugger()
        .map_or(settings.is_some_and(|s| s.paused), |d| d.paused());
    let measured = measured_speed(ui, mb, !paused);
    let figure = |speed: Option<f64>| speed.map_or("… %".to_owned(), |speed| format!("{speed:.0} %"));
    let text = if target.csl_running() {
        "CSL script".to_owned()
    } else if paused {
        format!("paused 0x{:04X}", mb.pc())
    } else {
        match settings.map(|s| s.speed) {
            Some(Speed::Max) => format!("{} (max)", figure(measured)),
            Some(Speed::Factor(f)) if (f - 1.0).abs() > 1e-3 => format!("{} of {:.0} %", figure(measured), f * 100.0),
            _ => figure(measured),
        }
    };
    // as wide as the widest it shows
    let width = widest(ui, &["8888 % of 800 %", "paused 0x8888", "88888 % (max)", "CSL script"]);
    let slow = !paused && measured.is_some_and(|speed| {
        let asked = match settings.map(|s| s.speed) {
            Some(Speed::Factor(f)) => f * 100.0,
            _ => 100.0,
        };
        !matches!(settings.map(|s| s.speed), Some(Speed::Max)) && speed < f64::from(asked) * 0.95
    });
    let mut marquee = crate::ui::marquee::Marquee::new(text).button().width(width).always(true);
    if slow {
        marquee = marquee.color(ui.visuals().warn_fg_color);
    }
    let response = marquee.show(ui);
    // the wheel goes from a speed to the next, the right button pauses or runs
    const SPEEDS: [(&str, f32); 7] = [
        (name!("speed-25"), 0.25),
        (name!("speed-50"), 0.5),
        (name!("speed-normal"), 1.0),
        (name!("speed-200"), 2.0),
        (name!("speed-400"), 4.0),
        (name!("speed-800"), 8.0),
        (name!("speed-max"), f32::INFINITY),
    ];
    let notches = wheel(ui, &response);
    if notches != 0 && !target.csl_running() {
        let now = match settings.map(|s| s.speed) {
            Some(Speed::Max) => f32::INFINITY,
            Some(Speed::Factor(f)) => f,
            None => 1.0,
        };
        let at = SPEEDS.iter().rposition(|(_, factor)| *factor <= now * 1.001).unwrap_or(0);
        let to = (at as i32 + notches).clamp(0, SPEEDS.len() as i32 - 1) as usize;
        if to != at {
            bus.push_id(SPEEDS[to].0);
        }
    }
    if response.secondary_clicked() {
        bus.push_id(if paused { name!("debug-run") } else { name!("debug-pause") });
    }
    let response = response.on_hover_text(
        "How fast the machine runs: the share of a real CPC's time (4 MHz Z80) it emulates each \
         second, and the speed asked for when it is not real time. In colour when the emulation \
         does not keep up. A click for the speeds, the wheel for the next or the previous one, the \
         right button to pause or run.",
    );
    part_menu(&response, |ui| {
        let (id, label) = if paused { (name!("debug-run"), "Run") } else { (name!("debug-pause"), "Pause") };
        if crate::ui::widgets::command_button(ui, target, bus, id, label).clicked() {
            ui.close();
        }
        ui.separator();
        items(ui, &["Machine", "Speed"], target, bus);
        ui.separator();
        one(ui, name!("video-frame-skip-toggle"), target, bus);
    });
}

/// A key of the bar, as large as its text is high: `icon`, brighter under the pointer.
fn key(ui: &mut egui::Ui, icon: crate::ui::widgets::Icon) -> egui::Response {
    let side = ui.text_style_height(&egui::TextStyle::Body);
    let (rect, response) = ui.allocate_exact_size(egui::vec2(side, side), egui::Sense::click());
    let color = if response.hovered() {
        ui.visuals().strong_text_color()
    } else {
        ui.visuals().text_color()
    };
    crate::ui::widgets::paint_icon(ui.painter(), rect.shrink(2.0), icon, color);
    response
}

/// The sound: its volume, or that it is muted (in the warning's colour), in a place of a fixed
/// width. A click for the volume and the Audio menu.
fn sound_part(
    ui: &mut egui::Ui,
    settings: &bemu_commands::commands::HostSettings,
    target: &dyn CommandTarget,
    bus: &mut CommandBus,
) {
    let text = if settings.muted { "muted".to_owned() } else { format!("vol {} %", settings.volume) };
    let width = widest(ui, &["vol 100 %", "muted"]);
    let mut marquee = crate::ui::marquee::Marquee::new(text).button().width(width).always(true);
    if settings.muted {
        marquee = marquee.color(ui.visuals().warn_fg_color);
    }
    let response = marquee.show(ui);
    // the wheel is the volume's knob, the right button mutes
    let notches = wheel(ui, &response);
    for _ in 0..notches.abs() {
        bus.push_id(if notches > 0 { name!("audio-volume-up") } else { name!("audio-volume-down") });
    }
    if response.secondary_clicked() {
        bus.push_id(id!("audio-mute-toggle"));
    }
    let response = response.on_hover_text(
        "The sound: a click for its volume and the Audio menu (its recordings too), the wheel for louder or \
         quieter, the right button to mute it or give it back",
    );
    part_menu(&response, |ui| {
        let mut volume = settings.volume;
        ui.spacing_mut().slider_width = 160.0;
        let slider = egui::Slider::new(&mut volume, 0..=100).suffix(" %");
        if ui.add(slider).on_hover_text("The volume").changed() {
            bus.push_with(id!("audio-volume-set"), Some(Arg::Number(i64::from(volume))));
        }
        ui.separator();
        items(ui, &["Audio"], target, bus);
    });
}

/// The joysticks: where each comes from (the host's, the simulated one), and a light lit while
/// a direction or a fire button is held, so that a joystick that does nothing is seen at once.
/// A click for the Joystick menu.
fn joystick_part(
    ui: &mut egui::Ui,
    settings: &bemu_commands::commands::HostSettings,
    target: &dyn CommandTarget,
    bus: &mut CommandBus,
    narrow: bool,
) {
    use bemu_input::joystick::JoystickSource;
    use bemu_input::keyboard::CpcKey;
    let green = theme::led_on(ui.visuals());
    let keyboard = target.motherboard().keyboard();
    let source = |source: JoystickSource| match source {
        JoystickSource::None => "–",
        JoystickSource::Host => "host",
        JoystickSource::Simulated => "sim",
    };
    let text = match (settings.joystick_1, settings.joystick_2) {
        (JoystickSource::None, JoystickSource::None) => "joy: keys".to_owned(),
        (first, JoystickSource::None) => format!("joy: {}", source(first)),
        (first, second) => format!("joy: {}/{}", source(first), source(second)),
    };
    // joystick 1's line has no key of the keyboard; joystick 2's is shared with keys, so it is
    // looked at only when a joystick is given to it
    let mut held: Vec<&str> = [
        (CpcKey::Joy0Up, "up"),
        (CpcKey::Joy0Down, "down"),
        (CpcKey::Joy0Left, "left"),
        (CpcKey::Joy0Right, "right"),
        (CpcKey::Joy0Fire1, "fire 1"),
        (CpcKey::Joy0Fire2, "fire 2"),
        (CpcKey::Joy0Fire3, "fire 3"),
    ]
    .into_iter()
    .filter(|(key, _)| keyboard.is_pressed(*key))
    .map(|(_, name)| name)
    .collect();
    if settings.joystick_2 != JoystickSource::None {
        let second = [
            (CpcKey::Joy1Up, "2: up"),
            (CpcKey::Joy1Down, "2: down"),
            (CpcKey::Joy1Left, "2: left"),
            (CpcKey::Joy1Right, "2: right"),
            (CpcKey::Joy1Fire1, "2: fire 1"),
            (CpcKey::Joy1Fire2, "2: fire 2"),
            (CpcKey::Joy1Fire3, "2: fire 3"),
        ];
        held.extend(second.into_iter().filter(|(key, _)| keyboard.is_pressed(*key)).map(|(_, name)| name));
    }
    // the light says enough in a narrow window: where they come from is under the pointer
    let (text, width) = if narrow {
        ("joy".to_owned(), widest(ui, &["joy"]))
    } else {
        (text.clone(), widest(ui, &["joy: host/host", "joy: keys"]))
    };
    let sources = match (settings.joystick_1, settings.joystick_2) {
        (first, second) => format!("1: {}, 2: {}", source(first), source(second)),
    };
    let response = crate::ui::marquee::Marquee::new(text).button().width(width).always(true).show(ui).on_hover_text(format!(
        "The joysticks (1, then 2 when there is one): the host's, the simulated one, or the \
         keyboard's keys only ({sources}). Held now: {}. A click for the Joystick menu, the right button for the simulated joystick's window.",
        if held.is_empty() { "nothing".to_owned() } else { held.join(", ") }
    ));
    if response.secondary_clicked() {
        bus.push_id(id!("joystick-simulated-window"));
    }
    part_menu(&response, |ui| items(ui, &["Machine", "Joystick"], target, bus));
    led(ui, !held.is_empty(), green).on_hover_text("lit while a direction or a fire button is held");
}

/// The frames whose picture was not made, a second, the machine too slow for real time (Video >
/// Skip frames when too slow): said only while some are, in the warning's colour.
fn skipped_part(
    ui: &mut egui::Ui,
    settings: &bemu_commands::commands::HostSettings,
    target: &dyn CommandTarget,
    bus: &mut CommandBus,
) {
    const WINDOW_S: f64 = 1.0;
    let now = ui.input(|i| i.time);
    let count = settings.pictures_skipped;
    let id = egui::Id::unique("status-pictures-skipped");
    let (mut t0, mut n0, mut rate): (f64, u64, u64) = ui.data(|d| d.get_temp(id)).unwrap_or((now, count, 0));
    if count < n0 {
        (t0, n0, rate) = (now, count, 0);
    } else if now - t0 >= WINDOW_S {
        rate = ((count - n0) as f64 / (now - t0)).round() as u64;
        (t0, n0) = (now, count);
    }
    ui.data_mut(|d| d.insert_temp(id, (t0, n0, rate)));
    if !settings.frame_skip {
        return;
    }
    ui.ctx().request_repaint_after(std::time::Duration::from_secs_f64(WINDOW_S));
    if rate == 0 {
        return;
    }
    crate::ui::widgets::rule(ui);
    let width = widest(ui, &["skip 88/s"]);
    let response = crate::ui::marquee::Marquee::new(format!("skip {rate}/s"))
        .button()
        .width(width)
        .color(ui.visuals().warn_fg_color)
        .show(ui)
        .on_hover_text(format!(
            "The machine is too slow for real time: {rate} of the 50 pictures a second are not made, so that the \
             program and the sound keep their speed (Video > Skip frames when too slow). {count} since the start."
        ));
    part_menu(&response, |ui| {
        one(ui, name!("video-frame-skip-toggle"), target, bus);
        one(ui, name!("video-crt-gpu-toggle"), target, bus);
    });
}

/// A text being typed on the CPC's keyboard (a paste, Tools > Auto-type): how far it is, said
/// for as long as it lasts; a click to stop it.
fn typing_part(ui: &mut egui::Ui, target: &dyn CommandTarget, bus: &mut CommandBus) {
    let id = egui::Id::unique("status-typing");
    let Some(debugger) = target.debugger().filter(|d| d.is_typing()) else {
        ui.data_mut(|d| d.remove::<usize>(id));
        return;
    };
    // the most keys there were to type since it started: what the keys left are a share of
    let left = debugger.typing_left();
    let most = ui.data(|d| d.get_temp::<usize>(id)).unwrap_or(0).max(left);
    ui.data_mut(|d| d.insert_temp(id, most));
    let done = if most == 0 { 100 } else { (most - left) * 100 / most };
    crate::ui::widgets::rule(ui);
    let width = widest(ui, &["typing 100 %"]);
    let response = crate::ui::marquee::Marquee::new(format!("typing {done} %"))
        .button()
        .width(width)
        .show(ui)
        .on_hover_text(format!(
            "A text is being typed on the CPC's keyboard: {left} keys left of {most}. A click to stop it."
        ));
    part_menu(&response, |ui| one(ui, name!("autotype-cancel"), target, bus));
    ui.ctx().request_repaint_after(std::time::Duration::from_millis(100));
}

/// What is being recorded (the sound in a WAV, the AY in a YM, a video, a series of screenshots):
/// each said while it runs, with a red light; a click to stop it.
fn recordings(ui: &mut egui::Ui, target: &dyn CommandTarget, bus: &mut CommandBus) {
    use bemu_commands::commands::Recording;
    let red = theme::led_rec(ui.visuals());
    for (recording, name, id) in [
        (Recording::Wav, "WAV", name!("wav-start")),
        (Recording::Ym, "YM", name!("ym-start")),
        (Recording::Video, "VIDEO", name!("video-start")),
        (Recording::ScreenshotSeries, "SHOTS", name!("screenshot-series-start")),
    ] {
        if !target.is_recording(recording) {
            continue;
        }
        crate::ui::widgets::rule(ui);
        let response = part(ui, format!("REC {name}"), true, 100.0)
            .on_hover_text(format!("Recording ({name}): a click to stop it"));
        part_menu(&response, |ui| one(ui, id, target, bus));
        // blinking, once a second
        let lit = ui.input(|i| i.time) % 1.0 < 0.6;
        ui.ctx().request_repaint_after(std::time::Duration::from_millis(200));
        led(ui, lit, red);
    }
}

/// The monitor shown and what draws it (the GPU or the CPU): a click for the monitors
/// (Video > Monitor > Rendering).
fn monitor_part(
    ui: &mut egui::Ui,
    settings: &bemu_commands::commands::HostSettings,
    target: &dyn CommandTarget,
    bus: &mut CommandBus,
    narrow: bool,
) {
    let monitor = settings.display.label();
    // "GPU · name of the card" is long: the kind here, the whole of it under the pointer
    let drawn_by = settings.crt_renderer.split(['·', '(']).next().unwrap_or("").trim();
    let text = if narrow || drawn_by.is_empty() || settings.display.is_raw() {
        monitor.to_owned()
    } else {
        format!("{monitor} · {drawn_by}")
    };
    let mut tip = "The monitor shown: a click for the others (Video > Monitor > Rendering).".to_owned();
    if !settings.crt_renderer.is_empty() {
        tip.push_str(&format!(
            "\n\nDrawn by: {}. The CPU draws it when Video > GPU acceleration is off (slower, the \
             same picture on every machine).",
            settings.crt_renderer
        ));
    }
    tip.push_str(&crate::ui::widgets::with_chord(ui.ctx(), 
        name!("video-rendering-next"),
        "\n\nThe right button or the wheel: the next rendering",
    ));
    let response = part(ui, text, false, 160.0);
    if response.secondary_clicked() || wheel(ui, &response) != 0 {
        bus.push_id(id!("video-rendering-next"));
    }
    let response = response.on_hover_text(tip);
    part_menu(&response, |ui| {
        items(ui, &["Video", "Monitor", "Rendering"], target, bus);
        ui.separator();
        // the GPU, or the CPU in its place
        one(ui, name!("video-crt-gpu-toggle"), target, bus);
    });
}

/// The machine's past is kept (Debug > History > Keep the past): its icon, lit, and how far
/// back the machine can go; a click for the steps back, and to stop keeping it.
#[cfg(feature = "rewind")]
fn past_indicator(ui: &mut egui::Ui, target: &dyn CommandTarget, bus: &mut CommandBus) {
    let amber = theme::bookmark(ui.visuals());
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
    crate::ui::widgets::paint_icon(ui.painter(), rect.shrink(1.0), crate::ui::widgets::Icon::Past, amber);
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
                .on_hover_text(crate::ui::widgets::with_chord(ui.ctx(), 
                    name!("history-rewind-toggle"),
                    "Forget the machine's past (Debug > History > Keep the past)",
                ))
                .clicked()
            {
                bus.push_id(id!("history-rewind-toggle"));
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

/// The LED of each drive, 0 to 1 as the eye sees it (see [`bemu_chips::fdc::LedMeter`]).
pub(super) fn drive_brightness(ui: &egui::Ui, fdc: &bemu_chips::fdc::Fdc) -> [f32; 2] {
    let id = egui::Id::unique("drive-leds-seen");
    ui.data_mut(|d| d.get_temp_mut_or_default::<bemu_chips::fdc::LedMeter>(id).look(fdc))
}

/// The drives, a slot of `width` each, right to left (B at the edge): the LED as bright as the drive's (see
/// [`drive_brightness`]), the track, brighter while the motor turns and
/// green a moment when its head changes track; the disc's name (bold and `*` once
/// written to).
fn drive_slots(ui: &mut egui::Ui, target: &dyn CommandTarget, bus: &mut CommandBus, width: f32) {
    use bemu_chips::fdc::FdcDrive;
    let green = theme::led_on(ui.visuals());
    /// How long the track stays lit after a step.
    const STEP_S: f64 = 0.25;
    let mb = target.motherboard();
    let settings = target.settings();
    let fdc = mb.fdc();
    let brightness = drive_brightness(ui, fdc);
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
        let stepping = now - tracks[unit].1 < STEP_S;
        if stepping {
            ui.ctx().request_repaint();
        }
        let disc = settings
            .and_then(|s| s.media.discs[unit].as_deref())
            .map(short_name);
        let text = match (fdc.has_disk(drive), disc) {
            (true, Some(name)) => name,
            (true, None) => "disc".to_owned(),
            (false, _) => "empty".to_owned(),
        };
        // a disc turned over in a 3" drive: its other side is read
        let reversed = fdc.has_disk(drive) && fdc.disc_side(drive) != 0;
        let label = format!("{}: {text}{}", crate::ui::widgets::drive_letter(unit), if reversed { " [R]" } else { "" });
        slot(ui, width, |ui| {
            led_at(ui, brightness[unit], green).on_hover_text(
                "lit while the FDC selects this drive; at rest it is drive B most of the time",
            );
            // the track under the head, as the drives' displays of other emulators: two digits, so
            // that the bar does not move as the head does
            let digits = egui::RichText::new(format!("{track:02}")).monospace();
            let digits = match (stepping, fdc.motor()) {
                (true, _) => digits.color(green),
                (false, true) => digits,
                (false, false) => digits.weak(),
            };
            ui.add(egui::Label::new(digits).selectable(false))
                .on_hover_text(if fdc.motor() {
                    "the track under the head (the motor turns)"
                } else {
                    "the track under the head (the motor is off)"
                });
            let response = if fdc.is_modified(drive) {
                slot_name(ui, format!("{label} *"), true)
            } else {
                slot_name(ui, label, false)
            };
            let letter = crate::ui::widgets::drive_letter(unit);
            part_menu(&response, |ui| {
                let recent = settings.map_or(&[][..], |s| &s.media.recent_discs[unit][..]);
                let id = format!("drive-{}-insert-recent", letter.to_ascii_lowercase());
                recent_files(ui, bus, &id, recent, "disc");
                items(ui, &["File", &format!("Drive {letter}")], target, bus);
            });
            response.on_hover_text(format!(
                "drive {}: {}, track {}{}{}",
                crate::ui::widgets::drive_letter(unit),
                fdc.drive_kind(drive).name(),
                track,
                if reversed {
                    ", the disc turned over [R]: its side B is read"
                } else {
                    ""
                },
                if fdc.is_modified(drive) {
                    ", written to (not saved)"
                } else {
                    ""
                }
            ));
        });
        if unit == 1 {
            crate::ui::widgets::rule(ui);
        }
    }
    ui.data_mut(|d| d.insert_temp(id, tracks));
}

#[cfg(test)]
mod name_test {
    use super::short_name;

    #[test]
    fn a_file_of_an_archive_keeps_the_archives_name() {
        assert_eq!(short_name("/discs/games.zip#sides/side b.dsk"), "games.zip#side b.dsk");
        assert_eq!(short_name("C:\\discs\\games.zip#a.dsk"), "games.zip#a.dsk");
        assert_eq!(short_name("/discs/alone.dsk"), "alone.dsk");
        assert_eq!(short_name("alone.dsk"), "alone.dsk");
    }
}
