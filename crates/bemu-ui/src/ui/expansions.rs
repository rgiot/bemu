//! The Expansions window: every card of Machine > Expansions, plugged or not, what it is doing and
//! its settings, a section a card.

use bemu_commands::commands::{CommandSpec, View};
use bemu_core::motherboard::Motherboard;

use super::window::{Cx, ViewWindow};
use super::{machine, theme, widgets};

type Facts = Vec<(&'static str, String)>;

#[derive(Default, serde::Serialize, serde::Deserialize)]
#[serde(default)]
pub(super) struct ExpansionsWindow {
    /// The plugged ones alone.
    plugged: bool,
}

#[cfg(feature = "ext-speech")]
fn speech(silent: bool) -> Facts {
    vec![("Speaking", widgets::fmt::on_off(!silent).into())]
}

/// What the card of the submenu `name` is doing; `None`: it is not plugged.
fn facts(mb: &Motherboard, name: &str) -> Option<Facts> {
    #[allow(unused_variables)]
    let port = mb.expansion_port();
    let printer = mb.printer_port();
    let on = widgets::fmt::on_off;
    match name {
        #[cfg(feature = "ext-albireo")]
        "Albireo" => {
            let card = port?.device::<bemu_ext_albireo::ch376::Albireo>()?;
            let (first, second) = ("0xFE80, 0xFE81", "0xFE40, 0xFE41");
            Some(match (card.has_mouse(), card.has_volume()) {
                (true, true) => vec![("USB mouse", first.into()), ("Key or card", second.into())],
                (true, false) => vec![("USB mouse", first.into())],
                (false, true) => vec![("Key or card", first.into())],
                (false, false) => vec![("Empty", first.into())],
            })
        }
        #[cfg(feature = "ext-nova")]
        "Nova" => {
            let card = port?.device::<bemu_ext_nova::nova::Nova>()?;
            let used = card.ram().iter().filter(|byte| **byte != 0).count();
            Some(vec![("NVRAM", format!("{}K, {} not 0", card.ram().len() / 1024, widgets::fmt::plural(used, "byte")))])
        }
        "Printer" => {
            let card = printer?.device_as::<bemu_ext_dmp2000::dmp2000::Dmp2000>()?;
            Some(vec![
                ("Received", widgets::fmt::plural(card.raw().len(), "byte")),
                ("Printed", widgets::fmt::plural(card.inked_pages().count(), "sheet")),
                ("Real time", on(card.realtime()).into()),
            ])
        }
        #[cfg(feature = "ext-digiblaster")]
        "Digiblaster" => {
            let card = printer?.device_as::<bemu_core::sound_cards::Digiblaster>()?;
            Some(vec![("Level", format!("{:+.2}", card.sample()))])
        }
        #[cfg(feature = "ext-digiblaster")]
        "AmDrum" => {
            let card = port?.device::<bemu_core::sound_cards::AmDrum>()?;
            Some(vec![("Level", format!("{:+.2}", card.sample()))])
        }
        #[cfg(feature = "ext-speech")]
        "SSA-1" => Some(speech(port?.device::<bemu_core::sound_cards::Ssa1>()?.chip().standby())),
        #[cfg(feature = "ext-speech")]
        "DK'Tronics speech" => Some(speech(port?.device::<bemu_core::sound_cards::DkSpeech>()?.chip().standby())),
        #[cfg(feature = "ext-speech")]
        "Techni-Musique speech" => {
            Some(speech(!port?.device::<bemu_core::sound_cards::TechniMusique>()?.chip().speaks()))
        }
        #[cfg(feature = "ext-play2cpc")]
        "Play2CPC" => {
            let card = port?.device::<bemu_core::sound_cards::Play2Cpc>()?;
            let cartridge = card.cartridge().map_or("none".into(), |cartridge| {
                let kind = if card.is_rewritable() { "can be written" } else { "read only" };
                let there = match cartridge.group() {
                    Some(group) => format!("group {} of {}: {}", group.number, cartridge.groups().len(), group.title),
                    None => format!("slot {} of {}", cartridge.slot() + 1, cartridge.slot_count()),
                };
                format!("{}K, {kind}, {there}", cartridge.page_count() * 16)
            });
            Some(vec![
                ("Cartridge", cartridge),
                ("Page at the bottom", card.bottom_page().to_string()),
                ("ROM chosen", format!("0x{:02X}", card.rom())),
                ("NMI on the CURSOR", on(card.interrupts()).into()),
            ])
        }
        #[cfg(feature = "ext-playcity")]
        "PlayCity" => {
            let card = port?.device::<bemu_core::sound_cards::PlayCity>()?;
            Some(vec![("AYs' clock", format!("{:.0} Hz", card.ay_clock_hz()))])
        }
        "Kempston mouse" => {
            let card = port?.device::<bemu_core::mice::KempstonMouse>()?;
            Some(vec![
                ("X, Y", format!("{}, {}", card.x(), card.y())),
                ("Buttons", widgets::fmt::bin8(card.buttons())),
            ])
        }
        "MultiPlay" => {
            let card = port?.device::<bemu_core::mice::MultiPlay>()?;
            let what = |port: usize| {
                let kind = if card.mice()[port] { "mouse" } else { "joystick" };
                format!("{kind}, {}", widgets::fmt::bin8(card.held()[port]))
            };
            Some(vec![("Port A", what(0)), ("Port B", what(1))])
        }
        #[cfg(feature = "ext-willy")]
        "Willy" => {
            use bemu_ext_willy::willy::{Opl3Lpt, S2p};
            let (opl3, s2p) = (port?.device::<Opl3Lpt>(), port?.device::<S2p>());
            let mut facts = Facts::new();
            if let Some(card) = opl3 {
                facts.push(("OPL3LPT", format!("{}, {} register writes", widgets::fmt::address(card.base()), card.register_writes())));
            }
            if let Some(card) = s2p {
                facts.push(("S2P", format!("{}, {} MIDI messages", widgets::fmt::address(card.base()), card.messages())));
            }
            (!facts.is_empty()).then_some(facts)
        }
        #[cfg(feature = "ext-m4")]
        "M4" => {
            let card = port?.device::<bemu_ext_m4::m4::M4Board>()?;
            Some(vec![("ROM slot", card.slot().to_string()), ("Folder", card.path())])
        }
        #[cfg(feature = "ext-booster")]
        "Booster" => {
            use bemu_ext_booster::booster::{Booster, Model};
            let card = port?.device::<Booster>()?;
            let model = match card.model() {
                Model::BoosterPlus => "Booster+",
                Model::MiniBooster => "MiniBooster",
            };
            Some(vec![("Model", model.into()), ("Ports", "0xFF00 to 0xFF27".into())])
        }
        #[cfg(feature = "ext-xmem")]
        "X-MEM" => {
            let card = port?.device::<bemu_ext_xmem::xmem::XMem>()?;
            // (an erased ROM is all &FF)
            let roms = (0..32).filter(|&place| card.rom(place).iter().any(|byte| *byte != 0xff)).count();
            let switches = card.switches();
            Some(vec![
                ("ROMs", format!("{roms} of 32")),
                ("Its firmware starts", on(switches.boot).into()),
                ("Can be written", on(switches.writable).into()),
                ("Seen by the CPC", on(switches.readable).into()),
            ])
        }
        #[cfg(feature = "ext-xmem")]
        "X-MASS" => {
            let card = port?.device::<bemu_ext_xmem::xmass::XMass>()?;
            Some(vec![("Disc", card.path().display().to_string()), ("Size", format!("{} MB", card.sectors() / 2048))])
        }
        #[cfg(feature = "ext-c4cpc")]
        "C4CPC" => {
            let card = mb.cartridge_device::<bemu_ext_c4cpc::c4cpc::C4Cpc>()?;
            let loaded = card.loaded().map_or("nothing".to_owned(), |file| file.display().to_string());
            Some(vec![
                ("Card", card.card().display().to_string()),
                ("Switches", card.switches().to_string()),
                ("Loaded", loaded),
            ])
        }
        #[cfg(feature = "ext-picogx")]
        "PicoGX" => {
            let card = mb.cartridge_device::<bemu_ext_picogx::picogx::PicoGx>()?;
            let last = card.last().map_or("nothing".to_owned(), |file| file.display().to_string());
            Some(vec![
                ("Card", card.card().display().to_string()),
                ("In its menu", on(card.in_menu()).into()),
                ("Last loaded", last),
            ])
        }
        #[cfg(feature = "ext-dandanator")]
        "Dandanator" => {
            let card = port?.device::<bemu_ext_dandanator::dandanator::Dandanator>()?;
            let configuration: Vec<String> = card.configuration().iter().map(|byte| format!("0x{byte:02X}")).collect();
            Some(vec![("Flash", format!("{}K", card.flash().len() / 1024)), ("Configuration", configuration.join(" "))])
        }
        #[cfg(feature = "ext-multiface")]
        "Multiface II" => {
            use bemu_ext_multiface::StopCard;
            let card = port?.device::<bemu_ext_multiface::multiface::Multiface2>()?;
            Some(vec![
                ("Hidden", on(!card.is_visible()).into()),
                ("Paged in", on(card.is_paged()).into()),
                ("Program stopped", on(card.is_stopped()).into()),
            ])
        }
        #[cfg(feature = "ext-multiface")]
        "Mirage Imager" => {
            use bemu_ext_multiface::StopCard;
            let card = port?.device::<bemu_ext_multiface::mirage::MirageImager>()?;
            Some(vec![("Paged in", on(card.is_paged()).into()), ("Program stopped", on(card.is_stopped()).into())])
        }
        #[cfg(feature = "ext-link")]
        "Virtual Net 96" => {
            let device = printer?.device_as::<bemu_ext_link::Vn96>()?;
            let level = |one: bool| if one { "one" } else { "zero" };
            Some(vec![
                ("Switch", on(device.is_on()).into()),
                ("Written by the CPC", level(!device.conducts()).into()),
                ("Read by the CPC", level(device.level()).into()),
                ("Other CPCs on the wire", device.others().to_string()),
            ])
        }
        #[cfg(feature = "ext-link")]
        "Link cable" => {
            let end = printer?.device_as::<bemu_ext_link::CableEnd>()?;
            let level = |one: bool| if one { "one" } else { "zero" };
            Some(vec![
                ("D0, written by the CPC", level(end.d0()).into()),
                ("BUSY, read by the CPC", level(end.level()).into()),
                ("Other end", if end.is_linked() { "in a CPC" } else { "free" }.into()),
            ])
        }
        #[cfg(feature = "ext-vortex")]
        "Vortex RAM" => {
            let card = port?.device::<bemu_ext_vortex::vortex::VortexRam>()?;
            let used = card.ram().iter().filter(|byte| **byte != 0).count();
            let seen = match card.mapped_half() {
                None => "the CPC's own".to_owned(),
                Some(upper) => {
                    format!("block {} at {}", card.block(), if upper { "0x8000-0xFFFF" } else { "0x0000-0x7FFF" })
                }
            };
            Some(vec![
                ("RAM", format!("{}K, {} not 0", card.size().kb(), widgets::fmt::plural(used, "byte"))),
                ("In the memory", seen),
                ("BOS ROM", on(card.has_rom()).into()),
            ])
        }
        #[cfg(feature = "ext-ulifac")]
        "ULIfAC" => {
            use bemu_ext_ulifac::ulifac::{FarEnd, RomMode, SLOTS};
            let card = port?.device::<bemu_ext_ulifac::ulifac::Ulifac>()?;
            let slots: Vec<String> = (0..SLOTS).filter(|&slot| card.enabled(slot)).map(|slot| slot.to_string()).collect();
            let lower = if card.lower() { format!("slot 0, upper ROM 0 from slot {}", card.mapping()) } else { "the CPC's".into() };
            Some(vec![
                ("Mode", card.mode().name().into()),
                ("RAM/ROM button", match card.rom_mode() {
                    RomMode::Rom32 => "to the 32 ROMs",
                    RomMode::Dual => "to the dual mode",
                }.into()),
                ("Upper ROMs enabled", if slots.is_empty() { "none".into() } else { slots.join(" ") }),
                ("Lower ROM", lower),
                ("Serial port", format!("{} bps, {} waiting", card.speed(), widgets::fmt::plural(card.waiting(), "byte"))),
                ("Connected to", match card.far_end() {
                    FarEnd::Nothing => "nothing".into(),
                    FarEnd::Pc(pc) if pc.receives_files() => "a PC, which receives files (|2PC)".into(),
                    FarEnd::Pc(pc) => format!("a PC, in {}, {} to send", pc.folder(), widgets::fmt::plural(pc.files_to_send(), "file")),
                    FarEnd::Wifi(wifi) => match wifi.joined() {
                        None => "the WiFi module, on no network".into(),
                        Some(name) => format!("the WiFi module, on {name}, {}", widgets::fmt::plural(wifi.connected(), "connection")),
                    },
                    FarEnd::Socket(_) => "a TCP null modem".into(),
                }),
                ("Its own ROM", format!("number {}", card.rom_number())),
                ("USB key", match (card.has_key(), card.usb()) {
                    (false, _) => "none".into(),
                    (true, false) => "plugged, not connected (|USB)".into(),
                    (true, true) => format!("connected, in {}", if card.folder().is_empty() { "/".into() } else { card.folder() }),
                }),
                ("Direct mode", on(card.direct()).into()),
                ("FDC emulation", match (card.fdc(), card.image()) {
                    (false, _) => "off".into(),
                    (true, (number, name)) => format!("on, image {number}: {name}"),
                }),
            ])
        }
        #[cfg(feature = "ext-multiface")]
        "Hackit" => {
            let card = port?.device::<bemu_ext_multiface::hackit::Hackit>()?;
            Some(vec![("Switch", on(card.is_on()).into())])
        }
        _ => {
            let _ = (port, printer);
            None
        }
    }
}

/// The window of a card that has one.
fn window(name: &str) -> Option<View> {
    Some(match name {
        "Printer" => View::Printer,
        "PlayCity" => View::PlayCity,
        "C4CPC" => View::C4Cpc,
        "X-MEM" => View::XMem,
        "PicoGX" => View::PicoGx,
        "Multiface II" => View::Multiface,
        "Mirage Imager" => View::MirageImager,
        _ => return None,
    })
}

fn card(ui: &mut egui::Ui, cx: &mut Cx, name: &str, groups: &[Group], facts: Option<&Facts>) {
    let title = egui::RichText::new(name);
    let title = if facts.is_some() { title.strong().color(theme::active(ui.visuals())) } else { title };
    egui::CollapsingHeader::new(title).id_salt(name).default_open(facts.is_some()).show(ui, |ui| {
        match facts {
            Some(facts) => widgets::kv_grid(ui, (name, "facts"), facts.iter().map(|(name, value)| (*name, value.as_str()))),
            None => {
                ui.weak("Not plugged");
            }
        }
        let view = window(name).filter(|_| facts.is_some());
        for (submenu, specs) in groups {
            ui.horizontal_wrapped(|ui| {
                if let Some(submenu) = submenu {
                    ui.label(*submenu);
                }
                for spec in specs.iter().filter(|spec| view.is_none_or(|view| spec.id != view.info().command)) {
                    machine::control(ui, cx, spec);
                }
                if let Some(view) = view.filter(|_| submenu.is_none()) {
                    let info = view.info();
                    widgets::command_button(ui, cx.target, cx.bus, info.command, "Its window");
                }
            });
        }
    });
}

/// Not a card: the CPCs at the other end of the wire or the cable.
const NETWORK_PLAY: &str = "Network play";

/// Commands of a card: those of its menu, or of the submenu named.
type Group = (Option<&'static str>, Vec<&'static CommandSpec>);

/// Every card: its kind, its name, its commands.
fn cards() -> impl Iterator<Item = (&'static str, &'static str, Vec<Group>)> {
    let mut cards: Vec<(&str, &str, Vec<Group>)> = Vec::new();
    for (menus, specs) in machine::groups("Expansions") {
        let [kind, name, submenus @ ..] = menus else { continue };
        let group = (submenus.last().copied(), specs);
        match cards.iter_mut().find(|card| (card.0, card.1) == (*kind, *name)) {
            Some(card) => card.2.push(group),
            None => cards.push((*kind, *name, vec![group])),
        }
    }
    cards.into_iter()
}

impl ViewWindow for ExpansionsWindow {
    fn ui(&mut self, ui: &mut egui::Ui, cx: &mut Cx) {
        let mb = cx.target.motherboard();
        let session = cx.target.settings().and_then(|settings| settings.link_session.as_ref());
        let of = |name| match name {
            NETWORK_PLAY => session.map(|session| vec![("Session", session.clone())]),
            _ => facts(mb, name),
        };
        let cards: Vec<_> = cards().map(|(kind, name, specs)| (kind, name, specs, of(name))).collect();
        let count = cards.iter().filter(|(_, name, _, facts)| *name != NETWORK_PLAY && facts.is_some()).count();
        ui.horizontal(|ui| {
            ui.label(format!("{count} plugged"));
            ui.checkbox(&mut self.plugged, "Plugged only");
        });
        widgets::rule(ui);
        egui::ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| {
            let mut last = None;
            for (kind, name, specs, facts) in &cards {
                if facts.is_some() || !self.plugged {
                    if last.replace(kind) != Some(kind) {
                        ui.add_space(4.0);
                        ui.strong(*kind);
                    }
                    card(ui, cx, name, specs, facts.as_ref());
                }
            }
            if self.plugged && count == 0 {
                ui.weak("No card plugged");
            }
        });
    }

    fn save(&self) -> serde_json::Value {
        serde_json::to_value(self).unwrap_or_default()
    }

    fn load(&mut self, saved: &serde_json::Value) {
        if let Ok(saved) = serde::Deserialize::deserialize(saved) {
            *self = saved;
        }
    }
}

