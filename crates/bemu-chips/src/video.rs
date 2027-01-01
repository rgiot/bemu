//! The video part of a board: the CRTC and the Gate Array, as the board sees them through their
//! pins. The parts are:
//!
//! - [`Discrete`]: a CPC's CRTC (types 0, 1 and 2) and its Gate Array (40007, 40008 or 40010),
//!   two chips with wires between them on the board;
//! - [`CostDownAsic`]: the ASIC of the cost-down CPC, the CRTC called 4 and its Gate Array in
//!   one chip;
//! - [`PlusAsic`]: the ASIC of the CPC+, the CRTC called 3 and its Gate Array in one chip, with
//!   the CPC+'s own video.
//!
//! Each holds its chips by value, of types known when the board is built: `Discrete<Ga40010,
//! Crtc0>` is compiled for that pair, with the kind's constants (see [`GaKind`]) and the CRTC's
//! calls inlined, and nothing left to choose on a tick.
//!
//! A part is a Gate Array ([`GaLike`]) and a CRTC ([`CrtcLike`]): it forwards each call to the
//! chip that answers it, and the board forwards its own `ga_*` and `crtc_*` calls to the part.
//!
//! Inside an ASIC the CRTC and the Gate Array may share what two chips cannot (the pins-only
//! rule holds between chips, not inside one): those wires are drawn here, in
//! [`VideoChips::sync`], and nowhere on the board.
//!
//! The CPC+'s video (its palette, sprites and soft scroll) is in the Gate Array of
//! [`PlusAsic`]; its registers, DMA and split are the board's `asic` (`asic::Asic`), which the
//! CPU maps in its memory.
//!
//! CRTC and Gate Array emulation based on the specifications of the Amstrad CPC CRTC Compendium,
//! by Longshot (CC BY-NC-ND 4.0).

use crate::asic::AsicVideo;
use crate::crtc::{
    Asic, Crtc, Crtc0, Crtc1, Crtc2, CrtcChip, CrtcCounters, CrtcPin, CrtcType,
};
use crate::ga::{GateArrayType, Ink, RgbLevels, Sync, RESET_CLOCK, SCHEMATIC_PERIOD_AHEAD};
use bemu_base::chip::Chip;
use bemu_base::shortcut::{Shortcuts, Stepping};
use crate::ga40010::{CostDownAsicGa, Ga, Ga40007_8, Ga40010, GaKind, GaPin, PlusAsicGa};
use delegate::delegate;

/// What the board and its host ask of a CRTC, whatever its type.
pub trait CrtcLike {
    fn crtc_type(&self) -> CrtcType;
    fn crtc_chip_name(&self) -> &'static str;
    /// R0 to R17 as written.
    fn crtc_registers(&self) -> [u8; 18];
    fn crtc_selected_register(&self) -> u8;
    fn crtc_counters(&self) -> CrtcCounters;
    /// The video memory address (MA) it counts.
    fn crtc_vma(&self) -> u16;
    /// Register `r` as written.
    fn crtc_regs_r(&self, r: usize) -> u8;
    /// Register `r` as the chip keeps it (its unused bits masked).
    fn crtc_register_value(&self, r: u8) -> u8;
    /// What a read of register `r` returns.
    fn crtc_do_read_register(&self, r: u8) -> u8;
    fn crtc_vsync(&self) -> bool;
    fn crtc_hsync(&self) -> bool;
    fn crtc_pin(&self, pin: CrtcPin) -> bool;
    /// The registers, the selected one and the counters as a snapshot holds them.
    fn crtc_restore(&mut self, regs: &[u8; 18], selected: u8, counters: Option<CrtcCounters>);
    /// Register `r` written with `v` by no pin (a test, a debugger).
    fn crtc_write_register(&mut self, r: u8, v: u8);
    /// Log the register writes from now (see `Crtc::start_write_log`).
    fn crtc_start_write_log(&mut self);
    /// The writes logged since (see `Crtc::take_write_log`).
    fn crtc_take_write_log(&mut self) -> Vec<(u8, u8, u8, u8, u8)>;
}

impl<C: CrtcChip> CrtcLike for Crtc<C> {
    #[inline]
    fn crtc_type(&self) -> CrtcType {
        self.crtc_type()
    }
    #[inline]
    fn crtc_chip_name(&self) -> &'static str {
        self.chip_name()
    }
    #[inline]
    fn crtc_registers(&self) -> [u8; 18] {
        self.registers()
    }
    #[inline]
    fn crtc_selected_register(&self) -> u8 {
        self.selected_register()
    }
    #[inline]
    fn crtc_counters(&self) -> CrtcCounters {
        self.counters()
    }
    #[inline]
    fn crtc_vma(&self) -> u16 {
        self.vma()
    }
    #[inline]
    fn crtc_regs_r(&self, r: usize) -> u8 {
        self.regs_r(r)
    }
    #[inline]
    fn crtc_register_value(&self, r: u8) -> u8 {
        self.register_value(r)
    }
    #[inline]
    fn crtc_do_read_register(&self, r: u8) -> u8 {
        self.do_read_register(r)
    }
    #[inline]
    fn crtc_vsync(&self) -> bool {
        self.vsync()
    }
    #[inline]
    fn crtc_hsync(&self) -> bool {
        self.hsync()
    }
    #[inline]
    fn crtc_pin(&self, pin: CrtcPin) -> bool {
        self.get_pin(pin)
    }
    #[inline]
    fn crtc_restore(&mut self, regs: &[u8; 18], selected: u8, counters: Option<CrtcCounters>) {
        self.restore(regs, selected, counters)
    }
    #[inline]
    fn crtc_write_register(&mut self, r: u8, v: u8) {
        self.do_write_register(r, v)
    }
    #[inline]
    fn crtc_start_write_log(&mut self) {
        self.start_write_log()
    }
    #[inline]
    fn crtc_take_write_log(&mut self) -> Vec<(u8, u8, u8, u8, u8)> {
        self.take_write_log()
    }
}

/// What the board and its host ask of a Gate Array, whatever its kind: its output pins (each
/// getter a read of the pin, for the board's readability), its registers, and its clock when
/// nothing else moves.
pub trait GaLike {
    /// Where the sequencer stands at the start of a board tick: the board times its answers
    /// to the Z80's bus cycles by it.
    fn ga_period(&self) -> u8;
    // (The output pins below: read on the pins when `stepping` is the ticks', worked out of the
    // chip's state with the short cuts of the precision of a NOP, which does not write the
    // pins on every period.)
    /// The CCLK pin: the CRTC's clock.
    fn ga_cclk<S: Stepping>(&self, stepping: S) -> bool;
    /// The PHI pin: the Z80's clock.
    fn ga_phi<S: Stepping>(&self, stepping: S) -> bool;
    /// The READY pin: the Z80's /WAIT.
    fn ga_ready<S: Stepping>(&self, stepping: S) -> bool;
    /// The /INT pin.
    fn ga_int_n<S: Stepping>(&self, stepping: S) -> bool;
    /// The /MWE pin, which strobes a Z80 write in the RAM.
    fn ga_mwe_n<S: Stepping>(&self, stepping: S) -> bool;
    /// The /244E pin: low while the 74LS244 puts the Z80's byte on the RAM's side of the bus.
    fn ga_e244_n<S: Stepping>(&self, stepping: S) -> bool;
    /// The /ROMEN and /RAMRD pins.
    fn ga_memory_pins<S: Stepping>(&self, stepping: S) -> (bool, bool);
    /// Whether the lower and the upper ROMs are paged in.
    fn ga_roms_paged(&self) -> (bool, bool);
    /// Pages the ROMs in or out with no write of the Z80 (a reset, a snapshot).
    fn ga_load_roms_paged(&mut self, lower: Option<bool>, upper: Option<bool>);
    /// What the monitor shows of the RGB pins.
    fn ga_rgb_levels(&self) -> RgbLevels;
    /// The monitor's HSYNC and VSYNC, as the chip makes them.
    fn ga_monitor_sync(&self) -> (bool, bool);
    /// The pens' and the border's colours, as hardware colour numbers.
    fn ga_palette(&self) -> [u8; 17];
    /// The same, as inks.
    #[inline]
    fn ga_inks(&self) -> [Ink; 17] {
        self.ga_palette().map(Ink::of_hardware)
    }
    /// The pen the next ink write sets: 0-15, or 16 for the border.
    fn ga_selected_pen(&self) -> u8;
    /// The RMR (`0x80` | interrupt reset | ROM disables | mode).
    fn ga_rmr(&self) -> u8;
    /// The count of HSYNCs since the last interrupt (R52).
    fn ga_r52(&self) -> u8;
    /// The mode the pixels are decoded in.
    fn ga_mode(&self) -> u8;
    /// The mode written, which the next line takes.
    fn ga_next_mode(&self) -> u8;
    /// A register write by no pin (a snapshot, a debugger): the byte an `OUT` would write.
    fn ga_load_register(&mut self, d: u8);
    /// The interrupt counter as a snapshot holds it.
    fn ga_load_r52(&mut self, count: u8);
    /// The family the chip is of.
    fn ga_type(&self) -> GateArrayType;
    /// The CPC+'s video, in its ASIC.
    #[inline]
    fn ga_plus(&self) -> Option<&AsicVideo> {
        None
    }
    #[inline]
    fn ga_plus_mut(&mut self) -> Option<&mut AsicVideo> {
        None
    }
    /// The RESET line.
    fn ga_reset(&mut self);
    /// One period with nothing else moving on the board (it waits for the Z80's clock after a
    /// reset).
    fn ga_clock_alone(&mut self);
    /// Moves the sequencer to stand on `period` at the start of the next tick.
    fn ga_align(&mut self, period: u8);
    /// Whether the picture is made (the chip always makes it).
    fn ga_video(&self) -> bool;
    fn ga_set_video(&mut self, on: bool);
}

