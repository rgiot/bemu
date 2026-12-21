//! The video part of a board: the CRTC and the Gate Array, as the board sees them through their
//! pins. Three of them exist:
//!
//! - [`Discrete`]: a CPC's CRTC (types 0, 1 and 2) and its Gate Array (40007, 40008 or 40010),
//!   two chips with wires between them on the board;
//! - [`CostDownAsic`]: the ASIC of the cost-down CPC, the CRTC called 4 and its Gate Array in
//!   one chip;
//! - [`PlusAsic`]: the ASIC of the CPC+, the CRTC called 3 and its Gate Array in one chip, with
//!   the CPC+'s own video.
//!
//! Each holds its chips by value, of types known when the board is built: `Discrete<Ga40010,
//! Crtc0>` is compiled for that pair, with the kind's constants (see [`GaKind`]) and the CRTC's
//! calls inlined, and nothing left to choose on a tick.
//!
//! Inside an ASIC the CRTC and the Gate Array may share what two chips cannot (the pins-only
//! rule holds between chips, not inside one): those wires are drawn here, in
//! [`VideoChips::sync`], and nowhere on the board.
//!
//! TRANSITION: the board does not hold one yet (it still holds the older `GateArray` of `ga.rs`
//! and a `Crtc<Box<dyn CrtcChip>>`); it is to be built for one of these (`Board<V>`). The CPC+'s
//! video (its palette, sprites, soft scroll and split, now in `GateArray::plus` and in the
//! board's `asic`) is to move into [`PlusAsic`], which owns it on the real machine.

use crate::crtc::{Asic, Crtc, Crtc0, Crtc1, Crtc2, CrtcChip, CrtcPin, CrtcType};
use crate::ga::{RgbLevels, Sync};
use crate::ga40010::{Clocked, CostDownAsicGa, Ga, Ga40007_8, Ga40010, GaKind, Pins, PlusAsicGa};
use bemu_base::chip::Chip;

/// A video part of a board (see the module).
pub trait VideoChips:
    Default + std::fmt::Debug + serde::Serialize + serde::de::DeserializeOwned + 'static
{
    /// The Gate Array's kind.
    type Ga: GaKind;
    /// The CRTC's chip.
    type Crtc: CrtcChip;
    /// The CRTC and the Gate Array are one chip (CRTC 3 and 4).
    const IS_ASIC: bool;
    /// The CPC+'s ASIC.
    const IS_PLUS: bool = false;

    fn ga(&self) -> &Ga<Self::Ga>;
    fn ga_mut(&mut self) -> &mut Ga<Self::Ga>;
    fn crtc(&self) -> &Crtc<Self::Crtc>;
    fn crtc_mut(&mut self) -> &mut Crtc<Self::Crtc>;

    /// One period of the Gate Array: `cpu` holds the Z80's lines (its CRTC lines are taken here
    /// from the CRTC's pins, whatever `cpu` says of them), `video` the byte the video RAM
    /// presents (see [`Ga::tick`]).
    #[inline]
    fn tick_ga(&mut self, mut cpu: Pins, video: u8) -> Clocked {
        let crtc = self.crtc();
        cpu.hsync = crtc.get_pin(CrtcPin::HS);
        cpu.vsync = crtc.get_pin(CrtcPin::VS);
        cpu.dispen = crtc.get_pin(CrtcPin::DE);
        self.ga_mut().tick(cpu, video)
    }

    /// What the monitor shows now (see [`GaKind::INKS`]).
    #[inline]
    fn rgb_levels(&self) -> RgbLevels {
        self.ga().rgb_levels()
    }

    /// The sync the monitor gets.
    #[inline]
    fn sync(&self) -> Sync {
        let (hsync, vsync) = self.ga().monitor_sync();
        Sync { hsync, vsync }
    }
}

macro_rules! parts {
    () => {
        #[inline]
        fn ga(&self) -> &Ga<Self::Ga> {
            &self.ga
        }
        #[inline]
        fn ga_mut(&mut self) -> &mut Ga<Self::Ga> {
            &mut self.ga
        }
        #[inline]
        fn crtc(&self) -> &Crtc<Self::Crtc> {
            &self.crtc
        }
        #[inline]
        fn crtc_mut(&mut self) -> &mut Crtc<Self::Crtc> {
            &mut self.crtc
        }
    };
}

/// The CRTCs of the CPCs with two chips (not the ASICs').
pub trait DiscreteCrtc:
    CrtcChip + Default + serde::Serialize + serde::de::DeserializeOwned + 'static
{
}
impl DiscreteCrtc for Crtc0 {}
impl DiscreteCrtc for Crtc1 {}
impl DiscreteCrtc for Crtc2 {}

/// A CPC's CRTC (0, 1 or 2) and Gate Array: two chips.
#[derive(Debug, serde::Serialize, serde::Deserialize)]
#[serde(bound(serialize = "C: serde::Serialize", deserialize = "C: serde::de::DeserializeOwned"))]
pub struct Discrete<K: GaKind, C: CrtcChip> {
    pub ga: Ga<K>,
    pub crtc: Crtc<C>,
}

/// The two kinds of Gate Array a CPC with two chips has.
pub type Discrete40010<C> = Discrete<Ga40010, C>;
pub type Discrete40007_8<C> = Discrete<Ga40007_8, C>;

