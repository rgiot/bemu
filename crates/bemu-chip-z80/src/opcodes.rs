//! What an opcode is, as plain data: no dependency on the rest of the chip, so that the build
//! script (`build.rs`) compiles this very file to generate the tables.

use cpclib_tokens::{FlagTest, Mnemonic};

use super::{Reg16, Reg8};

/// This enumeration aims at helping to treat the
/// prefixed operations
#[derive(Debug, PartialEq, Eq, Copy, Clone)]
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

/// Contains all the informations needed to drive the next
/// cycles of the instruction
#[derive(Debug, PartialEq, Clone, Copy)]
pub struct OpcodeInformation {
    /// Prefix for the current opcode
    pub prefix: OpcodePrefix,
    /// Number of bytes of the opcode that need to be fetched
    pub(crate) nb_additional_opcode_bytes: u8,
    /// Location of the reading address
    pub(crate) read_address: AddressSource,
    /// Location of the write address (memory or output)
    pub write_address: AddressSource,
    /// Write data
    pub write_data: DataSource,
    ///Read data
    pub read_data: DataDestination,
    /// Number of bytes to read from the address
    pub(crate) nb_bytes_to_read: u8,
    /// Number of bytes the instruction request to write (in memory or chip)
    pub(crate) nb_bytes_to_write: u8,
    /// Read in memory ? (otherwise chips) / No meaning when no read
    pub(crate) read_from_pins: bool,
    /// Write in memory ? (otherwise chip) / No meaning when no write
    pub(crate) write_to_pins: bool,
    /// Flag test for conditional execution of instruction
    pub(crate) flag_test: Option<FlagTest>,
    /// The opcode byte itself: with `prefix`, where this entry is in the tables.
    pub(crate) opcode: u8,
    /// Whether the read and write halves of this instruction share the
    /// same address, so the address already on the pins after the read
    /// can be reused for the write instead of recomputing it (true RMW,
    /// e.g. `INC (HL)`, `RLC (HL)`). False for every instruction whose
    /// read and write sides are on different buses or registers - the
    /// LDx family (HL to DE) and the block I/O family (a port to/from
    /// (HL), on the I/O bus for one side and the memory bus for the
    /// other) - even though both still round-trip the byte through the
    /// pins rather than computing anything from it.
    pub(crate) compute_between_read_write: bool,
    /// The instruction executes between its read and its write (read / operation / write).
    pub(crate) execute_in_middle: bool,
    /// OUTI/OUTD/OTIR/OTDR
    pub(crate) block_output: bool,
    /// IN r,(C) and INI/IND/INIR/INDR: the port is read a microsecond later than IN A,(n)
    /// reads it (see `Z80::input_start_state`).
    pub(crate) late_input: bool,
    /// What the block I/O instructions do to HL and B right after their read.
    pub(crate) post_read: PostRead,
    /// What the first read of the instruction makes of MEMPTR.
    pub(crate) memptr_on_read: MemptrOnRead,
    /// RET cc: `flag_test` decides between a read of the stack and one internal T-state.
    pub(crate) conditional_ret: bool,
    /// JP and CALL: MEMPTR takes their address, taken or not.
    pub(crate) jp_or_call: bool,
    /// The instruction, as cpclib names it, and its two operands: what cpclib's token holds,
    /// decoded once.
    pub(crate) mnemonic: Mnemonic,
    pub(crate) arg1: Arg,
    pub(crate) arg2: Arg,
}

impl OpcodeInformation {
    /// The 2 bytes go to the stack, the high byte first (PUSH, CALL: to SP-1 then SP-2; EX (SP),HL
    /// and EX (SP),IX/IY: to SP+1 then SP, as on a real Z80: Roudoudou's split test, against
    /// ACE-DL, has the palette entry's G byte cleared before its R and B).
    pub(crate) fn write_on_stack(&self) -> bool {
        matches!(self.write_address, AddressSource::Stack(_))
    }

    /// Fetch is finished for opcode of 1 byte with no memory/port access
    pub(crate) fn fetch_finished(&self) -> bool {
        self.nb_additional_opcode_bytes == 0
    }

    /// Check if CPU as to read from bus
    pub(crate) fn expect_read(&self) -> bool {
        self.nb_bytes_to_read != 0
    }

    /// Check if CPU as to write in bus
    pub(crate) fn expect_write(&self) -> bool {
        self.nb_bytes_to_write != 0
    }
}