/// The period the sequencer stands on when the Z80 leaves its reset (see `ga::RESET_CLOCK`).
pub const RESET_PERIOD: u8 = (RESET_CLOCK + SCHEMATIC_PERIOD_AHEAD + 1) % 16;

impl<K: GaKind> GaLike for Ga<K> {
    #[inline]
    fn ga_period(&self) -> u8 {
        self.period()
    }
    // The outputs. On the ticks they are read on the chip's pins. With the short cuts
    // (SHORTCUT: only at the precision of a NOP) they are worked out of the chip's state, which
    // is what its pins are driven from once it was clocked (`Ga::drive_outputs` checks it):
    // that board does not have the pins written on every period.
    #[inline]
    fn ga_cclk<S: Stepping>(&self, stepping: S) -> bool {
        match stepping.shortcuts() {
            None => self.get_pin(GaPin::CCLK),
            Some(permit) => self.shortcut_cclk(permit),
        }
    }
    #[inline]
    fn ga_phi<S: Stepping>(&self, stepping: S) -> bool {
        match stepping.shortcuts() {
            None => self.get_pin(GaPin::PHI),
            Some(permit) => self.shortcut_phi(permit),
        }
    }
    #[inline]
    fn ga_ready<S: Stepping>(&self, stepping: S) -> bool {
        match stepping.shortcuts() {
            None => self.get_pin(GaPin::READY),
            Some(permit) => self.shortcut_ready(permit),
        }
    }
    #[inline]
    fn ga_int_n<S: Stepping>(&self, stepping: S) -> bool {
        match stepping.shortcuts() {
            None => self.get_pin(GaPin::Neg_INT),
            Some(permit) => self.shortcut_int_pin_n(permit),
        }
    }
    #[inline]
    fn ga_mwe_n<S: Stepping>(&self, stepping: S) -> bool {
        match stepping.shortcuts() {
            None => self.get_pin(GaPin::Neg_MWE),
            Some(permit) => self.shortcut_mwe_n(permit),
        }
    }
    #[inline]
    fn ga_e244_n<S: Stepping>(&self, stepping: S) -> bool {
        match stepping.shortcuts() {
            None => self.get_pin(GaPin::Neg_244E),
            Some(permit) => self.shortcut_e244_n(permit),
        }
    }
    #[inline]
    fn ga_memory_pins<S: Stepping>(&self, stepping: S) -> (bool, bool) {
        match stepping.shortcuts() {
            None => (self.get_pin(GaPin::Neg_ROMEN), self.get_pin(GaPin::Neg_RAMRD)),
            Some(permit) => self.shortcut_memory_pins(permit),
        }
    }
    #[inline]
    fn ga_roms_paged(&self) -> (bool, bool) {
        self.roms_paged()
    }
    #[inline]
    fn ga_load_roms_paged(&mut self, lower: Option<bool>, upper: Option<bool>) {
        self.load_roms_paged(lower, upper)
    }
    #[inline]
    fn ga_rgb_levels(&self) -> RgbLevels {
        self.rgb_levels()
    }
    #[inline]
    fn ga_monitor_sync(&self) -> (bool, bool) {
        self.monitor_sync()
    }
    #[inline]
    fn ga_palette(&self) -> [u8; 17] {
        self.palette()
    }
    #[inline]
    fn ga_selected_pen(&self) -> u8 {
        self.selected_pen()
    }
    #[inline]
    fn ga_rmr(&self) -> u8 {
        self.rmr()
    }
    #[inline]
    fn ga_r52(&self) -> u8 {
        self.interrupt_count()
    }
    #[inline]
    fn ga_mode(&self) -> u8 {
        self.shown_mode()
    }
    #[inline]
    fn ga_next_mode(&self) -> u8 {
        self.mode()
    }
    #[inline]
    fn ga_load_register(&mut self, d: u8) {
        self.load_register(d)
    }
    #[inline]
    fn ga_load_r52(&mut self, count: u8) {
        self.load_interrupt_count(count)
    }
    #[inline]
    fn ga_type(&self) -> GateArrayType {
        K::TYPE
    }
    #[inline]
    fn ga_plus(&self) -> Option<&AsicVideo> {
        self.plus().map(|plus| &plus.video)
    }
    #[inline]
    fn ga_plus_mut(&mut self) -> Option<&mut AsicVideo> {
        self.plus_mut().map(|plus| &mut plus.video)
    }
    #[inline]
    fn ga_reset(&mut self) {
        Chip::reset(self);
        if let Some(plus) = self.plus_mut() {
            plus.video.reset();
        }
    }
    #[inline]
    fn ga_clock_alone(&mut self) {
        self.clock_alone();
    }
    #[inline]
    fn ga_align(&mut self, period: u8) {
        self.align(period);
    }
    /// (the chip always makes its pixels)
    #[inline]
    fn ga_video(&self) -> bool {
        true
    }
    #[inline]
    fn ga_set_video(&mut self, _on: bool) {}
}

/// A video part forwards the CRTC's calls to its `crtc` and the Gate Array's to its `ga`.
macro_rules! forward_to_chips {
    ($part:ty $(, $param:ident: $bound:path)*) => {
        impl<$($param: $bound),*> CrtcLike for $part {
            delegate! {
                to self.crtc {
                    fn crtc_type(&self) -> CrtcType;
                    fn crtc_chip_name(&self) -> &'static str;
                    fn crtc_registers(&self) -> [u8; 18];
                    fn crtc_selected_register(&self) -> u8;
                    fn crtc_counters(&self) -> CrtcCounters;
                    fn crtc_vma(&self) -> u16;
                    fn crtc_regs_r(&self, r: usize) -> u8;
                    fn crtc_register_value(&self, r: u8) -> u8;
                    fn crtc_do_read_register(&self, r: u8) -> u8;
                    fn crtc_vsync(&self) -> bool;
                    fn crtc_hsync(&self) -> bool;
                    fn crtc_pin(&self, pin: CrtcPin) -> bool;
                    fn crtc_restore(&mut self, regs: &[u8; 18], selected: u8, counters: Option<CrtcCounters>);
                    fn crtc_write_register(&mut self, r: u8, v: u8);
                    fn crtc_start_write_log(&mut self);
                    fn crtc_take_write_log(&mut self) -> Vec<(u8, u8, u8, u8, u8)>;
                }
            }
        }

        impl<$($param: $bound),*> GaLike for $part {
            delegate! {
                #[inline]
                to self.ga {
                    fn ga_period(&self) -> u8;
                    fn ga_cclk<S: Stepping>(&self, stepping: S) -> bool;
                    fn ga_phi<S: Stepping>(&self, stepping: S) -> bool;
                    fn ga_ready<S: Stepping>(&self, stepping: S) -> bool;
                    fn ga_int_n<S: Stepping>(&self, stepping: S) -> bool;
                    fn ga_mwe_n<S: Stepping>(&self, stepping: S) -> bool;
                    fn ga_e244_n<S: Stepping>(&self, stepping: S) -> bool;
                    fn ga_memory_pins<S: Stepping>(&self, stepping: S) -> (bool, bool);
                    fn ga_roms_paged(&self) -> (bool, bool);
                    fn ga_load_roms_paged(&mut self, lower: Option<bool>, upper: Option<bool>);
                    fn ga_rgb_levels(&self) -> RgbLevels;
                    fn ga_monitor_sync(&self) -> (bool, bool);
                    fn ga_palette(&self) -> [u8; 17];
                    fn ga_inks(&self) -> [Ink; 17];
                    fn ga_selected_pen(&self) -> u8;
                    fn ga_rmr(&self) -> u8;
                    fn ga_r52(&self) -> u8;
                    fn ga_mode(&self) -> u8;
                    fn ga_next_mode(&self) -> u8;
                    fn ga_load_register(&mut self, d: u8);
                    fn ga_load_r52(&mut self, count: u8);
                    fn ga_type(&self) -> GateArrayType;
                    fn ga_plus(&self) -> Option<&AsicVideo>;
                    fn ga_plus_mut(&mut self) -> Option<&mut AsicVideo>;
                    fn ga_reset(&mut self);
                    fn ga_clock_alone(&mut self);
                    fn ga_align(&mut self, period: u8);
                    fn ga_video(&self) -> bool;
                    fn ga_set_video(&mut self, on: bool);
                }
            }
        }
    };
}

