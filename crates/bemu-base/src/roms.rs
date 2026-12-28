//! The ROMs embedded in the executable (`inner://NAME`): those of the `bemu-roms` crate, which
//! alone carries them, and what bemu says of them that depends on the machine.

pub use bemu_roms::*;

/// The slot the HxC manager's ROM ([`HXC_ROM`]) goes in: one the firmware of `model` looks in for
/// commands: up to 7 on a 464 (RulezCharge, for the M4, wants the same), 15 on the others.
pub fn hxc_slot(model: crate::model::CpcModel) -> u8 {
    if model == crate::model::CpcModel::Cpc464 { 5 } else { 9 }
}
