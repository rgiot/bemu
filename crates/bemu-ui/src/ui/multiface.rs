//! The windows of the cards with a stop button, the Multiface II and the Mirage Imager: the red button,
//! the CPC's reset, and what the card is doing.

use bemu_commands::commands::CommandBus;
use bemu_core::motherboard::Motherboard;
#[cfg(feature = "ext-multiface")]
use bemu_ext_multiface::{mirage::MirageImager, multiface::Multiface2, StopCard};

/// Machine > Expansions > Stop buttons > Multiface II > Window.
pub fn multiface(ui: &mut egui::Ui, mb: &Motherboard, bus: &mut CommandBus) {
    #[cfg(feature = "ext-multiface")]
    show::<Multiface2>(ui, mb, bus, [name!("expansion-multiface-toggle"), name!("multiface-stop")], |card| {
        vec![
            ("Card", if card.is_visible() { "visible (0xFEE8 / 0xFEEA work)" } else { "hidden" }),
            ("Paged in", if card.is_paged() { "yes: its ROM at 0x0000, its RAM at 0x2000" } else { "no" }),
        ]
    });
    #[cfg(not(feature = "ext-multiface"))]
    left_out(ui, mb, bus);
}

/// Machine > Expansions > Stop buttons > Mirage Imager > Window.
pub fn imager(ui: &mut egui::Ui, mb: &Motherboard, bus: &mut CommandBus) {
    #[cfg(feature = "ext-multiface")]
    show::<MirageImager>(ui, mb, bus, [name!("expansion-imager-toggle"), name!("imager-stop")], |card| {
        vec![("Its ROM", if card.is_paged() { "at 0x0000-0x3FFF" } else { "paged out" })]
    });
    #[cfg(not(feature = "ext-multiface"))]
    left_out(ui, mb, bus);
}

#[cfg(not(feature = "ext-multiface"))]
fn left_out(ui: &mut egui::Ui, _: &Motherboard, _: &mut CommandBus) {
    super::widgets::missing(ui, "This build has no such card", None);
}

/// The buttons and the `facts` of a card plugged, a button to plug it otherwise.
#[cfg(feature = "ext-multiface")]
fn show<T: StopCard>(
    ui: &mut egui::Ui,
    mb: &Motherboard,
    bus: &mut CommandBus,
    [plug, press]: [&'static str; 2],
    facts: impl FnOnce(&T) -> Vec<(&'static str, &'static str)>,
) {
    let name = T::NAME;
    let Some(card) = mb.expansion_port().and_then(|port| port.device::<T>()) else {
        if super::widgets::missing(ui, &format!("No {name}"), Some("Plug it")) {
            bus.push_id(plug);
        }
        return;
    };
    ui.horizontal(|ui| {
        // the red button
        let stop = egui::Button::new(egui::RichText::new("STOP").strong().color(super::theme::on_fill()))
            .fill(super::theme::record(ui.visuals()))
            .min_size(egui::vec2(72.0, 40.0));
        let hint = format!("Stop the program: the {name}'s menu takes over");
        let stop = ui
            .add_enabled(!card.is_stopped(), stop)
            .on_hover_text(super::widgets::with_chord(ui.ctx(), press, &hint))
            .on_disabled_hover_text("A program it stopped is still to be given back");
        if stop.clicked() {
            bus.push_id(press);
        }
        let reset = ui
            .add(egui::Button::new("RESET").min_size(egui::vec2(72.0, 40.0)))
            .on_hover_text(super::widgets::with_chord(ui.ctx(), name!("machine-reset-soft"), "Reset the CPC and the card"));
        if reset.clicked() {
            bus.push_id(id!("machine-reset-soft"));
        }
    });
    let program = ("Program", if card.is_stopped() { "stopped" } else { "running" });
    super::widgets::kv_grid(ui, name, std::iter::once(program).chain(facts(card)));
}
