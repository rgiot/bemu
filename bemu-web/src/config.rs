//! The machine and display an embedding page asks for, as a JavaScript object.

use bemu::crtc::CrtcType;
use bemu::display::DisplayMode;
use bemu::ga::GateArrayType;
use bemu::motherboard::{CpcModel, MotherboardBuilder};
use bemu::ppi::Brand;
use serde::Deserialize;

/// `{ model, crtc, gateArray, ramKb, discInterface, driveA, driveB, playcity, digiblaster, amdrum, speech, dmp2000, dmp2000Charset, willyOpl3, mouse, language, brand, display, curvature, blackLevel }`, each optional:
/// a 6128 with its own disc interface, CRTC 0, Gate Array 40010, ctm display by default.
#[derive(Deserialize, Default, Clone, Debug)]
#[serde(rename_all = "camelCase", default, deny_unknown_fields)]
pub struct Config {
    /// "464", "664" or "6128"; a CPC+ (its ASIC is CRTC 3 whatever `crtc` says, and it takes a cartridge,
    /// see `Emulator::insert_cartridge`): "464plus", "6128plus" or "gx4000".
    pub model: Option<String>,
    /// 0 to 4 (1 is a 1A), "1A" or "1B".
    #[serde(deserialize_with = "bemu::crtc::setting::deserialize")]
    pub crtc: Option<CrtcType>,
    /// How finely the machine is stepped: "auto" (the default: what the Gate Array's ticks
    /// give, stepped on the Z80's clock; the detail of the picture is given up above 100 % and
    /// while the page does not keep up), "ga" (every tick of the Gate Array) or "nop" (the
    /// picture made a character of the CRTC at a time).
    pub precision: Option<String>,
    /// "40007", "40008" or "40010".
    pub gate_array: Option<String>,
    /// All the RAM, in KB: 64 to 576 by 64 (the standard extra banks), or 4160 (a 4MB expansion).
    pub ram_kb: Option<usize>,
    /// A disc interface fitted (a DDI-1 on a 464) or removed; the model's own if unset.
    pub disc_interface: Option<bool>,
    /// The drives: "3" (a CPC's own: one head, the disc turned by hand), "3.5" (double sided,
    /// its side chosen by the FDC: the default, which reads every disc image) or "gotek".
    pub drive_a: Option<String>,
    pub drive_b: Option<String>,
    /// A PlayCity plugged (two more AYs and a CTC).
    pub playcity: Option<bool>,
    /// A Digiblaster plugged (a DAC on the printer port).
    pub digiblaster: Option<bool>,
    /// An AmDrum plugged (a DAC at &FFxx).
    pub amdrum: Option<bool>,
    /// A speech synthesiser plugged: "ssa1", "dktronics" or "technimusique".
    pub speech: Option<String>,
    /// An Amstrad DMP2000 printer on the printer port; what it prints comes back with `printout()`.
    pub dmp2000: Option<bool>,
    /// The DMP2000's character set: "usa", "france", "germany", "uk", "denmark", "sweden", "italy",
    /// "spain" or "japan" ("usa" by default).
    pub dmp2000_charset: Option<String>,
    /// Willy with an OPL3LPT plugged: true (at &FEBC) or its base ("&FEAC"...).
    pub willy_opl3: Option<WillyOpl3>,
    /// "en" (the default) or "fr": the French 6128's ROMs, AZERTY keyboard.
    pub language: Option<String>,
    /// The name of the boot banner: "amstrad", "schneider", "awa", "orion", "saisho", "solavox",
    /// "triumph" or "isp".
    pub brand: Option<String>,
    /// "raw", or a CRT: "ctm", "trinitron", "gt65" (or "gt64", green), "mm12" (grey), "atari".
    pub display: Option<String>,
    /// How curved a CRT's glass is, times its profile's bulge: 0 (flat) to 4, 1 by default.
    pub curvature: Option<f32>,
    /// The level a black ink is drawn at, 0-255 (8 by default: a tube's dark grey).
    pub black_level: Option<u8>,
    /// The picture brighter or darker, -100 to 100 (0 by default: as it is).
    pub brightness: Option<i8>,
    /// The monitor's H-hold and V-hold knobs, -100 to 100 (0 by default: steady).
    pub h_hold: Option<i8>,
    pub v_hold: Option<i8>,
    /// "symbolic" (the default: a key types its character) or "positional" (a key presses the
    /// CPC key at its place, for games).
    pub keyboard: Option<String>,
    /// What the page's mouse moves: "kempston" (a Kempston mouse on the expansion port), "amx"
    /// (an AMX mouse on the joystick port) or "gunstick" (MHT's light gun, on the joystick port).
    pub mouse: Option<String>,
    /// The menu bar, the command palette (Ctrl+Shift+P) and the debugger's windows over the
    /// picture: true by default on WebGPU / WebGL (never on Canvas 2D); false hides them.
    pub menu: Option<bool>
}