#[cfg(test)]
mod test {
    use super::*;

    /// A card plugged says so, one that is not does not.
    #[test]
    fn a_plugged_card_says_what_it_does() {
        let mut mb = Motherboard::default();
        assert!(cards().all(|(_, name, _)| facts(&mb, name).is_none()));
        mb.plug_expansion(Box::<bemu_core::mice::KempstonMouse>::default());
        assert_eq!(facts(&mb, "Kempston mouse").unwrap()[0].0, "X, Y");
    }

    /// Every submenu of the cards has its facts, and a build has the cards of its features, no other.
    #[test]
    fn the_windows_are_the_menus() {
        let cards_of: [(bool, &[&str]); 18] = [
            (true, &["Printer", "Kempston mouse", "MultiPlay"]),
            (cfg!(feature = "ext-playcity"), &["PlayCity"]),
            (cfg!(feature = "ext-play2cpc"), &["Play2CPC"]),
            (cfg!(feature = "ext-digiblaster"), &["Digiblaster", "AmDrum"]),
            (cfg!(feature = "ext-speech"), &["SSA-1", "DK'Tronics speech", "Techni-Musique speech"]),
            (cfg!(feature = "ext-willy"), &["Willy"]),
            (cfg!(feature = "ext-c4cpc"), &["C4CPC"]),
            (cfg!(feature = "ext-picogx"), &["PicoGX"]),
            (cfg!(feature = "ext-dandanator"), &["Dandanator"]),
            (cfg!(feature = "ext-albireo"), &["Albireo"]),
            (cfg!(feature = "ext-m4"), &["M4"]),
            (cfg!(feature = "ext-xmem"), &["X-MEM", "X-MASS"]),
            (cfg!(feature = "ext-nova"), &["Nova"]),
            (cfg!(feature = "ext-vortex"), &["Vortex RAM"]),
            (cfg!(feature = "ext-ulifac"), &["ULIfAC"]),
            (cfg!(feature = "ext-multiface"), &["Multiface II", "Mirage Imager", "Hackit"]),
            (cfg!(feature = "ext-link"), &["Virtual Net 96", "Link cable"]),
            (cfg!(feature = "ext-booster"), &["Booster"]),
        ];
        assert_eq!(cards_of.iter().map(|(_, names)| names.len()).sum::<usize>(), 27);
        let mut expected: Vec<&str> = cards_of.iter().filter(|(built, _)| *built).flat_map(|(_, names)| *names).copied().collect();
        let mut names: Vec<&str> = cards().map(|(_, name, _)| name).filter(|name| *name != NETWORK_PLAY).collect();
        expected.sort_unstable();
        names.sort_unstable();
        assert_eq!(names, expected, "a card with no facts, or not of this build");
        // those of a submenu too
        if cfg!(feature = "ext-ulifac") {
            let serial = cards().find(|(_, name, _)| *name == "ULIfAC").unwrap().2.into_iter().find(|(submenu, _)| *submenu == Some("Serial port"));
            assert!(serial.unwrap().1.iter().any(|spec| spec.id == "ulifac-serial-wifi"));
        }
    }
}
