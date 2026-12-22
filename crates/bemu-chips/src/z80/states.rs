//! This module contains all that can help to manage the variuous states of the CPU
use lazy_static::lazy_static;
//use cpclib_asm::preamble::*;
use super::{OpcodePrefix, Reg16, Reg8, Z80Pin};
use cpclib_asm::preamble::{
    DataAccess, DataAccessElem, Expr, FlagTest, ListingElement, Mnemonic, Token,
};
use cpclib_tokens::OperandKind;

/// Provide all the information needed by the CPU to properly execute the instruction
trait OpcodeDecoder {
    /// Check if data has to be obtained from another chip
    fn read_data_from_bus(&self) -> bool;
    /// Check if data has to be sent to  another chip
    fn write_data_to_bus(&self) -> bool;
    /// For instructions reading from memory, get the location of the address
    fn read_address(&self) -> AddressSource;
    /// For instructions writting to memory, get the location of address
    fn write_address(&self) -> AddressSource;
    /// Where to get the data to write
    fn write_data(&self) -> DataSource;
    /// Where to write the data read
    fn read_data(&self) -> DataSource;
    /// The number of bytes to write
    fn nb_bytes_to_write(&self) -> u8;
    /// The number of bytes to read
    fn nb_bytes_to_read(&self) -> u8;
}

impl OpcodeDecoder for Token {
    fn read_data_from_bus(&self) -> bool {
        self.is_input_opcode()
    }

    fn write_data_to_bus(&self) -> bool {
        self.is_output_opcode()
    }

    fn read_address(&self) -> AddressSource {
        if self.is_input_opcode() {
            match self.mnemonic_arg2() {
                Some(DataAccess::PortC) | None => AddressSource::Register16(Reg16::Bc),
                Some(DataAccess::PortN(_)) => AddressSource::PortN,
                _ => unreachable!("{:?}", self),
            }
        } else if self.is_output_opcode() {
            if self.mnemonic_arg1().is_none() {
                // The instructions with no arg are those that read from memory
                AddressSource::Register16(Reg16::Hl)
            } else {
                AddressSource::None
            }
        } else if self.is_retlike_opcode()
            || matches!(self.mnemonic(), Some(Mnemonic::ExMemSp | Mnemonic::Pop))
        {
            AddressSource::Stack(StackDelta::Zero)
        } else if matches!(
            self.mnemonic(),
            Some(
                Mnemonic::Ldd
                    | Mnemonic::Lddr
                    | Mnemonic::Ldi
                    | Mnemonic::Ldir
                    | Mnemonic::Cpd
                    | Mnemonic::Cpdr
                    | Mnemonic::Cpi
                    | Mnemonic::Cpir
                    | Mnemonic::Rld
                    | Mnemonic::Rrd
            )
        ) {
            AddressSource::Register16(Reg16::Hl)
        } else if matches!(
            self,
            Token::OpCode(
                Mnemonic::Rlc
                    | Mnemonic::Rrc
                    | Mnemonic::Rl
                    | Mnemonic::Rr
                    | Mnemonic::Sla
                    | Mnemonic::Sra
                    | Mnemonic::Sl1
                    | Mnemonic::Srl,
                Some(DataAccess::IndexRegister16WithIndex(_, _, _)),
                Some(DataAccess::Register8(_)),
                None
            )
        ) {
            AddressSource::Indexed(
                self.mnemonic_arg1()
                    .unwrap()
                    .get_indexregister16()
                    .unwrap()
                    .into(),
            )
        } else if matches!(
            self,
            Token::OpCode(
                Mnemonic::Res | Mnemonic::Set,
                Some(_),
                Some(DataAccess::IndexRegister16WithIndex(_, _, _)),
                Some(_)
            )
        ) {
            AddressSource::Indexed(
                self.mnemonic_arg2()
                    .unwrap()
                    .get_indexregister16()
                    .unwrap()
                    .into(),
            )
        } else if self.mnemonic() == Some(&Mnemonic::Jp) {
            AddressSource::None // JP (HL) is a misleading name
        } else {
            // all other opcodes, rules are the same depending on the arguments

            match (self.mnemonic_arg1(), self.mnemonic_arg2()) {
                (_, Some(DataAccess::IndexRegister16WithIndex(reg, _, _)))
                | (Some(DataAccess::IndexRegister16WithIndex(reg, _, _)), None) => {
                    AddressSource::Indexed(reg.into())
                }

                (_, Some(DataAccess::MemoryRegister16(reg)))
                | (Some(DataAccess::MemoryRegister16(reg)), None) => {
                    AddressSource::Register16(reg.into())
                }

                (_, Some(DataAccess::MemoryIndexRegister16(reg)))
                | (Some(DataAccess::MemoryIndexRegister16(reg)), None) => {
                    AddressSource::IndexRegister16(reg.into())
                }

                (_, Some(DataAccess::Memory(_))) | (Some(DataAccess::Memory(_)), None) => {
                    AddressSource::Immediate
                }

                (_, _) => AddressSource::None,
            }
        }
    }

    fn write_address(&self) -> AddressSource {
        if self.is_output_opcode() {
            match self.mnemonic_arg1() {
                Some(DataAccess::PortC) | None => AddressSource::Register16(Reg16::Bc),
                Some(DataAccess::PortN(_)) => AddressSource::PortN,
                _ => unreachable!("{:?}", self),
            }
        }
        // INI/IND/INIR/INDR store the port byte into (HL) - the
        // read-side symmetric case of OUTI/OUTD reading it from there.
        else if self.is_input_opcode() && self.mnemonic_arg1().is_none() {
            AddressSource::Register16(Reg16::Hl)
        } else if let Some(Mnemonic::ExMemSp) = self.mnemonic() {
            AddressSource::Stack(StackDelta::Zero)
        } else if let Some(Mnemonic::Call | Mnemonic::Push | Mnemonic::Rst) = self.mnemonic() {
            AddressSource::Stack(StackDelta::MinusTwo)
        } else if matches!(
            self.mnemonic(),
            Some(Mnemonic::Ldd | Mnemonic::Lddr | Mnemonic::Ldi | Mnemonic::Ldir)
        ) {
            AddressSource::Register16(Reg16::De)
        } else if matches!(self.mnemonic(), Some(Mnemonic::Rld | Mnemonic::Rrd)) {
            AddressSource::Register16(Reg16::Hl)
        } else if let Some(Mnemonic::Bit) = self.mnemonic() {
            AddressSource::None
        } else if self.mnemonic() == Some(&Mnemonic::Jp) {
            AddressSource::None // JP (HL) is a misleading name
        } else {
            match (self.mnemonic_arg1(), self.mnemonic_arg2()) {
                (Some(DataAccess::IndexRegister16WithIndex(reg, _, _)), _)
                | (
                    Some(DataAccess::Expression(_)),
                    Some(DataAccess::IndexRegister16WithIndex(reg, _, _)),
                ) => AddressSource::Indexed(reg.into()),

                (Some(DataAccess::MemoryRegister16(reg)), _)
                | (Some(DataAccess::Expression(_)), Some(DataAccess::MemoryRegister16(reg))) => {
                    AddressSource::Register16(reg.into())
                }

                (Some(DataAccess::MemoryIndexRegister16(reg)), _)
                | (Some(DataAccess::Expression(_)), Some(DataAccess::MemoryIndexRegister16(reg))) => {
                    AddressSource::IndexRegister16(reg.into())
                }

                (Some(DataAccess::Memory(_)), _)
                | (Some(DataAccess::Expression(_)), Some(DataAccess::Memory(_))) => {
                    AddressSource::Immediate
                }

                (_, _) => AddressSource::None,
            }
        }
    }

