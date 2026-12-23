//! From cpclib's token of an instruction (see `decoder.rs`) to its entry in the Z80's tables.
//!
//! Compiled by the build script (`build.rs`), which runs it for every opcode of every prefix and
//! writes the tables as constants, and by the tests, which compare the tables with it. The chip
//! itself only reads the tables: nothing here runs with the emulator.

use cpclib_tokens::{DataAccess, DataAccessElem, Expr, ListingElement, Mnemonic, OperandKind, Token};

use super::{
    AddressSource, Arg, DataDestination, DataSource, MemptrOnRead, OpcodeInformation,
    OpcodePrefix, PostRead, Reg16, Reg8, StackDelta,
};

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

impl Arg {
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

impl OpcodePrefix {
    /// Retreive all the information needed to data collection for the current opcode
    pub(crate) fn build_opcode_information(&self, opcode: u8) -> OpcodeInformation {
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
        }
    }
}
