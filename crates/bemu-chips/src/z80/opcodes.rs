//! What an opcode is, as plain data: no dependency on the rest of the chip, so that the build
//! script (`build.rs`) compiles this very file to generate the tables.

/// This enumeration aims at helping to treat the
/// prefixed operations
#[derive(Debug, PartialEq, Copy, Clone)]
/// TODO modify for multiprefix opcodes
#[derive(Default, serde::Serialize, serde::Deserialize)]
pub enum OpcodePrefix {
    #[default]
    None,
    Dd,
    Fd,
    Cb,
    Ed,
    DdCb,
    FdCb,
}

impl From<u8> for OpcodePrefix {
    fn from(value: u8) -> Self {
        match value {
            0xcb => Self::Cb,
            0xdd => Self::Dd,
            0xed => Self::Ed,
            0xfd => Self::Fd,
            _ => Self::None,
        }
    }
}

impl OpcodePrefix {
    /// Every prefix, in the order of the enum: `prefix as usize` is its index in the tables.
    pub const ALL: [OpcodePrefix; 7] = [
        OpcodePrefix::None,
        OpcodePrefix::Dd,
        OpcodePrefix::Fd,
        OpcodePrefix::Cb,
        OpcodePrefix::Ed,
        OpcodePrefix::DdCb,
        OpcodePrefix::FdCb,
    ];

    /// Return true for 4 bytes opcode where penultimate byte is the index
    pub(crate) fn is_for_indexed_opcode(&self) -> bool {
        matches!(self, OpcodePrefix::DdCb | OpcodePrefix::FdCb)
    }
}
