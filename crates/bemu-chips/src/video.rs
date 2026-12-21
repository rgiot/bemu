//! The video part of a board: the CRTC and the Gate Array, as the board sees them through their
//! pins. The parts are:
//!
//! - [`Discrete`]: a CPC's CRTC (types 0, 1 and 2) and its Gate Array (40007, 40008 or 40010),
//!   two chips with wires between them on the board;
//! - [`CostDownAsic`]: the ASIC of the cost-down CPC, the CRTC called 4 and its Gate Array in
//!   one chip;
//! - [`PlusAsic`]: the ASIC of the CPC+, the CRTC called 3 and its Gate Array in one chip, with
//!   the CPC+'s own video;
//! - [`Legacy`] (TRANSITION): the older Gate Array automaton and a boxed CRTC, to compare.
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

use crate::asic::AsicVideo;
use crate::crtc::{
    Asic, Crtc, Crtc0, Crtc1, Crtc2, CrtcChip, CrtcCounters, CrtcPin, CrtcType,
};
use crate::ga::{
    GateArray, GateArrayPin, GateArrayType, Ink, RgbLevels, Sync, RESET_CLOCK,
    SCHEMATIC_PERIOD_AHEAD,
};
use crate::ga40010::{Clocked, CostDownAsicGa, Ga, Ga40007_8, Ga40010, GaKind, Pins, PlusAsicGa};
use bemu_base::chip::Chip;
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

