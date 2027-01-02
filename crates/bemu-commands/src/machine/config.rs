//! A front end's settings (JSON, camelCase), and the machine they make: a 6128 seen on a CTM644 by
//! default, optionally with the M4 board (its WiFi, RulezCharge), UniDOS on top of AMSDOS, the
//! PlayCity, and the media started by themselves (autorun).

use bemu_chips::fdc::{DriveKind, FdcDrive};
use bemu_display::display::DisplayMode;
use bemu_core::motherboard::{CpcModel, Motherboard};
use bemu_base::roms::load_rom;
use serde::{Deserialize, Serialize};

#[derive(Deserialize, Serialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase", default, deny_unknown_fields)]
pub struct Config {
    /// "464", "664", "6128", "6128plus", "464plus" or "gx4000".
    pub model: String,
    /// The CRTC: 0-4 (1 is a 1A), "1A" or "1B" (none: the model's).
    #[serde(with = "bemu_chips::crtc::setting")]
    pub crtc: Option<bemu_chips::crtc::CrtcType>,
    /// All the RAM, in KB: 64 to 576 by 64, or 4160 (a 4 MB card); none: the model's.
    pub ram_kb: Option<usize>,
    /// How finely the machine is stepped: "auto" (every tick of the Gate Array; as nop while
    /// the host does not keep up, or runs the machine faster than a CPC), "ga" (every tick of
    /// the Gate Array) or "nop" (by short cuts, the picture made a character of the CRTC at a
    /// time).
    pub precision: String,
    /// The language of the ROMs and of their keyboard: "en", "fr" (AZERTY) or "es" (464, 6128,
    /// Plus), or "dk" (464, 6128). One the model has no ROMs of is left as English.
    pub language: String,
    /// "ctm" (the CTM644 colour monitor, on a CPC+ its CM14), "krusty" (one CTM644 as measured), "cm14"
    /// (the colour monitor of the Plus, as measured), "gt65" (green), "mm12" (grey), "trinitron", "atari" or
    /// "raw" (the picture without a monitor: the cheapest).
    pub display: String,
    /// How curved the glass is, 0 (flat) to 4.
    pub curvature: f32,
    /// The M4 board, its SD card the app's folder.
    pub m4: bool,
    /// The M4's WiFi (the phone's network).
    pub m4_wifi: bool,
    /// RulezCharge in slot 5 (|RZ), with the M4's WiFi.
    pub rulezcharge: bool,
    /// UniDOS (and its M4 node) above AMSDOS.
    pub unidos: bool,
    /// The PlayCity (two more AYs).
    pub playcity: bool,
    /// A disc or a tape is started by itself once the machine has booted.
    pub autorun: bool,
    /// Sound.
    pub audio: bool,
    /// The disc drive heard too, its recording downloaded the first time (a build with `drive-sounds`).
    pub drive_sounds: bool,
    /// The keyboard heard too (a build with `keyboard-sounds`).
    pub keyboard_sounds: bool,
    /// What the host's mouse moves: "none", "kempston" (a Kempston mouse on the expansion port),
    /// "amx" (an AMX mouse on the joystick port) or "gunstick" (MHT's light gun, on the
    /// joystick port).
    pub mouse: String,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            model: "6128".to_owned(),
            crtc: None,
            ram_kb: None,
            precision: "auto".to_owned(),
            language: "en".to_owned(),
            display: "ctm".to_owned(),
            curvature: 1.0,
            m4: false,
            m4_wifi: false,
            rulezcharge: false,
            unidos: false,
            playcity: false,
            autorun: true,
            audio: true,
            drive_sounds: false,
            keyboard_sounds: false,
            mouse: "none".to_owned(),
        }
    }
}

impl Config {
    /// From the app's JSON; an empty string is the defaults.
    pub fn from_json(json: &str) -> Result<Self, String> {
        if json.trim().is_empty() {
            return Ok(Self::default());
        }
        serde_json::from_str(json).map_err(|e| format!("settings: {e}"))
    }

