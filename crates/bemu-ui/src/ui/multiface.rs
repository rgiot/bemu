//! Machine > Expansions > Multiface II > Window: the card's two buttons, and what it is doing.

use bemu_commands::commands::CommandBus;
use bemu_core::motherboard::Motherboard;

/// The window: the buttons when the card is plugged, a button to plug it otherwise.
pub fn show(ui: &mut egui::Ui, mb: &Motherboard, bus: &mut CommandBus) {
    #[cfg(feature = "ext-multiface")]
    if let Some(card) = mb
        .expansion_port()
        .and_then(|port| port.device::<bemu_ext_multiface::multiface::Multiface2>())
    {
        card_ui(ui, card, bus);
        return;
    }
    #[cfg(not(feature = "ext-multiface"))]
    let _ = mb;
    if cfg!(feature = "ext-multiface") {
        if super::widgets::missing(ui, "No Multiface II", Some("Plug it")) {
            bus.push_id("expansion-multiface-toggle");
        }
    } else {
        super::widgets::missing(ui, "This build has no Multiface II", None);
    }
}

#[cfg(feature = "ext-multiface")]
fn card_ui(ui: &mut egui::Ui, card: &bemu_ext_multiface::multiface::Multiface2, bus: &mut CommandBus) {
    ui.horizontal(|ui| {
        // the red button
        let stop = egui::Button::new(egui::RichText::new("STOP").strong().color(super::theme::on_fill()))
            .fill(super::theme::record(ui.visuals()))
            .min_size(egui::vec2(72.0, 40.0));
        let stop = ui
            .add_enabled(!card.is_stopped(), stop)
            .on_hover_text(super::widgets::with_chord(ui.ctx(), 
                "multiface-stop",
                "Stop the program: the Multiface's menu takes over",
            ))
            .on_disabled_hover_text("A program it stopped is still to be given back");
        if stop.clicked() {
            bus.push_id("multiface-stop");
        }
        let reset = ui
            .add(egui::Button::new("RESET").min_size(egui::vec2(72.0, 40.0)))
            .on_hover_text(super::widgets::with_chord(ui.ctx(), 
                "machine-reset-soft",
                "Reset the CPC: the Multiface shows itself again",
            ));
        if reset.clicked() {
            bus.push_id("machine-reset-soft");
        }
    });
    super::widgets::kv_grid(
        ui,
        "multiface",
        [
            ("Program", String::from(if card.is_stopped() { "stopped" } else { "running" })),
            ("Card", String::from(if card.is_visible() { "visible (&FEE8 / &FEEA work)" } else { "hidden" })),
            ("Paged in", String::from(if card.is_paged() { "yes: its ROM at &0000, its RAM at &2000" } else { "no" })),
        ],
    );
}