/// What the board and its host ask of a Gate Array, whatever its kind: its output pins, its
/// registers, and its clock when nothing else moves.
pub trait GaLike {
    /// Where the sequencer stands at the start of a board tick: the board times its answers
    /// to the Z80's bus cycles by it (see `GateArray::period`).
    fn ga_period(&self) -> u8;
    /// The CRTC's clock.
    fn ga_cclk(&self) -> bool;
    /// The Z80's clock.
    fn ga_phi(&self) -> bool;
    /// The Z80's /WAIT.
    fn ga_ready(&self) -> bool;
    /// The /INT pin.
    fn ga_int_n(&self) -> bool;
    /// The /MWE pin, which strobes a Z80 write in the RAM: `None` on the older automaton, which
    /// has the board time the writes.
    fn ga_mwe_n(&self) -> Option<bool>;
    /// The /ROMEN and /RAMRD pins: `None` on the older automaton.
    fn ga_memory_pins(&self) -> Option<(bool, bool)>;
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
    /// The CPC+'s video, in its ASIC (TRANSITION: and in the older Gate Array).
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
    /// Whether the picture is made (see `GateArray::set_video`).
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
    #[inline]
    fn ga_cclk(&self) -> bool {
        self.cclk()
    }
    #[inline]
    fn ga_phi(&self) -> bool {
        self.phi()
    }
    #[inline]
    fn ga_ready(&self) -> bool {
        self.ready()
    }
    #[inline]
    fn ga_int_n(&self) -> bool {
        self.int_pin_n()
    }
    #[inline]
    fn ga_mwe_n(&self) -> Option<bool> {
        Some(self.mwe_n())
    }
    #[inline]
    fn ga_memory_pins(&self) -> Option<(bool, bool)> {
        Some((self.romen_n(), self.ramrd_n()))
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
        // (the chip has no reset of its sequencer: see `ga::RESET_CLOCK`)
        self.align(RESET_PERIOD);
        if let Some(plus) = self.plus_mut() {
            plus.video.reset();
        }
    }
    #[inline]
    fn ga_clock_alone(&mut self) {
        self.clock();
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

/// TRANSITION: the older automaton, with the chip of the schematic in it when fitted.
impl GaLike for GateArray {
    #[inline]
    fn ga_period(&self) -> u8 {
        self.period()
    }
    #[inline]
    fn ga_cclk(&self) -> bool {
        self.get_pin(GateArrayPin::CCLK)
    }
    #[inline]
    fn ga_phi(&self) -> bool {
        self.get_pin(GateArrayPin::NCPU)
    }
    #[inline]
    fn ga_ready(&self) -> bool {
        self.get_pin(GateArrayPin::READY)
    }
    #[inline]
    fn ga_int_n(&self) -> bool {
        self.get_pin(GateArrayPin::INTERRUPT)
    }
    #[inline]
    fn ga_mwe_n(&self) -> Option<bool> {
        self.schematic().map(|chip| chip.mwe_n())
    }
    #[inline]
    fn ga_memory_pins(&self) -> Option<(bool, bool)> {
        self.schematic_memory_pins()
    }
    #[inline]
    fn ga_roms_paged(&self) -> (bool, bool) {
        (
            self.lower_rom_pagging().is_enabled(),
            self.upper_rom_pagging().is_enabled(),
        )
    }
    fn ga_load_roms_paged(&mut self, lower: Option<bool>, upper: Option<bool>) {
        let flag = |on: bool| {
            if on {
                crate::memory::Flag::Enable
            } else {
                crate::memory::Flag::Disable
            }
        };
        if let Some(lower) = lower {
            self.force_lower_rom_pagging(flag(lower));
        }
        if let Some(upper) = upper {
            self.force_upper_rom_pagging(flag(upper));
        }
    }
    #[inline]
    fn ga_rgb_levels(&self) -> RgbLevels {
        self.rgb()
    }
    #[inline]
    fn ga_monitor_sync(&self) -> (bool, bool) {
        let sync = self.sync();
        (sync.hsync, sync.vsync)
    }
    #[inline]
    fn ga_palette(&self) -> [u8; 17] {
        self.palette().map(|ink| ink.hardware_number() & 0x1f)
    }
    #[inline]
    fn ga_inks(&self) -> [Ink; 17] {
        *self.palette()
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
        self.r52()
    }
    #[inline]
    fn ga_mode(&self) -> u8 {
        self.active_video_mode() as u8
    }
    #[inline]
    fn ga_next_mode(&self) -> u8 {
        self.next_video_mode() as u8
    }
    #[inline]
    fn ga_load_register(&mut self, d: u8) {
        self.load_register(d)
    }
    #[inline]
    fn ga_load_r52(&mut self, count: u8) {
        self.set_r52(count)
    }
    #[inline]
    fn ga_type(&self) -> GateArrayType {
        self.gate_array_type()
    }
    #[inline]
    fn ga_plus(&self) -> Option<&AsicVideo> {
        self.plus()
    }
    #[inline]
    fn ga_plus_mut(&mut self) -> Option<&mut AsicVideo> {
        self.plus_mut()
    }
    #[inline]
    fn ga_reset(&mut self) {
        Chip::reset(self)
    }
    #[inline]
    fn ga_clock_alone(&mut self) {
        self.clock_alone()
    }
    #[inline]
    fn ga_align(&mut self, period: u8) {
        self.align_to_period(period)
    }
    #[inline]
    fn ga_video(&self) -> bool {
        self.video()
    }
    #[inline]
    fn ga_set_video(&mut self, on: bool) {
        self.set_video(on)
    }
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
                    fn ga_cclk(&self) -> bool;
                    fn ga_phi(&self) -> bool;
                    fn ga_ready(&self) -> bool;
                    fn ga_int_n(&self) -> bool;
                    fn ga_mwe_n(&self) -> Option<bool>;
                    fn ga_memory_pins(&self) -> Option<(bool, bool)>;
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
    /// The Gate Array.
    type Ga: GaLike;
    /// The CRTC's chip.
    type Crtc: CrtcChip;
    /// The CRTC and the Gate Array are one chip (CRTC 3 and 4).
    const IS_ASIC: bool;
    /// The CPC+'s ASIC.
    const IS_PLUS: bool = false;

    fn ga(&self) -> &Self::Ga;
    fn ga_mut(&mut self) -> &mut Self::Ga;
    fn crtc(&self) -> &Crtc<Self::Crtc>;
    fn crtc_mut(&mut self) -> &mut Crtc<Self::Crtc>;

    /// The part with a CRTC of this type (the ASICs have theirs).
    fn for_crtc(crtc_type: CrtcType) -> Self;

    /// TRANSITION: the older automaton and its CRTC, on [`Legacy`] only (a constant `None`
    /// elsewhere: what the board does with them is compiled out of the other boards).
    #[inline]
    fn legacy(&self) -> Option<(&GateArray, &Crtc)> {
        None
    }
    #[inline]
    fn legacy_mut(&mut self) -> Option<(&mut GateArray, &mut Crtc)> {
        None
    }

    /// The Gate Array of the schematic clocks the board (on [`Legacy`]: when fitted).
    #[inline]
    fn schematic(&self) -> bool {
        true
    }

    /// The video RAM's strobe on the last tick: `Some` when /CAS fell for a video byte, with
    /// the bit 0 of the byte's address (CCLK).
    fn video_fetch(&self) -> Option<bool>;

    /// One period of the Gate Array of the schematic: `cpu` holds the Z80's lines (its CRTC
    /// lines are taken here from the CRTC's pins, whatever `cpu` says of them), `video` the
    /// byte the video RAM presents (see [`Ga::tick`]).
    fn clock_ga(&mut self, cpu: Pins, video: u8);

    /// The CPC+'s ASIC raises its raster interrupt (see `asic::Asic::microsecond`).
    #[inline]
    fn raise_raster_interrupt(&mut self) {}

    /// PRI is set to a line on the CPC+ (see `ga40010::Ga::cancel_r52_interrupt`).
    #[inline]
    fn cancel_r52_interrupt(&mut self) {}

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
        fn clock_ga(&mut self, cpu: Pins, video: u8) {
            tick_ga(&mut self.ga, &self.crtc, cpu, video);
        }
    };
}

/// One period of a Gate Array of the schematic, its CRTC lines from the CRTC's pins.
#[inline]
pub fn tick_ga<K: GaKind, C: CrtcChip>(
    ga: &mut Ga<K>,
    crtc: &Crtc<C>,
    mut cpu: Pins,
    video: u8,
) -> Clocked {
    cpu.hsync = crtc.get_pin(CrtcPin::HS);
    cpu.vsync = crtc.get_pin(CrtcPin::VS);
    cpu.dispen = crtc.get_pin(CrtcPin::DE);
    ga.tick(cpu, video)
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
        let mut crtc = Crtc::with_chip(chip);
        crtc.set_real_clock(true);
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
    const IS_ASIC: bool = false;
    parts!();

    fn for_crtc(crtc_type: CrtcType) -> Self {
        Self::with_crtc(C::of_type(crtc_type))
    }
}

/// The VSYNC an ASIC sends the monitor: its Gate Array's, gated by its CRTC's (ACCC: the ASICs'
/// C-VSYNC needs the CRTC's VSYNC). A wire inside the chip.
#[inline]
fn asic_sync<K: GaKind>(ga: &Ga<K>, crtc: &Crtc<Asic>) -> Sync {
    let (hsync, vsync) = ga.monitor_sync();
    Sync {
        hsync,
        vsync: vsync && crtc.get_pin(CrtcPin::VS),
    }
}

/// The ASIC of the cost-down CPC: the CRTC called 4 and a Gate Array, one chip.
#[derive(Debug, serde::Serialize, serde::Deserialize)]
pub struct CostDownAsic {
    pub ga: Ga<CostDownAsicGa>,
    pub crtc: Crtc<Asic>,
}

impl Default for CostDownAsic {
    fn default() -> Self {
        let mut crtc = Crtc::with_chip(Asic::new(CrtcType::Crtc4));
        crtc.set_real_clock(true);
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
    const IS_ASIC: bool = true;
    parts!();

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
/// is, a wire inside the chip ([`VideoChips::clock_ga`]).
#[derive(Debug, serde::Serialize, serde::Deserialize)]
pub struct PlusAsic {
    pub ga: Ga<PlusAsicGa>,
    pub crtc: Crtc<Asic>,
}

impl Default for PlusAsic {
    fn default() -> Self {
        let mut crtc = Crtc::with_chip(Asic::new(CrtcType::Crtc3));
        crtc.set_real_clock(true);
        Self {
            ga: fresh_ga(),
            crtc,
        }
    }
}

forward_to_chips!(PlusAsic);

impl VideoChips for PlusAsic {
    type Ga = Ga<PlusAsicGa>;
    type Crtc = Asic;
    const IS_ASIC: bool = true;
    const IS_PLUS: bool = true;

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

    #[inline]
    fn clock_ga(&mut self, cpu: Pins, video: u8) {
        // (inside the ASIC: whether the CRTC's HSYNC ends with the line, for the interrupt)
        let with_line = self.crtc.hsync_ends_with_line();
        if let Some(plus) = self.ga.plus_mut() {
            plus.hsync_ends_with_line = with_line;
        }
        tick_ga(&mut self.ga, &self.crtc, cpu, video);
        // (inside the ASIC: the sprites are placed on the CRTC's counters, "Extra CPC Plus
        // Hardware Information")
        if let Some(second) = self.ga.video_fetch() {
            let c = self.crtc.counters();
            if let Some(plus) = self.ga.plus_mut() {
                plus.fetched(AsicVideo::beam_position(c.hcc, second, c.vcc, c.vlc));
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

    fn for_crtc(_crtc_type: CrtcType) -> Self {
        Self::default()
    }

    #[inline]
    fn sync(&self) -> Sync {
        asic_sync(&self.ga, &self.crtc)
    }
}

/// TRANSITION: the older pair, the `GateArray` of `ga.rs` (its automaton, and the chip of the
/// schematic inside it when fitted) and a CRTC of any type, boxed: `BEMU_GA40010=0` runs every
/// board on it, to compare.
///
/// (its fields in the order the board had them: a saved state's bytes are the same)
#[derive(Debug, Default, serde::Serialize, serde::Deserialize)]
pub struct Legacy {
    pub crtc: Crtc,
    pub ga: GateArray,
}

forward_to_chips!(Legacy);

impl VideoChips for Legacy {
    type Ga = GateArray;
    type Crtc = Box<dyn CrtcChip>;
    // (the board asks the CRTC and the Gate Array which they are)
    const IS_ASIC: bool = false;

    #[inline]
    fn ga(&self) -> &GateArray {
        &self.ga
    }
    #[inline]
    fn ga_mut(&mut self) -> &mut GateArray {
        &mut self.ga
    }
    #[inline]
    fn crtc(&self) -> &Crtc {
        &self.crtc
    }
    #[inline]
    fn crtc_mut(&mut self) -> &mut Crtc {
        &mut self.crtc
    }

    fn for_crtc(crtc_type: CrtcType) -> Self {
        Self {
            crtc: crtc_type.into(),
            ga: GateArray::default(),
        }
    }

    #[inline]
    fn legacy(&self) -> Option<(&GateArray, &Crtc)> {
        Some((&self.ga, &self.crtc))
    }
    #[inline]
    fn legacy_mut(&mut self) -> Option<(&mut GateArray, &mut Crtc)> {
        Some((&mut self.ga, &mut self.crtc))
    }

    #[inline]
    fn schematic(&self) -> bool {
        self.ga.schematic().is_some()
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
    fn video_fetch(&self) -> Option<bool> {
        self.ga.schematic_fetch()
    }

    #[inline]
    fn clock_ga(&mut self, mut cpu: Pins, video: u8) {
        // (the CRTC's own pins: the Gate Array's copies are only refreshed after, a tick too
        // late for this period)
        cpu.hsync = self.crtc.get_pin(CrtcPin::HS);
        cpu.vsync = self.crtc.get_pin(CrtcPin::VS);
        cpu.dispen = self.crtc.get_pin(CrtcPin::DE);
        self.ga.clock_schematic(cpu, video);
    }

    /// (the older automaton gates the ASICs' VSYNC itself, see `GateArray::fit_kind`)
    #[inline]
    fn sync(&self) -> Sync {
        self.ga.sync()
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
    /// TRANSITION: the older Gate Array runs every model (with `BEMU_GA40010=0`).
    impl<M: CpcVariant> Mounts<Legacy> for M {}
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
        assert_eq!(Legacy::for_crtc(CrtcType::Crtc2).crtc_type(), CrtcType::Crtc2);
        const {
            assert!(!Discrete40010::<Crtc0>::IS_ASIC && CostDownAsic::IS_ASIC && PlusAsic::IS_PLUS)
        };
    }

    #[test]
    fn the_gate_array_takes_its_crtc_lines_from_the_crtc_pins() {
        let mut part = CostDownAsic::default();
        part.crtc.set_pin(CrtcPin::HS, true);
        // whatever the board passes for them
        part.clock_ga(Pins::default(), 0);
        assert!(part.ga.pins_given().hsync);
        part.crtc.set_pin(CrtcPin::HS, false);
        part.clock_ga(
            Pins {
                hsync: true,
                ..Pins::default()
            },
            0,
        );
        assert!(!part.ga.pins_given().hsync);
    }

    #[test]
    fn a_part_keeps_its_chips_through_a_snapshot() {
        let part = Discrete40010::<Crtc1>::with_crtc(Crtc1::new(true));
        let bytes = postcard::to_stdvec(&part).unwrap();
        let back: Discrete40010<Crtc1> = postcard::from_bytes(&bytes).unwrap();
        assert_eq!(back.crtc_type(), CrtcType::Crtc1B);
        assert_eq!(back.ga, part.ga);
    }

    #[test]
    fn the_registers_read_the_same_on_both_gate_arrays() {
        let mut new = Discrete40010::<Crtc0>::default();
        let mut old = Legacy::default();
        old.ga.set_schematic(true);
        // (the older automaton starts its inks on black, the chip on colour 0: the firmware
        // sets them all)
        for pen in 0..17u8 {
            for d in [if pen == 16 { 0x10 } else { pen }, 0x40 | (pen + 3)] {
                new.ga_load_register(d);
                old.ga_load_register(d);
            }
        }
        for d in [0x03, 0x40 | 0x0a, 0x10, 0x40 | 0x14, 0x80 | 0x08 | 0x02, 0x05] {
            new.ga_load_register(d);
            old.ga_load_register(d);
        }
        new.ga_load_r52(17);
        old.ga_load_r52(17);
        // (the older automaton keeps inks: a duplicate colour number reads as its primary one)
        assert_eq!(new.ga_inks(), old.ga_inks());
        assert_eq!(new.ga_selected_pen(), old.ga_selected_pen());
        assert_eq!(new.ga_rmr(), old.ga_rmr());
        assert_eq!(new.ga_r52(), old.ga_r52());
        assert_eq!(new.ga_roms_paged(), old.ga_roms_paged());
        assert_eq!(new.ga_mode(), 2);
        // and a fresh board's sequencer stands where the older one's does
        assert_eq!(new.ga_period(), Legacy::default().ga_period());
    }
}
