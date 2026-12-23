//! MEMPTR, the internal address register of the Z80 as programs see it (through BIT n,(HL),
//! CPI and CPD).

use super::*;

/// What MEMPTR is made of, read before the instruction executes.
#[derive(Clone, Copy, serde::Serialize, serde::Deserialize)]
pub(super) struct MemptrInputs {
    pc: u16,
    a: u8,
    bc: u16,
    hl: u16,
    /// The 16-bit register an ADD/ADC/SBC adds to.
    destination: u16,
    /// Whether a conditional RET or JR is taken.
    taken: bool,
    /// The operand bytes of the instruction (W and Z).
    operands: u16,
}

/// MEMPTR (see also `memptr_on_read` and the (IX+d) writes, set as the
/// address goes out), after "MEMPTR, esoteric register of the Zilog Z80" (boo_boo and
/// Vladimir Kladov) and the z80test MEMPTR suite (Patrik Rak, which checks
/// it after every tested instruction).
impl Z80 {
    pub fn memptr(&self) -> u16 {
        self.memptr
    }

    pub fn set_memptr(&mut self, value: u16) {
        self.memptr = value;
    }

    /// The first read of an instruction: (IX+d) and (IY+d) set MEMPTR to
    /// their address (BIT n,(IX+d) then takes its X and Y flags from it), IN
    /// to its port plus 1 (INI) or minus 1 (IND), from the address bus: A
    /// and B may have changed by the time the instruction executes.
    pub(super) fn memptr_on_read(&mut self, address: u16) {
        if self.im2_stage == 2 {
            return;
        }
        let Some(info) = self.opcode_information() else {
            return;
        };
        match info.memptr_on_read {
            MemptrOnRead::Keep => {}
            MemptrOnRead::Address => self.memptr = address,
            MemptrOnRead::AddressPlusOne => self.memptr = address.wrapping_add(1),
            MemptrOnRead::AddressMinusOne => self.memptr = address.wrapping_sub(1),
        }
    }

    pub(super) fn memptr_inputs(&self, mnemonic: Mnemonic, arg1: Arg) -> MemptrInputs {
        let destination = match arg1 {
            Arg::Reg16(reg) => self.reg16(reg).value(),
            _ => 0,
        };
        let taken = match (mnemonic, arg1) {
            (Mnemonic::Ret | Mnemonic::Jr, Arg::Cond(test)) => self.test_flag(test),
            _ => true,
        };
        MemptrInputs {
            pc: self.pc.value(),
            a: self.a(),
            bc: self.bc(),
            hl: self.hl.value(),
            destination,
            taken,
            operands: self.wz.value(),
        }
    }

    pub(super) fn memptr_after(&mut self, mnemonic: Mnemonic, arg1: Arg, arg2: Arg, before: MemptrInputs) {
        // (an operand that follows the opcode: as fetched, before the instruction executed)
        let value = |access: Arg| match access {
            Arg::Byte0 | Arg::PortN => Some(before.operands & 0xff),
            Arg::Byte1 => Some(before.operands >> 8),
            Arg::Word | Arg::MemWord => Some(before.operands),
            Arg::Const(value) => Some(u16::from(value)),
            _ => None,
        };
        let is_a = |access: Arg| access == Arg::Reg8(Reg8::A);
        let pair = |access: Arg| match access {
            Arg::MemReg16(reg @ (Reg16::Bc | Reg16::De)) => Some(self.reg16(reg).value()),
            _ => None,
        };
        // A block instruction going round again: PC is back on it.
        let repeating = self.pc.value() != before.pc;
        let with_a = |low: u16| u16::from(before.a) << 8 | (low & 0xff);
        let pc = self.pc.value();
        self.memptr = match mnemonic {
            Mnemonic::Ld => match (arg1, arg2) {
                (Arg::MemWord, _) if is_a(arg2) => with_a(value(arg1).unwrap().wrapping_add(1)),
                (Arg::MemWord, _) => value(arg1).unwrap().wrapping_add(1),
                (_, Arg::MemWord) => value(arg2).unwrap().wrapping_add(1),
                _ if is_a(arg2) && pair(arg1).is_some() => {
                    with_a(pair(arg1).unwrap().wrapping_add(1))
                }
                _ if is_a(arg1) && pair(arg2).is_some() => pair(arg2).unwrap().wrapping_add(1),
                _ => return,
            },
            Mnemonic::ExMemSp => before.destination_after(self, arg1),
            Mnemonic::Add | Mnemonic::Adc | Mnemonic::Sbc
                if matches!(arg1, Arg::Reg16(_)) =>
            {
                before.destination.wrapping_add(1)
            }
            Mnemonic::Rld | Mnemonic::Rrd => before.hl.wrapping_add(1),
            // taken or not
            Mnemonic::Jp | Mnemonic::Call => match value(arg2).or(value(arg1)) {
                Some(address) => address,
                None => return, // JP (HL), JP (IX)
            },
            Mnemonic::Jr | Mnemonic::Ret if before.taken => pc,
            Mnemonic::Djnz if self.reg8(Reg8::B).value() != 0 => pc,
            Mnemonic::Reti | Mnemonic::Retn | Mnemonic::Rst => pc,
            Mnemonic::Out => match arg1 {
                Arg::PortN => with_a(value(arg1).unwrap().wrapping_add(1)),
                _ => before.bc.wrapping_add(1),
            },
            Mnemonic::Ldir | Mnemonic::Lddr if repeating => pc.wrapping_add(1),
            Mnemonic::Cpir | Mnemonic::Cpdr | Mnemonic::Inir | Mnemonic::Indr
            | Mnemonic::Otir | Mnemonic::Otdr
                if repeating =>
            {
                pc.wrapping_add(1)
            }
            Mnemonic::Cpi | Mnemonic::Cpir => self.memptr.wrapping_add(1),
            Mnemonic::Cpd | Mnemonic::Cpdr => self.memptr.wrapping_sub(1),
            Mnemonic::Outi | Mnemonic::Otir => self.bc().wrapping_add(1),
            Mnemonic::Outd | Mnemonic::Otdr => self.bc().wrapping_sub(1),
            _ => return,
        };
    }
}

impl MemptrInputs {
    /// EX (SP),HL/IX/IY: the value the register now holds.
    fn destination_after(self, cpu: &Z80, arg1: Arg) -> u16 {
        match arg1 {
            Arg::Reg16(reg) => cpu.reg16(reg).value(),
            _ => cpu.memptr,
        }
    }
}
