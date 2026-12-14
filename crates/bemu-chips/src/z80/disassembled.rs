//! An instruction as the disassembler gives it: its token, its address, its bytes.

use cpclib_asm::preamble::Token;
use smallvec::SmallVec;

#[derive(Debug, serde::Serialize, serde::Deserialize)]
pub struct DisassembledInstruction {
    pub token: Token,
    pub address: u16,
    pub memory: SmallVec<[u8; 4]>,
}

impl std::fmt::Display for DisassembledInstruction {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            f,
            "0x{:04x} {:<16} {:02x?}",
            self.address,
            self.token.to_string(),
            self.memory
        )
    }
}

impl DisassembledInstruction {
    /// Number of bytes of the current instruction
    pub fn len(&self) -> usize {
        self.memory.len()
    }

    pub fn is_empty(&self) -> bool {
        self.memory.is_empty()
    }

    /// The address the instruction names: a relative jump's target, or a 16-bit operand
    /// (a jump, a call, a load from or to an address, a constant that may be one).
    pub fn target(&self) -> Option<u16> {
        let bytes = &self.memory;
        match (bytes.len(), bytes.first()) {
            (2, Some(0x10 | 0x18 | 0x20 | 0x28 | 0x30 | 0x38)) => Some(
                self.address
                    .wrapping_add(2)
                    .wrapping_add(bytes[1] as i8 as u16),
            ),
            (3, Some(&prefix)) if prefix != 0xdd && prefix != 0xfd && prefix != 0xcb => {
                Some(u16::from_le_bytes([bytes[1], bytes[2]]))
            }
            // DD/FD/ED: the operand after the two opcode bytes
            (4, Some(0xdd | 0xfd | 0xed)) if bytes[1] != 0xcb && bytes[1] != 0x36 => {
                Some(u16::from_le_bytes([bytes[2], bytes[3]]))
            }
            _ => None,
        }
    }
}
