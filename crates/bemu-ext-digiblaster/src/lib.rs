//! The Digiblaster: an 8-bit DAC on the printer port. D0-D6 and /STROBE (bit 7 of the byte
//! written, inverted by the CPC) make an unsigned sample, so the byte written is a signed one.
//! And the other plain DAC, the [AmDrum](AmDrum), on the expansion port.

mod amdrum;

pub use amdrum::AmDrum;

use std::any::Any;

use bemu_base::chip::Chip;
use bemu_chips::expansion_port::{PrinterDevice, PrinterPin, PrinterPort};

/// The Digiblaster: an 8-bit DAC on the printer port.
#[derive(Clone, Debug, Default, serde::Serialize, serde::Deserialize)]
pub struct Digiblaster {
    /// -1..1.
    sample: f32,
}

impl Digiblaster {
    pub fn sample(&self) -> f32 {
        self.sample
    }
}

bemu_chips::device_state!(Digiblaster, b"DIGI");

impl PrinterDevice for Digiblaster {
    bemu_chips::device_state_hooks!();

    fn update(&mut self, port: &PrinterPort) {
        let unsigned = port.data() | u8::from(port.get_pin(PrinterPin::Neg_STROBE)) << 7;
        self.sample = (f32::from(unsigned) - 128.0) / 128.0;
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
mod test {
    use super::*;

    #[test]
    fn the_digiblaster_takes_the_printer_port() {
        let mut printer = PrinterPort::default();
        printer.plug(Box::new(Digiblaster::default()));
        printer.out(0x40);
        assert_eq!(printer.sound(), [0.25, 0.25]);
        printer.out(0xc0);
        assert_eq!(printer.sound(), [-0.25, -0.25]);
    }
}
