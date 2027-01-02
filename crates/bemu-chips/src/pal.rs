use bemu_base::chip::*;
use bemu_base::shortcut::Shortcuts;
use crate::memory::*;
use delegate::delegate;

/// The real CPC pal does not have access to D3-D5.
/// Extra memory selection is done elsewhere and I while not code the extra logic elswhere. Thus, there are more pins there
#[allow(non_camel_case_types)]
#[derive(Copy, Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
#[repr(u64)]
pub enum PalPin {
    /// Reset at start
    RESET = 1 << 3,
    /// Disable motherboard RAM
    RAMDIS = 1 << 4,

    CAS = 1 << 5,
    A15 = 1 << 6,
    A14 = 1 << 7,

    GND = 1 << 8,
    CPU = 1 << 9,

    /// The bank in the 64K the RAM answers with (the RAM's A15 and A14).
    A15_OUT = 1 << 12,
    /// Low: the extra RAM answers (the page PAGE0-2 give).
    CAS1 = 1 << 13,
    /// Low: the base 64K answers.
    CAS0 = 1 << 14,

    IOWR = 1 << 15,

    A14_OUT = 1 << 16,
    VDD = 1 << 17,

    /// The extra RAM's 64K page (D3-D5 as latched): not on the real PAL, whose extra RAM is a
    /// single page, like D3-D5 (see the enum's doc); a 512K card decodes them itself.
    PAGE0 = 1 << 18,
    PAGE1 = 1 << 19,
    PAGE2 = 1 << 20,

    D0 = 1 << 32,
    D1 = 1 << 33,
    D2 = 1 << 34,
    D3 = 1 << 35,
    D4 = 1 << 36,
    D5 = 1 << 37,
    D6_and_D7 = 1 << 38,
}

impl From<PalPin> for u64 {
    fn from(val: PalPin) -> Self {
        val as u64
    }
}

const PAL_PIN_DATA_BUS: [PalPin; 8] = [
    PalPin::D6_and_D7,
    PalPin::D6_and_D7,
    PalPin::D5,
    PalPin::D4,
    PalPin::D3,
    PalPin::D2,
    PalPin::D1,
    PalPin::D0,
];

/// MMR register that contains the RAM memory configuration
#[derive(Debug, serde::Serialize, serde::Deserialize)]
pub struct MMR(u8);

/// The base 64K, as after a reset.
impl Default for MMR {
    fn default() -> Self {
        Self(0b11000000)
    }
}

impl MMR {
    pub fn set(&mut self, b: u8) {
        assert_eq!(0b11000000 & b, 0b11000000);
        self.0 = b
    }

    pub fn get(&self) -> u8 {
        self.0
    }
}

#[derive(Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub(crate) struct MemoryMapping(u8);
#[derive(Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub(crate) struct PageMapping(u8);

impl From<PageMapping> for PageNumber {
    fn from(val: PageMapping) -> Self {
        val.0.into()
    }
}

impl From<MemoryMapping> for BankNumber {
    fn from(val: MemoryMapping) -> Self {
        val.0.into()
    }
}

impl MMR {
    pub(crate) fn memory_mapping(&self) -> MemoryMapping {
        MemoryMapping(self.0 & 0b11)
    }

    pub(crate) fn use_supplementary_pages(&self) -> bool {
        (self.0 & 1 << 2) != 0
    }

    pub(crate) fn page_mapping(&self) -> PageMapping {
        PageMapping((self.0 & 0b111000) >> 3)
    }

