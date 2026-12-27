//! The CPC's speech synthesisers, on its expansion port:
//!
//! - Amstrad's [SSA-1](Ssa1): an SP0256-AL2, at &FBEE;
//! - dk'tronics' [speech synthesiser](DkSpeech): the same chip, at &FBFE, clocked by the CPC;
//! - Techni-Musique's (TMPI) [speech synthesiser](TechniMusique): an MEA 8000, at &FBFE and &FBFF.
//!
//! Their programs (|SAY, |SPON...) came on tapes and in ROMs, which bemu does not have: a tape, a disc or a
//! ROM slot brings them.

mod mea8000;
mod sp0256;
mod sp0256_tables;

use std::any::Any;

use bemu_base::shortcut::Shortcuts;
use bemu_chips::expansion_port::{ExpansionDevice, ExpansionPort, Rested};

pub use mea8000::Mea8000;
pub use sp0256::Sp0256;

/// The expansion port's ticks.
const TICKS_PER_SECOND: u32 = 16_000_000;

/// A chip's samples, as the port's ticks go: the sound slides from one to the next.
#[derive(Clone, Debug, Default, serde::Serialize, serde::Deserialize)]
struct Samples {
    /// What went of a sample, in ticks times the chip's clock in units of 10 kHz.
    gone: u32,
    /// The last two.
    from: i16,
    to: i16,
}

/// The allophones peak at a third of what the chip can give, most at a tenth: speech over the AY's music
/// (the cards amplify it: by how much is not known).
const SP0256_LOUDNESS: f32 = 2.0;

/// The clocks here are in units of this, for whole numbers of 32 bits.
const UNIT: u32 = 10_000;

impl Samples {
    /// `ticks` go, for a chip of `clock` Hz that has a sample every `clocks`.
    #[inline]
    fn go(&mut self, ticks: u32, clock: u32, clocks: u32, mut sample: impl FnMut() -> i16) {
        let whole = Self::whole(clocks);
        self.gone += ticks * (clock / UNIT);
        while self.gone >= whole {
            self.gone -= whole;
            self.from = std::mem::replace(&mut self.to, sample());
        }
    }

    const fn whole(clocks: u32) -> u32 {
        TICKS_PER_SECOND / UNIT * clocks
    }

    /// The sound now, both sides, `loudness` that of the chip's loudest sample (a channel of the AY has 1/3).
    fn level(&self, clocks: u32, loudness: f32) -> [f32; 2] {
        let at = self.gone as f32 / Self::whole(clocks) as f32;
        let (from, to) = (f32::from(self.from), f32::from(self.to));
        [(from + (to - from) * at) / 32768.0 * loudness; 2]
    }
}

/// The parts of [`ExpansionDevice`] the three cards share: they only look at the ports, and count the time.
macro_rules! speech_card {
    ($card:ident, $code:expr, $name:literal) => {
        bemu_chips::device_state!($card, $code);

        impl ExpansionDevice for $card {
            bemu_chips::device_state_hooks!();

            fn name(&self) -> &'static str {
                $name
            }

            /// No memory cycle does anything to it, and it pulls no line.
            ///
            /// SHORTCUT: only at the precision of a NOP, never on the ticks.
            fn shortcut_rests(&self, _permit: Shortcuts, _upper_rom: bool) -> bool {
                true
            }

            /// SHORTCUT: only at the precision of a NOP, never on the ticks.
            fn shortcut_rested(&mut self, _permit: Shortcuts, time: Rested) {
                self.go(time.ticks);
            }

            fn tick(&mut self, port: &mut ExpansionPort) {
                if let Some((address, value)) = port.io_write_started() {
                    self.write(address, value);
                }
                if let Some(value) = port.io_read().and_then(|address| self.read(address)) {
                    port.drive_data(value);
                }
                self.go(1);
            }

            fn reset(&mut self) {
                *self = Self::default();
            }

            fn has_sound(&self) -> bool {
                true
            }

            fn sound(&self) -> [f32; 2] {
                self.samples.level(Self::CLOCKS_PER_SAMPLE, Self::LOUDNESS)
            }

            fn as_any(&self) -> &dyn Any {
                self
            }

            fn as_any_mut(&mut self) -> &mut dyn Any {
                self
            }
        }
    };
}

/// Amstrad's SSA-1. It decodes A10, A4 and A0 low (&FBEE, and &FAEE its first programs used): a write is
/// an allophone; a read has the chip's SBY in bit 7, and in bit 6 a 0 when it takes another allophone.
#[derive(Clone, Debug, Default, serde::Serialize, serde::Deserialize)]
pub struct Ssa1 {
    chip: Sp0256,
    samples: Samples,
}

impl Ssa1 {
    /// Its own oscillator.
    const CLOCK: u32 = 3_120_000;
    const CLOCKS_PER_SAMPLE: u32 = sp0256::CLOCKS_PER_SAMPLE;
    const LOUDNESS: f32 = SP0256_LOUDNESS;

    pub fn chip(&self) -> &Sp0256 {
        &self.chip
    }

    fn decodes(address: u16) -> bool {
        address & 0x0411 == 0
    }

    fn write(&mut self, address: u16, value: u8) {
        if Self::decodes(address) {
            self.chip.load(value);
        }
    }

    fn read(&self, address: u16) -> Option<u8> {
        Self::decodes(address)
            .then(|| 0x3f | u8::from(self.chip.standby()) << 7 | u8::from(!self.chip.requests()) << 6)
    }

    fn go(&mut self, ticks: u32) {
        self.samples.go(ticks, Self::CLOCK, Self::CLOCKS_PER_SAMPLE, || self.chip.sample());
    }
}

speech_card!(Ssa1, b"SSA1", "SSA-1");

