//! What an instruction of the history did on the bus, as it is told (the saved history, the
//! Instruction history window): its data reads and writes, its I/O, and an interrupt taken once
//! it ended.

use bemu_core::motherboard::{BusAccess, BusAccessKind};

/// What an access of an instruction's record is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Told {
    Read,
    Write,
    In,
    Out,
    /// An interrupt taken once the instruction ended: its acknowledge, which the writes after
    /// it (the address pushed) belong to.
    Interrupt,
}

impl Told {
    /// As the JSON Lines name it.
    pub fn name(self) -> &'static str {
        match self {
            Told::Read => "read",
            Told::Write => "write",
            Told::In => "in",
            Told::Out => "out",
            Told::Interrupt => "interrupt",
        }
    }

    /// `access`, which is this, as the listing and the CSV write it: `r &C000=3E`,
    /// `w &4000=12 (00)` (the byte replaced), `in &F500=7E`, `out &7F00=8C`, `int` (an interrupt
    /// taken: the writes after it push the address it comes back to).
    pub fn text(self, access: &BusAccess) -> String {
        let (address, value) = (access.address, access.value);
        match self {
            Told::Read => format!("r 0x{address:04X}={value:02X}"),
            Told::Write => format!("w 0x{address:04X}={value:02X} ({:02X})", access.previous),
            Told::In => format!("in 0x{address:04X}={value:02X}"),
            Told::Out => format!("out 0x{address:04X}={value:02X}"),
            Told::Interrupt => "int".to_owned(),
        }
    }
}

/// Whether the instruction made of `bytes` reads a port: IN A,(n), IN r,(C), INI, IND, INIR,
/// INDR.
fn reads_a_port(bytes: &[u8]) -> bool {
    let unprefixed = bytes
        .iter()
        .position(|byte| !matches!(byte, 0xdd | 0xfd))
        .unwrap_or(0);
    match &bytes[unprefixed..] {
        [0xdb, ..] => true,
        [0xed, opcode, ..] => opcode & 0xc7 == 0x40 || matches!(opcode, 0xa2 | 0xaa | 0xb2 | 0xba),
        _ => false,
    }
}

/// What the instruction at `pc`, made of `bytes`, did on the bus, apart from reading its own
/// bytes (those after the opcode are read as data: the reads at the instruction's addresses are
/// left out, with the rare read an instruction makes of itself). The board records an interrupt
/// acknowledge as an input: one the instruction cannot have made is the interrupt taken after it.
pub fn of<'a>(pc: u16, bytes: &[u8], accesses: &'a [BusAccess]) -> Vec<(Told, &'a BusAccess)> {
    let mut input = reads_a_port(bytes);
    let mut told = Vec::new();
    for access in accesses {
        let what = match access.kind {
            BusAccessKind::MemoryRead
                if usize::from(access.address.wrapping_sub(pc)) < bytes.len() =>
            {
                continue
            }
            BusAccessKind::MemoryRead => Told::Read,
            BusAccessKind::MemoryWrite => Told::Write,
            BusAccessKind::IoWrite => Told::Out,
            BusAccessKind::IoRead if std::mem::take(&mut input) => Told::In,
            BusAccessKind::IoRead => Told::Interrupt,
        };
        told.push((what, access));
    }
    told
}
