//! The SST39SF040, 512K of flash memory: the Dandanator's and the X-MEM's.
//!
//! It is read as a ROM. A write is taken as a command only after &AA at &5555 and &55 at &2AAA (it
//! looks at the low 15 address lines): &A0 programs the next byte written, which clears bits and sets
//! none; &80 then the two bytes again erase a sector of 4K (&30 written in it) or the whole chip (&10);
//! &90 shows the chip's name in place of its contents, until &F0. All is done at once: a program that
//! waits for the chip finds it ready.

pub const SIZE: usize = 512 * 1024;
const SECTOR: usize = 0x1000;
/// Its name: SST, the 39SF040.
const ID: [u8; 2] = [0xbf, 0xb7];

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
enum Command {
    #[default]
    None,
    Unlock1,
    Unlock2,
    Program,
    Erase,
    EraseUnlock1,
    EraseUnlock2,
}

/// The command under way: what a saved state keeps beside the contents.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct Registers {
    command: Command,
    /// It shows its name.
    named: bool,
}

pub struct Flash {
    bytes: Vec<u8>,
    registers: Registers,
    /// Its contents changed since they were last kept.
    changed: bool,
}

impl Flash {
    /// The chip holding `image`, the rest of it erased; what the image has beyond 512K is left out.
    pub fn new(image: &[u8]) -> Self {
        let mut bytes = image[..image.len().min(SIZE)].to_vec();
        bytes.resize(SIZE, 0xff);
        Self { bytes, registers: Registers::default(), changed: false }
    }

    pub fn bytes(&self) -> &[u8] {
        &self.bytes
    }

    /// The contents, to change them from outside.
    pub fn bytes_mut(&mut self) -> &mut [u8] {
        self.changed = true;
        &mut self.bytes
    }

    pub fn changed(&self) -> bool {
        self.changed
    }

    /// The contents were kept.
    pub fn kept(&mut self) {
        self.changed = false;
    }

    pub fn registers(&self) -> Registers {
        self.registers
    }

    pub fn set_registers(&mut self, registers: Registers) {
        self.registers = registers;
    }

    /// Switched on: a command under way is forgotten.
    pub fn power_on(&mut self) {
        self.registers = Registers::default();
    }

    #[inline]
    pub fn read(&self, address: usize) -> u8 {
        if self.registers.named {
            ID[address & 1]
        } else {
            self.bytes[address % SIZE]
        }
    }

    pub fn write(&mut self, address: usize, value: u8) {
        let address = address % SIZE;
        let place = address & 0x7fff;
        self.registers.command = match (self.registers.command, place, value) {
            // (whatever the byte is: &F0 is one as another)
            (Command::Program, ..) => {
                self.bytes[address] &= value;
                self.changed = true;
                Command::None
            }
            (Command::Unlock1, 0x2aaa, 0x55) => Command::Unlock2,
            (Command::Unlock2, 0x5555, 0xa0) => Command::Program,
            (Command::Unlock2, 0x5555, 0x80) => Command::Erase,
            (Command::Unlock2, 0x5555, 0x90) => {
                self.registers.named = true;
                Command::None
            }
            (Command::Erase, 0x5555, 0xaa) => Command::EraseUnlock1,
            (Command::EraseUnlock1, 0x2aaa, 0x55) => Command::EraseUnlock2,
            (Command::EraseUnlock2, _, 0x30) => {
                let sector = address & !(SECTOR - 1);
                self.bytes[sector..sector + SECTOR].fill(0xff);
                self.changed = true;
                Command::None
            }
            (Command::EraseUnlock2, 0x5555, 0x10) => {
                self.bytes.fill(0xff);
                self.changed = true;
                Command::None
            }
            (_, _, 0xf0) => {
                self.registers.named = false;
                Command::None
            }
            (Command::None, 0x5555, 0xaa) => Command::Unlock1,
            _ => Command::None,
        };
    }
}

#[cfg(test)]
mod test {
    use super::*;

    fn unlock(flash: &mut Flash, command: u8) {
        flash.write(0x5555, 0xaa);
        flash.write(0x1_2aaa, 0x55);
        flash.write(0x7_d555, command);
    }

    #[test]
    fn it_programs_a_byte_a_command_and_only_clears_bits() {
        let mut flash = Flash::new(&[]);
        flash.write(3, 0x12);
        assert!(!flash.changed() && flash.read(3) == 0xff, "no command");
        // &F0, the byte that ends the name, is programmed as any
        unlock(&mut flash, 0xa0);
        flash.write(3, 0xf0);
        flash.write(4, 0x00);
        assert_eq!((flash.read(3), flash.read(4)), (0xf0, 0xff));
        unlock(&mut flash, 0xa0);
        flash.write(3, 0x5f);
        assert_eq!(flash.read(3), 0x50);
        assert!(flash.changed());
    }

    #[test]
    fn it_erases_a_sector_or_everything() {
        let mut flash = Flash::new(&[0; SIZE]);
        unlock(&mut flash, 0x80);
        flash.write(0x5555, 0xaa);
        flash.write(0x2aaa, 0x55);
        flash.write(0x7_2abc, 0x30);
        assert!(flash.bytes()[0x7_2000..0x7_3000].iter().all(|&byte| byte == 0xff));
        assert_eq!((flash.read(0x7_1fff), flash.read(0x7_3000)), (0, 0));
        // half a command is none
        unlock(&mut flash, 0x80);
        flash.write(0x5555, 0x10);
        assert_eq!(flash.read(0), 0);
        unlock(&mut flash, 0x80);
        unlock(&mut flash, 0x10);
        assert!(flash.bytes().iter().all(|&byte| byte == 0xff));
    }

    #[test]
    fn it_says_its_name() {
        let mut flash = Flash::new(&[1; SIZE]);
        unlock(&mut flash, 0x90);
        assert_eq!((flash.read(0x4000), flash.read(0x4001)), (0xbf, 0xb7));
        flash.write(0x1234, 0xf0);
        assert_eq!(flash.read(0x4000), 1);
        unlock(&mut flash, 0x90);
        flash.power_on();
        assert_eq!(flash.read(0x4000), 1);
    }
}
