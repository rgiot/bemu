//! This module contains all that can help to manage the variuous states of the CPU
use super::{OpcodeInformation, OpcodePrefix, Z80Pin};

// OPCODES: the entry of every opcode of every prefix (`prefix as usize * 256 + opcode`), written
// by `build.rs` from cpclib's tokens (`opcode_build.rs`).
#[allow(clippy::all)]
mod generated {
    use super::super::{
        AddressSource, Arg, DataSource, MemptrOnRead, OpcodeInformation, OpcodePrefix, PostRead,
        Reg16, Reg8, StackDelta,
    };
    use cpclib_tokens::{FlagTest, Mnemonic};
    include!(concat!(env!("OUT_DIR"), "/z80_opcodes.rs"));
}

impl OpcodePrefix {
    /// Get the opcode information from the LUT
    #[inline]
    pub(crate) fn opcode_information(&self, opcode: u8) -> &'static OpcodeInformation {
        &generated::OPCODES[*self as usize * 256 + usize::from(opcode)]
    }
}

/// Possible states for a cycle
/// Warning: Wait state does not count
#[derive(Debug, PartialEq, Eq, Clone, Copy, Default, serde::Serialize, serde::Deserialize)]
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

/// Simulate the Cycles of the CPU. No need to simulate the pipeline stuff however
#[derive(Debug, PartialEq, Eq, Clone, Copy, serde::Serialize, serde::Deserialize)]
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
        MCycle::NEW_OPCODE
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
    /// The first T-state of an instruction: T1 of the fetch of its first byte.
    pub const NEW_OPCODE: MCycle = MCycle::FetchOpcode(TState::T1, 0, OpcodePrefix::None);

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
        *self == MCycle::NEW_OPCODE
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

    use cpclib_asm::preamble::{DataAccess, Expr, FlagTest, ListingElement, Mnemonic, Token};

    use super::*;
    use crate::z80::{
        AddressSource, Arg, DataDestination, DataSource, MemptrOnRead, PostRead, Reg16, Reg8,
        StackDelta,
    };

    /// The page of a prefix, indexed by the opcode.
    struct Page(OpcodePrefix);
    impl std::ops::Index<usize> for Page {
        type Output = OpcodeInformation;
        fn index(&self, opcode: usize) -> &OpcodeInformation {
            self.0.opcode_information(u8::try_from(opcode).unwrap())
        }
    }
    const OPCODE_PREFIX: Page = Page(OpcodePrefix::None);
    const OPCODE_PREFIX_CB: Page = Page(OpcodePrefix::Cb);
    const OPCODE_PREFIX_DD: Page = Page(OpcodePrefix::Dd);
    const OPCODE_PREFIX_ED: Page = Page(OpcodePrefix::Ed);
    const OPCODE_PREFIX_DDCB: Page = Page(OpcodePrefix::DdCb);

    /// The tables the build script wrote are what `opcode_build` makes of cpclib's tokens: the
    /// entries are constants of the program, this checks them against their source.
    #[test]
    fn the_generated_tables_are_what_the_tokens_give() {
        for prefix in OpcodePrefix::ALL {
            for opcode in 0..=255u8 {
                assert_eq!(
                    *prefix.opcode_information(opcode),
                    prefix.build_opcode_information(opcode),
                    "{prefix:?} {opcode:#04x}"
                );
            }
        }
    }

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