/// `willyOpl3`: `true` (at &FEBC) or the base its jumper sets (`"&FEAC"`...).
#[derive(Deserialize, Clone, Debug)]
#[serde(untagged)]
pub enum WillyOpl3 {
    Plugged(bool),
    At(String)
}

impl Config {
    pub fn from_js(value: wasm_bindgen::JsValue) -> Result<Self, String> {
        if value.is_undefined() || value.is_null() {
            return Ok(Self::default());
        }
        serde_wasm_bindgen::from_value(value).map_err(|e| format!("configuration: {e}"))
    }

    /// The preferences the configuration sets (their keys: the `Config` column of
    /// `doc/menu-ui.csv`), over those the page kept.
    pub fn preferences_given(&self) -> Vec<&'static str> {
        [
            (self.display.is_some(), "rendering"),
            (self.curvature.is_some(), "curvature"),
            (self.brightness.is_some(), "brightness"),
            (self.h_hold.is_some(), "hHold"),
            (self.v_hold.is_some(), "vHold"),
            (self.keyboard.is_some(), "keyboard"),
        ]
        .into_iter()
        .filter_map(|(given, key)| given.then_some(key))
        .collect()
    }

    /// The machine (interrupts enabled, as the firmware expects).
    pub fn machine(&self) -> Result<MotherboardBuilder, String> {
        let mut builder = MotherboardBuilder::default();
        builder.enable_interruptions();
        if let Some(model) = &self.model {
            builder.set_model(model.parse::<CpcModel>()?);
        }
        if let Some(crtc) = self.crtc {
            builder.set_crtc(crtc);
        }
        builder.set_precision(match &self.precision {
            Some(precision) => precision.parse()?,
            None => bemu::motherboard::Precision::Auto,
        });
        if let Some(ga) = &self.gate_array {
            builder.set_gate_array_type(match ga.as_str() {
                "40010" => GateArrayType::Ga40010,
                "40007" | "40008" => GateArrayType::Ga40007_8,
                other => return Err(format!("gateArray must be 40007, 40008 or 40010, not {other:?}"))
            });
        }
        match self.ram_kb {
            None => {},
            Some(4160) => {
                builder.plug_large_ram_expansion(64);
            },
            Some(kb) if (64..=576).contains(&kb) && kb % 64 == 0 => {
                builder.set_extra_ram_pages(kb / 64 - 1);
            },
            Some(kb) => return Err(format!("ramKb must be 64, 128, ... 576 or 4160, not {kb}"))
        }
        if let Some(fitted) = self.disc_interface {
            builder.set_disc_interface(fitted);
        }
        if let Some(brand) = &self.brand {
            builder.set_brand(brand_of(brand)?);
        }
        // the cards that need no file
        macro_rules! plug {
            ($(($wanted:expr, $feature:literal, $card:ident),)*) => {$(
                if $wanted {
                    #[cfg(feature = $feature)]
                    builder.plug::<bemu::sound_cards::$card>();
                    #[cfg(not(feature = $feature))]
                    return Err(concat!("this build has no ", stringify!($card)).into());
                }
            )*};
        }
        let speech = self.speech.as_deref();
        plug!(
            (self.playcity == Some(true), "ext-playcity", PlayCity),
            (self.amdrum == Some(true), "ext-digiblaster", AmDrum),
            (speech == Some("ssa1"), "ext-speech", Ssa1),
            (speech == Some("dktronics"), "ext-speech", DkSpeech),
            (speech == Some("technimusique"), "ext-speech", TechniMusique),
        );
        if let Some(other) = speech.filter(|name| !["ssa1", "dktronics", "technimusique"].contains(name)) {
            return Err(format!("speech must be ssa1, dktronics or technimusique, not {other:?}"));
        }
        match self.mouse.as_deref() {
            None | Some("none") => {},
            Some("kempston") => {
                builder.plug::<bemu::mice::KempstonMouse>();
            },
            Some("amx") => {
                builder.plug_amx_mouse();
            },
            Some("gunstick") => {
                builder.plug_gunstick();
            },
            Some(other) => return Err(format!("mouse must be kempston, amx or gunstick, not {other:?}"))
        }
        if self.digiblaster == Some(true) {
            #[cfg(feature = "ext-digiblaster")]
            builder.plug_digiblaster();
            #[cfg(not(feature = "ext-digiblaster"))]
            return Err("digiblaster: this build has no Digiblaster".into());
        }
        if self.dmp2000 == Some(true) {
            builder.plug_dmp2000();
            if let Some(country) = &self.dmp2000_charset {
                const COUNTRIES: [&str; 9] = ["usa", "france", "germany", "uk", "denmark", "sweden", "italy", "spain", "japan"];
                let charset = COUNTRIES
                    .iter()
                    .position(|name| name.eq_ignore_ascii_case(country))
                    .ok_or_else(|| format!("dmp2000Charset must be one of {}, not {country:?}", COUNTRIES.join(", ")))?;
                builder.set_dmp2000(charset as u8, false);
            }
        } else if self.dmp2000_charset.is_some() {
            return Err("dmp2000Charset needs dmp2000: true".into());
        }
        match &self.willy_opl3 {
            None | Some(WillyOpl3::Plugged(false)) => {},
            #[cfg(feature = "ext-willy")]
            Some(WillyOpl3::Plugged(true)) => {
                builder.plug_willy_opl3(bemu::willy::OPL3_BASE);
            },
            #[cfg(feature = "ext-willy")]
            Some(WillyOpl3::At(base)) => {
                builder.plug_willy_opl3(bemu::willy::parse_base(base).map_err(|e| format!("willyOpl3: {e}"))?);
            },
            #[cfg(not(feature = "ext-willy"))]
            Some(_) => return Err("willyOpl3: this build has no Willy".into())
        }
        match self.language.as_deref() {
            None | Some("en") => {},
            Some("fr") if self.model.as_deref().is_none_or(|model| model == "6128") => {
                builder.set_keyboard_layout(bemu::keyboard::KeyboardLayout::French);
            },
            Some("fr") => return Err("language fr: there are French ROMs for the 6128 only".to_owned()),
            Some(id @ ("es" | "dk")) if self.model.as_deref().is_none_or(|model| model == "6128") => {
                builder.set_keyboard_layout(bemu::keyboard::KeyboardLayout::from_id(id).unwrap_or_default());
            },
            Some("es" | "dk") => return Err("language es, dk: for the 6128 only here".to_owned()),
            Some(other) => return Err(format!("language must be en, fr, es or dk, not {other:?}"))
        }
        Ok(builder)
    }

    pub fn display(&self) -> Result<DisplayMode, String> {
        match self.display.as_deref().unwrap_or("ctm").parse()? {
            // the page's monitor is a tube's
            DisplayMode::Lcd => Err("the lcd display is not available in a page".to_owned()),
            mode => Ok(mode),
        }
    }

    pub fn curvature(&self) -> Result<f32, String> {
        match self.curvature {
            None => Ok(1.0),
            Some(c) if (0.0..=4.0).contains(&c) => Ok(c),
            Some(c) => Err(format!("curvature must be 0 to 4, not {c}"))
        }
    }

    pub fn keyboard(&self) -> Result<bemu::input::KeyboardMapping, String> {
        self.keyboard.as_deref().unwrap_or("symbolic").parse()
    }

    /// The kinds of drives A and B (see `drive_a`).
    pub fn drive_kinds(&self) -> Result<[bemu::fdc::DriveKind; 2], String> {
        use bemu::fdc::DriveKind;
        let kind = |name: &Option<String>, drive: &str| match name.as_deref() {
            None | Some("3.5") => Ok(DriveKind::ThreeAndHalfInch),
            Some("3") => Ok(DriveKind::ThreeInch),
            Some("gotek") => Ok(DriveKind::Gotek),
            Some(other) => Err(format!("{drive} must be \"3\", \"3.5\" or \"gotek\", not {other:?}"))
        };
        Ok([kind(&self.drive_a, "driveA")?, kind(&self.drive_b, "driveB")?])
    }

    pub fn black_level(&self) -> u8 {
        self.black_level.unwrap_or(8)
    }

    /// A monitor with the black level and the hold knobs the config says.
    pub fn monitor(&self) -> bemu::monitor::Monitor {
        bemu::monitor::Monitor::default()
            .with_black_level(self.black_level())
            .with_brightness(self.brightness.unwrap_or(0))
            .with_holds(self.h_hold.unwrap_or(0), self.v_hold.unwrap_or(0))
    }
}