/// A video part of a board (see the module).
pub trait VideoChips:
    GaLike
    + CrtcLike
    + Default
    + std::fmt::Debug
    + serde::Serialize
    + serde::de::DeserializeOwned
    + 'static
{
    /// The Gate Array: the board drives it and reads it through its pins.
    type Ga: GaLike + Chip<PinType = GaPin>;
    /// The CRTC's chip.
    type Crtc: CrtcChip;
    /// The board's PPI: an 8255, or the clone inside the CPC+'s ASIC.
    type PpiKind: crate::ppi::PpiKind;
    /// The CRTC and the Gate Array are one chip (CRTC 3 and 4).
    const IS_ASIC: bool;
    /// The CPC+'s ASIC.
    const IS_PLUS: bool = false;

    /// The rest of the CPC+'s ASIC (its DMA, its register page, what it does on the Z80's
    /// bus): `None` on the other boards, where it compiles to nothing.
    #[inline]
    fn plus_asic(&self) -> Option<&crate::asic::Asic> {
        None
    }
    /// The cartridge page on the CPC+ ASIC's `AsicPin::CART_A14`-`CART_A18`, for the ROM the
    /// Z80 addresses (0 on the other CPCs, which have no cartridge).
    #[inline]
    fn cartridge_page(&self) -> u8 {
        self.plus_asic().map_or(0, |asic| asic.cartridge_page())
    }
    /// See [`Self::plus_asic`].
    #[inline]
    fn plus_asic_mut(&mut self) -> Option<&mut crate::asic::Asic> {
        None
    }
    /// The ASIC with the video it holds in its Gate Array (see [`Self::plus_asic`]).
    #[inline]
    fn plus_parts(&self) -> Option<(&crate::asic::Asic, &AsicVideo)> {
        None
    }
    /// See [`Self::plus_parts`].
    #[inline]
    fn plus_parts_mut(&mut self) -> Option<(&mut crate::asic::Asic, &mut AsicVideo)> {
        None
    }
    /// The ASIC with the CRTC it holds (see [`Self::plus_asic`]).
    #[inline]
    fn plus_asic_and_crtc(&mut self) -> Option<(&mut crate::asic::Asic, &Crtc<Self::Crtc>)> {
        None
    }

    fn ga(&self) -> &Self::Ga;
    fn ga_mut(&mut self) -> &mut Self::Ga;
    fn crtc(&self) -> &Crtc<Self::Crtc>;
    fn crtc_mut(&mut self) -> &mut Crtc<Self::Crtc>;

    /// The part with a CRTC of this type (the ASICs have theirs).
    fn for_crtc(crtc_type: CrtcType) -> Self;

    /// The video RAM's strobe on the last tick: `Some` when /CAS fell for a video byte, with
    /// the bit 0 of the byte's address (CCLK).
    fn video_fetch(&self) -> Option<bool>;

    /// One period of the Gate Array, the board having set its pins on the Z80's side and the
    /// bus (its CRTC pins are wired here, to the CRTC's).
    fn clock_ga(&mut self);

    /// [`Self::clock_ga`] for a picture made a character at a time (see
    /// `ga40010::Ga::shortcut_tick_without_pixels`).
    /// `drive`: the Gate Array's output pins are written (the last period of an instruction).
    ///
    /// SHORTCUT: only at the precision of a NOP, never on the ticks.
    #[inline]
    fn shortcut_clock_ga_without_pixels(&mut self, _permit: Shortcuts, drive: bool) {
        let _ = drive;
        self.clock_ga();
    }

    /// Whether a tick that is not the CRTC's character clock moves no pin between the two
    /// chips: the CRTC has no sync on its way to its pins (see `Crtc::shortcut_is_quiet`), and
    /// the Gate Array has its HSYNC and its VSYNC on its own already.
    ///
    /// SHORTCUT: only at the precision of a NOP, never on the ticks.
    #[inline]
    fn shortcut_chips_are_quiet(&self, _permit: Shortcuts) -> bool {
        false
    }

    /// What [`Self::shortcut_chips_are_quiet`] says of the CRTC's outputs, whatever the Z80
    /// does to its registers.
    ///
    /// SHORTCUT: only at the precision of a NOP, never on the ticks.
    #[inline]
    fn shortcut_syncs_are_quiet(&self, _permit: Shortcuts) -> bool {
        false
    }

    /// Two periods of the Gate Array while [`Self::shortcut_chips_are_quiet`], the board
    /// having put the Z80's pins on it (see `ga40010::Ga::shortcut_half`): what the monitor
    /// gets before each, and the chip's /INT between the two.
    ///
    /// SHORTCUT: only at the precision of a NOP, never on the ticks.
    #[inline]
    fn shortcut_ga_half(&mut self, _permit: Shortcuts, _first: bool,
        _character: Option<(Option<u8>, Option<u8>)>,
    ) -> ([(RgbLevels, Sync); 2], bool) {
        unreachable!("no board without characters is quiet")
    }

    /// Two periods of a steady Gate Array (see `Ga::shortcut_steady_half`).
    ///
    /// SHORTCUT: only at the precision of a NOP, never on the ticks.
    #[inline]
    fn shortcut_ga_steady_half(&mut self, _permit: Shortcuts, _first: bool, _coasts: bool) {
        unreachable!("no board without characters is quiet")
    }

    /// Whether a steady Gate Array that takes the byte `d` in a register stays steady (see
    /// `Ga::shortcut_takes_quietly`).
    ///
    /// SHORTCUT: only at the precision of a NOP, never on the ticks.
    #[inline]
    fn shortcut_ga_takes_quietly(&self, _permit: Shortcuts, _d: u8) -> bool {
        unreachable!("no board without characters is quiet")
    }

    /// The byte `d` taken by a steady Gate Array (see `Ga::shortcut_takes`).
    ///
    /// SHORTCUT: only at the precision of a NOP, never on the ticks.
    #[inline]
    fn shortcut_ga_takes(&mut self, _permit: Shortcuts, _d: u8) {
        unreachable!("no board without characters is quiet")
    }

    /// The four periods of `quarters` quarters of a steady Gate Array (see
    /// `Ga::shortcut_steady_quarters`).
    ///
    /// SHORTCUT: only at the precision of a NOP, never on the ticks.
    #[inline]
    fn shortcut_ga_steady_quarters(&mut self, _permit: Shortcuts, _quarters: u16) {
        unreachable!("no board without characters is quiet")
    }

    /// The Gate Array's READY pin on a period of its own (see `Ga::shortcut_ready_at`).
    ///
    /// SHORTCUT: only at the precision of a NOP, never on the ticks.
    #[inline]
    fn shortcut_ga_ready_at(&self, _permit: Shortcuts, _period: u8) -> bool {
        unreachable!("no board without characters is quiet")
    }

    /// Whether a read of the memory at `address` reaches a ROM (see `Ga::shortcut_rom_at`).
    ///
    /// SHORTCUT: only at the precision of a NOP, never on the ticks.
    #[inline]
    fn shortcut_ga_rom_at(&self, _permit: Shortcuts, _address: u16) -> bool {
        unreachable!("no board without characters is quiet")
    }

    /// Whether the Gate Array is steady (see `Ga::shortcut_is_steady`).
    ///
    /// SHORTCUT: only at the precision of a NOP, never on the ticks.
    #[inline]
    fn shortcut_ga_is_steady(&self, _permit: Shortcuts) -> bool {
        false
    }

    /// Whether the Gate Array can be taken for a steady one through the quarter to come (see
    /// `Ga::shortcut_coasts`).
    ///
    /// SHORTCUT: only at the precision of a NOP, never on the ticks.
    #[inline]
    fn shortcut_ga_coasts(&self, _permit: Shortcuts) -> bool {
        false
    }

    /// What the Gate Array shows on `periods` ticks in a row, whether it is one thing through
    /// them (only `row[0]` is written then), and the syncs it sends (see `Ga::shortcut_row`).
    ///
    /// SHORTCUT: only at the precision of a NOP, never on the ticks.
    #[inline]
    fn shortcut_ga_row(
        &mut self,
        _permit: Shortcuts,
        _periods: usize,
        _row: &mut [RgbLevels; 16],
    ) -> (bool, Sync) {
        unreachable!("no board without characters is quiet")
    }

    /// The Z80's pins are on the Gate Array's (see `Ga::shortcut_inputs_settled`).
    ///
    /// SHORTCUT: only at the precision of a NOP, never on the ticks.
    #[inline]
    fn shortcut_ga_inputs_settled(&mut self, _permit: Shortcuts) {
        unreachable!("no board without characters is quiet")
    }

    /// The Z80's clock and READY as the Gate Array had them a period ago (see
    /// `ga40010::Ga::shortcut_clocks_a_period_ago`).
    ///
    /// SHORTCUT: only at the precision of a NOP, never on the ticks.
    #[inline]
    fn shortcut_ga_clocks_a_period_ago(&self, _permit: Shortcuts) -> (bool, bool) {
        unreachable!("no board without characters is quiet")
    }

    /// The Gate Array's pins as [`Self::shortcut_clock_ga_without_pixels`] leaves them, after
    /// periods of [`Self::shortcut_ga_half`].
    ///
    /// SHORTCUT: only at the precision of a NOP, never on the ticks.
    #[inline]
    fn shortcut_ga_drive(&mut self, _permit: Shortcuts) {}

    /// The character the CRTC addresses now, for that picture: its two bytes (`None`: the
    /// border). See `ga40010::Ga::shortcut_character`.
    ///
    /// SHORTCUT: only at the precision of a NOP, never on the ticks.
    #[inline]
    fn shortcut_ga_character(&mut self, _permit: Shortcuts, _bytes: (Option<u8>, Option<u8>)) {}

    /// Whether pixels under the border may be shown (the soft scroll of an ASIC), so that
    /// [`Self::shortcut_ga_under_border`] is to be told of them.
    ///
    /// SHORTCUT: only at the precision of a NOP, never on the ticks.
    #[inline(always)]
    fn shortcut_shows_under_border(&self, _permit: Shortcuts) -> bool {
        false
    }

    /// The two bytes under the character given last, all of it border (see
    /// `ga40010::Ga::shortcut_under_border`).
    ///
    /// SHORTCUT: only at the precision of a NOP, never on the ticks.
    fn shortcut_ga_under_border(&mut self, _permit: Shortcuts, _bytes: (u8, u8)) {}

    /// The halves of that character whose DISPEN moved before the Gate Array took their byte,
    /// given again. See `ga40010::Ga::shortcut_bytes_again`.
    ///
    /// SHORTCUT: only at the precision of a NOP, never on the ticks.
    #[inline]
    fn shortcut_ga_bytes_again(
        &mut self,
        _permit: Shortcuts,
        _bytes: (Option<u8>, Option<u8>),
        _halves: (bool, bool),
    ) {
    }

    /// Whether the VSYNC the monitor gets is the Gate Array's gated by the CRTC's, a wire
    /// inside the chip (the ASICs, see `asic_sync`): it then moves with the CRTC's character,
    /// before any clock of the Gate Array.
    const VSYNC_GATED_BY_CRTC: bool = false;

    /// See `ga40010::Ga::keep_detail`.
    #[inline]
    fn keep_picture_detail(&mut self, _detail: bool) {}

    /// The Gate Array was clocked with its pixels until now: see
    /// `ga40010::Ga::shortcut_take_over`.
    ///
    /// SHORTCUT: only at the precision of a NOP, never on the ticks.
    #[inline]
    fn shortcut_ga_takes_over(
        &mut self,
        _permit: Shortcuts,
        _last: Option<(Option<u8>, Option<u8>)>,
        _until_given: usize,
    ) {
    }

    /// Whether the rest of the CPC+'s ASIC leaves a quarter of a microsecond to the short cuts
    /// (see `asic::Asic::shortcut_is_idle`). The other boards have no such thing.
    ///
    /// SHORTCUT: only at the precision of a NOP, never on the ticks.
    #[inline(always)]
    fn shortcut_asic_is_idle(&self, _permit: Shortcuts) -> bool {
        true
    }

    /// Whether the DMA of the CPC+'s ASIC drives the PSG in the microsecond that comes (see
    /// `asic::Asic::shortcut_dma_loads_next`). The other boards have no such thing.
    ///
    /// SHORTCUT: only at the precision of a NOP, never on the ticks.
    #[inline(always)]
    fn shortcut_asic_dma_loads_next(&self, _permit: Shortcuts) -> bool {
        false
    }

    /// The CPC+'s ASIC counts the read of data the Z80 has on its pins, if any, as its Gate
    /// Array's period for it comes (`asic::DATA_READ_PERIOD`, the first of the quarter that
    /// starts): `sooner` ticks of its video before the tick that counts it on the ticks. The
    /// other boards count none.
    ///
    /// SHORTCUT: only at the precision of a NOP, never on the ticks.
    #[inline(always)]
    fn shortcut_asic_data_read(&mut self, _permit: Shortcuts, _sooner: u8) {}

    /// The CPC+'s ASIC looks at its Gate Array's interrupt request, `int_n` (see
    /// [`Self::watch_z80_acknowledge`]), no acknowledge being under way.
    ///
    /// SHORTCUT: only at the precision of a NOP, never on the ticks.
    #[inline(always)]
    fn shortcut_watch_ga_interrupt(&mut self, _permit: Shortcuts, _int_n: bool) {}

    /// The chips' state as `Board::save_state` encodes it, less what only the pixels read
    /// (see `ga40010::Ga::without_pixels`): equal for two machines that ran the same program,
    /// one of them making its picture a character at a time.
    fn state_without_pixels(&self) -> Vec<u8> {
        postcard::to_allocvec(self).expect("encodes")
    }

    /// What [`Self::state_without_pixels`] encodes, to read: a field per line (the tests that
    /// compare two machines name the lines that differ).
    fn described_without_pixels(&self) -> String {
        String::new()
    }

    /// The CPC+'s ASIC raises its raster interrupt (see `asic::Asic::microsecond`).
    #[inline]
    fn raise_raster_interrupt(&mut self) {}

    /// PRI is set to a line on the CPC+ (see `ga40010::Ga::cancel_r52_interrupt`).
    #[inline]
    fn cancel_r52_interrupt(&mut self) {}

    // The CPC+'s ASIC on the board's wires: these do nothing on the other boards. Inside the
    // ASIC, its parts (Gate Array, CRTC, PPI, DMA, register page) share what they know; from the
    // outside it sees only pins: the Z80's, the PSG's it drives.

    /// The ASIC samples the Z80's pins on each of the Z80's clocks (see
    /// `asic::Asic::watch_io` and `asic::Asic::watch_bus`).
    #[inline]
    fn watch_z80_clock(&mut self, _cpu: &crate::z80::Z80) {}

    /// [`Self::watch_z80_clock`] on a Z80's clock of a quiet quarter of a microsecond (see
    /// `asic::Asic::shortcut_watch_memory`).
    ///
    /// SHORTCUT: only at the precision of a NOP, never on the ticks.
    #[inline(always)]
    fn shortcut_watch_z80_clock(&mut self, _permit: Shortcuts, _cpu: &crate::z80::Z80) {}

    /// The ASIC samples its Gate Array's interrupt request while the Z80 is not acknowledging
    /// one (see `asic::Asic::note_ga_interrupt`).
    #[inline]
    fn watch_z80_acknowledge<S: Stepping>(&mut self, _stepping: S, _cpu: &crate::z80::Z80) {}

    /// The ASIC's PPI has driven the PSG's control and data pins: the ASIC keeps the address
    /// latched, for its DMA (see `asic::Asic::psg_address_latched`).
    #[inline]
    fn watch_psg_pins(&mut self, _psg: &crate::psg::Psg) {}

    /// Before the CRTC's character: inside the ASIC, its CRTC takes the vertical soft scroll and
    /// the split from the registers.
    #[inline]
    fn wire_asic_crtc(&mut self) {}

    /// The host writes `byte` at `addr` in the CPC+'s register page (the Z80's writes, the ASIC
    /// takes from its pins: see [`Self::asic_clock`]).
    #[inline]
    fn write_register_page(&mut self, _addr: u16, _byte: u8) {}

    /// One 16 MHz clock of the CPC+'s ASIC, before its Gate Array's and its CRTC's: it does the
    /// write to its register page it took from the Z80's pins (see `asic::Asic::clock`).
    #[inline(always)]
    fn asic_clock(&mut self) {}

    /// What the monitor shows now.
    #[inline]
    fn rgb_levels(&self) -> RgbLevels {
        self.ga_rgb_levels()
    }

    /// The sync the monitor gets.
    #[inline]
    fn sync(&self) -> Sync {
        let (hsync, vsync) = self.ga_monitor_sync();
        Sync { hsync, vsync }
    }
}

