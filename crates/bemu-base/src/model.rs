//! The models of the CPC family.

/// The CPC models: their ROMs (OS, BASIC 1.0 or 1.1, AMSDOS on the disc
/// machines) and whether the PAL banking the 6128's second 64K is fitted. The CPC+ (464+, 6128+,
/// and the GX4000 console) has its ASIC (CRTC 3) and a cartridge instead of ROMs.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, serde::Serialize, serde::Deserialize)]
pub enum CpcModel {
    Cpc464,
    Cpc664,
    #[default]
    Cpc6128,
    Cpc464Plus,
    Cpc6128Plus,
    Gx4000,
}

impl CpcModel {
    /// Whether the tape is heard on the speaker: the deck built in the 464 and the 464 Plus is
    /// wired to it through its preamplifier (the external deck of a 664 or a 6128 is not).
    pub fn has_tape_on_speaker(self) -> bool {
        matches!(self, CpcModel::Cpc464 | CpcModel::Cpc464Plus)
    }

    pub const ALL: [CpcModel; 6] = [
        CpcModel::Cpc464,
        CpcModel::Cpc664,
        CpcModel::Cpc6128,
        CpcModel::Cpc464Plus,
        CpcModel::Cpc6128Plus,
        CpcModel::Gx4000,
    ];

    /// "464", "664", "6128", "464plus", "6128plus" or "gx4000".
    pub fn name(&self) -> &'static str {
        match self {
            CpcModel::Cpc464 => "464",
            CpcModel::Cpc664 => "664",
            CpcModel::Cpc6128 => "6128",
            CpcModel::Cpc464Plus => "464plus",
            CpcModel::Cpc6128Plus => "6128plus",
            CpcModel::Gx4000 => "gx4000",
        }
    }

    /// The BASIC in ROM: 10 for 1.0, 11 for 1.1 (the CPC+'s cartridge has its own 1.1).
    pub fn basic_version(&self) -> u8 {
        match self {
            CpcModel::Cpc464 => 10,
            _ => 11,
        }
    }

    /// Whether the MMR (&7Fxx, &C0-&FF) banks RAM as bought: the 6128's (and 6128+'s) second
    /// 64K. A 464/664 gets it from a RAM expansion.
    pub fn has_ram_banking(&self) -> bool {
        matches!(self, CpcModel::Cpc6128 | CpcModel::Cpc6128Plus)
    }

    /// Whether a disc interface is built in (664, 6128, 6128+). A 464 gets one
    /// from a DDI-1.
    pub fn has_disc_interface(&self) -> bool {
        matches!(
            self,
            CpcModel::Cpc664 | CpcModel::Cpc6128 | CpcModel::Cpc6128Plus
        )
    }

    /// The model to fit a CRTC of `type_number` in: CRTC 3 is inside a CPC+'s ASIC, the other
    /// types are in a CPC. Itself if it already holds one, else its counterpart.
    pub fn for_crtc(self, type_number: u8) -> CpcModel {
        use CpcModel::*;
        match (self, type_number == 3) {
            (Cpc464, true) => Cpc464Plus,
            (Cpc664 | Cpc6128, true) => Cpc6128Plus,
            (Cpc464Plus, false) => Cpc464,
            (Cpc6128Plus | Gx4000, false) => Cpc6128,
            (model, _) => model,
        }
    }

    /// A CPC+ (or the GX4000): the ASIC, CRTC 3, and a cartridge.
    pub fn is_plus(&self) -> bool {
        matches!(
            self,
            CpcModel::Cpc464Plus | CpcModel::Cpc6128Plus | CpcModel::Gx4000
        )
    }
}

impl std::str::FromStr for CpcModel {
    type Err = String;

    fn from_str(text: &str) -> Result<Self, Self::Err> {
        // "cpc6128", "6128+", "6128 Plus"...
        let name = text
            .to_ascii_lowercase()
            .replace([' ', '-', '_'], "")
            .replace('+', "plus");
        let name = name.trim_start_matches("cpc");
        CpcModel::ALL
            .into_iter()
            .find(|model| model.name() == name)
            .ok_or_else(|| {
                format!("unknown CPC model \"{text}\": 464, 664, 6128, 464plus, 6128plus or gx4000")
            })
    }
}
