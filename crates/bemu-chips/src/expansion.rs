//! Cards plugged into the CPC's expansion port.
//!
//! On real hardware, the expansion port taps directly into the Z80's bus -
//! address, data, /IORQ, /WR, ... - exactly like any of the motherboard's
//! own chips do. So a plugged-in card is modelled the same way every other
//! chip in this codebase is: a [`Chip`] impl wired into [`Motherboard`]'s
//! pin-sync step, not a special case bolted onto [`Pal`]/[`Memory`].
//!
//! [`Motherboard`] doesn't use `dyn Chip` for these (`Chip::PinType` is an
//! associated type, so `Chip` isn't object-safe, and every other chip on
//! the board is already a concrete field wired at compile time, not a
//! trait object either) - a new expansion is added the same way `pal`/`ppi`/
//! `crtc` are: a new optional concrete field on `Motherboard`, plus one
//! wiring block in `sync_chips_pins()`.
//!
//! What *is* abstracted, so other code doesn't need to know which specific
//! card (if any) is plugged in, comes in two independent pieces:
//!
//! - [`RamBankExpansion`] (this module) is the small, `Chip`-independent
//!   *decode* side of RAM banking specifically - "what extra high bits does
//!   the current RAM-select write carry" - `Motherboard::memory_config()`
//!   uses it to build the address decode.
//! - [`crate::memory::Expansion`] is the *storage/content* side, covering
//!   RAM banks and any other byte-addressable thing a card provides (e.g.
//!   its own upper ROM image) - real expansion cards carry their own chips,
//!   so a card embeds its own [`Page`]s/ROM images and `Memory` only ever
//!   *borrows* them to service one read or write, never owns them (see
//!   that trait's own doc comment, including for what it deliberately
//!   *doesn't* cover - persistent storage, a "hacker menu" second computer
//!   on the bus, etc. - and why).
//!
//! [`Motherboard`]: bemu_core::motherboard::Motherboard
//! [`Pal`]: crate::pal::Pal
//! [`Memory`]: crate::memory::Memory

use bemu_base::chip::*;
use crate::memory::{Expansion as MemoryExpansion, Page};

/// The decode-side interface a RAM-bank-extending expansion card exposes:
/// what its *address* decode currently contributes, independent of how it
/// gets there or of its own storage (see [`crate::memory::Expansion`] for
/// that side).
pub trait RamBankExpansion {
    /// The extra high bits this card currently contributes to the
    /// effective RAM bank number (see [`LargeRamExpansion`] for the
    /// standard >512K protocol these come from). Combined by
    /// `Motherboard::memory_config()` with the gate array/PAL's own D3-D5
    /// bits, which it always computes regardless of whether a card is
    /// plugged in.
    fn ram_bank_high_bits(&self) -> u8;
}

/// An expansion card implementing the standard ">512K" RAM banking
/// protocol used by real Amstrad-compatible expansions (Yarek's CPC4MB,
/// RAM7, and others) - documented at
/// <https://www.cpcwiki.eu/index.php/Standard_Memory_Expansions#Extended_1M-4M_Expansions_.28RAM7.2FYarek-style.29>.
///
/// The CPC6128-style RAM select (port &7Fxx, value `11bbbccc`: `ccc` the
/// configuration, `bbb` the bank in 64K units, max 512K) is extended by
/// giving meaning to address bits the base machine's own decode already
/// ignores (see `Pal::execute_tick`: A15 low and nothing else, so on a stock
/// machine any port below &8000 behaves identically): a card watching
/// A8-A10 can layer 3 more bits of bank selection on top without
/// conflicting with the base machine. The card's own decode is
/// `0xxxxbbbxxxxxxxx` (the CPC4MB's, cpcwiki): A15 low like the PAL, A14 not
/// looked at either (programs are only advised to keep A14-A12 high, away
/// from other hardware). `bbb`
/// (D3-D5) becomes the *low* 3 bits of a 6-bit bank number; the *high* 3
/// bits come from address lines A8-A10, **inverted** (a card responds when
/// its assigned address line is driven low, standard practice for sharing
/// a bus with cards that may not be fitted) - so port &7Fxx (A8-A10 all
/// high) always means high-bits=0, keeping the first 512K numbered exactly
/// as plain dk'tronics hardware would, and successive ports &7Exx, &7Dxx,
/// ... address the next 512K blocks up to 4MB (64 banks) total.
#[derive(serde::Serialize, serde::Deserialize)]
pub struct LargeRamExpansion {
    pins: PinsBuffer,
    /// The card's own RAM chips - real hardware carries these on the card
    /// itself, not inside the CPC (see `crate::memory::Expansion`'s doc
    /// comment), one [`Page`] (64kb) per bank actually fitted. Not in its serde state: the RAM
    /// is kept with the machine's.
    #[serde(skip)]
    banks: Vec<Page>,
    /// Latched high bits (A8-A10, inverted) from the last RAM-select write
    /// this card saw - persists between writes exactly like `Pal`'s own
    /// `MMR` register does.
    high_bits: u8,
}

