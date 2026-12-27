//! The machine a front end asks for, said once: the command line, a page's configuration and an
//! app's settings each fill a [`MachineSpec`], and one function makes the machine of it.

use bemu_chips::crtc::CrtcType;
use bemu_chips::ga::GateArrayType;
use bemu_chips::ppi::Brand;
use bemu_core::motherboard::{CpcModel, MotherboardBuilder, Precision};
use bemu_input::keyboard::KeyboardLayout;

/// A speech synthesiser.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Speech {
    Ssa1,
    DkTronics,
    TechniMusique,
}

impl std::str::FromStr for Speech {
    type Err = String;

    fn from_str(name: &str) -> Result<Self, String> {
        match name {
            "ssa1" => Ok(Self::Ssa1),
            "dktronics" => Ok(Self::DkTronics),
            "technimusique" => Ok(Self::TechniMusique),
            other => Err(format!("ssa1, dktronics or technimusique, not {other:?}")),
        }
    }
}

/// What the host's mouse moves.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mouse {
    /// A Kempston mouse on the expansion port.
    Kempston,
    /// An AMX mouse on the joystick port.
    Amx,
    /// MHT's light gun, on the joystick port.
    Gunstick,
}

impl Mouse {
    /// The mouse of `name`; none for "none" and for no name.
    pub fn parse(name: &str) -> Result<Option<Self>, String> {
        match name {
            "" | "none" => Ok(None),
            "kempston" => Ok(Some(Self::Kempston)),
            "amx" => Ok(Some(Self::Amx)),
            "gunstick" => Ok(Some(Self::Gunstick)),
            other => Err(format!("none, kempston, amx or gunstick, not {other:?}")),
        }
    }
}

/// An Amstrad DMP2000 on the printer port.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Printer {
    /// Its character set, by its place in [`CHARSETS`].
    pub charset: u8,
    /// Printed at the pace of its head.
    pub realtime: bool,
    /// Where its pages are written, a prefix of file names.
    pub export_to: Option<&'static str>,
    /// Another EPROM than its own.
    pub font: Option<&'static [u8]>,
}

/// The countries of the DMP2000's character sets, in the order of its switches.
pub const CHARSETS: [&str; 9] = ["usa", "france", "germany", "uk", "denmark", "sweden", "italy", "spain", "japan"];

/// The DMP2000's character set of `country`.
pub fn charset(country: &str) -> Result<u8, String> {
    CHARSETS
        .iter()
        .position(|name| name.eq_ignore_ascii_case(country))
        .map(|position| position as u8)
        .ok_or_else(|| CHARSETS.join(", "))
}

/// The Gate Array of `name`.
pub fn gate_array(name: &str) -> Result<GateArrayType, String> {
    match name {
        "40010" => Ok(GateArrayType::Ga40010),
        "40007" | "40008" => Ok(GateArrayType::Ga40007_8),
        _ => Err("40007, 40008 or 40010".to_owned()),
    }
}

/// The name of the boot banner.
pub fn brand(name: &str) -> Result<Brand, String> {
    Ok(match name.to_ascii_lowercase().as_str() {
        "amstrad" => Brand::Amstrad,
        "schneider" => Brand::Schneider,
        "awa" => Brand::Awa,
        "orion" => Brand::Orion,
        "saisho" => Brand::Saisho,
        "solavox" => Brand::Solavox,
        "triumph" => Brand::Triumph,
        "isp" | "lsp" => Brand::Lsp,
        other => return Err(format!("unknown brand {other:?}")),
    })
}

/// The RAM of a 4MB expansion, in KB, beside the standard sizes.
pub const LARGE_RAM_KB: usize = 4160;

/// A machine: what is left out is the model's own. The cards here are the ones that need no
/// file; the others are plugged in the machine made (see [`crate::commands::cards`]).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct MachineSpec {
    pub model: Option<CpcModel>,
    pub crtc: Option<CrtcType>,
    pub gate_array: Option<GateArrayType>,
    pub precision: Option<Precision>,
    /// All the RAM, in KB: 64 to 576 by 64, or [`LARGE_RAM_KB`].
    pub ram_kb: Option<usize>,
    /// A disc interface fitted (a DDI-1 on a 464) or removed.
    pub disc_interface: Option<bool>,
    pub brand: Option<Brand>,
    /// The language of the ROMs and of their keyboard.
    pub language: Option<KeyboardLayout>,
    pub playcity: bool,
    pub amdrum: bool,
    pub digiblaster: bool,
    pub speech: Vec<Speech>,
    pub mice: Vec<Mouse>,
    pub printer: Option<Printer>,
    /// Willy with an OPL3LPT at this base.
    pub willy_opl3: Option<u16>,
}

/// A card this build has not: `name` comes with `feature`.
#[allow(dead_code)]
fn left_out(name: &str, feature: &str) -> String {
    format!("{name}: this bemu is built without the \"{feature}\" feature")
}