/// dk'tronics' speech synthesiser, at &FBFE: a write is an allophone (6 bits); bit 7 of a read is 0 when the
/// chip takes another. The CPC's 4 MHz clock the chip: it speaks higher and faster than the SSA-1.
#[derive(Clone, Debug, Default, serde::Serialize, serde::Deserialize)]
pub struct DkSpeech {
    chip: Sp0256,
    samples: Samples,
}

impl DkSpeech {
    const CLOCK: u32 = 4_000_000;
    const CLOCKS_PER_SAMPLE: u32 = sp0256::CLOCKS_PER_SAMPLE;
    const LOUDNESS: f32 = SP0256_LOUDNESS;
    /// (What address lines the card leaves out is not known.)
    const PORT: u16 = 0xfbfe;

    pub fn chip(&self) -> &Sp0256 {
        &self.chip
    }

    fn write(&mut self, address: u16, value: u8) {
        if address == Self::PORT {
            self.chip.load(value & 0x3f);
        }
    }

    fn read(&self, address: u16) -> Option<u8> {
        (address == Self::PORT).then(|| 0x7f | u8::from(!self.chip.requests()) << 7)
    }

    fn go(&mut self, ticks: u32) {
        self.samples.go(ticks, Self::CLOCK, Self::CLOCKS_PER_SAMPLE, || self.chip.sample());
    }
}

speech_card!(DkSpeech, b"DKSP", "DK'Tronics speech");

/// Techni-Musique's speech synthesiser: the MEA 8000's data at &FBFE, its command and its status at &FBFF.
/// The card looks at A7 to A0 only.
#[derive(Clone, Debug, Default, serde::Serialize, serde::Deserialize)]
pub struct TechniMusique {
    chip: Mea8000,
    samples: Samples,
}

impl TechniMusique {
    /// The chip's nominal clock: a version of the card has an oscillator, whose frequency is not known.
    const CLOCK: u32 = 3_840_000;
    const CLOCKS_PER_SAMPLE: u32 = mea8000::CLOCKS_PER_SAMPLE;
    const LOUDNESS: f32 = 0.5;

    pub fn chip(&self) -> &Mea8000 {
        &self.chip
    }

    fn write(&mut self, address: u16, value: u8) {
        match address & 0xff {
            0xfe => self.chip.data(value),
            0xff => self.chip.command(value),
            _ => {}
        }
    }

    fn read(&self, address: u16) -> Option<u8> {
        (address & 0xff == 0xff).then(|| self.chip.status())
    }

    fn go(&mut self, ticks: u32) {
        self.samples.go(ticks, Self::CLOCK, Self::CLOCKS_PER_SAMPLE, || self.chip.sample(Self::CLOCK));
    }
}

speech_card!(TechniMusique, b"TMPI", "Techni-Musique speech");

#[cfg(test)]
mod tests {
    use super::*;

    const MILLISECOND: u32 = TICKS_PER_SECOND / 1000;

    #[test]
    fn the_ssa1_says_when_it_takes_an_allophone() {
        let mut card = Ssa1::default();
        assert_eq!(card.read(0xfbee), Some(0xbf));
        assert_eq!(card.read(0xfaee), Some(0xbf));
        assert_eq!(card.read(0xfbfe), None, "A4");
        assert_eq!(card.read(0xffee), None, "A10");
        // a pause of 200 ms
        card.write(0xfbee, 4);
        assert_eq!(card.read(0xfbee), Some(0x7f), "taken, not begun");
        card.go(MILLISECOND);
        assert_eq!(card.read(0xfbee), Some(0x3f), "said, another can come");
        card.go(150 * MILLISECOND);
        assert_eq!(card.read(0xfbee), Some(0x3f));
        card.go(100 * MILLISECOND);
        assert_eq!(card.read(0xfbee), Some(0xbf));
    }

    /// The same word is said faster by the dk'tronics: 4 MHz, not 3.12.
    #[test]
    fn the_dktronics_goes_with_the_cpcs_clock() {
        let mut card = DkSpeech::default();
        card.write(0xfbfe, 0xc4);
        assert_eq!(card.read(0xfbfe), Some(0xff));
        card.go(MILLISECOND);
        assert_eq!(card.read(0xfbfe), Some(0x7f));
        let mut ms = 1;
        while !card.chip.standby() {
            card.go(MILLISECOND);
            ms += 1;
        }
        let mut other = Ssa1::default();
        other.write(0xfbee, 4);
        let mut slower = 0;
        while !other.chip.standby() {
            other.go(MILLISECOND);
            slower += 1;
        }
        let ratio = slower as f32 / ms as f32;
        assert!((ratio - 4.0 / 3.12).abs() < 0.03, "{slower} ms, {ms} ms");
    }

    #[test]
    fn a_rest_is_as_many_ticks() {
        let mut ticked = Ssa1::default();
        ticked.write(0xfbee, 5);
        let mut rested = ticked.clone();
        for _ in 0..1000 {
            for _ in 0..16 {
                ticked.go(1);
            }
            rested.go(16);
            assert_eq!(ticked.sound(), rested.sound());
        }
    }

    #[test]
    fn the_techni_musique_is_at_its_two_ports() {
        let mut card = TechniMusique::default();
        assert_eq!((card.read(0xfbff), card.read(0xfbfe)), (Some(0x80), None));
        for byte in [60, 0xa9, 0xb0, 0xc6, 0x60] {
            card.write(0xfbfe, byte);
        }
        assert!(card.chip.speaks());
        let mut heard = 0.0f32;
        for _ in 0..50 {
            card.go(MILLISECOND);
            heard = heard.max(card.sound()[0].abs());
        }
        assert!(heard > 0.01, "{heard}");
        card.write(0xfbff, 0x10);
        assert!(!card.chip.speaks());
    }
}