impl LargeRamExpansion {
    /// Takes the state of `saved` (a snapshot's, a checkpoint's), keeping the RAM (saved by
    /// banks, see [`LargeRamExpansion::ram_banks`]).
    pub fn restore(&mut self, mut saved: LargeRamExpansion) {
        saved.banks = std::mem::take(&mut self.banks);
        *self = saved;
    }

    /// The card's 16K banks, 4 for each of its 64K banks.
    pub fn ram_banks(&self) -> impl Iterator<Item = &[u8; 0x4000]> {
        self.banks.iter().flat_map(|page| page.banks())
    }

    /// The card's 16K banks to write, in the order of [`LargeRamExpansion::ram_banks`].
    pub fn ram_banks_mut(&mut self) -> impl Iterator<Item = &mut [u8; 0x4000]> {
        self.banks.iter_mut().flat_map(|page| page.banks_mut())
    }

    /// `bank_count` 64kb banks actually fitted (1-64: e.g. 8 for a 512K
    /// card, 64 for a full 4MB one).
    pub fn new(bank_count: usize) -> Self {
        assert!(
            (1..=64).contains(&bank_count),
            "a real card has 1 to 64 banks (64kb-4MB), got {bank_count}"
        );
        LargeRamExpansion {
            pins: (0, 0).into(),
            banks: vec![Page::default(); bank_count],
            high_bits: 0,
        }
    }
}

impl RamBankExpansion for LargeRamExpansion {
    fn ram_bank_high_bits(&self) -> u8 {
        self.high_bits
    }
}

impl MemoryExpansion for LargeRamExpansion {
    fn ram_bank_count(&self) -> usize {
        self.banks.len()
    }

    fn ram_page(&self, bank: u8) -> &Page {
        &self.banks[bank as usize]
    }

    fn ram_page_mut(&mut self, bank: u8) -> &mut Page {
        &mut self.banks[bank as usize]
    }
}

#[allow(non_camel_case_types)]
#[derive(Copy, Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
#[repr(u64)]
pub enum LargeRamExpansionPin {
    A8 = 1 << 0,
    A9 = 1 << 1,
    A10 = 1 << 2,
    A14 = 1 << 3,
    A15 = 1 << 4,
    /// Derived, active-high `!(/IORQ | /WR)` - see how `Pal::IOWR` is fed
    /// in `Motherboard::sync_chips_pins`.
    IOWR = 1 << 5,

    D0 = 1 << 8,
    D1 = 1 << 9,
    D2 = 1 << 10,
    D3 = 1 << 11,
    D4 = 1 << 12,
    D5 = 1 << 13,
    D6 = 1 << 14,
    D7 = 1 << 15,
}

impl From<LargeRamExpansionPin> for u64 {
    fn from(val: LargeRamExpansionPin) -> Self {
        val as u64
    }
}

// `Chip::get_value_from_pins` reads this array MSB-first (see `Pal`'s own
// `PAL_PIN_DATA_BUS`, ordered the same way) - getting this backwards
// silently reverses every data byte read, so both directions are covered
// by `execute_tick`'s own tests via a round trip through `set_pin`/`tick`.
const DATA_PINS: [LargeRamExpansionPin; 8] = {
    use LargeRamExpansionPin::*;
    [D7, D6, D5, D4, D3, D2, D1, D0]
};

impl DataChip for LargeRamExpansion {
    fn pins_data() -> &'static [Self::PinType; 8] {
        &DATA_PINS
    }
}

impl ReadDataChip for LargeRamExpansion {}

impl Chip for LargeRamExpansion {
    type PinType = LargeRamExpansionPin;

    #[inline(always)]
    fn pins_buffer_mut(&mut self) -> &mut PinsBuffer {
        &mut self.pins
    }

    #[inline(always)]
    fn pins_buffer(&self) -> &PinsBuffer {
        &self.pins
    }