    fn write_data(&self) -> DataSource {
        if self.is_output_opcode() {
            match self.mnemonic_arg2() {
                // OUT (C),0: the only output with a literal, and no
                // immediate byte follows the opcode
                Some(DataAccess::Expression(Expr::Value(0))) => DataSource::Zero,
                Some(position) => position.into(),
                None => DataSource::Pins, // the data is already on the pins
            }
        } else if self.is_autocopy_opcode() {
            DataSource::Pins // copy to register is manually handled in the emulator
        } else if let Some(Mnemonic::ExMemSp) = self.mnemonic() {
            let reg = match self.mnemonic_arg1() {
                Some(DataAccess::Register16(reg)) => reg.into(),
                Some(DataAccess::IndexRegister16(reg)) => reg.into(),
                _ => unreachable!(),
            };
            DataSource::Register16(reg)
        } else if let Some(Mnemonic::Rst) = self.mnemonic() {
            DataSource::Register16(Reg16::Pc)
        } else {
            match self.write_address() {
                AddressSource::None => DataSource::None,
                AddressSource::Stack(_) => match self.mnemonic() {
                    Some(Mnemonic::Call) => DataSource::Register16(Reg16::Pc),
                    Some(Mnemonic::Push) => {
                        let reg: Reg16 = match self.mnemonic_arg1() {
                            Some(DataAccess::Register16(reg)) => reg.into(),
                            Some(DataAccess::IndexRegister16(reg)) => reg.into(),
                            _ => unreachable!(),
                        };
                        DataSource::Register16(reg)
                    }

                    _ => unreachable!(),
                },
                _ => match self.mnemonic_arg2() {
                    Some(stuff) => stuff.into(),
                    None => DataDestination::Pins,
                },
            }
        }
    }

    fn read_data(&self) -> DataDestination {
        // input like opcodes
        if self.is_input_opcode() {
            match self.mnemonic_arg1() {
                Some(DataAccess::Register8(reg)) => DataDestination::Register8(reg.into()),
                // IN F,(C) (undocumented): the byte is only used to
                // compute flags (see execute_opcode), never stored, so
                // the generic read-store must not clobber F with it
                // before execute_opcode runs.
                Some(DataAccess::Expression(Expr::Value(0))) => DataDestination::Pins,
                None => DataDestination::Pins,
                _ => unreachable!(),
            }
        }
        // retlike opcodes
        else if self.is_retlike_opcode() {
            // stack content is stored in PC
            DataDestination::Register16(Reg16::Pc)
        }
        // ld like opcocdes
        else if let Token::OpCode(
            Mnemonic::Ld,
            Some(DataAccess::Register16(reg)),
            Some(DataAccess::Memory(_)),
            _,
        ) = self
        {
            DataDestination::Register16(reg.into())
        } else if let Token::OpCode(
            Mnemonic::Ld,
            Some(DataAccess::IndexRegister16(reg)),
            Some(DataAccess::Memory(_)),
            _,
        ) = self
        {
            DataDestination::IndexRegister16(reg.into())
        } else if let Token::OpCode(
            Mnemonic::Ld,
            Some(DataAccess::Register8(ref reg)),
            Some(
                DataAccess::Memory(_)
                | DataAccess::MemoryRegister16(_)
                | DataAccess::IndexRegister16WithIndex(_, _, _),
            ),
            _,
        ) = self
        {
            DataDestination::Register8(reg.into())
        }
        // pop
        else if let Token::OpCode(Mnemonic::Pop, Some(DataAccess::Register16(reg)), _, _) = self {
            DataDestination::Register16(reg.into())
        } else if let Token::OpCode(Mnemonic::Pop, Some(DataAccess::IndexRegister16(reg)), _, _) =
            self
        {
            DataDestination::Register16(reg.into())
        }
        // dec-inc
        else if let Token::OpCode(
            Mnemonic::Inc | Mnemonic::Dec,
            Some(DataAccess::MemoryRegister16(_) | DataAccess::IndexRegister16WithIndex(_, _, _)),
            _,
            _,
        ) = self
        {
            DataDestination::Pins // here we read/write on the data pins
        }
        // JP / jr
        else if let Token::OpCode(Mnemonic::Jp | Mnemonic::Jr, _, _, _) = self {
            DataDestination::None // notation is erroneous; the value of the register is taken into account, not its address
        }
        // others (mathematicla ?)
        else if let Token::OpCode(
            _,
            _,
            Some(DataAccess::MemoryRegister16(_) | DataAccess::IndexRegister16WithIndex(_, _, _)),
            _,
        ) = self
        {
            DataDestination::Pins
        } else if let Token::OpCode(
            _,
            Some(DataAccess::MemoryRegister16(_) | DataAccess::IndexRegister16WithIndex(_, _, _)),
            None,
            _,
        ) = self
        {
            DataDestination::Pins
        }
        // repetition
        else if matches!(
            self.mnemonic(),
            Some(
                Mnemonic::Outi
                    | Mnemonic::Outd
                    | Mnemonic::Otir
                    | Mnemonic::Otdr
                    | Mnemonic::Ldi
                    | Mnemonic::Ldd
                    | Mnemonic::Ldir
                    | Mnemonic::Lddr
                    | Mnemonic::Cpi
                    | Mnemonic::Cpd
                    | Mnemonic::Cpir
                    | Mnemonic::Cpdr
                    | Mnemonic::Rld
                    | Mnemonic::Rrd
            )
        ) {
            DataDestination::Pins
        } else if let Some(Mnemonic::ExMemSp) = self.mnemonic() {
            DataDestination::Register16(Reg16::Wz)
        } else if matches!(
            self,
            Token::OpCode(
                Mnemonic::Rlc
                    | Mnemonic::Rrc
                    | Mnemonic::Rl
                    | Mnemonic::Rr
                    | Mnemonic::Sla
                    | Mnemonic::Sra
                    | Mnemonic::Sl1
                    | Mnemonic::Srl,
                Some(DataAccess::IndexRegister16WithIndex(_, _, _)),
                Some(DataAccess::Register8(_)),
                None
            )
        ) {
            DataDestination::Pins
        } else {
            assert_eq!(AddressSource::None, self.read_address(), "{:?}", self);
            DataDestination::None // TODO implement the other ones
        }
    }

    fn nb_bytes_to_write(&self) -> u8 {
        if let Some(Mnemonic::ExMemSp) = self.mnemonic() {
            2
        } else {
            match self.write_data() {
                DataSource::None => 0,
                DataSource::Register16(_) => 2,
                DataSource::IndexRegister16(_) => 2,
                DataSource::Register8(_) => 1,
                DataSource::IndexRegister8(_) => 1,
                DataSource::Immediate => 1, // XXX not sure of that
                DataSource::Pins => 1,      // the byte is already on the pins
                DataSource::Zero => 1,
            }
        }
    }

    fn nb_bytes_to_read(&self) -> u8 {
        if let Some(Mnemonic::ExMemSp) = self.mnemonic() {
            2
        } else if self.is_output_opcode() {
            if self.mnemonic_arg1().is_none() {
                1
            } else {
                0
            }
        } else {
            match self.read_data() {
                DataSource::None => 0,
                DataSource::Register16(_) => 2,
                DataSource::IndexRegister16(_) => 2,
                DataSource::Register8(_) => 1,
                DataSource::IndexRegister8(_) => 1,
                DataSource::Immediate => 1, // XXX not sure of that
                DataSource::Pins => 1,      // the byte is already on the pins
                DataSource::Zero => 1,
            }
        }
    }
}

