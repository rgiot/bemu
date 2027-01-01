//! A cartridge that is more than a ROM: one with a processor of its own beside its memory (a
//! C4CPC). The CPC+'s cartridge port has no write line, so such a cartridge learns what the
//! program wants from the addresses it reads.

use crate::asic::Cartridge;
use std::any::Any;

/// What a cartridge's processor does after a read.
pub enum CartridgeAnswer {
    /// Nothing the Z80 sees.
    Nothing,
    /// The Z80 gets this byte in place of the one that was there, for this read only.
    Byte(u8),
    /// It has written these bytes in the cartridge's memory, each run from an address of it
    /// (page * &4000 + offset): they are there from the next read on.
    Write(Vec<(u32, Vec<u8>)>),
    /// The cartridge's memory holds another cartridge, from the next read on. (The program that
    /// asked for it starts it: the port has no reset line.)
    Load(Box<Cartridge>),
}

/// What is in the CPC+'s cartridge slot beside the memory the Z80 reads ([`Cartridge`]).
pub trait CartridgeDevice: Any {
    /// The Z80 has read `offset` (0-&3FFF) of page `page` of `cartridge`, what is in the
    /// cartridge's memory. It has the byte that was there: the answer is for the reads that
    /// follow (but [`CartridgeAnswer::Byte`]).
    fn read(&mut self, page: u8, offset: u16, cartridge: &Cartridge) -> CartridgeAnswer;

    /// The reads are its own for now: they are no command for the groups of a CRO.
    fn keeps_the_reads(&self) -> bool {
        false
    }

    /// The machine is switched on: what the cartridge's memory holds then.
    fn power_on(&mut self) -> Result<Cartridge, String>;

    /// Its name, to say that its state is not saved.
    fn name(&self) -> &'static str;

    fn as_any(&self) -> &dyn Any;
    fn as_any_mut(&mut self) -> &mut dyn Any;
}