/// An operand of an instruction, decoded once for the tables: where the Z80 finds it when the
/// instruction executes. cpclib's `DataAccess` without its expressions: an operand that follows
/// the opcode is named by its place, its value is in W and Z by then.
#[derive(Debug, PartialEq, Copy, Clone)]
pub(crate) enum Arg {
    /// No operand at this place
    None,
    /// r, the halves of IX and IY, I and R
    Reg8(Reg8),
    /// rr, IX, IY
    Reg16(Reg16),
    /// (BC), (DE), (HL); the (HL), (IX) and (IY) of JP
    MemReg16(Reg16),
    /// (IX+d), (IY+d): d is the first operand byte
    Indexed(Reg16),
    /// (nn)
    MemWord,
    /// n, the first operand byte
    Byte0,
    /// n, the second operand byte (LD (IX+d),n)
    Byte1,
    /// nn
    Word,
    /// e, the offset of JR and DJNZ
    Relative,
    /// (n), the port of IN A,(n) and OUT (n),A
    PortN,
    /// (C)
    PortC,
    /// A value the opcode itself holds: the bit of BIT, RES and SET, the address of RST, the
    /// mode of IM, the 0 of OUT (C),0
    Const(u8),
    /// cc
    Cond(FlagTest),
}

impl Arg {
    /// This operand, or `other` when there is none at this place.
    #[inline]
    pub(crate) fn or(self, other: Arg) -> Arg {
        match self {
            Arg::None => other,
            _ => self,
        }
    }

    /// The value the opcode holds (the bit of BIT, RES and SET, the address of RST, the mode
    /// of IM).
    #[inline]
    pub(crate) fn constant(self) -> u8 {
        match self {
            Arg::Const(value) => value,
            _ => unreachable!("{self:?} is not a constant"),
        }
    }

    /// (BC), (DE), (HL), (IX+d), (IY+d), (nn)
    #[inline]
    pub(crate) fn is_memory(self) -> bool {
        matches!(self, Arg::MemReg16(_) | Arg::Indexed(_) | Arg::MemWord)
    }
}

/// What a block I/O instruction does right after its read (see `Z80::post_read_action`).
#[derive(Debug, PartialEq, Copy, Clone)]
pub(crate) enum PostRead {
    Nothing,
    /// OUTD/OTDR: HL and B decremented
    DecHlDecB,
    /// OUTI/OTIR: HL incremented, B decremented
    IncHlDecB,
    /// INI/IND/INIR/INDR: B decremented (HL moves once the byte is written)
    DecB,
}

/// What the first read of an instruction makes of MEMPTR (see `Z80::memptr_on_read`).
#[derive(Debug, PartialEq, Copy, Clone)]
pub(crate) enum MemptrOnRead {
    Keep,
    /// (IX+d), (IY+d): the address read
    Address,
    /// IN, INI, INIR: the port plus 1
    AddressPlusOne,
    /// IND, INDR: the port minus 1
    AddressMinusOne,
}

/// Where the CPU searches the address information to be put on the address line
#[derive(Debug, PartialEq, Copy, Clone, serde::Serialize, serde::Deserialize)]
pub enum AddressSource {
    /// No address handled by the opcode
    None,
    /// The address has been read by the CPU and is stored in extra bytes
    Immediate,
    /// The address is contained inside a 16 bits register
    Register16(Reg16),
    /// The address is contained in a 16 bits indexed regiser
    IndexRegister16(Reg16),
    /// The delta has already been read by the CPU
    Indexed(Reg16),
    /// We are doing an operation on the stack / thus address is SP
    Stack(StackDelta),
    /// Uses A and Immediate value
    PortN,
}

// Some operations use a modified value of the the SP register
#[derive(Debug, PartialEq, Copy, Clone, serde::Serialize, serde::Deserialize)]
pub enum StackDelta {
    /// Use the stack value
    Zero,
    /// Use the stack value - 2
    MinusTwo,
}

/// Where the CPU searches the information to link with the data bus
#[derive(Debug, PartialEq, Copy, Clone, serde::Serialize, serde::Deserialize)]
pub enum DataSource {
    /// No data handled by the opcode
    None,
    /// The data value has been read by the CPU and is stored in extra bytes
    Immediate,
    /// Data stays on the pins
    Pins,
    /// The constant 0 (undocumented OUT (C),0, ED 71)
    Zero,
    /// The value is in a 8 bit register
    Register8(Reg8),
    /// The value is in a 16 bit register
    Register16(Reg16),
    /// The value is in a 16 bits indexed register
    IndexRegister16(Reg16),
    /// The value is in a 8 bits indexed register
    IndexRegister8(Reg8),
}

pub(crate) type DataDestination = DataSource;