// Generate the various lookup tables needed to control the opcodes execution
// rust is currently unable to do that in a static way
lazy_static! {
    pub static ref OPCODE_PREFIX: [OpcodeInformation; 256] =
        array_init::array_init(|i| OpcodePrefix::None.build_opcode_information(i as u8));
    pub static ref OPCODE_PREFIX_CB: [OpcodeInformation; 256] =
        array_init::array_init(|i| OpcodePrefix::Cb.build_opcode_information(i as u8));
    pub static ref OPCODE_PREFIX_DD: [OpcodeInformation; 256] =
        array_init::array_init(|i| OpcodePrefix::Dd.build_opcode_information(i as u8));
    pub static ref OPCODE_PREFIX_ED: [OpcodeInformation; 256] =
        array_init::array_init(|i| OpcodePrefix::Ed.build_opcode_information(i as u8));
    pub static ref OPCODE_PREFIX_FD: [OpcodeInformation; 256] =
        array_init::array_init(|i| OpcodePrefix::Fd.build_opcode_information(i as u8));
    pub static ref OPCODE_PREFIX_DDCB: [OpcodeInformation; 256] =
        array_init::array_init(|i| OpcodePrefix::DdCb.build_opcode_information(i as u8));
    pub static ref OPCODE_PREFIX_FDCB: [OpcodeInformation; 256] =
        array_init::array_init(|i| OpcodePrefix::FdCb.build_opcode_information(i as u8));
}

/// Possible states for a cycle
/// Warning: Wait state does not count
#[derive(Debug, PartialEq, Default, serde::Serialize, serde::Deserialize)]
pub enum TState {
    #[default]
    T1,
    T2,
    T3,
    T4,
}

/// serde for the opcode under way: its prefix and its byte, which find it again in the tables.
pub(crate) mod opcode_key {
    use super::*;

    pub fn serialize<S: serde::Serializer>(
        info: &Option<&'static OpcodeInformation>,
        s: S,
    ) -> Result<S::Ok, S::Error> {
        let key = info.map(|info| (info.prefix, info.opcode));
        serde::Serialize::serialize(&key, s)
    }

    pub fn deserialize<'de, D: serde::Deserializer<'de>>(
        d: D,
    ) -> Result<Option<&'static OpcodeInformation>, D::Error> {
        let key: Option<(OpcodePrefix, u8)> = serde::Deserialize::deserialize(d)?;
        Ok(key.map(|(prefix, op)| prefix.opcode_information(op)))
    }
}

