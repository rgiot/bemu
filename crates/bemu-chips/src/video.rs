//! The video part of a board: what makes the CRTC's counters and the Gate Array's pixels, as
//! the board sees it through its pins. Three of them exist:
//!
//! - [`Discrete`]: a CPC's CRTC (types 0, 1 and 2) and its Gate Array, two chips with wires
//!   between them on the board;
//! - [`CostDownAsic`]: the ASIC of the cost-down CPC, the CRTC called 4 and its Gate Array in
//!   one chip;
//! - [`PlusAsic`]: the ASIC of the CPC+, the CRTC called 3 and its Gate Array in one chip, with
//!   the CPC+'s own video.
//!
//! Inside an ASIC the CRTC and the Gate Array may share what two chips cannot (the pins-only
//! rule holds between chips, not inside one): those wires are drawn here, in
//! [`VideoChips::inner_wires`] and [`VideoChips::sync`], and nowhere on the board.
//!
//! TRANSITION: the parts are still the board's older `GateArray` (which keeps the chip of the
//! schematic, see `ga40010.rs`) and `Crtc`, reached through [`VideoChips::ga`] and
//! [`VideoChips::crtc`]; the board is to be built for one of the three (`Motherboard<V>`).

use crate::crtc::{Crtc, CrtcType};
use crate::ga::{GateArray, GateArrayKind, Sync};
use bemu_base::chip::Chip;

/// A video part of a board (see the module).
pub trait VideoChips:
    Default + std::fmt::Debug + serde::Serialize + serde::de::DeserializeOwned + 'static
{
    /// The CRTC and the Gate Array are one chip (CRTC 3 and 4).
    const IS_ASIC: bool;
    /// The CPC+'s ASIC.
    const IS_PLUS: bool = false;

    fn ga(&self) -> &GateArray;
    fn ga_mut(&mut self) -> &mut GateArray;
    fn crtc(&self) -> &Crtc;
    fn crtc_mut(&mut self) -> &mut Crtc;
    /// Both parts at once, for the board's wires between them.
    fn parts_mut(&mut self) -> (&mut GateArray, &mut Crtc);

    /// The wires inside the chip, from its CRTC to its Gate Array, on each tick before the Gate
    /// Array runs. Two chips have none.
    #[inline]
    fn inner_wires(&mut self) {}

    /// The sync the monitor gets.
    #[inline]
    fn sync(&self) -> Sync {
        self.ga().sync()
    }
}

macro_rules! parts {
    () => {
        #[inline]
        fn ga(&self) -> &GateArray {
            &self.ga
        }
        #[inline]
        fn ga_mut(&mut self) -> &mut GateArray {
            &mut self.ga
        }
        #[inline]
        fn crtc(&self) -> &Crtc {
            &self.crtc
        }
        #[inline]
        fn crtc_mut(&mut self) -> &mut Crtc {
            &mut self.crtc
        }
        #[inline]
        fn parts_mut(&mut self) -> (&mut GateArray, &mut Crtc) {
            (&mut self.ga, &mut self.crtc)
        }
    };
}

/// A CPC's CRTC (0, 1 or 2) and Gate Array: two chips.
#[derive(Debug, serde::Serialize, serde::Deserialize)]
pub struct Discrete {
    pub ga: GateArray,
    pub crtc: Crtc,
}

impl Discrete {
    pub fn new(crtc_type: CrtcType) -> Self {
        debug_assert!(matches!(
            crtc_type,
            CrtcType::Crtc0 | CrtcType::Crtc1A | CrtcType::Crtc1B | CrtcType::Crtc2
        ));
        let mut ga = GateArray::default();
        ga.fit_kind(GateArrayKind::Discrete);
        Self {
            ga,
            crtc: crtc_type.into(),
        }
    }
}

impl Default for Discrete {
    fn default() -> Self {
        Self::new(CrtcType::Crtc0)
    }
}

impl VideoChips for Discrete {
    const IS_ASIC: bool = false;
    parts!();
}

/// The ASIC of the cost-down CPC: the CRTC called 4 and a Gate Array, one chip.
#[derive(Debug, serde::Serialize, serde::Deserialize)]
pub struct CostDownAsic {
    pub ga: GateArray,
    pub crtc: Crtc,
}

impl Default for CostDownAsic {
    fn default() -> Self {
        let mut ga = GateArray::default();
        ga.fit_kind(GateArrayKind::CostDownAsic);
        Self {
            ga,
            crtc: CrtcType::Crtc4.into(),
        }
    }
}

/// The wires of an ASIC between its CRTC and its Gate Array (CRTC 3 and 4).
#[inline]
fn asic_wires(ga: &mut GateArray, crtc: &Crtc) {
    // an HSYNC that ends now ends, for the interrupt, with its line (see
    // `CrtcChip::hsync_ends_with_line`)
    ga.set_hsync_ends_with_line(crtc.hsync_ends_with_line());
}

/// The VSYNC an ASIC sends the monitor: its Gate Array's, gated by its CRTC's (ACCC: the ASICs'
/// C-VSYNC needs the CRTC's VSYNC, see `GateArray::fit_kind`).
#[inline]
fn asic_sync(ga: &GateArray, crtc: &Crtc) -> Sync {
    let sync = ga.sync();
    Sync {
        hsync: sync.hsync,
        vsync: sync.vsync && crtc.get_pin(crate::crtc::CrtcPin::VS),
    }
}

impl VideoChips for CostDownAsic {
    const IS_ASIC: bool = true;
    parts!();

    #[inline]
    fn inner_wires(&mut self) {
        asic_wires(&mut self.ga, &self.crtc);
    }

    #[inline]
    fn sync(&self) -> Sync {
        asic_sync(&self.ga, &self.crtc)
    }
}

/// The ASIC of the CPC+: the CRTC called 3, a Gate Array and the CPC+'s video, one chip.
#[derive(Debug, serde::Serialize, serde::Deserialize)]
pub struct PlusAsic {
    pub ga: GateArray,
    pub crtc: Crtc,
}

impl Default for PlusAsic {
    fn default() -> Self {
        let mut ga = GateArray::default();
        ga.set_plus(true);
        ga.fit_kind(GateArrayKind::PlusAsic);
        Self {
            ga,
            crtc: CrtcType::Crtc3.into(),
        }
    }
}

impl VideoChips for PlusAsic {
    const IS_ASIC: bool = true;
    const IS_PLUS: bool = true;
    parts!();

    #[inline]
    fn inner_wires(&mut self) {
        asic_wires(&mut self.ga, &self.crtc);
    }

    #[inline]
    fn sync(&self) -> Sync {
        asic_sync(&self.ga, &self.crtc)
    }
}

#[cfg(test)]
mod test {
    use super::*;

    #[test]
    fn each_video_part_has_its_crtc_and_gate_array() {
        assert_eq!(Discrete::default().crtc().crtc_type(), CrtcType::Crtc0);
        assert_eq!(Discrete::new(CrtcType::Crtc2).crtc().crtc_type(), CrtcType::Crtc2);
        let cost_down = CostDownAsic::default();
        assert_eq!(cost_down.crtc().crtc_type(), CrtcType::Crtc4);
        assert!(cost_down.ga().plus().is_none());
        let plus = PlusAsic::default();
        assert_eq!(plus.crtc().crtc_type(), CrtcType::Crtc3);
        assert!(plus.ga().plus().is_some());
        const { assert!(!Discrete::IS_ASIC && CostDownAsic::IS_ASIC && PlusAsic::IS_PLUS) };
    }
}