macro_rules! parts {
    () => {
        #[inline]
        fn ga(&self) -> &Self::Ga {
            &self.ga
        }
        #[inline]
        fn ga_mut(&mut self) -> &mut Self::Ga {
            &mut self.ga
        }
        #[inline]
        fn crtc(&self) -> &Crtc<Self::Crtc> {
            &self.crtc
        }
        #[inline]
        fn crtc_mut(&mut self) -> &mut Crtc<Self::Crtc> {
            &mut self.crtc
        }
        #[inline]
        fn video_fetch(&self) -> Option<bool> {
            self.ga.video_fetch()
        }
        #[inline]
        fn clock_ga(&mut self) {
            tick_ga(&mut self.ga, &self.crtc);
        }
    };
}

/// The short cuts of a part, whose picture is then made a character at a time: its Gate
/// Array's, with the CRTC's lines from the CRTC's pins.
///
/// `$sync`: the syncs the monitor gets, from the Gate Array's (an ASIC gates its VSYNC, see
/// [`asic_sync`]). `$wire`: the wires inside the chip that a period of its Gate Array reads (the
/// CPC+'s, see [`wire_plus_inside`]). `$beam`: where the character the CRTC counted is for the
/// CPC+'s sprites. `$read`: what the chip makes of a read of data by the Z80 (the CPC+'s, see
/// [`shortcut_plus_data_read`]).
macro_rules! picture_by_characters {
    ($sync:ident, $wire:ident, $beam:ident, $read:ident) => {
        // SHORTCUT: only at the precision of a NOP, never on the ticks.
        #[inline]
        fn shortcut_clock_ga_without_pixels(&mut self, permit: Shortcuts, drive: bool) {
            $wire(self);
            let (ga, crtc) = (&mut self.ga, &self.crtc);
            wire_crtc_lines(ga, crtc);
            ga.shortcut_tick_without_pixels(permit, drive);
            // (as `clock_ga` on the ticks)
            if self.ga.period() == crate::asic::DATA_READ_PERIOD {
                $read(self, permit, 0);
            }
        }

        // SHORTCUT: only at the precision of a NOP, never on the ticks.
        #[inline(always)]
        fn shortcut_asic_data_read(&mut self, permit: Shortcuts, sooner: u8) {
            $read(self, permit, sooner);
        }

        // SHORTCUT: only at the precision of a NOP, never on the ticks.
        #[inline]
        fn shortcut_ga_character(&mut self, permit: Shortcuts, bytes: (Option<u8>, Option<u8>)) {
            let beam = $beam(&self.crtc);
            self.ga.shortcut_character(permit, bytes, beam);
        }

        // SHORTCUT: only at the precision of a NOP, never on the ticks.
        #[inline]
        fn shortcut_ga_bytes_again(
            &mut self,
            permit: Shortcuts,
            bytes: (Option<u8>, Option<u8>),
            halves: (bool, bool),
        ) {
            self.ga.shortcut_bytes_again(permit, bytes, halves);
        }

        #[inline]
        fn keep_picture_detail(&mut self, detail: bool) {
            self.ga.keep_detail(detail);
        }

        // SHORTCUT: only at the precision of a NOP, never on the ticks.
        #[inline]
        fn shortcut_ga_takes_over(
            &mut self,
            permit: Shortcuts,
            last: Option<(Option<u8>, Option<u8>)>,
            until_given: usize,
        ) {
            let beam = $beam(&self.crtc);
            self.ga.shortcut_take_over(permit, last, beam, until_given);
        }

        // SHORTCUT: only at the precision of a NOP, never on the ticks.
        #[inline(always)]
        fn shortcut_chips_are_quiet(&self, permit: Shortcuts) -> bool {
            self.crtc.shortcut_is_quiet(permit) && self.shortcut_syncs_are_quiet(permit)
        }

        // SHORTCUT: only at the precision of a NOP, never on the ticks.
        #[inline(always)]
        fn shortcut_syncs_are_quiet(&self, permit: Shortcuts) -> bool {
            let (ga, crtc) = (&self.ga, &self.crtc);
            crtc.shortcut_outputs_are_quiet(permit)
                && crtc.get_pin(CrtcPin::HS) == ga.get_pin(GaPin::HSYNC)
                && crtc.get_pin(CrtcPin::HS_AT_CLOCK) == ga.get_pin(GaPin::HSYNC_AT_CLOCK)
                && crtc.get_pin(CrtcPin::VS) == ga.get_pin(GaPin::VSYNC)
        }

        // SHORTCUT: only at the precision of a NOP, never on the ticks.
        #[inline(always)]
        fn shortcut_ga_half(&mut self, permit: Shortcuts, first: bool,
            character: Option<(Option<u8>, Option<u8>)>,
        ) -> ([(RgbLevels, Sync); 2], bool) {
            $wire(self);
            let character = character.map(|bytes| (bytes, $beam(&self.crtc)));
            let (shown, int_n) = self.ga.shortcut_half(permit, first, character);
            (shown.map(|(levels, sync)| (levels, $sync(&self.crtc, sync))), int_n)
        }

        // SHORTCUT: only at the precision of a NOP, never on the ticks.
        #[inline(always)]
        fn shortcut_ga_clocks_a_period_ago(&self, permit: Shortcuts) -> (bool, bool) {
            self.ga.shortcut_clocks_a_period_ago(permit)
        }

        // SHORTCUT: only at the precision of a NOP, never on the ticks.
        #[inline(always)]
        fn shortcut_ga_steady_half(&mut self, permit: Shortcuts, first: bool, coasts: bool) {
            self.ga.shortcut_steady_half(permit, first, coasts);
        }

        // SHORTCUT: only at the precision of a NOP, never on the ticks.
        #[inline(always)]
        fn shortcut_ga_takes_quietly(&self, permit: Shortcuts, d: u8) -> bool {
            self.ga.shortcut_takes_quietly(permit, d)
        }

        // SHORTCUT: only at the precision of a NOP, never on the ticks.
        #[inline(always)]
        fn shortcut_ga_takes(&mut self, permit: Shortcuts, d: u8) {
            self.ga.shortcut_takes(permit, d);
        }

        // SHORTCUT: only at the precision of a NOP, never on the ticks.
        #[inline(always)]
        fn shortcut_ga_steady_quarters(&mut self, permit: Shortcuts, quarters: u16) {
            self.ga.shortcut_steady_quarters(permit, quarters);
        }

        // SHORTCUT: only at the precision of a NOP, never on the ticks.
        #[inline(always)]
        fn shortcut_ga_ready_at(&self, permit: Shortcuts, period: u8) -> bool {
            self.ga.shortcut_ready_at(permit, period)
        }

        // SHORTCUT: only at the precision of a NOP, never on the ticks.
        #[inline(always)]
        fn shortcut_ga_rom_at(&self, permit: Shortcuts, address: u16) -> bool {
            self.ga.shortcut_rom_at(permit, address)
        }

        // SHORTCUT: only at the precision of a NOP, never on the ticks.
        #[inline(always)]
        fn shortcut_ga_is_steady(&self, permit: Shortcuts) -> bool {
            self.ga.shortcut_is_steady_now(permit)
        }

        // SHORTCUT: only at the precision of a NOP, never on the ticks.
        #[inline(always)]
        fn shortcut_ga_coasts(&self, permit: Shortcuts) -> bool {
            self.ga.shortcut_coasts(permit)
        }

        // SHORTCUT: only at the precision of a NOP, never on the ticks.
        #[inline(always)]
        fn shortcut_ga_row(
            &mut self,
            permit: Shortcuts,
            periods: usize,
            row: &mut [RgbLevels; 16],
        ) -> (bool, Sync) {
            let (one, sync) = self.ga.shortcut_row(permit, periods, row);
            (one, $sync(&self.crtc, sync))
        }

        // SHORTCUT: only at the precision of a NOP, never on the ticks.
        #[inline(always)]
        fn shortcut_ga_inputs_settled(&mut self, permit: Shortcuts) {
            self.ga.shortcut_inputs_settled(permit);
        }

        // SHORTCUT: only at the precision of a NOP, never on the ticks.
        #[inline]
        fn shortcut_ga_drive(&mut self, permit: Shortcuts) {
            $wire(self);
            let (ga, crtc) = (&mut self.ga, &self.crtc);
            wire_crtc_lines(ga, crtc);
            ga.shortcut_drive(permit);
        }
    };
}