impl<K: GaKind, C: DiscreteCrtc> Discrete<K, C> {
    /// With this CRTC chip (a CRTC 1B: `Crtc1::new(true)`).
    pub fn with_crtc(chip: C) -> Self {
        Self {
            ga: Ga::default(),
            crtc: Crtc::with_chip(chip),
        }
    }
}

impl<K: GaKind, C: DiscreteCrtc> Default for Discrete<K, C> {
    fn default() -> Self {
        Self::with_crtc(C::default())
    }
}

impl<K: GaKind, C: DiscreteCrtc> VideoChips for Discrete<K, C> {
    type Ga = K;
    type Crtc = C;
    const IS_ASIC: bool = false;
    parts!();
}

/// The VSYNC an ASIC sends the monitor: its Gate Array's, gated by its CRTC's (ACCC: the ASICs'
/// C-VSYNC needs the CRTC's VSYNC). A wire inside the chip.
#[inline]
fn asic_sync<K: GaKind>(ga: &Ga<K>, crtc: &Crtc<Asic>) -> Sync {
    let (hsync, vsync) = ga.monitor_sync();
    Sync {
        hsync,
        vsync: vsync && crtc.get_pin(CrtcPin::VS),
    }
}

/// The ASIC of the cost-down CPC: the CRTC called 4 and a Gate Array, one chip.
#[derive(Debug, serde::Serialize, serde::Deserialize)]
pub struct CostDownAsic {
    pub ga: Ga<CostDownAsicGa>,
    pub crtc: Crtc<Asic>,
}

impl Default for CostDownAsic {
    fn default() -> Self {
        Self {
            ga: Ga::default(),
            crtc: Crtc::with_chip(Asic::new(CrtcType::Crtc4)),
        }
    }
}

impl VideoChips for CostDownAsic {
    type Ga = CostDownAsicGa;
    type Crtc = Asic;
    const IS_ASIC: bool = true;
    parts!();

    #[inline]
    fn sync(&self) -> Sync {
        asic_sync(&self.ga, &self.crtc)
    }
}

/// The ASIC of the CPC+: the CRTC called 3, a Gate Array and the CPC+'s video, one chip.
///
/// TRANSITION: the CPC+'s video is not here yet (see the module), and the CPC+ does not run on
/// this Gate Array yet: its board keeps the older one.
#[derive(Debug, serde::Serialize, serde::Deserialize)]
pub struct PlusAsic {
    pub ga: Ga<PlusAsicGa>,
    pub crtc: Crtc<Asic>,
}

impl Default for PlusAsic {
    fn default() -> Self {
        Self {
            ga: Ga::default(),
            crtc: Crtc::with_chip(Asic::new(CrtcType::Crtc3)),
        }
    }
}

impl VideoChips for PlusAsic {
    type Ga = PlusAsicGa;
    type Crtc = Asic;
    const IS_ASIC: bool = true;
    const IS_PLUS: bool = true;
    parts!();

    #[inline]
    fn sync(&self) -> Sync {
        asic_sync(&self.ga, &self.crtc)
    }
}

/// TRANSITION: the older pair, the `GateArray` of `ga.rs` (its automaton, and the chip of the
/// schematic inside it when fitted) and a CRTC of any type, boxed. The CPC+ runs on it until
/// its video is in [`PlusAsic`]; `BEMU_GA40010=0` runs every board on it, to compare.
///
/// (its fields in the order the board had them: a saved state's bytes are the same)
#[derive(Debug, Default, serde::Serialize, serde::Deserialize)]
pub struct Legacy {
    pub crtc: Crtc,
    pub ga: crate::ga::GateArray,
}

#[cfg(test)]
mod test {
    use super::*;

    #[test]
    fn each_video_part_has_its_crtc_and_gate_array() {
        assert_eq!(Discrete40010::<Crtc0>::default().crtc().crtc_type(), CrtcType::Crtc0);
        assert_eq!(Discrete40010::<Crtc2>::default().crtc().crtc_type(), CrtcType::Crtc2);
        let b = Discrete40007_8::with_crtc(Crtc1::new(true));
        assert_eq!(b.crtc().crtc_type(), CrtcType::Crtc1B);
        assert_eq!(CostDownAsic::default().crtc().crtc_type(), CrtcType::Crtc4);
        assert_eq!(PlusAsic::default().crtc().crtc_type(), CrtcType::Crtc3);
        const {
            assert!(!Discrete40010::<Crtc0>::IS_ASIC && CostDownAsic::IS_ASIC && PlusAsic::IS_PLUS)
        };
    }

    #[test]
    fn the_gate_array_takes_its_crtc_lines_from_the_crtc_pins() {
        let mut part = CostDownAsic::default();
        part.crtc.set_pin(CrtcPin::HS, true);
        // whatever the board passes for them
        part.tick_ga(Pins::default(), 0);
        assert!(part.ga.pins_given().hsync);
        part.crtc.set_pin(CrtcPin::HS, false);
        part.tick_ga(
            Pins {
                hsync: true,
                ..Pins::default()
            },
            0,
        );
        assert!(!part.ga.pins_given().hsync);
    }

    #[test]
    fn a_part_keeps_its_chips_through_a_snapshot() {
        let part = Discrete40010::<Crtc1>::with_crtc(Crtc1::new(true));
        let bytes = postcard::to_stdvec(&part).unwrap();
        let back: Discrete40010<Crtc1> = postcard::from_bytes(&bytes).unwrap();
        assert_eq!(back.crtc().crtc_type(), CrtcType::Crtc1B);
        assert_eq!(back.ga, part.ga);
    }
}