/// Contains all the informations needed to drive the next
/// cycles of the instruction
#[derive(Debug, PartialEq)]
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
    pub(crate) flag_test: Option<cpclib_asm::preamble::FlagTest>,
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
    /// The instruction, as cpclib names it, and its two operands: what `token` holds, decoded
    /// once.
    pub(crate) mnemonic: Mnemonic,
    pub(crate) arg1: Arg,
    pub(crate) arg2: Arg,
    //   /// Token just in case it is usefull (to be removed if not)
    pub token: Token,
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

    /// The operand of a token decoded with `decoder::Slots`. The match on cpclib's kinds has no
    /// default: an operand form added there does not compile here.
    fn of(access: Option<&DataAccess>) -> Arg {
        use super::decoder::Slots;
        let Some(access) = access else {
            return Arg::None;
        };
        let slot = || match access.get_expression() {
            Some(Expr::Label(label)) => label.as_str(),
            other => unreachable!("{other:?} is not an operand slot"),
        };
        match access.kind() {
            OperandKind::Reg8(register) => Arg::Reg8(register.into()),
            OperandKind::IndexReg8 => Arg::Reg8(access.get_indexregister8().unwrap().into()),
            OperandKind::SpecialI => Arg::Reg8(Reg8::I),
            OperandKind::SpecialR => Arg::Reg8(Reg8::R),
            OperandKind::Reg16(register) => Arg::Reg16(register.into()),
            OperandKind::IndexReg16(register) => Arg::Reg16(register.into()),
            OperandKind::MemReg16(register) => Arg::MemReg16(register.into()),
            OperandKind::MemIndexReg16 => {
                Arg::MemReg16(access.get_indexregister16().unwrap().into())
            }
            OperandKind::Indexed => {
                let (_, displacement) = access.get_index().unwrap();
                assert_eq!(displacement, &Expr::Label(Slots::BYTE[0].into()));
                Arg::Indexed(access.get_indexregister16().unwrap().into())
            }
            OperandKind::Memory => {
                assert_eq!(slot(), Slots::WORD);
                Arg::MemWord
            }
            OperandKind::PortN => {
                assert_eq!(slot(), Slots::BYTE[0]);
                Arg::PortN
            }
            OperandKind::PortC => Arg::PortC,
            OperandKind::FlagTest => Arg::Cond(access.get_flag_test().unwrap()),
            OperandKind::Expression => match access.get_expression().unwrap() {
                Expr::Value(value) => Arg::Const(u8::try_from(*value).unwrap()),
                _ => match slot() {
                    slot if slot == Slots::BYTE[0] => Arg::Byte0,
                    slot if slot == Slots::BYTE[1] => Arg::Byte1,
                    slot if slot == Slots::WORD => Arg::Word,
                    slot if slot == Slots::RELATIVE => Arg::Relative,
                    slot => unreachable!("{slot}"),
                },
            },
        }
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

impl TState {
    fn inc_state(&self) -> Self {
        match self {
            TState::T1 => TState::T2,
            TState::T2 => TState::T3,
            TState::T3 => TState::T4,
            TState::T4 => panic!("MCycle need to change"),
        }
    }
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

impl OpcodePrefix {
    /// Get the opcode information from the LUT
    pub(crate) fn opcode_information(&self, opcode: u8) -> &'static OpcodeInformation {
        let table: &[OpcodeInformation; 256] = match self {
            Self::None => &OPCODE_PREFIX,
            Self::Cb => &OPCODE_PREFIX_CB,
            Self::Dd => &OPCODE_PREFIX_DD,
            Self::Ed => &OPCODE_PREFIX_ED,
            Self::Fd => &OPCODE_PREFIX_FD,
            Self::DdCb => &OPCODE_PREFIX_DDCB,
            Self::FdCb => &OPCODE_PREFIX_FDCB,
        };
        &table[opcode as usize]
    }

    /// Retreive all the information needed to data collection for the current opcode
    fn build_opcode_information(&self, opcode: u8) -> OpcodeInformation {
        // A DD/FD-prefixed opcode that doesn't touch HL/H/L/(HL)
        // decodes as its unprefixed form - it is not a no-op: the real
        // CPU executes it as such (e.g. `DD 41` is `LD B,C`, with 4
        // wasted T-states for the prefix fetch; zexall's "ld
        // <bcdexya>,<bcdexya>" test checks it), operand bytes included
        // (`DD 01 nnnn` is `LD BC,nnnn`). See `decoder.rs`.
        let token = super::decoder::template(*self, opcode);

        let read_from_pins = token.read_data_from_bus();
        let write_to_pins = token.write_data_to_bus();
        let read_address = token.read_address();
        let write_address = token.write_address();
        let write_data: DataSource = token.write_data();
        let read_data = token.read_data();
        let nb_bytes_to_write = token.nb_bytes_to_write();

        if read_address != AddressSource::None {
            assert!(
                read_data != DataSource::None,
                "{:?} / {:?} expect read_data to be filled",
                token,
                read_address
            );
        }

        let nb_bytes_to_read = token.nb_bytes_to_read();

        let flag_test = match token.mnemonic_arg1() {
            Some(DataAccess::FlagTest(f)) => Some(*f),
            _ => None,
        };

        // (the operands a second time, named by their place)
        let slots = super::decoder::decode(*self, opcode, &super::decoder::Slots);
        let arg1 = Arg::of(slots.mnemonic_arg1());
        let arg2 = Arg::of(slots.mnemonic_arg2());

        let mnemonic = token.mnemonic();
        let compute_between_read_write = read_data == DataSource::Pins
            && write_data == DataSource::Pins
            && !matches!(
                mnemonic,
                Some(
                    Mnemonic::Ldd
                        | Mnemonic::Lddr
                        | Mnemonic::Ldi
                        | Mnemonic::Ldir
                        | Mnemonic::Ini
                        | Mnemonic::Ind
                        | Mnemonic::Inir
                        | Mnemonic::Indr
                        | Mnemonic::Outi
                        | Mnemonic::Outd
                        | Mnemonic::Otir
                        | Mnemonic::Otdr
                )
            );
        let post_read = match mnemonic {
            Some(Mnemonic::Outd | Mnemonic::Otdr) => PostRead::DecHlDecB,
            Some(Mnemonic::Outi | Mnemonic::Otir) => PostRead::IncHlDecB,
            Some(Mnemonic::Ind | Mnemonic::Indr | Mnemonic::Ini | Mnemonic::Inir) => PostRead::DecB,
            _ => PostRead::Nothing,
        };
        let memptr_on_read = if matches!(read_address, AddressSource::Indexed(_)) {
            MemptrOnRead::Address
        } else if read_from_pins {
            match mnemonic {
                Some(Mnemonic::In | Mnemonic::Ini | Mnemonic::Inir) => MemptrOnRead::AddressPlusOne,
                Some(Mnemonic::Ind | Mnemonic::Indr) => MemptrOnRead::AddressMinusOne,
                _ => MemptrOnRead::Keep,
            }
        } else {
            MemptrOnRead::Keep
        };

        OpcodeInformation {
            prefix: *self,
            // Warning: for DD CB / FD CB this counts the displacement
            // and the opcode, which follow the prefixes.
            nb_additional_opcode_bytes: super::decoder::nb_operand_bytes(*self, opcode),
            read_address,
            write_address,
            write_data,
            read_data,
            nb_bytes_to_read,
            nb_bytes_to_write,
            read_from_pins,
            write_to_pins,
            flag_test,
            opcode,
            compute_between_read_write,
            execute_in_middle: compute_between_read_write && !token.is_output_opcode(),
            block_output: matches!(
                mnemonic,
                Some(Mnemonic::Outi | Mnemonic::Outd | Mnemonic::Otir | Mnemonic::Otdr)
            ),
            late_input: matches!(
                token,
                Token::OpCode(Mnemonic::In, _, Some(DataAccess::PortC), _)
                    | Token::OpCode(
                        Mnemonic::Ini | Mnemonic::Ind | Mnemonic::Inir | Mnemonic::Indr,
                        _,
                        _,
                        _
                    )
            ),
            post_read,
            memptr_on_read,
            conditional_ret: matches!(
                token,
                Token::OpCode(Mnemonic::Ret, Some(DataAccess::FlagTest(_)), None, None)
            ),
            jp_or_call: matches!(mnemonic, Some(Mnemonic::Jp | Mnemonic::Call)),
            mnemonic: *mnemonic.unwrap(),
            arg1,
            arg2,
            token,
        }
    }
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

impl From<&DataAccess> for DataSource {
    fn from(d: &DataAccess) -> DataSource {
        match d {
            DataAccess::IndexRegister16(reg) => DataSource::IndexRegister16(reg.into()),
            DataAccess::IndexRegister8(reg) => DataSource::IndexRegister8(reg.into()),
            DataAccess::Register16(reg) => DataSource::Register16(reg.into()),
            DataAccess::Register8(reg) => DataSource::Register8(reg.into()),
            DataAccess::Expression(_) => DataSource::Immediate, // to be read
            DataAccess::MemoryRegister16(_) | DataAccess::IndexRegister16WithIndex(_, _, _) => {
                DataSource::Pins
            } // what has bin read is stored in the pins
            _ => panic!("{:?} unimplemented", d),
        }
    }
}

/// Simulate the Cycles of the CPU. No need to simulate the pipeline stuff however
#[derive(Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub enum MCycle {
    /// M1 (State, byte number, opcode prefix)
    /// - T1: request the reading of a byte
    /// - T2: read the byte
    /// - T3&T4: memory refresh / decode the opcode
    FetchOpcode(TState, u8, OpcodePrefix),
    /// M1 state dedicated to the interruption acknowledge
    InterruptM1(TState),
    /// Read state (state, byte index to read) opciode information is stored by CPU
    Read(TState, u8),
    /// Write in memory
    Write(TState, u8),
    /// Read from a chip
    Input(TState, u8),
    /// Write to a chip
    Output(TState, u8),
    /// Fake state to simulate additional computations
    Fake(TState, u8),
    /// One microsecond of waiting before an I/O cycle (`true`: an output,
    /// else an input). ACCC 4.4.3: the effect of IN r,(C) and INI/IND lands
    /// on the 4th microsecond of the instruction, OUTI/OUTD on the 5th.
    IoWait(TState, bool),
    /// Extra microseconds of the interrupt response (ACCC 27.4: the call to
    /// #38 lasts 5 us, an RST #38 4 us and the M1 plus the two pushes 3),
    /// before the return address is pushed: (T-state, microseconds left)
    InterruptWait(TState, u8),
    /// One microsecond before the acknowledge cycle of an interrupt (see
    /// `Z80::instruction_finished`): nothing moves on the pins.
    InterruptLead(TState),
}

impl Default for MCycle {
    fn default() -> Self {
        MCycle::FetchOpcode(TState::default(), 0, OpcodePrefix::None)
    }
}
impl std::fmt::Display for MCycle {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let inner = match self {
            Self::FetchOpcode(t, b, pr) => {
                format!("F({:#?},{},{:#?})", t, b, pr)
            }
            Self::InterruptM1(t) => {
                format!("I({:#?})", t)
            }
            Self::Read(t, b) => {
                format!("R({:#?},{})", t, b)
            }
            Self::Write(t, b) => {
                format!("W({:#?},{})", t, b)
            }
            Self::Input(t, b) => {
                format!("I({:#?},{})", t, b)
            }
            Self::Output(t, b) => {
                format!("O({:#?},{})", t, b)
            }
            Self::Fake(t, c) => {
                format!("F({:#?},{})", t, c)
            }
            Self::IoWait(t, out) => {
                format!("W({:#?},{})", t, out)
            }
            Self::InterruptWait(t, left) => {
                format!("IW({:#?},{})", t, left)
            }
            Self::InterruptLead(t) => {
                format!("IL({:#?})", t)
            }
        };
        write!(f, "\"{}\"", inner)
    }
}

impl MCycle {
    pub(crate) fn new_fake(duration: u8) -> Self {
        MCycle::Fake(TState::T1, duration)
    }

    /// The response to an interrupt: its acknowledge cycle, a microsecond later when `late`.
    pub(crate) fn new_interruption(late: bool) -> Self {
        if late {
            MCycle::InterruptLead(TState::T1)
        } else {
            MCycle::InterruptM1(TState::T1)
        }
    }

}

