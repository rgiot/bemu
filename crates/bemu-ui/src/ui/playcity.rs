//! Debug > Chips > PlayCity: the card's two AYs, as the PSG window shows the CPC's (registers lit
//! when they change, notes at the clock the CTC gives them, envelope, levels), and its CTC's four
//! channels.

use bemu_commands::commands::CommandBus;
use bemu_core::motherboard::Motherboard;

/// The window: what to plug when no PlayCity is.
pub fn show(ui: &mut egui::Ui, mb: &Motherboard, bus: &mut CommandBus) {
    #[cfg(feature = "ext-playcity")]
    if let Some(card) = mb
        .expansion_port()
        .and_then(|port| port.device::<bemu_core::sound_cards::PlayCity>())
    {
        card_ui(ui, mb, card);
        return;
    }
    #[cfg(not(feature = "ext-playcity"))]
    let _ = mb;
    if cfg!(feature = "ext-playcity") {
        if super::widgets::missing(ui, "No PlayCity", Some("Plug it")) {
            bus.push_id(id!("expansion-playcity-toggle"));
        }
    } else {
        super::widgets::missing(ui, "This build has no PlayCity", None);
    }
}

#[cfg(feature = "ext-playcity")]
fn card_ui(ui: &mut egui::Ui, mb: &Motherboard, card: &bemu_core::sound_cards::PlayCity) {
    let clock = card.ay_clock_hz();
    ui.label(format!(
        "AY clock: {:.3} MHz ({})",
        clock / 1e6,
        if card.ctc().channel_state(0).running {
            "the CTC's channel 0, halved"
        } else {
            "CLK4 halved: the CTC's channel 0 does not count"
        }
    ));
    ctc_ui(ui, card.ctc());
    let [right, left] = card.ays();
    for (name, ay, id) in [("Left AY (0xF988 / 0xF888)", left, "playcity-left"), ("Right AY (0xF984 / 0xF884)", right, "playcity-right")] {
        egui::CollapsingHeader::new(egui::RichText::new(name).strong())
            .id_salt(id)
            .default_open(true)
            .show(ui, |ui| super::psg::show_chip(ui, mb, ay, clock, id, None));
    }
}

/// The CTC's four channels: mode, time constant, counter, interrupt.
#[cfg(feature = "ext-playcity")]
fn ctc_ui(ui: &mut egui::Ui, ctc: &bemu_core::sound_cards::Ctc) {
    /// What each channel drives on the card.
    const ROLES: [&str; 4] = [
        "the AYs' clock (CLK4 its trigger)",
        "NMI (the CRTC's CURSOR its trigger)",
        "channel 3's trigger",
        "interrupts only",
    ];
    egui::CollapsingHeader::new(egui::RichText::new("CTC (0xF880-0xF883)").strong())
        .id_salt("playcity-ctc")
        .default_open(true)
        .show(ui, |ui| {
            ui.monospace(format!("Interrupt vector 0x{:02X}", ctc.vector()));
            super::widgets::table("playcity-ctc-channels").show(ui, |ui| {
                super::widgets::table_header(ui, &["", "Control", "Mode", "Constant", "Counter", "Interrupt", "On the card"]);
                for (index, role) in ROLES.iter().enumerate() {
                    let channel = ctc.channel_state(index);
                    ui.strong(format!("{index}"));
                    ui.monospace(format!("0x{:02X}", channel.control));
                    ui.monospace(match (channel.running, channel.counter_mode) {
                        (false, _) => "stopped".to_owned(),
                        (true, true) => "counter".to_owned(),
                        (true, false) => format!("timer /{}", channel.prescale),
                    });
                    ui.monospace(format!("{}", channel.time_constant));
                    ui.monospace(format!("{}", channel.counter));
                    ui.monospace(match (channel.interrupt_enabled, channel.interrupt_pending, channel.in_service) {
                        (false, _, _) => "off",
                        (true, _, true) => "in service",
                        (true, true, false) => "pending",
                        (true, false, false) => "on",
                    });
                    ui.weak(*role);
                    ui.end_row();
                }
            });
        });
}
