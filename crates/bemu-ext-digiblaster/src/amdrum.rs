//! Cheetah's AmDrum: a drum kit's 8-bit DAC (a ZN428E) on the expansion port. It is only written to:
//! the board decodes /IORQ, /WR and A8-A15 (&FF00 to &FFFF), and the byte is an unsigned sample, mono.

use std::any::Any;

use bemu_base::shortcut::Shortcuts;
use bemu_chips::expansion_port::{ExpansionDevice, ExpansionPort};

#[derive(Clone, Debug, Default, serde::Serialize, serde::Deserialize)]
pub struct AmDrum {
    /// -1..1; 0, the middle, until a first sample.
    sample: f32,
}

impl AmDrum {
    pub fn sample(&self) -> f32 {
        self.sample
    }

    /// A byte written to `address`.
    fn write(&mut self, address: u16, byte: u8) {
        if address >= 0xff00 {
            self.sample = (f32::from(byte) - 128.0) / 128.0;
        }
    }
}

bemu_chips::device_state!(AmDrum, b"AMDR");

impl ExpansionDevice for AmDrum {
    fn name(&self) -> &'static str {
        "AmDrum"
    }

    bemu_chips::device_state_hooks!();

    /// It only takes what is written to its port.
    ///
    /// SHORTCUT: only at the precision of a NOP, never on the ticks.
    fn shortcut_rests(&self, _permit: Shortcuts, _upper_rom: bool) -> bool {
        true
    }

    /// SHORTCUT: only at the precision of a NOP, never on the ticks.
    fn shortcut_only_takes_outputs(&self, _permit: Shortcuts) -> bool {
        true
    }

    /// SHORTCUT: only at the precision of a NOP, never on the ticks.
    fn shortcut_output(&mut self, _permit: Shortcuts, address: u16, byte: u8) {
        self.write(address, byte);
    }

    fn tick(&mut self, port: &mut ExpansionPort) {
        if let Some((address, byte)) = port.io_write_started() {
            self.write(address, byte);
        }
    }

    fn has_sound(&self) -> bool {
        true
    }

    fn sound(&self) -> [f32; 2] {
        [self.sample * 0.5; 2]
    }

    fn as_any(&self) -> &dyn Any {
        self
    }

    fn as_any_mut(&mut self) -> &mut dyn Any {
        self
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn it_takes_any_port_of_its_page() {
        let mut card = AmDrum::default();
        assert_eq!(card.sound(), [0.0; 2]);
        card.write(0xff00, 0xc0);
        assert_eq!(card.sound(), [0.25; 2]);
        card.write(0xfeff, 0);
        assert_eq!(card.sound(), [0.25; 2], "not its page");
        card.write(0xffff, 0x40);
        assert_eq!(card.sound(), [-0.25; 2]);
    }
}