impl MCycle {
    /// Test if we are handling a new opcode in the next cycle
    pub fn is_new_opcode(&self) -> bool {
        *self == MCycle::default()
    }

    pub(crate) fn is_input(&self) -> bool {
        matches!(self, Self::Input(_, _))
    }

    pub(crate) fn is_output(&self) -> bool {
        matches!(self, Self::Output(_, _))
    }

    pub(crate) fn is_interruption(&self) -> bool {
        matches!(self, Self::InterruptM1(_) | Self::InterruptLead(_))
    }

    pub(crate) fn inc_state(&mut self) {
        *self = match self {
            MCycle::FetchOpcode(TState::T4, _nb, _prefix) => panic!("Ambigous"),
            MCycle::FetchOpcode(t, nb, prefix) => MCycle::FetchOpcode(t.inc_state(), *nb, *prefix),

            MCycle::Read(TState::T4, _nb) => panic!("Ambigous"),
            MCycle::Read(t, nb) => MCycle::Read(t.inc_state(), *nb),

            MCycle::Write(TState::T4, _nb) => panic!("Ambigous"),
            MCycle::Write(t, nb) => MCycle::Write(t.inc_state(), *nb),

            MCycle::Output(TState::T4, _nb) => panic!("Ambigous"),
            MCycle::Output(t, nb) => MCycle::Output(t.inc_state(), *nb),

            MCycle::Input(TState::T4, _nb) => panic!("Ambigous"),
            MCycle::Input(t, nb) => MCycle::Input(t.inc_state(), *nb),

            MCycle::IoWait(TState::T4, true) => MCycle::Output(TState::T1, 0),
            MCycle::IoWait(TState::T4, false) => MCycle::Input(TState::T1, 0),
            MCycle::IoWait(t, out) => MCycle::IoWait(t.inc_state(), *out),

            MCycle::InterruptWait(TState::T4, 1) => MCycle::Write(TState::T1, 0),
            MCycle::InterruptWait(TState::T4, left) => MCycle::InterruptWait(TState::T1, *left - 1),
            MCycle::InterruptWait(t, left) => MCycle::InterruptWait(t.inc_state(), *left),

            MCycle::Fake(TState::T4, nb) => MCycle::Fake(TState::T1, *nb - 1),
            MCycle::Fake(t, nb) => MCycle::Fake(t.inc_state(), *nb),

            MCycle::InterruptM1(TState::T4) => MCycle::Write(TState::T1, 0),
            MCycle::InterruptM1(t) => MCycle::InterruptM1(t.inc_state()),

            MCycle::InterruptLead(TState::T4) => MCycle::InterruptM1(TState::T1),
            MCycle::InterruptLead(t) => MCycle::InterruptLead(t.inc_state()),
        }
    }

    pub fn prefix(&self) -> OpcodePrefix {
        match self {
            MCycle::FetchOpcode(_, _, prefix) => *prefix,
            _ => unreachable!(),
        }
    }

    pub(crate) fn read_pin_type(&self) -> Option<Z80Pin> {
        match self {
            Self::Input(_, _) | Self::InterruptM1(_) => Some(Z80Pin::Neg_IORQ),
            Self::Read(_, _) | Self::FetchOpcode(_, _, _) => Some(Z80Pin::Neg_MREQ),
            _ => unreachable!(),
        }
    }

    pub(crate) fn write_pin_type(&self) -> Option<Z80Pin> {
        match self {
            Self::Output(_, _) => Some(Z80Pin::Neg_IORQ),
            Self::Write(_, _) => Some(Z80Pin::Neg_MREQ),
            _ => unreachable!(),
        }
    }
}

#[cfg(test)]
mod test {

    use cpclib_asm::preamble::FlagTest;

    use super::*;

    /// The operand of cpclib's token that `arg` stands for, with these operand bytes.
    fn resolved(arg: Arg, bytes: [u8; 2]) -> Option<DataAccess> {
        use crate::z80::decoder::{Bytes, Operands};
        use cpclib_asm::preamble::{
            BinaryOperation, IndexRegister16, IndexRegister8, Register16, Register8,
        };
        let operands = Bytes(bytes);
        let register8 = |register| match register {
            Reg8::A => DataAccess::Register8(Register8::A),
            Reg8::B => DataAccess::Register8(Register8::B),
            Reg8::C => DataAccess::Register8(Register8::C),
            Reg8::D => DataAccess::Register8(Register8::D),
            Reg8::E => DataAccess::Register8(Register8::E),
            Reg8::H => DataAccess::Register8(Register8::H),
            Reg8::L => DataAccess::Register8(Register8::L),
            Reg8::Ixh => DataAccess::IndexRegister8(IndexRegister8::Ixh),
            Reg8::Ixl => DataAccess::IndexRegister8(IndexRegister8::Ixl),
            Reg8::Iyh => DataAccess::IndexRegister8(IndexRegister8::Iyh),
            Reg8::Iyl => DataAccess::IndexRegister8(IndexRegister8::Iyl),
            Reg8::I => DataAccess::SpecialRegisterI,
            Reg8::R => DataAccess::SpecialRegisterR,
            other => unreachable!("{other:?}"),
        };
        let register16 = |register| match register {
            Reg16::Af => Ok(Register16::Af),
            Reg16::Bc => Ok(Register16::Bc),
            Reg16::De => Ok(Register16::De),
            Reg16::Hl => Ok(Register16::Hl),
            Reg16::Sp => Ok(Register16::Sp),
            Reg16::Ix => Err(IndexRegister16::Ix),
            Reg16::Iy => Err(IndexRegister16::Iy),
            other => unreachable!("{other:?}"),
        };
        Some(match arg {
            Arg::None => return None,
            Arg::Reg8(register) => register8(register),
            Arg::Reg16(register) => match register16(register) {
                Ok(register) => DataAccess::Register16(register),
                Err(index) => DataAccess::IndexRegister16(index),
            },
            Arg::MemReg16(register) => match register16(register) {
                Ok(register) => DataAccess::MemoryRegister16(register),
                Err(index) => DataAccess::MemoryIndexRegister16(index),
            },
            Arg::Indexed(register) => DataAccess::IndexRegister16WithIndex(
                register16(register).unwrap_err(),
                BinaryOperation::Add,
                operands.byte(0),
            ),
            Arg::MemWord => DataAccess::Memory(operands.word()),
            Arg::Byte0 => DataAccess::Expression(operands.byte(0)),
            Arg::Byte1 => DataAccess::Expression(operands.byte(1)),
            Arg::Word => DataAccess::Expression(operands.word()),
            Arg::Relative => DataAccess::Expression(operands.relative()),
            Arg::PortN => DataAccess::PortN(operands.byte(0)),
            Arg::PortC => DataAccess::PortC,
            Arg::Const(value) => DataAccess::Expression(Expr::Value(i32::from(value))),
            Arg::Cond(test) => DataAccess::FlagTest(test),
        })
    }

    /// The mnemonic and the two operands the tables keep are the token the decoder builds from
    /// the operand bytes: every opcode of every prefix, every first operand byte and a spread
    /// of second ones.
    #[test]
    fn the_stored_operands_are_the_token_of_the_decoder() {
        for prefix in OpcodePrefix::ALL {
            for opcode in 0..=255u8 {
                let info = prefix.opcode_information(opcode);
                let first_bytes: Vec<u8> = if info.nb_additional_opcode_bytes == 0 {
                    vec![0x5a]
                } else {
                    (0..=255).collect()
                };
                for &low in &first_bytes {
                    for high in [0x00, 0x01, 0x7f, 0x80, 0xc3, 0xff] {
                        let bytes = [low, high];
                        let token = crate::z80::decoder::with_operands(prefix, opcode, bytes);
                        assert_eq!(
                            (
                                Some(&info.mnemonic),
                                resolved(info.arg1, bytes).as_ref(),
                                resolved(info.arg2, bytes).as_ref()
                            ),
                            (token.mnemonic(), token.mnemonic_arg1(), token.mnemonic_arg2()),
                            "{prefix:?} {opcode:#04x} {low:#04x} {high:#04x}"
                        );
                    }
                }
            }
        }
    }