    /// Provides the RAM configuration given the MMR value
    pub fn get_ram_configuration(&self) -> RamConfig {
        if self.use_supplementary_pages() {
            RamConfig([
                BankConfig(PageNumber::Base, BankNumber::Bank0),
                BankConfig(self.page_mapping().into(), self.memory_mapping().into()),
                BankConfig(PageNumber::Base, BankNumber::Bank2),
                BankConfig(PageNumber::Base, BankNumber::Bank3),
            ])
        } else {
            match self.memory_mapping() {
                MemoryMapping(0) => RamConfig([
                    BankConfig(PageNumber::Base, BankNumber::Bank0),
                    BankConfig(PageNumber::Base, BankNumber::Bank1),
                    BankConfig(PageNumber::Base, BankNumber::Bank2),
                    BankConfig(PageNumber::Base, BankNumber::Bank3),
                ]),

                MemoryMapping(1) => RamConfig([
                    BankConfig(PageNumber::Base, BankNumber::Bank0),
                    BankConfig(PageNumber::Base, BankNumber::Bank1),
                    BankConfig(PageNumber::Base, BankNumber::Bank2),
                    BankConfig(self.page_mapping().into(), BankNumber::Bank3),
                ]),

                MemoryMapping(2) => RamConfig([
                    BankConfig(self.page_mapping().into(), BankNumber::Bank0),
                    BankConfig(self.page_mapping().into(), BankNumber::Bank1),
                    BankConfig(self.page_mapping().into(), BankNumber::Bank2),
                    BankConfig(self.page_mapping().into(), BankNumber::Bank3),
                ]),

                MemoryMapping(3) => RamConfig([
                    BankConfig(PageNumber::Base, BankNumber::Bank0),
                    BankConfig(PageNumber::Base, BankNumber::Bank3),
                    BankConfig(PageNumber::Base, BankNumber::Bank2),
                    BankConfig(self.page_mapping().into(), BankNumber::Bank3),
                ]),

                _ => unreachable!(),
            }
        }
    }
}

/// Pal manages the memory selection.
/// On a real CPC it does not have access to bit 3-5 of the data.
/// Here, we take the liberty to do it
#[derive(Debug, serde::Serialize, serde::Deserialize)]
pub struct Pal {
    pins: PinsBuffer,
    mmr: MMR,
    /// The output pins for each quarter A15 and A14 give, worked out of the MMR (a cache: the
    /// MMR they come from in `outputs_of`, 0 for none, an MMR having bits 7-6 set).
    #[serde(skip)]
    outputs: [u64; 4],
    #[serde(skip)]
    outputs_of: u8,
}

/// The PAL's output pins.
const OUTPUT_PINS: u64 = PalPin::A15_OUT as u64
    | PalPin::A14_OUT as u64
    | PalPin::CAS0 as u64
    | PalPin::CAS1 as u64
    | PalPin::PAGE0 as u64
    | PalPin::PAGE1 as u64
    | PalPin::PAGE2 as u64;

/// The inputs the outputs follow at once: the Z80's quarter, and the strobe of a write.
const ADDRESS_AND_STROBE: u64 = PalPin::A15 as u64 | PalPin::A14 as u64 | PalPin::IOWR as u64;
/// The data the latch takes during a write.
const DATA_PINS: u64 = PalPin::D0 as u64
    | PalPin::D1 as u64
    | PalPin::D2 as u64
    | PalPin::D3 as u64
    | PalPin::D4 as u64
    | PalPin::D5 as u64
    | PalPin::D6_and_D7 as u64;

impl DataChip for Pal {
    fn pins_data() -> &'static [Self::PinType; 8] {
        &PAL_PIN_DATA_BUS
    }
}

impl ReadDataChip for Pal {}

impl Default for Pal {
    fn default() -> Self {
        let mut pal = Pal {
            pins: (0, 0).into(),
            mmr: MMR(0xc0),
            outputs: [0; 4],
            outputs_of: 0,
        };
        pal.drive_outputs();
        pal
    }
}

impl Chip for Pal {
    type PinType = PalPin;

    #[inline(always)]
    fn pins_buffer_mut(&mut self) -> &mut PinsBuffer {
        &mut self.pins
    }
    #[inline(always)]
    fn pins_buffer(&self) -> &PinsBuffer {
        &self.pins
    }

    /// The PAL has no clock: it works when an input it depends on moved since it last did (the
    /// Z80's quarter, the write strobe; the data bus during a write). Most ticks none did: the
    /// Z80 keeps its address for a whole cycle, and runs in one quarter for long.
    #[inline(always)]
    fn must_execute_tick(&self) -> bool {
        let moved = self.pins.0 ^ self.pins.1;
        moved & ADDRESS_AND_STROBE != 0
            || (moved & DATA_PINS != 0 && self.pins.1 & PalPin::IOWR as u64 != 0)
    }