    pub fn display(&self) -> Result<DisplayMode, String> {
        match self.display.parse()? {
            // this machine's monitor is a tube's (`Machine::monitor`)
            DisplayMode::Lcd => Err("the lcd display is not available here".to_owned()),
            mode => Ok(mode),
        }
    }

    pub fn curvature(&self) -> f32 {
        self.curvature.clamp(0.0, 4.0)
    }

    /// The model configured; `crtc = 3` makes it its CPC+ (the CRTC is inside the ASIC).
    pub fn model(&self) -> Result<CpcModel, String> {
        let model = self.model.parse::<CpcModel>()?;
        Ok(match self.crtc {
            Some(bemu_chips::crtc::CrtcType::Crtc3) => model.for_crtc(3),
            _ => model,
        })
    }

    /// The precision asked for.
    pub fn precision(&self) -> Result<bemu_core::motherboard::Precision, String> {
        self.precision.parse()
    }

    /// Settings that determine the motherboard, its ROMs and expansions.
    pub(crate) fn requires_restart(&self, other: &Self) -> bool {
        self.model != other.model
            || self.crtc != other.crtc
            || self.ram_kb != other.ram_kb
            || self.language != other.language
            || self.m4 != other.m4
            || self.m4_wifi != other.m4_wifi
            || self.rulezcharge != other.rulezcharge
            || self.unidos != other.unidos
            || self.playcity != other.playcity
    }

    /// This machine with the picture, the sound, the mouse and the autorun of `host`.
    pub(crate) fn on_the_host_of(self, host: &Self) -> Self {
        Self {
            precision: host.precision.clone(),
            display: host.display.clone(),
            curvature: host.curvature,
            autorun: host.autorun,
            audio: host.audio,
            drive_sounds: host.drive_sounds,
            keyboard_sounds: host.keyboard_sounds,
            mouse: host.mouse.clone(),
            ..self
        }
    }

    /// The machine, `model` replacing the configured one (a cartridge needs a CPC+), with its
    /// expansions and ROMs; `sd`: the M4's SD card folder.
    pub fn build(&self, model: Option<CpcModel>, #[allow(unused_variables)] sd: &std::path::Path) -> Result<Motherboard, String> {
        let model = match model {
            Some(model) => model,
            None => self.model()?,
        };
        let language = match self.language.as_str() {
            "" => None,
            id => match bemu_input::keyboard::KeyboardLayout::from_id(id) {
                // (no ROMs of it for this model: the English ones)
                Some(layout) => Some(layout).filter(|layout| layout.fits(model)),
                None => return Err(format!("language must be en, fr, es or dk, not {id:?}")),
            },
        };
        let spec = crate::machine_spec::MachineSpec {
            model: Some(model),
            crtc: self.crtc,
            ram_kb: self.ram_kb,
            precision: Some(self.precision()?),
            language,
            playcity: self.playcity,
            ..Default::default()
        };
        let builder = spec.builder()?;
        // no such CPC was made (a 664 with a CRTC 4, a CPC+ with another CRTC than its ASIC's)
        builder.check()?;
        let mut motherboard = builder.build();
        // the drives of the 6128 and the CPC+
        let disc = motherboard.has_disc_interface();
        motherboard.fdc_mut().set_drive_kind(FdcDrive::A, DRIVE);
        #[cfg(feature = "ext-m4")]
        if self.m4 {
            std::fs::create_dir_all(sd).map_err(|e| format!("{}: {e}", sd.display()))?;
            let slot = if self.unidos && disc {
                bemu_ext_m4::m4::M4_ROM_SLOT_WITH_UNIDOS
            } else {
                bemu_ext_m4::m4::M4_ROM_SLOT
            };
            let files = crate::commands::DeviceFiles {
                m4_sd: Some(sd.to_owned()),
                m4_slot: slot,
                m4_wifi: self.m4_wifi,
                ..Default::default()
            };
            motherboard.plug_expansion(Box::new(crate::commands::cards::m4(&files)?));
        }
        #[cfg(not(feature = "ext-m4"))]
        if self.m4 {
            return Err("this build has no M4 board".into());
        }
        for (slot, rom) in self.roms(disc) {
            motherboard.set_upper_rom(slot, Some(&load_rom(rom)?))?;
        }
        self.plug_mouse(&mut motherboard)?;
        motherboard.restart();
        Ok(motherboard)
    }