/// The syncs the monitor gets from a Gate Array of its own chip: the ones it makes.
#[inline(always)]
fn discrete_sync<C: CrtcChip>(_crtc: &Crtc<C>, (hsync, vsync): (bool, bool)) -> Sync {
    Sync { hsync, vsync }
}

/// The syncs the monitor gets from an ASIC: its Gate Array's, the VSYNC gated by its CRTC's
/// (see [`asic_sync`]).
#[inline(always)]
fn gated_sync(crtc: &Crtc<Asic>, (hsync, vsync): (bool, bool)) -> Sync {
    Sync { hsync, vsync: vsync && crtc.get_pin(CrtcPin::VS) }
}

/// No wire inside the chip that a period of the Gate Array reads.
#[inline(always)]
fn no_wire_inside<P>(_part: &mut P) {}

/// Inside the CPC+'s ASIC: whether the CRTC's HSYNC ends with the line, for the Gate Array's
/// interrupt (see `ga40010::PLUS_LINE_END_INTERRUPT_PERIODS`).
#[inline(always)]
fn wire_plus_inside(part: &mut PlusAsic) {
    let with_line = part.crtc.hsync_ends_with_line();
    if let Some(plus) = part.ga.plus_mut() {
        plus.hsync_ends_with_line = with_line;
    }
}