    /// What the Z80 worked out of the token of the instruction each time it needed it is stored
    /// in the tables: the same answers, for every opcode of every prefix.
    #[test]
    fn the_stored_facts_are_what_the_token_says() {
        for prefix in OpcodePrefix::ALL {
            for opcode in 0..=255u8 {
                let info = prefix.opcode_information(opcode);
                let token = crate::z80::decoder::template(prefix, opcode);
                let context = format!("{prefix:?} {opcode:#04x} {token:?}");
                assert_eq!((info.prefix, info.opcode), (prefix, opcode), "{context}");

                // `OpcodeInformation::compute_between_read_write`
                let compute_between_read_write = info.read_data == DataSource::Pins
                    && info.write_data == DataSource::Pins
                    && !matches!(
                        token.mnemonic(),
                        Some(
                            Mnemonic::Ldd
                                | Mnemonic::Lddr
                                | Mnemonic::Ldi
                                | Mnemonic::Ldir
                                | Mnemonic::Ini
                                | Mnemonic::Ind
                                | Mnemonic::Inir
                                | Mnemonic::Indr
                                | Mnemonic::Outi
                                | Mnemonic::Outd
                                | Mnemonic::Otir
                                | Mnemonic::Otdr
                        )
                    );
                assert_eq!(info.compute_between_read_write, compute_between_read_write, "{context}");
                // `Z80::must_execute_instruction_in_middle`
                assert_eq!(
                    info.execute_in_middle,
                    compute_between_read_write && !token.is_output_opcode(),
                    "{context}"
                );
                // `Z80::is_block_output`
                assert_eq!(
                    info.block_output,
                    matches!(
                        token.mnemonic(),
                        Some(Mnemonic::Outi | Mnemonic::Outd | Mnemonic::Otir | Mnemonic::Otdr)
                    ),
                    "{context}"
                );
                // `Z80::input_start_state`
                assert_eq!(
                    info.late_input,
                    matches!(
                        Some(&token),
                        Some(Token::OpCode(Mnemonic::In, _, Some(DataAccess::PortC), _))
                            | Some(Token::OpCode(
                                Mnemonic::Ini | Mnemonic::Ind | Mnemonic::Inir | Mnemonic::Indr,
                                _,
                                _,
                                _
                            ))
                    ),
                    "{context}"
                );
                // `Z80::post_read_action`
                let post_read = match token.mnemonic() {
                    Some(Mnemonic::Outd | Mnemonic::Otdr) => PostRead::DecHlDecB,
                    Some(Mnemonic::Outi | Mnemonic::Otir) => PostRead::IncHlDecB,
                    Some(Mnemonic::Ind | Mnemonic::Indr | Mnemonic::Ini | Mnemonic::Inir) => {
                        PostRead::DecB
                    }
                    _ => PostRead::Nothing,
                };
                assert_eq!(info.post_read, post_read, "{context}");
                // `Z80::memptr_on_read`
                let memptr_on_read = if matches!(info.read_address, AddressSource::Indexed(_)) {
                    MemptrOnRead::Address
                } else if info.read_from_pins {
                    match token.mnemonic() {
                        Some(Mnemonic::In | Mnemonic::Ini | Mnemonic::Inir) => {
                            MemptrOnRead::AddressPlusOne
                        }
                        Some(Mnemonic::Ind | Mnemonic::Indr) => MemptrOnRead::AddressMinusOne,
                        _ => MemptrOnRead::Keep,
                    }
                } else {
                    MemptrOnRead::Keep
                };
                assert_eq!(info.memptr_on_read, memptr_on_read, "{context}");
                // `Z80::decode_step`: RET cc, and its test
                match &token {
                    Token::OpCode(Mnemonic::Ret, Some(DataAccess::FlagTest(test)), None, None) => {
                        assert!(info.conditional_ret, "{context}");
                        assert_eq!(info.flag_test, Some(*test), "{context}");
                    }
                    _ => assert!(!info.conditional_ret, "{context}"),
                }
                // `Z80::run_state`: JP cc and CALL cc not taken
                assert_eq!(
                    info.jp_or_call,
                    matches!(token.mnemonic(), Some(Mnemonic::Jp | Mnemonic::Call)),
                    "{context}"
                );
            }
        }
    }

    #[test]
    fn lookup_check_hl() {
        // ld hl, xxxx
        assert_eq!(dbg!(&OPCODE_PREFIX[0x21]).nb_additional_opcode_bytes, 2);
    }

    #[test]
    fn lookup_check_bit_2_hl() {
        let bit = dbg!(&OPCODE_PREFIX_CB[0b01010110]);

        assert_eq!(bit.nb_additional_opcode_bytes, 0);
        assert_eq!(bit.read_address, AddressSource::Register16(Reg16::Hl));
        assert_eq!(bit.write_address, AddressSource::None);
    }

    #[test]
    fn lookup_check_call() {
        // call pq
        let call = dbg!(&OPCODE_PREFIX[0xcd]);
        assert_eq!(call.nb_additional_opcode_bytes, 2);
        assert!(!call.read_from_pins);
        assert_eq!(call.read_address, AddressSource::None);
        assert_eq!(call.nb_bytes_to_read, 0);
        assert_eq!(call.flag_test, None);
        assert!(!call.expect_read());
        assert_eq!(
            call.write_address,
            AddressSource::Stack(StackDelta::MinusTwo)
        ); // we want to write on the stack
        assert_eq!(call.write_data, DataSource::Register16(Reg16::Pc)); // we want to write PC
    }

    #[test]
    fn lookup_check_cpi() {
        let cpi = dbg!(&OPCODE_PREFIX_ED[0xa1]);
        assert_eq!(cpi.read_address, AddressSource::Register16(Reg16::Hl));
        assert_eq!(cpi.read_data, DataSource::Pins);
        assert_eq!(cpi.nb_bytes_to_read, 1);
    }
    #[test]
    fn lookup_check_call_conditional() {
        use cpclib_asm::preamble::FlagTest;
        let call = dbg!(&OPCODE_PREFIX[0b11000100]);
        assert_eq!(call.nb_additional_opcode_bytes, 2);
        assert_eq!(
            call.write_address,
            AddressSource::Stack(StackDelta::MinusTwo)
        ); // we want to write on the stack
        assert_eq!(call.write_data, DataSource::Register16(Reg16::Pc)); // we want to write PC
        assert_eq!(call.flag_test, Some(FlagTest::NZ))
    }

    #[test]
    fn lookup_check_dec_mem_hl() {
        let dec = dbg!(&OPCODE_PREFIX[0x35]);
        assert_eq!(dec.read_address, AddressSource::Register16(Reg16::Hl));
        assert_eq!(dec.read_data, DataSource::Pins);
        assert_eq!(dec.nb_bytes_to_read, 1);
        assert_eq!(dec.write_address, AddressSource::Register16(Reg16::Hl));
        assert_eq!(dec.write_data, DataSource::Pins);
        assert_eq!(dec.nb_bytes_to_write, 1);
    }