    /// The pointing device of [`Config::mouse`] on `motherboard`, the others unplugged.
    pub(crate) fn plug_mouse(&self, motherboard: &mut Motherboard) -> Result<(), String> {
        use bemu_core::mice::{AmxMouse, Gunstick, KempstonMouse};
        motherboard.unplug_expansion::<KempstonMouse>();
        motherboard.unplug_joystick_port();
        use crate::machine_spec::Mouse;
        match Mouse::parse(&self.mouse).map_err(|e| format!("mouse must be {e}"))? {
            None => {}
            Some(Mouse::Kempston) => motherboard.plug_expansion(Box::new(KempstonMouse::default())),
            Some(Mouse::Amx) => motherboard.plug_joystick_port(Box::new(AmxMouse::default())),
            Some(Mouse::Gunstick) => motherboard.plug_joystick_port(Box::new(Gunstick::default())),
        }
        Ok(())
    }

    /// The upper ROMs (slot, inner name) besides the model's.
    fn roms(&self, disc: bool) -> Vec<(u8, &'static str)> {
        let mut roms = Vec::new();
        // UniDOS replaces AMSDOS's commands, a disc interface needed
        if self.unidos && disc {
            roms.extend([(7, "inner://unidos"), (14, "inner://unitools"), (15, "inner://amsdos")]);
            if self.m4 {
                roms.push((1, "inner://unidos-m4"));
            }
        }
        if self.m4 && self.m4_wifi && self.rulezcharge {
            roms.push((5, "inner://rulezcharge"));
        }
        roms
    }
}

/// Drive A: what the CPCs still in use have, and what the demos of today are made for. Some of
/// their loaders start the motor faster than a 3" drive gets to its speed.
pub(crate) const DRIVE: DriveKind = DriveKind::ThreeAndHalfInch;

#[cfg(test)]
mod tests {
    use super::*;