/// No chip of the board counts the Z80's reads of data.
///
/// SHORTCUT: only at the precision of a NOP, never on the ticks.
#[inline(always)]
fn shortcut_no_data_read<P>(_part: &mut P, _permit: Shortcuts, _sooner: u8) {}

/// Inside the CPC+'s ASIC: a read of data by the Z80, on its pins as the ASIC last saw them,
/// counts for the sprites (see `AsicVideo::cpu_data_access`), `sooner` ticks of its video
/// before the tick that counts it on the ticks ([`VideoChips::clock_ga`]).
///
/// SHORTCUT: only at the precision of a NOP, never on the ticks.
#[inline(always)]
fn shortcut_plus_data_read(part: &mut PlusAsic, permit: Shortcuts, sooner: u8) {
    if let (Some(sprite), Some(plus)) = (part.asic.data_read(), part.ga.plus_mut()) {
        plus.video.shortcut_cpu_data_access(permit, sprite, sooner);
    }
}

/// No sprite on the board: its characters are nowhere for them.
#[inline(always)]
fn no_beam<C: CrtcChip>(_crtc: &Crtc<C>) -> (u16, u16) {
    (0, 0)
}

/// Where the character the CPC+'s CRTC counted is for the sprites: they are placed on its
/// counters (see `AsicVideo::beam_position`).
#[inline(always)]
fn plus_beam(crtc: &Crtc<Asic>) -> (u16, u16) {
    let c = crtc.counters();
    AsicVideo::beam_position(c.hcc, false, c.vcc, c.vlc)
}

/// One period of a Gate Array of the schematic, its CRTC lines from the CRTC's pins.
#[inline]
pub fn tick_ga<K: GaKind, C: CrtcChip>(
    ga: &mut Ga<K>,
    crtc: &Crtc<C>,
) {
    wire_crtc_lines(ga, crtc);
    ga.tick();
}

/// The CRTC's lines on the Gate Array's pins.
#[inline(always)]
fn wire_crtc_lines<K: GaKind, C: CrtcChip>(ga: &mut Ga<K>, crtc: &Crtc<C>) {
    ga.set_pin(GaPin::HSYNC, crtc.get_pin(CrtcPin::HS));
    ga.set_pin(GaPin::HSYNC_AT_CLOCK, crtc.get_pin(CrtcPin::HS_AT_CLOCK));
    ga.set_pin(GaPin::VSYNC, crtc.get_pin(CrtcPin::VS));
    ga.set_pin(GaPin::DISPEN, crtc.get_pin(CrtcPin::DE));
}

/// The CRTCs of the CPCs with two chips (not the ASICs').
pub trait DiscreteCrtc:
    CrtcChip + Default + serde::Serialize + serde::de::DeserializeOwned + std::fmt::Debug + 'static
{
    /// The chip of this type (a variant of the family: CRTC 1A or 1B).
    fn of_type(crtc_type: CrtcType) -> Self {
        let _ = crtc_type;
        Self::default()
    }
}
impl DiscreteCrtc for Crtc0 {}
impl DiscreteCrtc for Crtc1 {
    fn of_type(crtc_type: CrtcType) -> Self {
        Crtc1::new(crtc_type == CrtcType::Crtc1B)
    }
}
impl DiscreteCrtc for Crtc2 {}

/// A CPC's CRTC (0, 1 or 2) and Gate Array: two chips.
#[derive(Debug, serde::Serialize, serde::Deserialize)]
#[serde(bound(serialize = "C: serde::Serialize", deserialize = "C: serde::de::DeserializeOwned"))]
pub struct Discrete<K: GaKind, C: CrtcChip> {
    pub ga: Ga<K>,
    pub crtc: Crtc<C>,
}

/// The two kinds of Gate Array a CPC with two chips has.
pub type Discrete40010<C> = Discrete<Ga40010, C>;
pub type Discrete40007_8<C> = Discrete<Ga40007_8, C>;

/// A Gate Array as the board builds it: on the period of a machine just reset, as the older
/// automaton starts (see [`RESET_PERIOD`]).
fn fresh_ga<K: GaKind>() -> Ga<K> {
    let mut ga = Ga::default();
    ga.align(RESET_PERIOD);
    ga
}

impl<K: GaKind, C: DiscreteCrtc> Discrete<K, C> {
    /// With this CRTC chip (a CRTC 1B: `Crtc1::new(true)`).
    pub fn with_crtc(chip: C) -> Self {
        let crtc = Crtc::with_chip(chip);
        Self {
            ga: fresh_ga(),
            crtc,
        }
    }
}

impl<K: GaKind, C: DiscreteCrtc> Default for Discrete<K, C> {
    fn default() -> Self {
        Self::with_crtc(C::default())
    }
}

forward_to_chips!(Discrete<K, C>, K: GaKind, C: DiscreteCrtc);

impl<K: GaKind, C: DiscreteCrtc> VideoChips for Discrete<K, C> {
    type Ga = Ga<K>;
    type Crtc = C;
    type PpiKind = crate::ppi::I8255;
    const IS_ASIC: bool = false;
    parts!();

    picture_by_characters!(discrete_sync, no_wire_inside, no_beam, shortcut_no_data_read);

    fn state_without_pixels(&self) -> Vec<u8> {
        postcard::to_allocvec(&(self.ga.without_pixels(), &self.crtc)).expect("encodes")
    }

    fn described_without_pixels(&self) -> String {
        format!("{:#?}\n{:#?}", self.ga.without_pixels(), self.crtc)
    }

    fn for_crtc(crtc_type: CrtcType) -> Self {
        Self::with_crtc(C::of_type(crtc_type))
    }
}

/// The VSYNC an ASIC sends the monitor: its Gate Array's, gated by its CRTC's (ACCC: the ASICs'
/// C-VSYNC needs the CRTC's VSYNC). A wire inside the chip.
#[inline]
fn asic_sync<K: GaKind>(ga: &Ga<K>, crtc: &Crtc<Asic>) -> Sync {
    gated_sync(crtc, ga.monitor_sync())
}

/// The ASIC of the cost-down CPC: the CRTC called 4 and a Gate Array, one chip.
#[derive(Debug, serde::Serialize, serde::Deserialize)]
pub struct CostDownAsic {
    pub ga: Ga<CostDownAsicGa>,
    pub crtc: Crtc<Asic>,
}

