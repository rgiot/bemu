//! The status bar: the machine, its speed, the drives' LEDs.

use super::*;

/// The file name of a path or a name given (`games.zip#side b.dsk` → `side b.dsk`).
fn short_name(name: &str) -> &str {
    let name = name.rsplit(['/', '\\']).next().unwrap_or(name);
    name.rsplit('#').next().unwrap_or(name)
}

/// The status bar of the main window: the machine's configuration, the drives with their LED,
/// the tape, and whether it runs.
pub(crate) fn status_bar(ui: &mut egui::Ui, target: &dyn bemu_commands::commands::CommandTarget) {
    let mb = target.motherboard();
    let settings = target.settings();
    const GREEN: egui::Color32 = egui::Color32::from_rgb(60, 220, 90);
    const RED: egui::Color32 = egui::Color32::from_rgb(230, 60, 60);
    ui.horizontal(|ui| {
        // the tape and the recorder
        let motor = mb.ppi().get_data_c_from_pins() & 0x10 != 0;
        if let Some(deck) = mb.tape_deck() {
            led(ui, motor && deck.playing(), GREEN);
            let name = settings
                .and_then(|s| s.media.tape.as_deref())
                .map(short_name)
                .unwrap_or("tape");
            crate::ui::marquee::Marquee::new(format!(
                "{name} {:.0}/{:.0} s",
                deck.position_seconds(),
                deck.tape().duration_seconds()
            ))
            .max_width(240.0)
            .show(ui);
            crate::ui::widgets::rule(ui);
        }
        if let Some(recorder) = mb.tape_recorder() {
            led(ui, motor, RED);
            ui.label(format!("REC {:.1} s", recorder.seconds()));
            crate::ui::widgets::rule(ui);
        }
        // the machine
        let crtc = mb.crtc();
        let ram = mb.total_ram_kb();
        let ga = match (mb.ga().plus(), mb.ga().gate_array_type()) {
            (Some(_), _) => "ASIC",
            (None, bemu_chips::ga::GateArrayType::Ga40010) => "GA 40010",
            _ => "GA 40007/8",
        };
        let mut machine = format!(
            "CPC {} · CRTC {} · {ga} · {ram}K",
            mb.model().name(),
            crtc.crtc_type() as u8
        );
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
        if !cards.is_empty() {
            machine.push_str(&format!(" · {}", cards.join(", ")));
        }
        // what is left of the bar goes to the machine and the drives: half each at most
        let room = ui.available_width() * 0.5;
        crate::ui::marquee::Marquee::new(machine)
            .max_width(room)
            .show(ui)
            .on_hover_text(format!(
                "{} (CRTC type {}), {}K of RAM",
                crtc.chip_name(),
                crtc.crtc_type() as u8,
                ram
            ));
        // on the right, from the right edge: the drives, then how it runs
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            drive_leds(ui, target);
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
fn drive_leds(ui: &mut egui::Ui, target: &dyn bemu_commands::commands::CommandTarget) {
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
            crate::ui::marquee::Marquee::new(format!("{label} *")).strong()
        } else {
            crate::ui::marquee::Marquee::new(label)
        }
        .max_width(260.0)
        .show(ui);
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