    fn sd() -> std::path::PathBuf {
        let dir = std::env::temp_dir().join(format!("bemu-config-sd-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn the_defaults_make_the_default_machine() {
        let config = Config::from_json("").unwrap();
        assert_eq!(config, Config::default());
        assert!(!config.m4 && !config.rulezcharge, "the lighter machine by default");
        assert!(!config.display().unwrap().is_raw(), "the CTM by default");
        config.build(None, &sd()).unwrap();
    }

    /// The M4 with its WiFi and RulezCharge, and UniDOS: their ROMs are embedded with the features.
    #[cfg(all(feature = "ext-m4-wifi", feature = "os-unidos"))]
    #[test]
    fn the_whole_machine_is_built() {
        let config = Config { m4: true, m4_wifi: true, rulezcharge: true, unidos: true, ..Config::default() };
        let mb = config.build(None, &sd()).unwrap();
        assert!(mb.has_expansion::<bemu_ext_m4::m4::M4Board>());
        assert!(mb.upper_rom(5).is_some(), "RulezCharge");
        assert!(mb.upper_rom(1).is_some(), "UniDOS's M4 node");
        assert_eq!(bemu_basic::autorun::boot_seconds(&mb), bemu_basic::autorun::AUTORUN_EXPANDED_AT_SECONDS);
    }

    #[test]
    fn only_motherboard_settings_require_restart() {
        let config = Config { m4: true, m4_wifi: true, rulezcharge: true, unidos: true, ..Config::default() };
        let live = [
            Config { display: "raw".into(), ..config.clone() },
            Config { curvature: 0.0, ..config.clone() },
            Config { audio: false, ..config.clone() },
            Config { autorun: false, ..config.clone() },
        ];
        let hardware = [
            Config { model: "464".into(), ..config.clone() },
            Config { crtc: Some(bemu_chips::crtc::CrtcType::Crtc1A), ..config.clone() },
            Config { ram_kb: Some(576), ..config.clone() },
            Config { language: "fr".into(), ..config.clone() },
            Config { m4: false, ..config.clone() },
            Config { m4_wifi: false, ..config.clone() },
            Config { rulezcharge: false, ..config.clone() },
            Config { unidos: false, ..config.clone() },
            Config { playcity: true, ..config.clone() },
        ];
        for changed in live {
            assert!(!config.requires_restart(&changed), "{changed:?}");
        }
        for changed in hardware {
            assert!(config.requires_restart(&changed), "{changed:?}");
        }
    }

    #[test]
    fn settings_are_read_and_checked() {
        let config = Config::from_json(r#"{"display": "raw", "m4": false, "unidos": false}"#).unwrap();
        assert!(config.display().unwrap().is_raw());
        let mb = config.build(None, &sd()).unwrap();
        #[cfg(feature = "ext-m4")]
        assert!(!mb.has_expansion::<bemu_ext_m4::m4::M4Board>());
        assert_eq!(bemu_basic::autorun::boot_seconds(&mb), bemu_basic::autorun::AUTORUN_AT_SECONDS);
        assert!(Config::from_json(r#"{"colour": true}"#).is_err());
        assert!(Config::from_json(r#"{"display": "tv"}"#).unwrap().display().is_err());
        let plus = config.build(Some(CpcModel::Cpc6128Plus), &sd()).unwrap();
        assert!(plus.model().is_plus());
    }

    #[test]
    fn any_machine_takes_more_ram() {
        for model in ["464", "664", "6128", "464plus", "6128plus"] {
            for kb in [128, 576, 4160] {
                let config = Config::from_json(&format!(r#"{{"model": "{model}", "ramKb": {kb}}}"#)).unwrap();
                assert_eq!(config.build(None, &sd()).unwrap().total_ram_kb(), kb, "{model}");
            }
        }
        assert_eq!(Config::default().build(None, &sd()).unwrap().total_ram_kb(), 128);
        assert!(Config { ram_kb: Some(100), ..Config::default() }.build(None, &sd()).is_err());
    }

    /// `crtc`: a number (1 is a 1A) or a name, written back as before for all but a 1B.
    #[test]
    fn the_crtc_is_a_number_or_a_name() {
        use bemu_chips::crtc::CrtcType;
        let crtc = |json: &str| Config::from_json(&format!(r#"{{"crtc": {json}}}"#)).map(|c| c.crtc);
        assert_eq!(crtc("1"), Ok(Some(CrtcType::Crtc1A)));
        assert_eq!(crtc(r#""1A""#), Ok(Some(CrtcType::Crtc1A)));
        assert_eq!(crtc(r#""1b""#), Ok(Some(CrtcType::Crtc1B)));
        assert_eq!(crtc("2"), Ok(Some(CrtcType::Crtc2)));
        assert_eq!(crtc("null"), Ok(None));
        assert!(crtc("5").is_err());
        assert!(crtc("-1").is_err());
        assert!(crtc(r#""1C""#).is_err());
        for (kind, json) in [(CrtcType::Crtc1A, "1"), (CrtcType::Crtc1B, r#""1B""#), (CrtcType::Crtc4, "4")] {
            let written = serde_json::to_string(&Config { crtc: Some(kind), ..Config::default() }).unwrap();
            assert!(written.contains(&format!(r#""crtc":{json}"#)), "{written}");
            assert_eq!(Config::from_json(&written).unwrap().crtc, Some(kind));
        }
        let mb = Config { crtc: Some(CrtcType::Crtc1B), ..Config::default() }.build(None, &sd()).unwrap();
        assert_eq!(mb.crtc_type(), CrtcType::Crtc1B);
    }
}
