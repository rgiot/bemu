//! A cartridge that is more than a ROM: one with a processor of its own beside its memory (a
//! C4CPC). The CPC+'s cartridge port has no write line, so such a cartridge learns what the
//! program wants from the addresses it reads.

use crate::asic::Cartridge;
use std::any::Any;

/// What a cartridge's processor does after a read.
pub enum CartridgeAnswer {
    /// Nothing the Z80 sees.
    Nothing,
    /// The page `.0` of the cartridge's memory now holds this, from the next read on.
    Page(u8, Box<[u8; 0x4000]>),
    /// Its memory holds another cartridge, and it resets the machine.
    Load(Box<Cartridge>),
}

/// What is in the CPC+'s cartridge slot beside the memory the Z80 reads ([`Cartridge`]).
pub trait CartridgeDevice: Any {
    /// The Z80 has read `offset` (0-&3FFF) of the cartridge's page `page`. It has the byte
    /// that was there: the answer is for the reads that follow.
    fn read(&mut self, page: u8, offset: u16) -> CartridgeAnswer;

    /// The machine is switched on: what the cartridge's memory holds then.
    fn power_on(&mut self) -> Result<Cartridge, String>;

    /// Its name, to say that its state is not saved.
    fn name(&self) -> &'static str;

    fn as_any(&self) -> &dyn Any;
    fn as_any_mut(&mut self) -> &mut dyn Any;
}