impl Default for CostDownAsic {
    fn default() -> Self {
        let crtc = Crtc::with_chip(Asic::new(CrtcType::Crtc4));
        Self {
            ga: fresh_ga(),
            crtc,
        }
    }
}

forward_to_chips!(CostDownAsic);

impl VideoChips for CostDownAsic {
    type Ga = Ga<CostDownAsicGa>;
    type Crtc = Asic;
    // (the cost-down ASIC holds the Gate Array and the CRTC: the PPI is still an 8255)
    type PpiKind = crate::ppi::I8255;
    const IS_ASIC: bool = true;
    parts!();
    const VSYNC_GATED_BY_CRTC: bool = true;

    picture_by_characters!(gated_sync, no_wire_inside, no_beam, shortcut_no_data_read);

    fn state_without_pixels(&self) -> Vec<u8> {
        postcard::to_allocvec(&(self.ga.without_pixels(), &self.crtc)).expect("encodes")
    }

    fn described_without_pixels(&self) -> String {
        format!("{:#?}\n{:#?}", self.ga.without_pixels(), self.crtc)
    }

    fn for_crtc(_crtc_type: CrtcType) -> Self {
        Self::default()
    }

    #[inline]
    fn sync(&self) -> Sync {
        asic_sync(&self.ga, &self.crtc)
    }
}

/// The ASIC of the CPC+: the CRTC called 3, a Gate Array and the CPC+'s video, one chip. The
/// video is in the Gate Array ([`crate::ga40010::PlusVideo`]); the CRTC tells it where the beam
/// is, a wire inside the chip ([`VideoChips::clock_ga`]). The rest of the chip (the DMA, the
/// register page, the hold of the PPI's cycles) is `asic`. Its PPI is the board's, of the kind
/// [`crate::ppi::AsicPpi`].
#[derive(Debug, serde::Serialize, serde::Deserialize)]
pub struct PlusAsic {
    pub ga: Ga<PlusAsicGa>,
    pub crtc: Crtc<Asic>,
    pub asic: Box<crate::asic::Asic>,
}

impl Default for PlusAsic {
    fn default() -> Self {
        let crtc = Crtc::with_chip(Asic::new(CrtcType::Crtc3));
        Self {
            ga: fresh_ga(),
            crtc,
            asic: Default::default(),
        }
    }
}

forward_to_chips!(PlusAsic);

impl VideoChips for PlusAsic {
    type Ga = Ga<PlusAsicGa>;
    type Crtc = Asic;
    // (the CPC+'s ASIC holds the PPI too, a clone of the 8255)
    type PpiKind = crate::ppi::AsicPpi;
    const IS_ASIC: bool = true;
    const IS_PLUS: bool = true;

    #[inline]
    fn plus_asic(&self) -> Option<&crate::asic::Asic> {
        Some(&self.asic)
    }
    #[inline]
    fn plus_asic_mut(&mut self) -> Option<&mut crate::asic::Asic> {
        Some(&mut self.asic)
    }
    #[inline]
    fn plus_parts(&self) -> Option<(&crate::asic::Asic, &AsicVideo)> {
        Some((&self.asic, &self.ga.plus()?.video))
    }
    #[inline]
    fn plus_parts_mut(&mut self) -> Option<(&mut crate::asic::Asic, &mut AsicVideo)> {
        Some((&mut self.asic, &mut self.ga.plus_mut()?.video))
    }
    #[inline]
    fn plus_asic_and_crtc(&mut self) -> Option<(&mut crate::asic::Asic, &Crtc<Asic>)> {
        Some((&mut self.asic, &self.crtc))
    }

    #[inline]
    fn ga(&self) -> &Self::Ga {
        &self.ga
    }
    #[inline]
    fn ga_mut(&mut self) -> &mut Self::Ga {
        &mut self.ga
    }
    #[inline]
    fn crtc(&self) -> &Crtc<Asic> {
        &self.crtc
    }
    #[inline]
    fn crtc_mut(&mut self) -> &mut Crtc<Asic> {
        &mut self.crtc
    }
    #[inline]
    fn video_fetch(&self) -> Option<bool> {
        self.ga.video_fetch()
    }

    const VSYNC_GATED_BY_CRTC: bool = true;

    picture_by_characters!(gated_sync, wire_plus_inside, plus_beam, shortcut_plus_data_read);

    // SHORTCUT: only at the precision of a NOP, never on the ticks.
    #[inline(always)]
    fn shortcut_asic_is_idle(&self, permit: Shortcuts) -> bool {
        self.asic.shortcut_is_idle(permit)
    }

    // SHORTCUT: only at the precision of a NOP, never on the ticks.
    #[inline(always)]
    fn shortcut_asic_dma_loads_next(&self, permit: Shortcuts) -> bool {
        self.asic.shortcut_dma_loads_next(permit)
    }

    // SHORTCUT: only at the precision of a NOP, never on the ticks.
    #[inline(always)]
    fn shortcut_watch_ga_interrupt(&mut self, _permit: Shortcuts, int_n: bool) {
        self.asic.note_ga_interrupt(!int_n);
    }

    fn state_without_pixels(&self) -> Vec<u8> {
        postcard::to_allocvec(&(self.ga.without_pixels(), &self.crtc, &self.asic)).expect("encodes")
    }

    fn described_without_pixels(&self) -> String {
        format!("{:#?}\n{:#?}\n{:#?}", self.ga.without_pixels(), self.crtc, self.asic)
    }

    #[inline]
    fn clock_ga(&mut self) {
        // (inside the ASIC: whether the CRTC's HSYNC ends with the line, for the interrupt)
        wire_plus_inside(self);
        tick_ga(&mut self.ga, &self.crtc);
        // (inside the ASIC: the sprites are placed on the CRTC's counters, "Extra CPC Plus
        // Hardware Information")
        if let Some(second) = self.ga.video_fetch() {
            let c = self.crtc.counters();
            if let Some(plus) = self.ga.plus_mut() {
                plus.fetched(AsicVideo::beam_position(c.hcc, second, c.vcc, c.vlc));
            }
        }
        // (inside the ASIC: a read of data by the Z80 counts for the sprites on this period of
        // the sequencer; a read held over several counts once, see `cpu_data_access`)
        if self.ga.period() == crate::asic::DATA_READ_PERIOD {
            if let (Some(sprite), Some(plus)) = (self.asic.data_read(), self.ga.plus_mut()) {
                plus.video.cpu_data_access(sprite);
            }
        }
    }

    #[inline]
    fn raise_raster_interrupt(&mut self) {
        self.ga.raise_raster_interrupt();
    }

    #[inline]
    fn cancel_r52_interrupt(&mut self) {
        self.ga.cancel_r52_interrupt();
    }

    #[inline]
    fn watch_z80_clock(&mut self, cpu: &crate::z80::Z80) {
        use crate::z80::Z80Pin;
        self.asic.watch_io(
            cpu.get_pin(Z80Pin::Neg_IORQ),
            cpu.get_pin(Z80Pin::Neg_M1),
            cpu.get_pin(Z80Pin::A11),
        );
        if let Some(plus) = self.ga.plus_mut() {
            // (the lock opens the register page and RMR2 to the Gate Array of the ASIC)
            if self.asic.watch_bus(cpu, &plus.video) {
                plus.video.unlocked = self.asic.unlocked();
            }
            // (inside the ASIC: a write of the Z80 is an access that reads no sprite's pixels)
            if self.asic.z80_writes_memory() {
                plus.video.cpu_data_access(None);
            }
        }
    }

    // SHORTCUT: only at the precision of a NOP, never on the ticks.
    #[inline(always)]
    fn shortcut_shows_under_border(&self, permit: Shortcuts) -> bool {
        self.ga.plus().is_some_and(|plus| plus.shortcut_scrolls(permit))
    }

    // SHORTCUT: only at the precision of a NOP, never on the ticks.
    fn shortcut_ga_under_border(&mut self, permit: Shortcuts, bytes: (u8, u8)) {
        self.ga.shortcut_under_border(permit, bytes);
    }

    // SHORTCUT: only at the precision of a NOP, never on the ticks.
    #[inline(always)]
    fn shortcut_watch_z80_clock(&mut self, permit: Shortcuts, cpu: &crate::z80::Z80) {
        let Some(plus) = self.ga.plus_mut() else {
            return;
        };
        if self.asic.shortcut_watch_memory(permit, cpu, &plus.video) {
            if self.asic.z80_writes_memory() {
                plus.video.cpu_data_access(None);
            }
        } else {
            self.watch_z80_clock(cpu);
        }
    }