impl MachineSpec {
    /// The machine's builder (interrupts enabled, as the firmware expects), or what of the
    /// description cannot be. (Whether such a CPC was made is the builder's `check`.)
    pub fn builder(&self) -> Result<MotherboardBuilder, String> {
        let mut builder = MotherboardBuilder::default();
        builder.enable_interruptions();
        if let Some(model) = self.model {
            builder.set_model(model);
        }
        if let Some(crtc) = self.crtc {
            builder.set_crtc(crtc);
        }
        if let Some(gate_array) = self.gate_array {
            builder.set_gate_array_type(gate_array);
        }
        if let Some(precision) = self.precision {
            builder.set_precision(precision);
        }
        match self.ram_kb {
            None => {}
            Some(LARGE_RAM_KB) => {
                builder.plug_large_ram_expansion(64);
            }
            Some(kb) if (64..=576).contains(&kb) && kb % 64 == 0 => {
                builder.set_extra_ram_pages(kb / 64 - 1);
            }
            Some(kb) => return Err(format!("the RAM is 64, 128, ... 576 or {LARGE_RAM_KB} KB, not {kb}")),
        }
        if let Some(fitted) = self.disc_interface {
            builder.set_disc_interface(fitted);
        }
        if let Some(brand) = self.brand {
            builder.set_brand(brand);
        }
        if let Some(language) = self.language {
            builder.set_keyboard_layout(language);
        }
        if self.playcity {
            #[cfg(feature = "ext-playcity")]
            builder.plug::<bemu_core::sound_cards::PlayCity>();
            #[cfg(not(feature = "ext-playcity"))]
            return Err(left_out("the PlayCity", "playcity"));
        }
        if self.amdrum {
            #[cfg(feature = "ext-digiblaster")]
            builder.plug::<bemu_core::sound_cards::AmDrum>();
            #[cfg(not(feature = "ext-digiblaster"))]
            return Err(left_out("the AmDrum", "digiblaster"));
        }
        if self.digiblaster {
            #[cfg(feature = "ext-digiblaster")]
            builder.plug_digiblaster();
            #[cfg(not(feature = "ext-digiblaster"))]
            return Err(left_out("the Digiblaster", "digiblaster"));
        }
        #[allow(unused_variables)]
        for speech in &self.speech {
            #[cfg(feature = "ext-speech")]
            match speech {
                Speech::Ssa1 => builder.plug::<bemu_core::sound_cards::Ssa1>(),
                Speech::DkTronics => builder.plug::<bemu_core::sound_cards::DkSpeech>(),
                Speech::TechniMusique => builder.plug::<bemu_core::sound_cards::TechniMusique>(),
            };
            #[cfg(not(feature = "ext-speech"))]
            return Err(left_out("a speech synthesiser", "speech"));
        }
        for mouse in &self.mice {
            match mouse {
                Mouse::Kempston => builder.plug::<bemu_core::mice::KempstonMouse>(),
                Mouse::Amx => builder.plug_amx_mouse(),
                Mouse::Gunstick => builder.plug_gunstick(),
            };
        }
        if let Some(printer) = self.printer {
            if let Some(font) = printer.font {
                builder.set_dmp2000_font(font);
            }
            builder.plug_dmp2000();
            if let Some(prefix) = printer.export_to {
                builder.export_dmp2000_to(prefix);
            }
            builder.set_dmp2000(printer.charset, printer.realtime);
        }
        #[allow(unused_variables)]
        if let Some(base) = self.willy_opl3 {
            #[cfg(feature = "ext-willy")]
            builder.plug_willy_opl3(base);
            #[cfg(not(feature = "ext-willy"))]
            return Err(left_out("Willy", "willy"));
        }
        Ok(builder)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_description_makes_its_machine() {
        let spec = MachineSpec {
            model: Some(CpcModel::Cpc464),
            crtc: Some(CrtcType::Crtc2),
            gate_array: Some(gate_array("40007").unwrap()),
            ram_kb: Some(576),
            disc_interface: Some(true),
            brand: Some(brand("Schneider").unwrap()),
            mice: vec![Mouse::Kempston],
            ..MachineSpec::default()
        };
        let mb = spec.builder().unwrap().build();
        assert_eq!(mb.model(), CpcModel::Cpc464);
        assert_eq!(mb.crtc_type(), CrtcType::Crtc2);
        assert_eq!(mb.total_ram_kb(), 576);
        assert!(mb.has_disc_interface());
        assert!(mb.has_expansion::<bemu_core::mice::KempstonMouse>());
    }

    #[test]
    fn what_cannot_be_is_told() {
        let ram = MachineSpec { ram_kb: Some(100), ..MachineSpec::default() };
        assert!(ram.builder().is_err_and(|e| e.contains("not 100")));
        let large = MachineSpec { ram_kb: Some(LARGE_RAM_KB), ..MachineSpec::default() };
        assert!(large.builder().is_ok());
        // no such CPC was made
        let never = MachineSpec { model: Some(CpcModel::Cpc664), crtc: Some(CrtcType::Crtc4), ..MachineSpec::default() };
        assert!(never.builder().unwrap().check().is_err());
        assert_eq!(charset("France"), Ok(1));
        assert!(charset("mars").is_err() && gate_array("1").is_err() && brand("x").is_err());
        assert_eq!(Mouse::parse("none"), Ok(None));
        assert_eq!("dktronics".parse(), Ok(Speech::DkTronics));
    }
}