    /// Latch the MMR on an OUT to it, then drive the RAM's lines for the Z80's address.
    fn execute_tick(&mut self) {
        // (these inputs are taken, see `must_execute_tick`: the data only during a write, so
        // that what the chip remembers of its pins is what it read of them)
        let inputs = if self.pins.1 & PalPin::IOWR as u64 != 0 {
            ADDRESS_AND_STROBE | DATA_PINS
        } else {
            ADDRESS_AND_STROBE
        };
        self.pins.0 = (self.pins.0 & !inputs) | (self.pins.1 & inputs);
        // The RAM configuration is decoded on A15=0 only (A14 is ignored), so
        // programs may write it through ports such as &01C4.
        if !self.get_pin(PalPin::A15) && self.get_pin(PalPin::IOWR) {
            let a = self.get_data_from_pins();
            if (a & (1 << 7)) != 0 && (a & (1 << 6) != 0) {
                self.mmr.set(a);
            }
        }
        self.drive_outputs();
    }

    fn reset(&mut self) {
        self.mmr = MMR(0xc0);
        self.drive_outputs();
    }
}

/// The output pins selecting `bank`.
fn output_word(BankConfig(page, bank): BankConfig) -> u64 {
    let bank = bank.index();
    let extra = match page {
        PageNumber::Base => None,
        PageNumber::Page(page) | PageNumber::Expansion(page) => Some(page),
    };
    let page = extra.unwrap_or(0);
    let pin = |pin: PalPin, level: bool| if level { pin as u64 } else { 0 };
    pin(PalPin::A15_OUT, bank & 2 != 0)
        | pin(PalPin::A14_OUT, bank & 1 != 0)
        | pin(PalPin::CAS0, extra.is_some())
        | pin(PalPin::CAS1, extra.is_none())
        | pin(PalPin::PAGE0, page & 1 != 0)
        | pin(PalPin::PAGE1, page & 2 != 0)
        | pin(PalPin::PAGE2, page & 4 != 0)
}

impl Pal {
    /// The RAM's lines for the quarter A15 and A14 give: the bank in the 64K, and which RAM
    /// answers. (The real PAL passes the Gate Array's /CAS to /CAS0 or /CAS1; the board reads
    /// the RAM on its own period, so the strobe is left out: CAS0 or CAS1 is low as if /CAS
    /// were.)
    #[inline]
    fn drive_outputs(&mut self) {
        if self.outputs_of != self.mmr.0 {
            self.outputs = self.mmr.get_ram_configuration().0.map(output_word);
            self.outputs_of = self.mmr.0;
        }
        let quarter = usize::from(self.get_pin(PalPin::A15)) << 1 | usize::from(self.get_pin(PalPin::A14));
        let word = &mut self.pins.1;
        *word = (*word & !OUTPUT_PINS) | self.outputs[quarter];
    }

    /// The RAM bank the PAL's output pins select.
    #[inline]
    pub fn selected_bank(&self) -> BankConfig {
        let bank = (usize::from(self.get_pin(PalPin::A15_OUT)) << 1
            | usize::from(self.get_pin(PalPin::A14_OUT))) as u8;
        let page = if self.get_pin(PalPin::CAS1) {
            PageNumber::Base
        } else {
            PageNumber::Page(
                u8::from(self.get_pin(PalPin::PAGE0))
                    | u8::from(self.get_pin(PalPin::PAGE1)) << 1
                    | u8::from(self.get_pin(PalPin::PAGE2)) << 2,
            )
        };
        BankConfig(page, bank.into())
    }

    /// The RAM bank of a `quarter` of the Z80's addresses, from the MMR: what
    /// [`Self::selected_bank`] reads on the output pins once the address is on the chip's.
    ///
    /// SHORTCUT: only at the precision of a NOP, never on the ticks (the register is asked what
    /// the pins would say, and the address is not put on the chip's pins).
    #[inline]
    pub fn shortcut_bank_of_quarter(&self, _permit: Shortcuts, quarter: usize) -> BankConfig {
        self.mmr.get_ram_configuration().0[quarter]
    }

    /// The MMR as last written (`0xC0` | page bits | configuration).
    pub fn mmr(&self) -> u8 {
        self.mmr.0
    }

    /// Set the MMR (a snapshot's): bits 7-6 are forced to 11.
    pub fn force_mmr(&mut self, value: u8) {
        self.mmr.set(0xc0 | value);
        self.drive_outputs();
    }

    delegate! {
        // Delegate all methods EXCEPT video mode as it is bufferized
        to self.mmr {
            pub fn get_ram_configuration(&self) -> RamConfig;
        }
    }
}

#[cfg(test)]
mod test {
    use super::*;
    #[test]
    fn test_activation() {
        let _pal = Pal::default();
    }