    #[inline]
    fn watch_z80_acknowledge<S: Stepping>(&mut self, stepping: S, cpu: &crate::z80::Z80) {
        use crate::z80::Z80Pin;
        if cpu.get_pin(Z80Pin::Neg_M1) || cpu.get_pin(Z80Pin::Neg_IORQ) {
            // (the pin on the ticks; what it is driven from with the short cuts)
            self.asic.note_ga_interrupt(!self.ga.ga_int_n(stepping));
        }
    }

    #[inline]
    fn watch_psg_pins(&mut self, psg: &crate::psg::Psg) {
        use crate::psg::PsgPin;
        if psg.get_pin(PsgPin::BDIR) && psg.get_pin(PsgPin::BC1) {
            self.asic.psg_address_latched(psg.byte_on_pins(PsgPin::DA0));
        }
    }

    #[inline]
    fn wire_asic_crtc(&mut self) {
        if let Some(plus) = self.ga.plus() {
            self.crtc.set_plus_vertical_scroll(plus.video.sscr >> 4);
        }
        self.crtc.set_plus_split(self.asic.split());
    }

    #[inline]
    fn write_register_page(&mut self, addr: u16, byte: u8) {
        if let Some(plus) = self.ga.plus_mut() {
            self.asic.write(&mut plus.video, addr, byte);
        }
        // (a PRI set to a line cancels the Gate Array's pending interrupt: inside the ASIC)
        if addr == 0x6800 && byte != 0 {
            self.ga.cancel_r52_interrupt();
        }
    }

    #[inline(always)]
    fn asic_clock(&mut self) {
        if !self.asic.page_write_waits() {
            return;
        }
        let written = self.ga.plus_mut().and_then(|plus| self.asic.clock(&mut plus.video));
        // (a PRI set to a line cancels the Gate Array's pending interrupt: inside the ASIC)
        if let Some((0x6800, 1..)) = written {
            self.ga.cancel_r52_interrupt();
        }
    }

    fn for_crtc(_crtc_type: CrtcType) -> Self {
        Self::default()
    }

    #[inline]
    fn sync(&self) -> Sync {
        asic_sync(&self.ga, &self.crtc)
    }
}

/// Which video chips the motherboards of each CPC take, as types: a board is built (or a
/// machine moved to it) only for a model that [`Mounts`](mounts::Mounts) its video part, so a
/// combination no CPC was made with does not compile. The table (the CPC compendium, "Gate
/// Array", from Gérald Vincent's survey of the boards):
///
/// | model | 40007 | 40008 | 40010 | ASIC |
/// |---|---|---|---|---|
/// | 464 | yes | yes | yes | 40226 (the cost-down board, CRTC 4) |
/// | 664 | | | yes | |
/// | 6128 | yes | yes | yes | 40226 (the cost-down board, CRTC 4) |
/// | 464+, 6128+, GX4000 | | | | 40489 (CRTC 3) |
///
/// The 40007 and 40008 are pin compatible, one kind here ([`Ga40007_8`]); the 40010 is not pin
/// compatible with them, but some 464 and 6128 boards have a place for each. The CRTC 0, 1 and
/// 2 go with any of the three.
pub mod mounts {
    use super::*;
    use bemu_base::model::CpcModel;

    /// A CPC model, as a type.
    pub trait CpcVariant: 'static {
        const MODEL: CpcModel;
    }

    macro_rules! variants {
        ($($name:ident),*) => {$(
            #[doc = concat!("The ", stringify!($name), ", as a type.")]
            #[derive(Debug, Clone, Copy, Default)]
            pub struct $name;
            impl CpcVariant for $name {
                const MODEL: CpcModel = CpcModel::$name;
            }
        )*};
    }
    variants!(Cpc464, Cpc664, Cpc6128, Cpc464Plus, Cpc6128Plus, Gx4000);

    /// The model's boards have a place for a Gate Array of the kind `K` (its CRTC apart).
    pub trait TakesGa<K: GaKind>: CpcVariant {}
    impl TakesGa<Ga40010> for Cpc464 {}
    impl TakesGa<Ga40010> for Cpc664 {}
    impl TakesGa<Ga40010> for Cpc6128 {}
    // (no 664 board takes a 40007 or a 40008)
    impl TakesGa<Ga40007_8> for Cpc464 {}
    impl TakesGa<Ga40007_8> for Cpc6128 {}

    /// The model was also made on the cost-down board: the ASIC 40226, its CRTC called 4.
    pub trait CostDownBoard: CpcVariant {}
    impl CostDownBoard for Cpc464 {}
    impl CostDownBoard for Cpc6128 {}

    /// The model is a CPC+: the ASIC 40489, its CRTC called 3.
    pub trait PlusBoard: CpcVariant {}
    impl PlusBoard for Cpc464Plus {}
    impl PlusBoard for Cpc6128Plus {}
    impl PlusBoard for Gx4000 {}

    /// The model's motherboard carries the video part `V`.
    ///
    /// ```compile_fail
    /// use bemu_chips::{crtc::Crtc0, video::{mounts::*, Discrete40007_8}};
    /// fn mounted<M: Mounts<V>, V: bemu_chips::video::VideoChips>() {}
    /// // no 664 board takes a 40007/40008
    /// mounted::<Cpc664, Discrete40007_8<Crtc0>>();
    /// ```
    ///
    /// ```compile_fail
    /// use bemu_chips::video::{mounts::*, CostDownAsic};
    /// fn mounted<M: Mounts<V>, V: bemu_chips::video::VideoChips>() {}
    /// // no 664 was made on the cost-down board
    /// mounted::<Cpc664, CostDownAsic>();
    /// ```
    ///
    /// ```
    /// use bemu_chips::{crtc::Crtc1, video::{mounts::*, Discrete40007_8, CostDownAsic}};
    /// fn mounted<M: Mounts<V>, V: bemu_chips::video::VideoChips>() {}
    /// mounted::<Cpc6128, Discrete40007_8<Crtc1>>();
    /// mounted::<Cpc464, CostDownAsic>();
    /// ```
    pub trait Mounts<V: VideoChips>: CpcVariant {}
    impl<M: TakesGa<K>, K: GaKind, C: DiscreteCrtc> Mounts<Discrete<K, C>> for M {}
    impl<M: CostDownBoard> Mounts<CostDownAsic> for M {}
    impl<M: PlusBoard> Mounts<PlusAsic> for M {}
}

#[cfg(test)]
mod test {
    use super::*;

    #[test]
    fn each_video_part_has_its_crtc_and_gate_array() {
        assert_eq!(Discrete40010::<Crtc0>::default().crtc_type(), CrtcType::Crtc0);
        assert_eq!(Discrete40010::<Crtc2>::default().crtc_type(), CrtcType::Crtc2);
        let b = Discrete40007_8::<Crtc1>::for_crtc(CrtcType::Crtc1B);
        assert_eq!(b.crtc_type(), CrtcType::Crtc1B);
        assert_eq!(b.ga_type(), GateArrayType::Ga40007_8);
        assert_eq!(CostDownAsic::default().crtc_type(), CrtcType::Crtc4);
        assert_eq!(PlusAsic::default().crtc_type(), CrtcType::Crtc3);
        const {
            assert!(!Discrete40010::<Crtc0>::IS_ASIC && CostDownAsic::IS_ASIC && PlusAsic::IS_PLUS)
        };
    }

    #[test]
    fn the_gate_array_takes_its_crtc_lines_from_the_crtc_pins() {
        let mut part = CostDownAsic::default();
        part.crtc.set_pin(CrtcPin::HS, true);
        // whatever the board put on the Gate Array's pin
        part.ga.set_pin(GaPin::HSYNC, false);
        part.clock_ga();
        assert!(part.ga.get_pin(GaPin::HSYNC));
        part.crtc.set_pin(CrtcPin::HS, false);
        part.ga.set_pin(GaPin::HSYNC, true);
        part.clock_ga();
        assert!(!part.ga.get_pin(GaPin::HSYNC));
    }

    #[test]
    fn a_part_keeps_its_chips_through_a_snapshot() {
        let part = Discrete40010::<Crtc1>::with_crtc(Crtc1::new(true));
        let bytes = postcard::to_stdvec(&part).unwrap();
        let back: Discrete40010<Crtc1> = postcard::from_bytes(&bytes).unwrap();
        assert_eq!(back.crtc_type(), CrtcType::Crtc1B);
        assert_eq!(back.ga, part.ga);
    }
}