fn brand_of(name: &str) -> Result<Brand, String> {
    Ok(match name.to_ascii_lowercase().as_str() {
        "amstrad" => Brand::Amstrad,
        "schneider" => Brand::Schneider,
        "awa" => Brand::Awa,
        "orion" => Brand::Orion,
        "saisho" => Brand::Saisho,
        "solavox" => Brand::Solavox,
        "triumph" => Brand::Triumph,
        "isp" | "lsp" => Brand::Lsp,
        other => return Err(format!("unknown brand {other:?}"))
    })
}

#[cfg(test)]
mod test {
    use super::*;

    fn config(json: &str) -> Result<Config, String> {
        serde_json::from_str(json).map_err(|e| e.to_string())
    }

    #[test]
    fn a_configuration_builds_its_machine() {
        let c = config(r#"{"model": "464", "crtc": 2, "gateArray": "40007", "ramKb": 576, "discInterface": true,
                           "brand": "Schneider", "display": "ctm", "blackLevel": 0}"#)
            .unwrap();
        let machine = c.machine().unwrap();
        assert_eq!(machine.crtc(), CrtcType::Crtc2);
        assert_eq!(machine.gate_array_type(), GateArrayType::Ga40007_8);
        assert!(!c.display().unwrap().is_raw());
        assert_eq!(c.black_level(), 0);
        let mb = machine.build();
        assert_eq!(mb.model(), CpcModel::Cpc464);
        assert!(mb.has_disc_interface());

        assert!(config("{}").unwrap().machine().is_ok(), "all defaults");
        assert!(config(r#"{"crtc": 5}"#).is_err());
        assert_eq!(config(r#"{"crtc": 1}"#).unwrap().crtc, Some(CrtcType::Crtc1A));
        assert_eq!(config(r#"{"crtc": "1a"}"#).unwrap().crtc, Some(CrtcType::Crtc1A));
        assert_eq!(config(r#"{"crtc": "1B"}"#).unwrap().crtc, Some(CrtcType::Crtc1B));
        assert!(config(r#"{"ramKb": 100}"#).unwrap().machine().is_err());
        assert!(config(r#"{"model": "6129"}"#).unwrap().machine().is_err());
        assert!(config(r#"{"display": "tv"}"#).unwrap().display().is_err());
        assert!(config(r#"{"display": "lcd"}"#).unwrap().display().is_err());
        assert!(config(r#"{"colour": true}"#).is_err(), "unknown fields are refused");
        let french = config(r#"{"language": "fr"}"#).unwrap().machine().unwrap().build();
        assert_eq!(french.keyboard_layout(), bemu::keyboard::KeyboardLayout::French);
        assert!(config(r#"{"language": "fr", "model": "464"}"#).unwrap().machine().is_err());
        assert!(config(r#"{"language": "de"}"#).unwrap().machine().is_err());
    }

    #[test]
    fn the_drives_are_3_5_unless_asked() {
        use bemu::fdc::DriveKind::*;
        assert_eq!(config("{}").unwrap().drive_kinds().unwrap(), [ThreeAndHalfInch, ThreeAndHalfInch]);
        let asked = config(r#"{"driveA": "3", "driveB": "gotek"}"#).unwrap();
        assert_eq!(asked.drive_kinds().unwrap(), [ThreeInch, Gotek]);
        assert!(config(r#"{"driveA": "5.25"}"#).unwrap().drive_kinds().is_err());
    }

    #[cfg(feature = "ext-willy")]
    #[test]
    fn willy_with_an_opl3_is_plugged_at_its_base() {
        let plugged = |json: &str| {
            let mb = config(json).unwrap().machine().unwrap().build();
            mb.expansion_port().and_then(|port| port.device::<bemu::willy::Opl3Lpt>()).map(|card| card.base())
        };
        assert_eq!(plugged(r#"{"willyOpl3": true}"#), Some(0xfebc));
        assert_eq!(plugged(r#"{"willyOpl3": "&FEAC"}"#), Some(0xfeac));
        assert_eq!(plugged(r#"{"willyOpl3": false}"#), None);
        assert!(config(r#"{"willyOpl3": "&FE00"}"#).unwrap().machine().is_err());
    }
}