    #[test]
    fn lookup_check_ex_sp_hl() {
        let ex = dbg!(&OPCODE_PREFIX[0xe3]);
        assert_eq!(ex.read_address, AddressSource::Stack(StackDelta::Zero));
        assert_eq!(ex.read_data, DataSource::Register16(Reg16::Wz)); // wz expected
        assert_eq!(ex.nb_bytes_to_read, 2);
        assert_eq!(ex.write_address, AddressSource::Stack(StackDelta::Zero));
        assert_eq!(ex.write_data, DataSource::Register16(Reg16::Hl));
        assert_eq!(ex.nb_bytes_to_write, 2);
    }

    #[test]
    fn lookup_check_ret() {
        let ret = dbg!(&OPCODE_PREFIX[0xc9]);
        assert_eq!(ret.nb_additional_opcode_bytes, 0);
        assert_eq!(ret.read_address, AddressSource::Stack(StackDelta::Zero)); // we want to write on the stack
        assert_eq!(ret.nb_bytes_to_read, 2);
        assert_eq!(ret.read_data, DataSource::Register16(Reg16::Pc)); // we want to override PC
    }

    #[test]
    fn lookup_check_reti() {
        let ret = dbg!(&OPCODE_PREFIX_ED[0x4d]);
        assert_eq!(ret.nb_additional_opcode_bytes, 0);
        assert_eq!(ret.read_address, AddressSource::Stack(StackDelta::Zero)); // we want to write on the stack
        assert_eq!(ret.nb_bytes_to_read, 2);
        assert_eq!(ret.read_data, DataSource::Register16(Reg16::Pc)); // we want to override PC
    }

    #[test]
    fn lookup_check_ret_c() {
        let ret = dbg!(&OPCODE_PREFIX[0b11011000]);
        assert_eq!(ret.nb_additional_opcode_bytes, 0);
        assert_eq!(ret.read_address, AddressSource::Stack(StackDelta::Zero)); // we want to write on the stack
        assert_eq!(ret.nb_bytes_to_read, 2);
        assert_eq!(ret.read_data, DataSource::Register16(Reg16::Pc));
        assert_eq!(ret.flag_test, Some(FlagTest::C));
    }

    #[test]
    fn lookup_halt() {
        let halt = dbg!(&OPCODE_PREFIX[0x76]);
        assert_eq!(halt.nb_additional_opcode_bytes, 0);
        assert_eq!(halt.nb_bytes_to_read, 0);
        assert_eq!(halt.nb_bytes_to_write, 0);
    }

    #[test]
    fn lookup_checks_jr() {
        let jr = dbg!(&OPCODE_PREFIX[0x18]);
        assert_eq!(jr.nb_additional_opcode_bytes, 1);
        assert_eq!(jr.nb_bytes_to_read, 0);
        assert_eq!(jr.nb_bytes_to_write, 0);
    }
    #[test]
    fn lookup_check_ld_sp() {
        let call = dbg!(&OPCODE_PREFIX[0x31]);
        assert_eq!(call.nb_additional_opcode_bytes, 2);
    }

    #[test]
    fn lookup_check_ld_hl_mem() {
        let ld = dbg!(&OPCODE_PREFIX[0x2a]);
        assert_eq!(ld.nb_additional_opcode_bytes, 2);
        assert_eq!(ld.nb_bytes_to_read, 2);
        assert_eq!(ld.read_address, AddressSource::Immediate);
        assert_eq!(ld.read_data, DataDestination::Register16(Reg16::Hl));
    }

    #[test]
    fn lookup_check_ld_sp_mem() {
        let ld = dbg!(&OPCODE_PREFIX_ED[0x7b]);
        assert_eq!(ld.nb_additional_opcode_bytes, 2);
        assert_eq!(ld.nb_bytes_to_read, 2);
        assert_eq!(ld.read_address, AddressSource::Immediate);
        assert_eq!(ld.read_data, DataDestination::Register16(Reg16::Sp));
    }

    #[test]
    fn lookup_check_ld_a_mem_ix_delta() {
        let ld = dbg!(&OPCODE_PREFIX_DD[0x7e]);
        assert_eq!(ld.nb_additional_opcode_bytes, 1);
        assert_eq!(ld.nb_bytes_to_read, 1);
        assert_eq!(ld.read_address, AddressSource::Indexed(Reg16::Ix));
        assert_eq!(ld.read_data, DataDestination::Register8(Reg8::A));
    }

    #[test]
    fn lookup_check_ld_a_mem_bc() {
        let ld = dbg!(&OPCODE_PREFIX[0x0a]);
        assert_eq!(ld.nb_additional_opcode_bytes, 0);
        assert_eq!(ld.nb_bytes_to_read, 1);
        assert_eq!(ld.read_address, AddressSource::Register16(Reg16::Bc));
        assert_eq!(ld.read_data, DataDestination::Register8(Reg8::A));
    }

    #[test]
    fn lookup_check_ldd() {
        let ldd = dbg!(&OPCODE_PREFIX_ED[0xA8]);
        assert_eq!(ldd.nb_bytes_to_read, 1);
        assert_eq!(ldd.nb_bytes_to_write, 1);
        assert_eq!(ldd.read_address, AddressSource::Register16(Reg16::Hl));
        assert_eq!(ldd.write_address, AddressSource::Register16(Reg16::De));
        assert_eq!(ldd.read_data, DataDestination::Pins);
        assert_eq!(ldd.write_data, DataSource::Pins);
    }

    #[test]
    fn lookup_check_ldir() {
        let ldd = dbg!(&OPCODE_PREFIX_ED[0xb0]);
        assert_eq!(ldd.nb_bytes_to_read, 1);
        assert_eq!(ldd.nb_bytes_to_write, 1);
        assert_eq!(ldd.read_address, AddressSource::Register16(Reg16::Hl));
        assert_eq!(ldd.write_address, AddressSource::Register16(Reg16::De));
        assert_eq!(ldd.read_data, DataDestination::Pins);
        assert_eq!(ldd.write_data, DataSource::Pins);
    }

    #[test]
    fn lookup_check_in_a_c() {
        let ina = dbg!(&OPCODE_PREFIX_ED[0b01111000]);

        assert_eq!(ina.nb_additional_opcode_bytes, 0);
        assert_eq!(ina.nb_bytes_to_read, 1);
        assert_eq!(ina.read_address, AddressSource::Register16(Reg16::Bc));
        assert_eq!(ina.read_data, DataSource::Register8(Reg8::A)); // we want to write PC
    }

    #[test]
    fn lookup_check_in_a_n() {
        let ina = dbg!(&OPCODE_PREFIX[0xdb]);

        assert_eq!(ina.nb_additional_opcode_bytes, 1);
        assert_eq!(ina.nb_bytes_to_read, 1);
        assert_eq!(ina.read_address, AddressSource::PortN);
        assert_eq!(ina.read_data, DataSource::Register8(Reg8::A)); // we want to write PC
    }

    #[test]
    fn lookup_check_in_0() {
        // IN F,(C) (undocumented): only the flags change, the byte read
        // is never stored anywhere - in particular not in F itself,
        // which execute_opcode still needs at its original value to
        // preserve the carry flag.
        let ina = dbg!(&OPCODE_PREFIX_ED[0b01110000]);
        assert_eq!(ina.nb_additional_opcode_bytes, 0);
        assert_eq!(ina.nb_bytes_to_read, 1);
        assert_eq!(ina.read_address, AddressSource::Register16(Reg16::Bc));
        assert_eq!(ina.read_data, DataSource::Pins);
    }