    /// The same partial decode as the PAL's (`Pal::execute_tick`): an I/O write with A15 low,
    /// whatever A14 is. With another decode than the PAL's, a write through a port such as
    /// &3EC4 would move the PAL's bank bits and leave the card's: the two halves of one bank
    /// number.
    fn must_execute_tick(&self) -> bool {
        use LargeRamExpansionPin::*;
        !self.get_pin(A15) && self.get_pin(IOWR)
    }

    fn execute_tick(&mut self) {
        use LargeRamExpansionPin::*;
        let data = self.get_data_from_pins();
        // Bits 7-6 must be 11 for this to be a RAM-select write at all
        // (matches `Pal::execute_tick`'s own check).
        if data & 0b1100_0000 != 0b1100_0000 {
            return;
        }
        let raw = (self.get_pin(A10) as u8) << 2
            | (self.get_pin(A9) as u8) << 1
            | (self.get_pin(A8) as u8);
        self.high_bits = (!raw) & 0b111;
    }

    fn reset(&mut self) {
        self.high_bits = 0;
    }
}

#[cfg(test)]
mod test {
    use super::*;

    fn select(card: &mut LargeRamExpansion, port: u16, data: u8) {
        use LargeRamExpansionPin::*;
        card.set_pin(A15, (port & (1 << 15)) != 0);
        card.set_pin(A14, (port & (1 << 14)) != 0);
        card.set_pin(A10, (port & (1 << 10)) != 0);
        card.set_pin(A9, (port & (1 << 9)) != 0);
        card.set_pin(A8, (port & (1 << 8)) != 0);
        for (i, pin) in [D0, D1, D2, D3, D4, D5, D6, D7].into_iter().enumerate() {
            card.set_pin(pin, (data & (1 << i)) != 0);
        }
        card.set_pin(IOWR, true);
        card.tick();
        card.set_pin(IOWR, false);
        card.tick();
    }

    /// Port &7Fxx (all of A8-A10 high) must keep behaving exactly like
    /// plain dk'tronics hardware: high bits 0, so the effective bank number
    /// is just `bbb` (D3-D5) unchanged - explicitly required by the spec
    /// ("The first 512K (Port 7Fxxh) are fully compatible with dk'tronics").
    #[test]
    fn port_7f_reproduces_plain_dktronics_numbering() {
        let mut card = LargeRamExpansion::new(64);
        select(&mut card, 0x7fff, 0b1101_1001); // ccc=001, bbb=011
        assert_eq!(card.ram_bank_high_bits(), 0);
    }

    /// A14 is not decoded, by the card as by the PAL: a write to &3Exx counts as one to &7Exx.
    /// A15 high is not a RAM select.
    #[test]
    fn a14_is_not_decoded() {
        let mut card = LargeRamExpansion::new(64);
        select(&mut card, 0x3eff, 0b1100_0100);
        assert_eq!(card.ram_bank_high_bits(), 1);
        select(&mut card, 0xfdff, 0b1100_0100);
        assert_eq!(card.ram_bank_high_bits(), 1, "A15 high: not for the card");
    }

    /// Successive ports 7E, 7D, 7C, ... address the next 512K blocks, per
    /// the spec's own worked example.
    #[test]
    fn successive_ports_address_successive_512k_blocks() {
        let mut card = LargeRamExpansion::new(64);
        for (port, expected_high_bits) in [
            (0x7fff, 0u8),
            (0x7eff, 1),
            (0x7dff, 2),
            (0x7cff, 3),
            (0x7bff, 4),
            (0x7aff, 5),
            (0x79ff, 6),
            (0x78ff, 7),
        ] {
            select(&mut card, port, 0b1100_0000);
            assert_eq!(
                card.ram_bank_high_bits(),
                expected_high_bits,
                "port {port:04x}"
            );
        }
    }

    /// A write whose data bits 7-6 aren't `11` isn't a RAM-select write at
    /// all (same convention `Pal` follows) and must not disturb the latch.
    #[test]
    fn non_ram_select_writes_are_ignored() {
        let mut card = LargeRamExpansion::new(64);
        select(&mut card, 0x7fff, 0b1101_1000); // establishes high_bits=0
        select(&mut card, 0x78ff, 0b0000_0000); // NOT a RAM-select write (bits 7-6 aren't 11)
        assert_eq!(
            card.ram_bank_high_bits(),
            0,
            "a non-RAM-select write must not change the latch"
        );
    }
}
