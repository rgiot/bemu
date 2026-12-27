//! The instructions of a board's memory, disassembled.

use super::*;

impl<V: VideoChips> Board<V> {
    /// Return the opcode that will be executed
    pub fn disassemble_next_instruction(&self) -> DisassembledInstruction {
        self.disassemble_instruction_at(self.cpu.pc.value())
    }

    /// Disassemble a bunch of instruction given an address
    pub fn disassemble_instructions_from(
        &self,
        mut pc: u16,
        count: usize,
    ) -> Vec<DisassembledInstruction> {
        let mut res = Vec::new();
        for _ in 0..count {
            let inst = self.disassemble_instruction_at(pc);
            pc = pc.wrapping_add(inst.len() as u16);
            res.push(inst);
        }
        res
    }

    /// Disassemble the instruction at the given address
    pub fn disassemble_instruction_at(&self, mut pc: u16) -> DisassembledInstruction {
        let address = pc;
        disassemble_from(address, || {
            let byte = self.read_byte(pc);
            pc = pc.wrapping_add(1);
            byte
        })
    }
}

/// The instruction made of `bytes`, as if at `address` (the bytes an instruction was fetched
/// from, kept by a history: the memory may hold others now). Bytes missing are zeros.
pub fn disassemble_bytes(address: u16, bytes: &[u8]) -> DisassembledInstruction {
    let mut bytes = bytes.iter().copied();
    disassemble_from(address, || bytes.next().unwrap_or(0))
}

/// A DD or FD before another prefix (`bytes`: both): the processor forgets it and goes on
/// from the second, which is the start of the next instruction. Four T-states of nothing.
fn lone_prefix(address: u16, mut bytes: SmallVec<[u8; 4]>) -> DisassembledInstruction {
    bytes.truncate(1);
    DisassembledInstruction {
        token: bemu_chips::z80::decoder::with_operands(OpcodePrefix::None, 0x00, [0, 0]),
        memory: bytes,
        address,
    }
}

/// The instruction at `address`, whose bytes `read` gives one after the other.
pub fn disassemble_from(address: u16, mut read: impl FnMut() -> u8) -> DisassembledInstruction {
    {
        let mut current_prefix = OpcodePrefix::None;
        let mut instruction_bytes: SmallVec<[u8; 4]> = Default::default();
        let mut ir;
        loop {
            ir = read();
            instruction_bytes.push(ir);
            match current_prefix {
                OpcodePrefix::None => {
                    current_prefix = match ir {
                        0xdd => OpcodePrefix::Dd,
                        0xfd => OpcodePrefix::Fd,
                        0xcb => OpcodePrefix::Cb,
                        0xed => OpcodePrefix::Ed,
                        _ => OpcodePrefix::None,
                    };

                    if current_prefix == OpcodePrefix::None {
                        break;
                    }
                }

                OpcodePrefix::Cb | OpcodePrefix::Ed => {
                    break;
                }

                OpcodePrefix::Dd => {
                    if ir == 0xcb {
                        current_prefix = OpcodePrefix::DdCb
                    } else if matches!(ir, 0xdd | 0xed | 0xfd) {
                        return lone_prefix(address, instruction_bytes);
                    } else {
                        break;
                    }
                }

                OpcodePrefix::Fd => {
                    if ir == 0xcb {
                        current_prefix = OpcodePrefix::FdCb
                    } else if matches!(ir, 0xdd | 0xed | 0xfd) {
                        return lone_prefix(address, instruction_bytes);
                    } else {
                        break;
                    }
                }

                OpcodePrefix::DdCb | OpcodePrefix::FdCb => {
                    break;
                }
            }
        }

        // Decoded from the bits (see `z80::decoder`), like the CPU does.
        let token = if matches!(current_prefix, OpcodePrefix::DdCb | OpcodePrefix::FdCb) {
            // DD CB d op: `ir` is the displacement, the opcode follows.
            let opcode = read();
            instruction_bytes.push(opcode);
            bemu_chips::z80::decoder::with_operands(current_prefix, opcode, [ir, 0])
        } else {
            let mut operands = [0u8; 2];
            for operand in operands
                .iter_mut()
                .take(bemu_chips::z80::decoder::nb_operand_bytes(current_prefix, ir) as usize)
            {
                *operand = read();
                instruction_bytes.push(*operand);
            }
            bemu_chips::z80::decoder::with_operands(current_prefix, ir, operands)
        };

        DisassembledInstruction {
            token,
            memory: instruction_bytes,
            address,
        }
    }
}