    /// The PAL works when an input moved, once: a write latches the MMR as its strobe rises,
    /// or as the data moves under the strobe; the outputs follow the quarter.
    #[test]
    fn the_pal_works_when_an_input_moved() {
        let mut pal = Pal::default();
        assert!(!pal.must_execute_tick(), "nothing moved");
        assert_eq!(pal.selected_bank(), BankConfig(PageNumber::Base, BankNumber::Bank0));
        // OUT &7Fxx, &C2: A15 low, the strobe, the data
        let write = |pal: &mut Pal, data: u8| {
            pal.set_pin(PalPin::D6_and_D7, data & 0xc0 == 0xc0);
            for (bit, pin) in [PalPin::D0, PalPin::D1, PalPin::D2, PalPin::D3, PalPin::D4, PalPin::D5]
                .into_iter()
                .enumerate()
            {
                pal.set_pin(pin, data >> bit & 1 != 0);
            }
        };
        write(&mut pal, 0xc2);
        assert!(!pal.must_execute_tick(), "the data bus alone, no write");
        pal.set_pin(PalPin::IOWR, true);
        assert!(pal.must_execute_tick());
        pal.tick();
        assert_eq!(pal.mmr(), 0xc2);
        assert!(!pal.must_execute_tick(), "taken");
        // (configuration 2: the extra page everywhere)
        assert_eq!(pal.selected_bank(), BankConfig(PageNumber::Page(0), BankNumber::Bank0));
        write(&mut pal, 0xc0);
        assert!(pal.must_execute_tick(), "the data moved under the strobe");
        pal.tick();
        assert_eq!(pal.mmr(), 0xc0);
        pal.set_pin(PalPin::IOWR, false);
        pal.tick();
        // the quarter
        pal.set_pin(PalPin::A15, true);
        assert!(pal.must_execute_tick());
        pal.tick();
        assert_eq!(pal.selected_bank(), BankConfig(PageNumber::Base, BankNumber::Bank2));
        // a MMR forced (a snapshot) and a reset show on the pins without a tick
        pal.force_mmr(0x02);
        assert_eq!(pal.selected_bank(), BankConfig(PageNumber::Page(0), BankNumber::Bank2));
        pal.reset();
        assert_eq!(pal.selected_bank(), BankConfig(PageNumber::Base, BankNumber::Bank2));
    }

    #[test]
    fn test_memory_decoding() {
        let mut pal = Pal::default();

        pal.mmr.set(0xc0);
        assert_eq!(pal.mmr.memory_mapping(), MemoryMapping(0));
        assert!(!pal.mmr.use_supplementary_pages());
        assert_eq!(pal.mmr.page_mapping(), PageMapping(0));
        assert_eq!(
            pal.mmr.get_ram_configuration(),
            RamConfig([
                BankConfig(PageNumber::Base, BankNumber::Bank0),
                BankConfig(PageNumber::Base, BankNumber::Bank1),
                BankConfig(PageNumber::Base, BankNumber::Bank2),
                BankConfig(PageNumber::Base, BankNumber::Bank3),
            ])
        );

        // the pins: the quarter in, the bank out
        pal.force_mmr(0x07 | 2 << 3);
        for (quarter, expected) in [
            (0, BankConfig(PageNumber::Base, BankNumber::Bank0)),
            (1, BankConfig(PageNumber::Page(2), BankNumber::Bank3)),
            (3, BankConfig(PageNumber::Base, BankNumber::Bank3)),
        ] {
            pal.set_pin(PalPin::A15, quarter & 2 != 0);
            pal.set_pin(PalPin::A14, quarter & 1 != 0);
            pal.tick();
            assert_eq!(pal.selected_bank(), expected, "quarter {quarter}");
        }

        pal.mmr.set(0xc7);
        assert_eq!(pal.mmr.memory_mapping(), MemoryMapping(3));
        assert!(pal.mmr.use_supplementary_pages());
        assert_eq!(pal.mmr.page_mapping(), PageMapping(0));
        assert_eq!(
            pal.mmr.get_ram_configuration(),
            RamConfig([
                BankConfig(PageNumber::Base, BankNumber::Bank0),
                BankConfig(0.into(), 3.into()),
                BankConfig(PageNumber::Base, BankNumber::Bank2),
                BankConfig(PageNumber::Base, BankNumber::Bank3),
            ])
        );
    }
}