    #[test]
    fn lookup_check_out() {
        // out(c), a
        assert_eq!(
            dbg!(&OPCODE_PREFIX_ED[0x79]).nb_additional_opcode_bytes,
            0 // ed is the already additional
        );
        assert_eq!(dbg!(&OPCODE_PREFIX_ED[0x79]).nb_bytes_to_write, 1);
        assert!(dbg!(&OPCODE_PREFIX_ED[0x79]).write_to_pins);
        assert_eq!(
            dbg!(&OPCODE_PREFIX_ED[0x79]).write_address,
            AddressSource::Register16(Reg16::Bc)
        );
        assert_eq!(
            dbg!(&OPCODE_PREFIX_ED[0x79]).read_address,
            AddressSource::None
        );
        assert_eq!(
            dbg!(&OPCODE_PREFIX_ED[0x79]).write_data,
            DataSource::Register8(Reg8::A)
        );

        // out (n), a
        let out = dbg!(&OPCODE_PREFIX[0xd3]);
        assert_eq!(out.nb_additional_opcode_bytes, 1);
        assert_eq!(out.nb_bytes_to_write, 1);
        assert_eq!(out.nb_bytes_to_read, 0);
        assert_eq!(out.write_address, AddressSource::PortN);

        // outd
        let desc = dbg!(&OPCODE_PREFIX_ED[0xab]);
        assert_eq!(desc.nb_bytes_to_write, 1);
        assert_eq!(desc.nb_bytes_to_read, 1);
        assert_eq!(desc.nb_additional_opcode_bytes, 0);
        assert_eq!(desc.read_address, AddressSource::Register16(Reg16::Hl));
        assert_eq!(desc.write_address, AddressSource::Register16(Reg16::Bc));
        assert!(desc.write_to_pins);
        assert!(!desc.read_from_pins);
        assert_eq!(
            desc.write_data,
            DataSource::Pins // we assume data are already on the pins because they have been read one cycle before
        );
    }

    #[test]
    fn lookup_check_push_hl() {
        // call pq
        let call = dbg!(&OPCODE_PREFIX[0xe5]);
        assert_eq!(call.nb_additional_opcode_bytes, 0);
        assert_eq!(
            call.write_address,
            AddressSource::Stack(StackDelta::MinusTwo)
        ); // we want to write on the stack
        assert_eq!(call.write_data, DataSource::Register16(Reg16::Hl));
    }

    #[test]
    fn lookup_check_rlc_indexed() {
        // Here we have a difficulty because 06 is obtained AFTER having read the two bytes... so extra should be viewed as 0
        let rlc = dbg!(&OPCODE_PREFIX_DDCB[6]);
        assert_eq!(2, rlc.nb_additional_opcode_bytes);
        assert_eq!(1, rlc.nb_bytes_to_read);
        assert_eq!(1, rlc.nb_bytes_to_write);
        assert_eq!(rlc.read_data, DataDestination::Pins);
        assert_eq!(rlc.write_data, DataDestination::Pins);
        assert_eq!(rlc.read_address, AddressSource::Indexed(Reg16::Ix));
        assert_eq!(rlc.write_address, AddressSource::Indexed(Reg16::Ix));
    }

    #[test]
    fn lookup_check_rlc_indexed_hidden() {
        // Here we have a difficulty because 06 is obtained AFTER having read the two bytes... so extra should be viewed as 0
        let rlc = dbg!(&OPCODE_PREFIX_DDCB[00]);
        assert_eq!(2, rlc.nb_additional_opcode_bytes);
        assert_eq!(1, rlc.nb_bytes_to_read);
        assert_eq!(1, rlc.nb_bytes_to_write);
        assert_eq!(rlc.read_data, DataDestination::Pins);
        assert_eq!(rlc.write_data, DataDestination::Pins);
        assert_eq!(rlc.read_address, AddressSource::Indexed(Reg16::Ix));
        assert_eq!(rlc.write_address, AddressSource::Indexed(Reg16::Ix));
    }

    #[test]
    fn lookup_check_rst() {
        // call pq
        let rst = dbg!(&OPCODE_PREFIX[0b11001111]);
        assert_eq!(rst.nb_additional_opcode_bytes, 0);
        assert_eq!(
            rst.write_address,
            AddressSource::Stack(StackDelta::MinusTwo)
        ); // we want to write on the stack
        assert_eq!(rst.write_data, DataSource::Register16(Reg16::Pc));
    }

    #[test]
    fn lookup_check_pop_hl() {
        // call pq
        let pop = dbg!(&OPCODE_PREFIX[0xe1]);
        assert_eq!(pop.nb_additional_opcode_bytes, 0);
        assert_eq!(pop.read_address, AddressSource::Stack(StackDelta::Zero)); // we want to write on the stack
        assert_eq!(pop.read_data, DataSource::Register16(Reg16::Hl));
    }

    #[test]
    fn lookup_check_rld() {
        // call pq
        let rld = dbg!(&OPCODE_PREFIX_ED[0x6f]);
        assert_eq!(rld.nb_additional_opcode_bytes, 0);
        assert_eq!(rld.write_address, AddressSource::Register16(Reg16::Hl));
        assert_eq!(rld.read_address, AddressSource::Register16(Reg16::Hl));
        assert_eq!(rld.write_data, DataSource::Pins);
        assert_eq!(rld.read_data, DataSource::Pins);
    }

    #[test]
    fn lookup_check_srl_mem_hl() {
        let srl = dbg!(&OPCODE_PREFIX_CB[0x3e]);
        assert_eq!(srl.nb_bytes_to_read, 1);
        assert_eq!(srl.nb_bytes_to_write, 1);
        assert_eq!(srl.write_data, DataSource::Pins);
        assert_eq!(srl.read_data, DataSource::Pins);
        assert_eq!(srl.read_address, AddressSource::Register16(Reg16::Hl));
        assert_eq!(srl.write_address, AddressSource::Register16(Reg16::Hl));
        assert!(srl.compute_between_read_write);
    }

    #[test]
    fn lookup_or_mem_hl() {
        // call pq
        let pop = dbg!(&OPCODE_PREFIX[0xb6]);
        assert_eq!(pop.nb_additional_opcode_bytes, 0);
        assert_eq!(pop.read_address, AddressSource::Register16(Reg16::Hl)); // we want to write on the stack
        assert_eq!(pop.read_data, DataSource::Pins); // ie Z
    }

    #[test]
    fn lookup_inc_mem_hl() {
        // call pq
        let pop = dbg!(&OPCODE_PREFIX[0x34]);
        assert_eq!(pop.nb_additional_opcode_bytes, 0);
        assert_eq!(pop.read_address, AddressSource::Register16(Reg16::Hl)); // we want to write on the stack
        assert_eq!(pop.read_data, DataSource::Pins);
        assert_eq!(pop.write_address, AddressSource::Register16(Reg16::Hl)); // we want to write on the stack
        assert_eq!(pop.write_data, DataSource::Pins);
    }

    #[test]
    fn lookup_set_mem_hl() {
        let set = dbg!(&OPCODE_PREFIX_CB[0b11111110]);
        assert_eq!(set.nb_additional_opcode_bytes, 0);
        assert_eq!(set.read_address, AddressSource::Register16(Reg16::Hl)); //
        assert_eq!(set.read_data, DataSource::Pins);
        assert_eq!(set.write_address, AddressSource::Register16(Reg16::Hl)); // we want to write on the stack
        assert_eq!(set.write_data, DataSource::Pins);
    }
}
