//! The 6845-family CRTCs of the CPC (ACCC numbering 0 to 4).
//!
//! `core.rs` holds what every chip has (counters, registers, pins, video pointers), `model.rs`
//! the [`CrtcChip`] trait, and each chip its own state and behaviour: `type0.rs` (HD6845S),
//! `type1.rs` (UM6845R), `type2.rs` (MC6845) and `asic.rs` (CRTC 3 and 4). [`Crtc`] runs the
//! character clock and calls the chip where they differ.
//!
//! CRTC and Gate Array emulation based on the specifications of the Amstrad CPC CRTC Compendium,
//! by Longshot (CC BY-NC-ND 4.0).

mod asic;
mod core;
mod model;
mod type0;
mod type1;
mod type2;

pub use self::core::Core;
pub use asic::Asic;
pub use type0::Crtc0;
pub use type1::Crtc1;
pub use type2::Crtc2;
use model::PreviousRegisters;
pub use model::{setting, CrtcChip, CrtcType, DisplaySkew, ReadContext, Registers, NB_REGISTERS};

use std::ops::{Deref, DerefMut};

use bemu_base::chip::*;
use bemu_base::shortcut::Shortcuts;

#[allow(non_camel_case_types)]
#[derive(Copy, Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
#[repr(u64)]
pub enum CrtcPin {
    D0 = 1 << 0,
    D1 = 1 << 1,
    D2 = 1 << 2,
    D3 = 1 << 3,
    D4 = 1 << 4,
    D5 = 1 << 5,
    D6 = 1 << 6,
    D7 = 1 << 7,

    /// Register select (A8)
    RS = 1 << 8,
    /// Chip Select (14)
    CS = 1 << 9,
    /// Read Write (A9)
    RW = 1 << 10,
    /// Enable the CRTC
    EN = 1 << 11,

    /// Vertical Sync
    VS = 1 << 12,
    /// Horizontal Sync
    HS = 1 << 13,

    /// Display Enable
    DE = 1 << 14,

    /// Clock
    CCLK = 1 << 15,

    /// Reset
    RESET = 1 << 16,

    MA13 = 1 << 17,
    MA12 = 1 << 18,
    MA11 = 1 << 19,
    MA10 = 1 << 20,
    MA9 = 1 << 21,
    MA8 = 1 << 22,
    MA7 = 1 << 23,
    MA6 = 1 << 24,
    MA5 = 1 << 25,
    MA4 = 1 << 26,
    MA3 = 1 << 27,
    MA2 = 1 << 28,
    MA1 = 1 << 29,
    MA0 = 1 << 30,

    RA0 = 1 << 31,
    RA1 = 1 << 32,
    RA2 = 1 << 33,
    RA3 = 1 << 34,
    RA4 = 1 << 35,

    /// The cursor output (on the CPC it only goes to the expansion port).
    CURSOR = 1 << 36,

    /// The level of the HS pin where the clock of the Gate Array finds it, at the end of the tick
    /// (no other pin of the chip: HS has a level a tick, and a CRTC 2's falls in the middle of
    /// one, see `CrtcChip::hs_falls_in_mid_tick`).
    HS_AT_CLOCK = 1 << 37,
}

impl From<CrtcPin> for u64 {
    fn from(val: CrtcPin) -> Self {
        val as u64
    }
}

const CRTC_PIN_DATA_BUS: [CrtcPin; 8] = [
    CrtcPin::D7,
    CrtcPin::D6,
    CrtcPin::D5,
    CrtcPin::D4,
    CrtcPin::D3,
    CrtcPin::D2,
    CrtcPin::D1,
    CrtcPin::D0,
];

const CRTC_PIN_ADDRESS_BUS: [CrtcPin; 16] = [
    CrtcPin::MA13,
    CrtcPin::MA12,
    CrtcPin::RA2,
    CrtcPin::RA1,
    CrtcPin::RA0,
    CrtcPin::MA9,
    CrtcPin::MA8,
    CrtcPin::MA7,
    CrtcPin::MA6,
    CrtcPin::MA5,
    CrtcPin::MA4,
    CrtcPin::MA3,
    CrtcPin::MA2,
    CrtcPin::MA1,
    CrtcPin::MA0,
    CrtcPin::CCLK,
];

/// Where MA13-MA0 (fourteen pins in a row, MA13 the lowest) and RA0-RA4 (five, RA0 the lowest)
/// are in the pin word: see [`Crtc::set_address_on_pins`].
const MA13_SHIFT: u32 = (CrtcPin::MA13 as u64).trailing_zeros();
const RA0_SHIFT: u32 = (CrtcPin::RA0 as u64).trailing_zeros();
const ADDRESS_PINS: u64 = 0x3fff << MA13_SHIFT | 0x1f << RA0_SHIFT;
const _: () = assert!(
    CrtcPin::MA0 as u64 == 1 << (MA13_SHIFT + 13)
        && CrtcPin::RA4 as u64 == 1 << (RA0_SHIFT + 4)
        && CrtcPin::D7 as u64 == 0x80
);

/// R0 values up to this one do not end the line when written on C0=R0 (see `do_write_register`).
const R0_SHORT_LINE: u8 = 4;
/// A raise written on C0=R0 ends the line, whatever its size, up to this R0 (Overflow's Hi-Tech preview
/// writes R0=63 on the last character of its R0=7 lines: AMSpiriT and CPCEC wrap there, as it did
/// not here, and the band entered 7 us out of phase; empirical, like the rule above it).
const R0_SHORT_LINE_ENDS: u8 = 8;
/// The tick of the character at which an OUT (C),r8 reaches the CRTC (an OUTI is on tick 0).
const R0_OUT_PHASE_TICKS: u8 = 4;
/// An R0 raised by this much or more on C0=R0 is taken (R0SIDE: 41 -> 61), a smaller one still ends the line
/// (Overflow: 60 -> 63, 13 -> 24).
const R0_RAISE_TAKEN: u16 = 16;

/// A CRTC: the shared 6845 machinery ([`Core`]) driven at each character clock, and the chip
/// ([`CrtcChip`]: `type0.rs`, `type1.rs`, `type2.rs`, `asic.rs`) called wherever the chips
/// differ. Reads through [`Core`] (counters, sync states) work on it directly.
#[derive(Debug, serde::Serialize, serde::Deserialize)]
#[serde(bound(
    serialize = "C: serde::Serialize",
    deserialize = "C: serde::de::DeserializeOwned"
))]
pub struct Crtc<C: CrtcChip = Box<dyn CrtcChip>> {
    core: Core,
    chip: C,
    /// A write may be waiting in the chip (see [`CrtcChip::queue_write`]): its queue is only
    /// looked at then, not through a virtual call on every tick
    writes_queued: bool,
}

impl<C: CrtcChip> Deref for Crtc<C> {
    type Target = Core;

    fn deref(&self) -> &Core {
        &self.core
    }
}

impl<C: CrtcChip> DerefMut for Crtc<C> {
    fn deref_mut(&mut self) -> &mut Core {
        &mut self.core
    }
}

impl Default for Crtc {
    fn default() -> Self {
        Crtc::from(CrtcType::default())
    }
}

impl From<&CrtcType> for Crtc {
    fn from(from: &CrtcType) -> Self {
        Crtc::from(*from)
    }
}

impl From<CrtcType> for Crtc {
    fn from(from: CrtcType) -> Self {
        Crtc::with_chip(from.new_chip())
    }
}

impl<C: CrtcChip> Crtc<C> {
    /// A CRTC with this chip, in its power-on state.
    pub fn with_chip(chip: C) -> Self {
        let mut crtc = Crtc {
            core: Core::default(),
            chip,
            writes_queued: false,
        };
        crtc.reset();
        crtc
    }
}

impl CrtcType {
    /// A chip of this type, in its power-on state.
    pub fn new_chip(self) -> Box<dyn CrtcChip> {
        match self {
            CrtcType::Crtc0 => Box::new(type0::Crtc0::new()),
            CrtcType::Crtc1A => Box::new(type1::Crtc1::new(false)),
            CrtcType::Crtc1B => Box::new(type1::Crtc1::new(true)),
            CrtcType::Crtc2 => Box::new(type2::Crtc2::default()),
            CrtcType::Crtc3 | CrtcType::Crtc4 => Box::new(asic::Asic::new(self)),
        }
    }
}

impl<C: CrtcChip> Crtc<C> {
    pub fn r0(&self) -> u8 {
        self.regs[0]
    }
    pub fn r1(&self) -> u8 {
        self.regs[1]
    }
    pub fn r2(&self) -> u8 {
        self.regs[2]
    }
    pub fn r3(&self) -> u8 {
        self.regs[3]
    }
    pub fn r4(&self) -> u8 {
        self.regs[4]
    }
    pub fn r5(&self) -> u8 {
        self.regs[5]
    }
    pub fn r6(&self) -> u8 {
        self.regs[6]
    }
    pub fn r7(&self) -> u8 {
        self.regs[7]
    }
    pub fn r8(&self) -> u8 {
        self.regs[8]
    }
    pub fn r9(&self) -> u8 {
        self.regs[9]
    }
    pub fn r10(&self) -> u8 {
        self.regs[10]
    }
    pub fn r11(&self) -> u8 {
        self.regs[11]
    }
    pub fn r12(&self) -> u8 {
        self.regs[12]
    }
    pub fn r13(&self) -> u8 {
        self.regs[13]
    }
    pub fn r14(&self) -> u8 {
        self.regs[14]
    }
    pub fn r16(&self) -> u8 {
        self.regs[16]
    }
    pub fn ar(&self) -> u8 {
        self.ar
    }

    /// Which chip this is.
    pub fn crtc_type(&self) -> CrtcType {
        self.chip.crtc_type()
    }

    /// Become `variant` of the same chip (CRTC 1A and 1B), its whole state kept; false, and
    /// nothing changed, when `variant` is another chip.
    pub fn become_variant(&mut self, variant: CrtcType) -> bool {
        self.chip.become_variant(variant)
    }

    /// The chip's name (HD6845S, UM6845R...).
    pub fn chip_name(&self) -> &'static str {
        self.chip.name()
    }
}

impl<C: CrtcChip> Crtc<C> {
    /// Execute the CRTC register selection
    pub(crate) fn select_crtc_register(&mut self) {
        let reg = self.get_data_from_pins();
        self.core.ar = reg & 0b11111;
    }

    /// Execute the CRTC register write (the ASICs take it later, see `asic.rs`).
    pub(crate) fn write_crtc_register(&mut self) {
        let val = self.get_data_from_pins();
        let r = self.core.ar;
        if self.is_register_writable(r) {
            let fresh = self.core.write_held_ticks <= self.fresh_write_ticks();
            if self.chip.queue_write(r, val, fresh) {
                self.writes_queued = true;
            } else {
                self.do_write_register(r, val);
            }
        }
    }

    /// Execute the CRTC register status (read of &BE00): what the data bus
    /// carries is the chip's business.
    pub fn status_register(&mut self) {
        let data = self.chip.read_status(&Self::read_context(&mut self.core));
        self.set_data_on_pins(data);
    }

    /// Execute the CRTC register read (read of &BF00).
    pub(crate) fn read_crtc_register(&mut self) {
        let data = self.chip.read_register(&Self::read_context(&mut self.core));
        if matches!(self.core.ar & 0x1f, 16 | 17) {
            self.core.light_pen_read = true;
        }
        self.set_data_on_pins(data);
    }

    /// The data outputs follow the pins at once (a 6845's are not clocked): while the chip is
    /// selected for a read (see [`Chip::driven_pins`]), the selected register, or the status
    /// with RS low. The board calls it once it has set the pins. A read's side effects (the
    /// light pen's flag, the noise of a floating read) are the clock edge's, see
    /// `execute_tick`: none here, the noise is taken as it is.
    pub fn settle_data_pins(&mut self) {
        if self.drives(CrtcPin::D0) {
            let context = Self::context(&self.core);
            let data = if self.get_pin(CrtcPin::RS) {
                self.chip.read_register(&context)
            } else {
                self.chip.read_status(&context)
            };
            self.set_data_on_pins(data);
        }
    }

    /// The byte the data bus reads while the chip's pins show its register file written
    /// (selected, RS high, R/W low) and *nothing drives the bus*, if it is not the board's
    /// floating one (`CrtcChip::left_on_the_bus_when_written`: the CRTC 1). The chip does not
    /// drive its data pins then (see `driven_pins`): a Z80 that writes wins, and this byte only
    /// shows in an IN from the write port, which the 6845 cannot tell from an OUT.
    #[inline(always)]
    pub fn bus_when_written(&self) -> Option<u8> {
        (!self.get_pin(CrtcPin::CS)
            && !self.get_pin(CrtcPin::EN)
            && self.get_pin(CrtcPin::RS)
            && !self.get_pin(CrtcPin::RW))
        .then(|| self.chip.left_on_the_bus_when_written())
        .flatten()
    }

    /// Whether the chip's data outputs win against the Z80's when both drive the bus (an OUT
    /// to a port that also selects the chip for a read): the lines are then ANDed. A property
    /// of the part's output stage (see `CrtcChip::drives_bus_in_a_write`).
    pub fn pulls_the_bus_against_the_z80(&self) -> bool {
        self.chip.drives_bus_in_a_write()
    }

    /// What a register read may depend on. Advances the noise source, as a
    /// floating bus would return something different each time.
    fn read_context(core: &mut Core) -> ReadContext<'_> {
        // xorshift32
        core.noise ^= core.noise << 13;
        core.noise ^= core.noise >> 17;
        core.noise ^= core.noise << 5;
        Self::context(core)
    }

    /// What a register read may depend on, the noise as it is.
    fn context(core: &Core) -> ReadContext<'_> {
        ReadContext {
            registers: &core.regs,
            selected: core.ar,
            vertical_border: core.vertical_border,
            status_border_r6: core.status_border_r6,
            noise: core.noise & 1 != 0,
            c0: core.hcc,
            c4: core.vcc.value(),
            c9: core.vlc.value(),
            in_vertical_adjust: core.in_vertical_adjust,
            adjust_lines: core.vtac,
            vsync_line: core.vsync_running.then_some(core.vsc),
            vma: core.crtc_vma,
            vma_prime: core.crtc_vma_prime,
            fields: core.fields,
            frames: core.frames,
            light_pen_full: !core.light_pen_read,
        }
    }

    /// Whether register `r` can be written on this CRTC (R0-R15; R16/R17
    /// are the read-only light pen).
    pub(crate) fn is_register_writable(&self, r: u8) -> bool {
        r <= 15
    }

    /// Store `v` in register `r`, keeping only the bits this chip has, with the side effects of
    /// the write. Registers that don't exist are ignored.
    pub fn do_write_register(&mut self, r: u8, v: u8) {
        {
            use std::sync::OnceLock;
            static TRACE: OnceLock<bool> = OnceLock::new();
            if *TRACE.get_or_init(|| std::env::var("BEMU_TRACE_REG").is_ok()) {
                eprintln!(
                    "W R{r}<-{v} C0={} C4={} C9={} ph={} hs={} hsc={}",
                    self.hcc,
                    self.vcc.value(),
                    self.vlc.value(),
                    self.core.phase_ticks,
                    self.core.hsync(),
                    self.core.hsc
                );
            }
        }
        let (hcc, vcc, vlc) = (self.core.hcc, self.core.vcc.value(), self.core.vlc.value());
        if let Some(log) = self.core.write_log.as_mut() {
            log.push((hcc, vcc, vlc, r, v));
        }
        if !self.chip.accepts_write(&self.core, r) {
            return;
        }
        let mask = self.chip.write_mask(r);
        let previous = PreviousRegisters {
            r0: self.core.regs[0],
            r3l: self.core.regs[3] & 0x0f,
            r4: self.core.regs[4],
            r5: self.core.regs[5],
            r8: self.core.regs[8],
            r9: self.core.regs[9],
        };
        if r == 0 && self.chip.r0_lowered_on_c0_ends_line() {
            // An R0 written by an OUT (C),r8 (on the quarter of a microsecond after the character's
            // start) during the character C0=R0 itself ends the line there (Overflow's R0=110 -> 63
            // on C0=110, 60 -> 63 on C0=60, 13 -> 24 on C0=13). FITTED on two demos against AMSpiriT
            // Lite and CPCSyntaxError, which do not take these writes on that character but one
            // later (the demo's code is about a microsecond off the CRTC here, the cause is not
            // found): lines of 5 characters or less are left alone (Madness' R0=4 -> 58 makes lines
            // of 59 characters), and an OUTI (on the edge) enlarges the line (Shaker B6 A, ACCC 13.6.1).
            // A raise written on that character is not an end: it is taken, the line goes on (R0SIDE's
            // S rows, AMSpiriT: the alternating E.E.E come from these raises landing on C0=R0).
            let old = self.core.regs[0];
            self.core.r0_ends_line = self.core.hcc == old
                && old > R0_SHORT_LINE
                && self.core.phase_ticks == R0_OUT_PHASE_TICKS
                && (u16::from(v & mask) < u16::from(old) + R0_RAISE_TAKEN || old <= R0_SHORT_LINE_ENDS);
            self.core.r0_ends_at = old;
        } else if r == 0
            && self.chip.r0_on_its_end_edge_ends_line()
            && self.core.due_write_fresh
            && self.core.hcc == self.core.regs[0]
        {
            self.core.r0_ends_line = true;
            self.core.r0_ends_at = self.core.regs[0];
        }
        self.chip.before_write(&mut self.core, r, v & mask);
        if let Some(register) = self.core.regs.get_mut(usize::from(r)) {
            *register = v & mask;
        }
        self.chip.register_written(&mut self.core, r, previous);

        // ACCC 19.2.1: the BORDER ON function (R8 skew 3) and its end are considered at once, not
        // on the next character: the display stops or comes back where the OUT lands, half a
        // character (8 mode 2 pixels) before or after the edge the character clock would give.
        // Borderline (Pulpo Corrosivo) builds its letters with R8=#30/#00 every 4 us: lines
        // started one character early and an 8 pixel strip of the wrong palette at each edge.
        // ACCC 18.2.3: so is R6 on a CRTC 1, wherever C0 stands (Shaker AP J).
        if r == 8 || (r == 6 && self.chip.shows_r6_at_once()) {
            let before = self.chip.display_skew(previous.r8);
            let now = self.chip.display_skew(self.core.regs[8]);
            if r == 6 || before != now {
                let horizontal_border = self.core.horizontal_border(now);
                let vertical_border = self.chip.border_r6(&mut self.core);
                self.core
                    .set_display(!(horizontal_border || vertical_border));
            }
        }

        // R3.JIT, ACCC §14.5.4: R3l written (by an OUT(C),r8, on CRTC
        // 0, 1 and 2) with exactly the running C3l, while it was above it,
        // stops the HSYNC at once instead of letting the 4-bit counter wrap.
        // On CRTC 1 so does R3l=0, whatever C3l (ACCC §14.5.2; Shaker AY A).
        if r == 3 && self.core.hsync() {
            let new_r3l = self.core.regs[3] & 0x0f;
            // (a 0 that stands for 16, CRTC 2, is not reached: the pulse that just started
            // runs its 16 characters, Shaker BI A on the real CPC)
            let jit = self.chip.supports_r3_jit()
                && new_r3l == self.core.hsc
                && previous.r3l > self.core.hsc
                && !(new_r3l == 0 && self.chip.hsync_width(0).is_some());
            let cancelled = new_r3l == 0 && self.chip.zero_r3_cancels_running_hsync();
            if jit || cancelled {
                self.core.stop_hsync();
            }
        }
        // ACCC §15.3.3, CRTC 0: two HSYNCs do not chain when C0=R2 comes back on the character
        // the first one ends, unless R3l is rewritten there: a new HSYNC then starts without C3l
        // being zeroed, part-way through the character like an R2.JIT one, and lasts until C3l
        // reaches the new R3l (Shaker DH A2-A8 on the real CPC: R0=7, R2=6, R3=8 then #0B-#0E
        // on C0=6, a second black run of 3 to 6 characters).
        if r == 3
            && !self.core.hsync()
            && self.core.regs[3] & 0x0f != previous.r3l
            && self.chip.r3_write_restarts_hsync(&self.core)
        {
            let core = &mut self.core;
            core.start_hsync();
        }
        // ACCC §17.5: R1=0 written after C0=0 is too late for this line
        if r == 1
            && self.core.regs[1] == 0
            && (self.core.hcc > 0 || !self.chip.acknowledges_r1_zero_on_c0_zero())
        {
            self.core.r1_zero_late = true;
        }
        // ACCC §17.3: "the condition C0=R1 is considered immediately on a
        // line", and it can be met several times in one line by reprogramming
        // R1: the video pointer is updated (on the last scan line of the
        // row) and the BORDER starts at once.
        if r == 1 && self.chip.compares_r1_at_write() && self.core.hcc == self.core.regs[1] {
            self.chip.r1_reached(&mut self.core);
            self.core.border_history[0] = true;
            self.core.r1_latch = true;
            if let DisplaySkew::Delayed(chars) = self.chip.display_skew(self.core.regs[8]) {
                if self.core.border_history[usize::from(chars)] {
                    self.core.set_display(false);
                }
            }
        }
        // R2.JIT, ACCC §14.7.1: "if the update of R2 occurs while C0=R2
        // (during the 3rd usec of an OUT(C),r8) then the CRTC sends the HSYNC
        // signal later to the Gate Array". The compare of C0 with R2 already
        // went by at the start of this character; the HSYNC it would have
        // raised starts now, part-way through it.
        if r == 2
            && self.chip.supports_r2_jit()
            && self.core.hcc == self.core.regs[2]
            && !self.core.hsync()
            && self.hsync_width().is_some()
        {
            let core = &mut self.core;
            core.hsc = 0;
            core.start_hsync();
            core.hdc = 0;
            // (the pin rises part-way through the character: the Gate Array samples it on its
            // own clock, see `ga40010`)
        }
    }

    /// One tick of the board's clock (every tick, before the chip runs): the chip counts the
    /// ticks since its CCLK pin last fell (its character starts there, see `Activable`), its
    /// phase inside the character. It has no pin telling
    /// it more: the count is the time elapsed since its own clock edge, which a real chip lives
    /// through (its write setup and hold, its HSYNC part-way through a character).
    pub fn clock_ticked(&mut self) {
        let phase = if self.is_activated() {
            0
        } else {
            self.core.phase_ticks.saturating_add(1)
        };
        self.set_phase_ticks(phase);
    }

    /// Whether a tick that is not the chip's character clock leaves it as it is but for its
    /// count of ticks and the levels behind its sync pins ([`Self::clock_ticked`] then only
    /// counts, and [`Self::drive_pins`] moves no pin): no register access (an I/O cycle of
    /// another chip is none: the chip is not selected) and none queued,
    /// each of its two sync pins at the level the chip decided and nothing on its way to them
    /// (the level has been there for as many ticks as the pin is late, see
    /// `CrtcChip::hs_output_delay_ticks`: the older steps of the lines are read by nothing),
    /// and a DE that does not move with the half of the character.
    ///
    /// SHORTCUT: only at the precision of a NOP, never on the ticks.
    #[inline(always)]
    pub fn shortcut_is_quiet(&self, permit: Shortcuts) -> bool {
        let core = &self.core;
        !self.writes_queued
            && (self.get_pin(CrtcPin::EN) || self.get_pin(CrtcPin::CS))
            && core.write_held_ticks == 0
            && !core.write_taken
            && self.shortcut_outputs_are_quiet(permit)
    }

    /// What [`Self::shortcut_is_quiet`] says of the outputs, whatever the Z80 does to the chip's
    /// registers: the sync pins at their levels, a DE that does not move with the half of the
    /// character.
    ///
    /// SHORTCUT: only at the precision of a NOP, never on the ticks.
    #[inline(always)]
    pub fn shortcut_outputs_are_quiet(&self, _permit: Shortcuts) -> bool {
        let core = &self.core;
        // (the steps of each line a tick still reads: the newest, to the one on the pin)
        let hs_steps = self.chip.hs_output_delay_ticks() + u8::from(self.chip.hs_falls_in_mid_tick());
        let hs_way = (2u8 << hs_steps) - 1;
        let vs_way = (2u8 << self.chip.vs_output_delay_ticks()) - 1;
        !core.hs_glitch
            && core.hs_line & hs_way == if core.hsync_on { hs_way } else { 0 }
            && core.vs_line & vs_way == if core.vs_on { vs_way } else { 0 }
            && !(core.display
                && (self.second_byte_is_border() || self.r6_conflict_first_byte_is_border()))
    }

    /// Whether the four ticks to come leave the sync outputs as they are and move the DE for a
    /// whole character or not at all, where the Z80 writes to the chip: the chip is ticked
    /// through them ([`Self::clock_ticked`] and its register access), but nothing else of the
    /// machine has to be. `register`: RS, `byte`: what is written; both are looked at until
    /// the chip has the write. `counts`: the chip counts a character in these ticks.
    ///
    /// Only a write to R2 or R3 moves a sync at once, and only where C0 or the HSYNC says so
    /// (see [`Self::do_write_register`]); R0 names the character whose second byte is border, R6
    /// the line whose first bytes are. An ASIC, which takes its writes on its character clock,
    /// for the next one, is not asked.
    ///
    /// SHORTCUT: only at the precision of a NOP, never on the ticks.
    #[inline(always)]
    pub fn shortcut_write_moves_no_sync(&self, permit: Shortcuts, register: bool, byte: u8, counts: bool) -> bool {
        // (a chip that takes a write anywhere in a character)
        const INSIDE_A_CHARACTER: u8 = 1;
        if self.writes_queued
            || !self.chip.samples_write_at(INSIDE_A_CHARACTER)
            || !self.shortcut_outputs_are_quiet(permit)
        {
            return false;
        }
        let core = &self.core;
        if core.write_taken || !register {
            return true;
        }
        let value = byte & self.chip.write_mask(core.ar.min(15));
        match core.ar {
            0 => !counts && core.hcc != value && core.hcc != core.regs[0],
            1 | 6 | 8 => !counts && core.hcc != core.regs[0] && core.vcc != 0,
            2 => !counts && core.hcc != value && !core.hsync(),
            3 => !counts && !core.hsync() && !self.chip.r3_write_restarts_hsync(core),
            _ => true,
        }
    }

    /// [`Self::clock_ticked`] for a chip that [`Self::shortcut_is_quiet`], on `ticks` ticks
    /// none of which is its character clock: so many more ticks in the character, and as
    /// many more steps of the levels behind its sync pins.
    ///
    /// SHORTCUT: only at the precision of a NOP, never on the ticks.
    #[inline(always)]
    pub fn shortcut_clock_ticked_quiet(&mut self, permit: Shortcuts, ticks: u8) {
        debug_assert!(ticks == 0 || self.shortcut_is_quiet(permit));
        self.core.phase_ticks = self.core.phase_ticks.saturating_add(ticks);
        self.core.shortcut_sync_lines_ticked(permit, ticks);
    }

    /// How many characters to come are plain: the chip only counts them (C0, the video address,
    /// the characters since the HSYNC), every output but the address as it is. It has to be a
    /// chip that [`Self::shortcut_is_quiet`], with nothing left to the next character by the
    /// last one ([`CrtcChip::waits_for_no_character`], a BORDER on its way through the skew):
    /// past the start of the line, where the chips decide what the line is, out of the HSYNC,
    /// and before the next of C0=R1, C0=R2 and C0=R0. Not in the interlace modes, which have
    /// more to do in the middle of a line.
    ///
    /// To be asked once a character has been counted, and again after a write of the Z80 to the
    /// chip has had its character.
    ///
    /// SHORTCUT: only at the precision of a NOP, never on the ticks.
    #[inline]
    pub fn shortcut_plain_characters(&self, permit: Shortcuts) -> u8 {
        /// The chips have made up their minds on the line once C0 has gone past it.
        const LINE_STARTED: u8 = 2;
        let core = &self.core;
        let c0 = core.hcc;
        let [r0, r1, r2] = [core.regs[0], core.regs[1], core.regs[2]];
        let settled = c0 > LINE_STARTED
            && c0 < r0
            && !core.hsync()
            && !core.r0_ends_line
            && !core.interlaced()
            && !core.ivm_lines
            && core.border_history == [core.r1_latch; 3]
            && self.chip.waits_for_no_character()
            && self.shortcut_is_quiet(permit);
        if !settled {
            return 0;
        }
        let before = |event: u8| if event > c0 { event - c0 - 1 } else { u8::MAX };
        before(r0).min(before(r1)).min(before(r2))
    }

    /// `characters` characters that are plain ([`Self::shortcut_plain_characters`]), the ticks
    /// between them included: the chip as its last one leaves it, on its tick.
    ///
    /// SHORTCUT: only at the precision of a NOP, never on the ticks.
    #[inline]
    pub fn shortcut_count_plain(&mut self, permit: Shortcuts, characters: u8) {
        debug_assert!((1..=self.shortcut_plain_characters(permit)).contains(&characters));
        let core = &mut self.core;
        core.hcc += characters;
        core.hdc = core.hdc.wrapping_add(characters);
        core.crtc_vma = core.crtc_vma.wrapping_add(u16::from(characters)) & 0x3fff;
        core.phase_ticks = 0;
        core.shortcut_sync_lines_ticked(permit, 16);
        self.set_address_on_pins();
        let cursor = self.cursor_shown();
        self.core.set_pin(CrtcPin::CURSOR, cursor);
    }

    /// Where in the character clock this tick falls: see [`Crtc::clock_ticked`] (tests set it
    /// directly).
    fn set_phase_ticks(&mut self, phase: u8) {
        self.core.phase_ticks = phase;
        self.core.next_tick();
        if self.get_pin(CrtcPin::CS) || self.get_pin(CrtcPin::EN) || self.get_pin(CrtcPin::RW) {
            self.core.write_taken = false;
            self.core.write_held_ticks = 0;
        } else {
            self.core.write_held_ticks = self.core.write_held_ticks.saturating_add(1);
        }
        if self.writes_queued {
            match self.chip.due_writes() {
                Some(due) => {
                    for (r, v, fresh) in due {
                        self.core.due_write_fresh = fresh;
                        self.do_write_register(r, v);
                        self.core.due_write_fresh = false;
                    }
                }
                None => self.writes_queued = false,
            }
        }
        self.drive_pins();
    }

    /// Whether a register write has been held long enough for the chip to have it: two ticks on a
    /// CRTC 0 and 2, at once on a CRTC 1 ([`CrtcChip::write_setup_ticks`]).
    ///
    /// On the tick before the character clock it is another matter: on a real CPC the IORQ of an
    /// OUTI falls 1 to 1.5 ticks before that clock, and the write counts for that character or not
    /// ([`CrtcChip::takes_edge_write_before_character`]; Shaker A4, "OUTI ON C0vs=#3c:01" on a
    /// real CRTC 0: it does not).
    ///
    /// (The character clock comes from the Gate Array, whose CCLK falls where the real one
    /// does: a tick and a half after the IORQ of an OUTI.)
    fn write_is_set_up(&self) -> bool {
        const LAST_TICK: u8 = 15;
        self.core.write_held_ticks >= self.chip.write_setup_ticks()
            || self.core.phase_ticks == LAST_TICK && self.chip.takes_edge_write_before_character()
    }

    /// The ticks a write may have been held and still count as begun on this edge (an `OUTI`'s
    /// IORQ, see [`CrtcChip::queue_write`]), not up for most of the microsecond as an
    /// `OUT (C),r`'s. The IORQ falls 1 to 1.5 ticks before CCLK (see
    /// [`Crtc::write_is_set_up`]): the ASIC (CRTC 4) takes such an `OUTI` held 2 ticks
    /// (Shaker A4 and B6 A; the others are held 14).
    fn fresh_write_ticks(&self) -> u8 {
        2
    }

    /// See [`CrtcChip::takes_edge_write_before_character`].
    pub fn takes_edge_write_before_character(&self) -> bool {
        self.chip.takes_edge_write_before_character()
    }

    pub fn phase_ticks(&self) -> u8 {
        self.core.phase_ticks
    }


    /// See [`CrtcChip::hsync_ends_with_line`].
    pub fn hsync_ends_with_line(&self) -> bool {
        self.chip.hsync_ends_with_line(&self.core)
    }

    /// Start recording the register writes (diagnostics).
    pub fn start_write_log(&mut self) {
        self.core.write_log = Some(Vec::new());
    }

    /// The writes recorded since the last call, as (C0, C4, C9, register, value).
    pub fn take_write_log(&mut self) -> Vec<(u8, u8, u8, u8, u8)> {
        self.core
            .write_log
            .as_mut()
            .map(std::mem::take)
            .unwrap_or_default()
    }

    /// Register `r` as last written (0 past R17), for debuggers: unlike
    /// [`Self::do_read_register`], whatever the CRTC type lets the CPU read.
    pub fn register_value(&self, r: u8) -> u8 {
        self.regs.get(usize::from(r)).copied().unwrap_or(0)
    }

    /// The register the next data write goes to (diagnostics).
    pub fn selected_register(&self) -> u8 {
        self.ar
    }

    /// ACCC 17.6.2: on this character (C0=R0 reached with the display still
    /// on) only the first of its two bytes carries video, the second is
    /// BORDER (CRTC 0 and 2, without an R8 display skew).
    fn second_byte_is_border(&self) -> bool {
        let skew = (self.regs[8] >> 4) & 3;
        self.chip.anticipates_border_byte()
            && self.hcc == self.regs[0]
            && self.core.display
            && (skew == 0 || skew == 3)
    }

    /// ACCC 18.3.2: on the first line of a frame with R6=0, CRTC 0 and 2
    /// alternate a byte of BORDER and a byte of video as long as R1 has not
    /// been reached. On the screen the BORDER byte comes first (Shaker B7 I,
    /// real CPC).
    ///
    /// Not while R8 delays the display by 1 or 2 characters (CRTC 0, the one of the two with that
    /// skew): the video is whole then, from the character R8 is written on, and the alternation comes
    /// back with a skew of 0. Measured on four CPC 464 by LambdaMikel's CRTC Lab
    /// (<https://github.com/lambdamikel/cpc-crtc-lab>, December 2026; ACCC 1.11 does not say it); a
    /// CRTC 2, which has no skew, alternates whatever R8.
    fn r6_conflict_first_byte_is_border(&self) -> bool {
        self.chip.has_r6_zero_conflict()
            && !matches!(self.chip.display_skew(self.regs[8]), DisplaySkew::Delayed(1..))
            && self.vcc == 0
            && self.vlc == 0
            && self.regs[6] == 0
            && self.core.display
    }

    /// The display enable of each of the two bytes of the character the chip stands on: what
    /// [`Self::drive_display`] puts on the DE pin in each half of the character clock.
    ///
    /// SHORTCUT: only at the precision of a NOP, never on the ticks (they read the pin).
    #[inline]
    pub fn shortcut_display_of_bytes(&self, _permit: Shortcuts) -> (bool, bool) {
        let on = self.core.display;
        (
            on && !self.r6_conflict_first_byte_is_border(),
            on && !self.second_byte_is_border(),
        )
    }

    /// [`Self::shortcut_display_of_bytes`] where this tick may move it otherwise than by the
    /// chip's count: a write of the Z80 is on the pins, or one the chip took is still due.
    ///
    /// SHORTCUT: only at the precision of a NOP, never on the ticks (they read the pin).
    #[inline(always)]
    pub fn shortcut_display_a_write_may_move(&self, permit: Shortcuts) -> Option<(bool, bool)> {
        let written =
            !self.get_pin(CrtcPin::CS) && !self.get_pin(CrtcPin::EN) && !self.get_pin(CrtcPin::RW);
        (written || self.writes_queued).then(|| self.shortcut_display_of_bytes(permit))
    }

    /// Puts the display enable on the DE pin for this tick.
    ///
    /// A character is two video bytes: the Gate Array fetches one in each half of the character
    /// clock, and blanks a byte when DE is low as it fetches it. Most characters are displayed or
    /// BORDER as a whole. On two kinds of characters the chip moves DE in the middle, when the
    /// character clock changes level (the CRTC sees both edges of CCLK on its pin):
    /// - C0=R0 with the display still on (CRTC 0 and 2, ACCC 17.6.2): DE falls for the second
    ///   byte;
    /// - the first line of a frame with R6=0 (CRTC 0 and 2, ACCC 18.3.2): DE is low for the
    ///   first byte and comes up for the second (see `r6_conflict_first_byte_is_border`).
    ///
    /// The motherboard used to read these two conditions inside the chip and to mix them with DE
    /// for the Gate Array. The chip now drives its pin itself, and the Gate Array's DISPEN is
    /// that pin and nothing else.
    fn drive_display(&mut self) {
        // (the level of the pin itself: the 40010 keeps CCLK low for 11 of the 16 periods of a
        // character, not for half of them)
        let second_byte = self.core.get_pin(CrtcPin::CCLK);
        let on = self.core.display
            && !(second_byte && self.second_byte_is_border())
            && !(!second_byte && self.r6_conflict_first_byte_is_border());
        self.core.set_pin(CrtcPin::DE, on);
    }

    /// The chip's outputs for this tick, once it has done its work.
    fn drive_pins(&mut self) {
        self.drive_display();
        self.core.drive_hs(self.chip.hs_output_delay_ticks(), self.chip.hs_falls_in_mid_tick());
        self.core.drive_vs(self.chip.vs_output_delay_ticks());
        let cursor = self.cursor_shown();
        self.core.set_pin(CrtcPin::CURSOR, cursor);
    }

    /// The CRTC 0 "last line of the frame" state (diagnostics).
    pub fn last_line(&self) -> bool {
        self.chip.last_line()
    }

    /// Register `r` as stored (tools)
    pub fn regs_r(&self, r: usize) -> u8 {
        self.regs[r]
    }

    /// The value of C9 as it goes out on RA0-RA4.
    pub fn c9(&self) -> u8 {
        self.chip.c9_vma(&self.core)
    }

    /// The register as stored (no chip-dependent read behaviour: for that
    /// see [`Crtc::read_crtc_register`]).
    pub fn do_read_register(&self, r: u8) -> u8 {
        self.regs.get(usize::from(r)).copied().unwrap_or(0xff)
    }

    /// VSync in lines
    #[cfg(test)]
    fn vsync_height(&self) -> u8 {
        self.chip.vsync_width(self.regs[3])
    }

    /// HSync width in chars; `None` when no HSYNC is produced.
    fn hsync_width(&self) -> Option<u8> {
        self.chip.hsync_width(self.regs[3])
    }

    /// Run all the CRTC machinery for one character clock.
    fn update_memory_address(&mut self) {
        let chip = &mut self.chip;
        let core = &mut self.core;
        chip.new_character(core);

        // ACCC §14.5: C3l is a 4-bit counter. Lowering R3l below it during HSYNC (R3.JIT) makes
        // it count up to 15 and come back round: 0 is only the value that is "never early to
        // reach". (CRTC 1 cancels the HSYNC when R3l=0 is written, in `write_register`.)
        core.hs_glitch = false;
        let hsync_before = core.hsync();
        if core.hsync() {
            core.hsc = (core.hsc + 1) & 0x0f;
            let r3l = core.regs[3] & 0x0f;
            if core.hsc == r3l {
                chip.hsync_ended(core);
                core.stop_hsync();
            }
        }

        core.hcc = core.hcc.wrapping_add(1);
        core.hdc = core.hdc.wrapping_add(1);
        // CRTC-VMA (ACCC §17.3): a real counter, advanced once per character whatever the display
        // state, so a mid-frame R1/R12/R13 change only affects rows from that point on.
        core.crtc_vma = core.crtc_vma.wrapping_add(1) & 0x3fff;

        // ACCC §17.1/§17.4: VMA' takes where the next row starts the moment this row's active
        // portion ends (C0=R1) on its last scan line. `==` rather than `>=`: a mid-line R1 rewrite
        // (ACCC §17.3) can make it true a second time on the same line. When the counter does not
        // reach R0+1 it wraps to 0 instead (ACCC §17.2.2: with R1>R0, VMA' is stuck).
        let line_end = core.hcc == core.regs[0].wrapping_add(1)
            || (core.r0_ends_line && core.hcc == core.r0_ends_at.wrapping_add(1))
            || (chip.line_ends_past_r0() && core.regs[0] != 0xff && core.hcc > core.regs[0]);
        if core.hcc == core.regs[1] && !line_end {
            chip.r1_reached(core);
        }

        if line_end {
            core.r0_ends_line = false;
            // (a line of one character: C0 stayed at 0)
            let c0_stayed_at_0 = core.hcc == 0;
            core.hcc = 0;
            core.line_ends += 1;

            // the end of the VSYNC, independent of the vertical adjustment (R3 and R5 are
            // unrelated and can overlap)
            if core.vsync() {
                if core.vsync_skips_first_line_end {
                    core.vsync_skips_first_line_end = false;
                } else if c0_stayed_at_0 && chip.vsync_counter_frozen_on_r0_zero(core) {
                    // ACCC 16.4.1.2: C3h does not count while C0 stays at 0 (CRTC 0)
                } else {
                    // a 4 bit counter: an R3 lowered below the count makes it go round
                    // (16 lines more), and a width of 16 is the counter back at 0
                    core.vsc = (core.vsc + 1) & 0x0f;
                    if core.vsc == chip.vsync_width(core.regs[3]) & 0x0f {
                        core.vsync_running = false;
                        core.set_vs(false);
                        core.vsync_ended_on_r7 = core.vcc == core.regs[7];
                    }
                }
            }

            chip.line_wraps(core);
            let c4_before = core.vcc.value();
            let adjust_before = core.in_vertical_adjust;
            let new_frame = chip.count_line(core);
            if new_frame {
                core.frames = core.frames.wrapping_add(1);
            }
            // a new row (or frame, C4 back to 0 with R4=0, or adjustment, C4 kept on R4 on
            // CRTC 3/4) may start a VSYNC again
            if new_frame
                || core.vcc.value() != c4_before
                || (core.in_vertical_adjust && !adjust_before)
            {
                core.vsync_ended_on_r7 = false;
            }
            chip.line_started(core, new_frame, c4_before);

            // Sampled once per line, at C0=R0 (ACCC §21.3.3); an R6 of 0
            // while the frame is running is not detected by the chip.
            core.vertical_border = core.regs[6] != 0 && core.vcc >= core.regs[6];
            // ACCC 21.3.3: CRTC 1's V bit is a state, taken on these two conditions only, at the
            // start of a frame (C4=C9=0) and of the row C4=R6 (C9=0, or its parity in IVM): an R6
            // moved above C4 later does not clear it, one moved under C4 does not set it, and
            // R6=0 while C4>0 is not seen
            if new_frame {
                core.status_border_r6 = false;
            } else if core.vcc.value() != c4_before && core.regs[6] != 0 && core.vcc == core.regs[6]
            {
                core.status_border_r6 = true;
            }
        }
        chip.character_counted(core);

        // ACCC §19.2.3/§19.2.4: the horizontal BORDER condition (C0 reached R1 - or R0 if R1 was
        // not reached, CRTC 0 and 2) goes through a delay line of 0 to 2 characters set by the R8
        // skew field.
        // The C0=R0 condition enters the delay line whatever the skew of the moment: a skew set
        // on the next character still gets its BORDER from it (ACCC §19.2.5.2; Shaker A2 A on
        // the real CPC 0, R8=#10 written on C0=0 of every R0=3 line: the 4th bar of the first
        // line keeps the BORDER character on its left). Unskewed, it is only the half
        // character of `second_byte_is_border`.
        let skew = chip.display_skew(core.regs[8]);
        let replaced_by_r0 = chip.anticipates_border_byte() && core.hcc == core.regs[0];
        let wrapped = core.hcc == 0 && !line_end;
        // (each entry a character older; the first is written below)
        let [newest, older, _] = core.border_history;
        core.border_history = [false, newest, older];
        // ACCC §17.3-§17.5: on every CRTC the BORDER R1 is a state set by the C0=R1 equality (or
        // R1=0), cleared when a line starts; raising R1 afterwards does not bring the display back
        // before the next line, and an R1 lowered under C0 does not set it (Shaker AO_H on CRTC
        // 2, 3, 4: R1=0 then R1=40 during a line); C0 back to 0 by a 255 -> 0 wrap is no line
        // start on the chips that say so (ACCC 17.1)
        if core.hcc == 0 && !(wrapped && !chip.c0_wrap_enables_display()) {
            core.r1_zero_late = false;
            core.r1_latch = false;
        }
        if core.hcc == core.regs[1] || (core.regs[1] == 0 && !core.r1_zero_late) {
            core.r1_latch = true;
        }
        let by_r1 = core.r1_latch;
        core.border_history[0] = by_r1 || replaced_by_r0;
        let horizontal_border = core.horizontal_border(skew);
        let vertical_border = chip.border_r6(core);
        core.set_display(!(horizontal_border || vertical_border));

        // ACCC 15.1: during a HSYNC the C0=R2 condition is not managed, so a HSYNC cannot restart
        // within a HSYNC (and a zero width produces none on the chips that treat it that way)
        if core.hcc == core.regs[2]
            && !core.hsync()
            && !chip.hsync_start_blocked()
            && chip.hsync_width(core.regs[3]).is_some()
        {
            // ACCC §15.3.4: C0=R2 on the character the HSYNC ends: C3l is not zeroed
            if hsync_before && chip.keeps_c3_when_hsync_chains() {
                // (the pin goes low for a tick, though the HSYNC runs again)
                core.hs_glitch = chip.drops_hs_between_chained_hsyncs();
                core.start_hsync();
            } else {
                core.hsc = 0;
                core.start_hsync();
            }
            core.hdc = 0;
        }

        // ACCC §19.7.2: in interlace, on an even frame the VSYNC starts in the middle of the line
        // (C0=R0/2)
        let mid_vsync_wait = chip.mid_vsync(core) && core.hcc < core.regs[0] / 2;
        chip.before_vsync_check(core);
        if core.vcc != core.regs[7] {
            core.vsync_ended_on_r7 = false;
        }
        let vsync_wanted = core.vcc == core.regs[7]
            && !core.vsync()
            && !core.vsync_ended_on_r7
            && !mid_vsync_wait
            && chip.vsync_may_start_here(core)
            && !chip.vsync_blocked();
        if vsync_wanted && chip.vsync_refused() {
            // ACCC §13.2.2: refused, and this C4=R7 occurrence is spent
            core.vsync_ended_on_r7 = true;
        } else if vsync_wanted {
            core.vsc = 0;
            // ACCC 16.4.1: the line counter of a VSYNC begun mid-line starts at the next C0=0
            core.vsync_skips_first_line_end = chip.vsync_counts_from_next_line() && core.hcc > 0;
            core.vsync_running = true;
            core.fields = core.fields.wrapping_add(1);
            // the HSYNC window runs up to the character where the HSYNC ends
            let ghost = chip.ghost_vsync_during_hsync()
                && core.regs[2] != 0
                && (core.hsync() || hsync_before);
            core.set_vs(!ghost);
        }
        chip.after_vsync_check(core);

        // ACCC §17.4/§20.3: at the start of every line VMA takes VMA' (the frame's first line
        // is special-cased per chip)
        if core.hcc == 0 {
            chip.reload_vma(core);
        }
        chip.after_vma_reload(core);
        self.set_address_on_pins();
    }

    /// MA and RA are variables manipulated during the process
    /// they are directly wired to the pin; this fonction replicate them here
    /// should not be called outside of Crtc. Public only for test reasons
    #[inline]
    pub fn set_address_on_pins(&mut self) {
        // MA13-MA0 are fourteen pins in a row, MA13 the lowest: the address mirrored; RA0-RA4
        // follow them, RA0 the lowest. One write for the nineteen.
        let ma = u64::from(self.core.crtc_vma.reverse_bits() >> 2);
        let ra = u64::from(self.chip.c9_vma(&self.core) & 0x1f);
        let pins = &mut self.pins_buffer_mut().1;
        *pins = *pins & !ADDRESS_PINS | ma << MA13_SHIFT | ra << RA0_SHIFT;
    }

    /// Seed `crtc_vma`/`crtc_vma_prime` as if `row` whole character rows had
    /// already played out from `base_address` with R1 held constant the
    /// whole time - a shortcut for tests that want to start mid-frame (at
    /// the current `hcc`/`vlc`) without actually driving every tick of the
    /// rows before it. Public only for test reasons.
    pub fn seed_vma_for_test(&mut self, base_address: u16, row: u16) {
        let stride = self.regs[1] as u16;
        let row_start = base_address.wrapping_add(row.wrapping_mul(stride)) & 0x3fff;
        self.core.crtc_vma = row_start.wrapping_add(self.hcc as u16) & 0x3fff;
        self.core.crtc_vma_prime = row_start.wrapping_add(stride) & 0x3fff;
    }
}

/// The CRTC counters of a version 3 snapshot (offsets &A9-&B1).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct CrtcCounters {
    /// C0
    pub hcc: u8,
    /// C4
    pub vcc: u8,
    /// C9
    pub vlc: u8,
    /// the vertical total adjust counter
    pub vtac: u8,
    /// C3l
    pub hsc: u8,
    /// C3h
    pub vsc: u8,
    pub hsync: bool,
    pub vsync: bool,
    pub in_vertical_adjust: bool,
}

impl<C: CrtcChip> Crtc<C> {
    /// Restores the CRTC from a snapshot: the registers as stored (no write side
    /// effect: they are not written in the middle of a frame), the selected
    /// register and, from a version 3 snapshot, the counters. Without counters
    /// the CRTC restarts at the top of a frame.
    pub fn restore(&mut self, regs: &[u8; 18], selected: u8, counters: Option<CrtcCounters>) {
        self.reset();
        for (r, &v) in regs.iter().enumerate() {
            self.core.regs[r] = v & self.chip.write_mask(r as u8);
        }
        let c = counters.unwrap_or_default();
        let core = &mut self.core;
        core.ar = selected & 0b11111;
        core.hcc = c.hcc;
        core.vcc = (c.vcc & 0x7f).into();
        core.vlc = (c.vlc & 0x1f).into();
        core.vtac = c.vtac & 0x1f;
        core.hsc = c.hsc & 0x0f;
        core.vsc = c.vsc & 0x0f;
        core.in_vertical_adjust = c.in_vertical_adjust;
        core.vsync_running = c.vsync;
        core.restore_vs(c.vsync);
        core.restore_hsync(c.hsync);
        self.chip.restored(&mut self.core);
        // VMA as the standard frame has it: the row starts R1 characters after the previous one
        let row = if c.in_vertical_adjust {
            0
        } else {
            u16::from(c.vcc & 0x7f)
        };
        let row_start = self
            .core
            .base_address()
            .wrapping_add(row * u16::from(self.regs[1]))
            & 0x3fff;
        self.core.crtc_vma = row_start.wrapping_add(u16::from(c.hcc)) & 0x3fff;
        self.core.crtc_vma_prime = if self.chip.c9_is_last(&self.core) && c.hcc > self.regs[1] {
            row_start.wrapping_add(u16::from(self.regs[1])) & 0x3fff
        } else {
            row_start
        };
    }

    /// The registers as stored, as a snapshot stores them.
    pub fn registers(&self) -> [u8; 18] {
        let mut regs = [0; 18];
        regs.copy_from_slice(&self.regs[..18]);
        regs
    }

    /// The counters, as a version 3 snapshot stores them.
    pub fn counters(&self) -> CrtcCounters {
        CrtcCounters {
            hcc: self.hcc,
            vcc: self.vcc.value(),
            vlc: self.vlc.value(),
            vtac: self.vtac,
            hsc: self.hsc,
            vsc: self.vsc,
            hsync: self.hsync(),
            vsync: self.vsync(),
            in_vertical_adjust: self.in_vertical_adjust,
        }
    }

    /// The level of the CURSOR pin (on the CPC, only on the expansion port: the PlayCity counts
    /// it): in the displayed area, MA on R14:R15 and RA within R10..R11, as R10's bits 6-5 make
    /// it blink (00 steady, 01 off, 10 every 16 fields, 11 every 32). The skew of R8 is not
    /// applied. The chip drives the pin with its other outputs (see `drive_pins`).
    fn cursor_shown(&self) -> bool {
        if !self.core.display {
            return false;
        }
        let core = &self.core;
        let address = u16::from(core.regs[14] & 0x3f) << 8 | u16::from(core.regs[15]);
        if core.crtc_vma & 0x3fff != address {
            return false;
        }
        let ra = self.chip.c9_vma(core);
        if ra < core.regs[10] & 0x1f || ra > core.regs[11] & 0x1f {
            return false;
        }
        match core.regs[10] >> 5 & 3 {
            0 => true,
            1 => false,
            2 => core.fields & 8 != 0,
            _ => core.fields & 16 != 0,
        }
    }

    /// The CPC+'s vertical soft scroll (SSCR bits 6-4), from the next character on.
    pub fn set_plus_vertical_scroll(&mut self, lines: u8) {
        self.core.plus_vscroll = lines & 7;
    }

    /// The CPC+'s screen split: after line `line` (as the ASIC numbers lines), the display
    /// goes on from `address` (`None`: no split).
    pub fn set_plus_split(&mut self, split: Option<(u8, u16)>) {
        self.core.plus_split = split;
    }

    /// The Video display address. This is derived from the MA register in the CRTC, the horizontal character count HCC and the current row address (RA) register in the CRTC. This is effectively the CPC memory address of the data displayed on the monitor.
    pub fn vma(&self) -> u16 {
        self.get_address_from_pins()
    }
}

impl<C: CrtcChip> Chip for Crtc<C> {
    type PinType = CrtcPin;

    #[inline(always)]
    fn pins_buffer_mut(&mut self) -> &mut PinsBuffer {
        &mut self.core.pins
    }
    #[inline(always)]
    fn pins_buffer(&self) -> &PinsBuffer {
        &self.core.pins
    }

    /// D0-D7 while the CPU reads it (selected, R/W high); its other outputs always.
    #[inline(always)]
    fn driven_pins(&self) -> u64 {
        const D: u64 = 0xff;
        let reading =
            !self.get_pin(CrtcPin::CS) && !self.get_pin(CrtcPin::EN) && self.get_pin(CrtcPin::RW);
        !D | if reading { D } else { 0 }
    }

    fn must_execute_tick(&self) -> bool {
        !self.get_pin(CrtcPin::CS) & !self.get_pin(CrtcPin::EN)
            && (self.get_pin(CrtcPin::RW)
                || (self.chip.samples_write_at(self.core.phase_ticks)
                    && self.write_is_set_up()))
    }

    /// Execute the requested command from the CPU
    fn execute_tick(&mut self) {
        // a write is latched once per bus cycle, however long the CPU holds it
        if !self.get_pin(CrtcPin::RW) {
            if self.core.write_taken {
                return;
            }
            self.core.write_taken = true;
        }
        match (self.get_pin(CrtcPin::RW), self.get_pin(CrtcPin::RS)) {
            (false, false) => self.select_crtc_register(),
            (false, true) => self.write_crtc_register(),
            (true, false) => self.status_register(),
            (true, true) => self.read_crtc_register(),
        };
        self.drive_pins();
    }

    /// Execute the normal CRTC address behavior
    fn pre_tick(&mut self) {
        self.update_memory_address();
        self.drive_pins();
    }

    fn reset(&mut self) {
        self.core.reset();
        self.chip.reset(&mut self.core);
    }
}

impl<C: CrtcChip> DataChip for Crtc<C> {
    fn pins_data() -> &'static [Self::PinType; 8] {
        &CRTC_PIN_DATA_BUS
    }
}
impl<C: CrtcChip> ReadDataChip for Crtc<C> {
    #[inline(always)]
    fn get_data_from_pins(&self) -> u8 {
        self.byte_on_pins(CrtcPin::D0)
    }
}
impl<C: CrtcChip> WriteDataChip for Crtc<C> {
    #[inline(always)]
    fn set_data_on_pins(&mut self, byte: u8) {
        self.set_byte_on_pins(CrtcPin::D0, byte)
    }
}

impl<C: CrtcChip> AddressChip for Crtc<C> {
    fn pins_address() -> &'static [Self::PinType; 16] {
        &CRTC_PIN_ADDRESS_BUS
    }
}
impl<C: CrtcChip> ReadAddressChip for Crtc<C> {
    /// CCLK as to be negated
    #[inline]
    fn get_address_from_pins(&self) -> u16 {
        // (the pins of `CRTC_PIN_ADDRESS_BUS`, read with shifts: the board asks for each video
        // byte)
        let pins = self.pins_buffer().1;
        let ma = ((pins >> MA13_SHIFT) as u16 & 0x3fff).reverse_bits() >> 2;
        let ra = (pins >> RA0_SHIFT) as u16 & 7;
        let cclk = u16::from(pins & CrtcPin::CCLK as u64 != 0);
        (ma & 0x3000) << 2 | ra << 11 | (ma & 0x03ff) << 1 | (cclk ^ 1)
    }
}
// Does not implement the writable one because adress is generated
impl<C: CrtcChip> Activable for Crtc<C> {
    fn activated_at_up_front() -> bool {
        false
    }
    fn clock_pin() -> Self::PinType {
        CrtcPin::CCLK
    }
}

#[cfg(test)]
mod test {
    use super::*;

    /// The address and data pins written and read in one operation are the pins the generic,
    /// pin by pin helpers give: every MA, every RA, CCLK, every byte, the other pins kept.
    #[test]
    fn buses_in_one_operation() {
        const MA: [CrtcPin; 14] = [
            CrtcPin::MA13, CrtcPin::MA12, CrtcPin::MA11, CrtcPin::MA10, CrtcPin::MA9,
            CrtcPin::MA8, CrtcPin::MA7, CrtcPin::MA6, CrtcPin::MA5, CrtcPin::MA4, CrtcPin::MA3,
            CrtcPin::MA2, CrtcPin::MA1, CrtcPin::MA0,
        ];
        const RA: [CrtcPin; 5] =
            [CrtcPin::RA4, CrtcPin::RA3, CrtcPin::RA2, CrtcPin::RA1, CrtcPin::RA0];
        for others in [0, !0_u64] {
            let mut crtc = Crtc::default();
            let mut generic = Crtc::default();
            for vma in 0..=u16::MAX {
                crtc.core.crtc_vma = vma;
                if vma % 517 == 0 {
                    // (every line count, against every part of the address)
                    crtc.core.vlc.inc();
                }
                crtc.pins_buffer_mut().1 = others;
                crtc.set_pin(CrtcPin::CCLK, vma & 1 != 0);
                generic.pins_buffer_mut().1 = crtc.pins_buffer().1;
                crtc.set_address_on_pins();
                let c9 = crtc.chip.c9_vma(&crtc.core);
                generic.set_value_in_pins(vma, &MA);
                generic.set_value_in_pins(c9, &RA);
                assert_eq!(crtc.pins_buffer().1, generic.pins_buffer().1, "MA {vma:04x} RA {c9}");
                assert_eq!(
                    crtc.get_address_from_pins(),
                    generic.get_value_from_pins(&CRTC_PIN_ADDRESS_BUS) ^ 1,
                    "MA {vma:04x} RA {c9}"
                );
            }
            for byte in 0..=u8::MAX {
                crtc.pins_buffer_mut().1 = others;
                generic.pins_buffer_mut().1 = others;
                crtc.set_data_on_pins(byte);
                generic.set_value_in_pins(byte, &CRTC_PIN_DATA_BUS);
                assert_eq!(crtc.pins_buffer().1, generic.pins_buffer().1);
                assert_eq!(crtc.get_data_from_pins(), byte);
                assert_eq!(generic.get_8bit_value_from_pins(&CRTC_PIN_DATA_BUS), byte);
            }
        }
    }

    //   #[test]
    //   fn test_chip_selection() {
    //       unimplemented!()

    #[test]
    fn test_address_generation_0xc000() {
        let mut crtc = Crtc::default();
        crtc.reset();

        assert_eq!(crtc.regs[1], 40);
        assert_eq!(crtc.regs[4], 38);
        assert_eq!(crtc.regs[9], 7);

        crtc.set_pin(CrtcPin::CCLK, true);
        crtc.set_pin(CrtcPin::CS, false);
        crtc.set_pin(CrtcPin::RW, false);
        crtc.set_pin(CrtcPin::RS, false);
        crtc.set_pin(CrtcPin::EN, false);

        crtc.regs[12] = 0x30;
        crtc.regs[13] = 0x00;
        crtc.vcc.reset();
        crtc.vlc.reset();
        crtc.hcc = 0;
        crtc.crtc_vma = 0x3000;
        crtc.set_address_on_pins();

        let address1 = crtc.get_address_from_pins();

        crtc.set_pin(CrtcPin::CCLK, false);
        crtc.set_address_on_pins();

        let address2 = crtc.get_address_from_pins();

        assert_eq!((0xc000, 0xc001), (address1, address2));
    }

    #[test]
    fn test_address_generation_0x0000() {
        let mut crtc = Crtc::default();
        crtc.reset();

        assert_eq!(crtc.regs[1], 40);
        assert_eq!(crtc.regs[4], 38);
        assert_eq!(crtc.regs[9], 7);

        crtc.set_pin(CrtcPin::CCLK, true);
        crtc.set_pin(CrtcPin::CS, false);
        crtc.set_pin(CrtcPin::RW, false);
        crtc.set_pin(CrtcPin::RS, false);
        crtc.set_pin(CrtcPin::EN, false);

        crtc.regs[12] = 0x00;
        crtc.regs[13] = 0x00;
        crtc.vcc.reset();
        crtc.vlc.reset();
        crtc.hcc = 0;
        crtc.crtc_vma = 0x0000;
        crtc.set_address_on_pins();

        let address1 = crtc.get_address_from_pins();

        crtc.set_pin(CrtcPin::CCLK, false);
        crtc.set_address_on_pins();

        let address2 = crtc.get_address_from_pins();

        assert_eq!((0x0000, 0x0001), (address1, address2));
    }

    /// Test the inner working of crtc for a standard screen
    #[test]
    fn test_standard_crtc() {
        let mut crtc = Crtc::default();
        // (selected, its bus read: a write would need its setup ticks, see `write_is_set_up`)
        crtc.set_pin(CrtcPin::RW, true);

        for char_line in 0..=crtc.regs[4] {
            for scan_line in 0..=crtc.regs[9] {
                for char in 0..=crtc.regs[0] {
                    crtc.save_pins_state();
                    crtc.set_pin(CrtcPin::CCLK, true);

                    assert!(!crtc.is_activated());

                    crtc.save_pins_state();
                    crtc.set_pin(CrtcPin::CCLK, false);
                    assert!(crtc.is_activated());
                    assert!(crtc.must_execute_tick());

                    // execute the CRTC address computation
                    crtc.tick();

                    //  dbg!(char_line, scan_line, char, &crtc);

                    // Check that main internal counter are correct
                    assert!(crtc.vcc <= crtc.regs[4]);
                    assert!(crtc.vlc.value() <= crtc.regs[9]);
                    assert!(crtc.hcc <= crtc.regs[0]);

                    assert!(crtc.vcc == char_line);
                    assert!(crtc.vlc.value() == scan_line);
                    assert!(crtc.hcc == char);

                    // Test for border
                    if crtc.hcc >= crtc.regs[1] || crtc.vcc >= crtc.regs[6] {
                        assert!(!crtc.get_pin(CrtcPin::DE));
                    } else {
                        assert!(crtc.get_pin(CrtcPin::DE));
                    }

                    // Test for hsync
                    if crtc.hcc >= crtc.regs[2]
                        && crtc.hcc < crtc.regs[2] + crtc.hsync_width().unwrap()
                    {
                        assert!(crtc.hsync());
                    } else {
                        assert!(!crtc.hsync());
                    }

                    // VSYNC duration is expressed in raster lines, not in character lines.
                    let raster_line = (crtc.vcc.value() as u16) * (crtc.regs[9] as u16 + 1)
                        + crtc.vlc.value() as u16;
                    let vsync_start = (crtc.regs[7] as u16) * (crtc.regs[9] as u16 + 1);
                    let vsync_end = vsync_start + crtc.vsync_height() as u16;
                    if raster_line >= vsync_start && raster_line < vsync_end {
                        assert!(crtc.core.vs_on);
                    } else {
                        assert!(!crtc.core.vs_on);
                    }

                    // test for address
                    if crtc.get_pin(CrtcPin::DE) {
                        let expected = 0xc000
                            + 0x800 * (scan_line as u16)
                            + 80 * (char_line as u16)
                            + 2 * (char as u16)
                            + 1;
                        let collected = crtc.get_address_from_pins();

                        assert_eq!(expected, collected, "0x{:x}!=0x{:x}", expected, collected);
                    }
                }
            }
        }
    }

    #[test]
    fn test_hsync() {
        let mut crtc = Crtc::default();

        crtc.update_memory_address();

        // ensure hsync is not present
        while !crtc.hsync() | crtc.vsync() {
            crtc.update_memory_address();
        }

        for _i in 0..2 {
            let mut hsync_duration = 0;
            while crtc.hsync() {
                hsync_duration += 1;
                crtc.update_memory_address();
            }
            assert_eq!(Some(hsync_duration), crtc.hsync_width());

            let mut hsync_wait = 0;
            while !crtc.hsync() {
                hsync_wait += 1;
                crtc.update_memory_address();
            }
            assert_eq!(hsync_duration + hsync_wait, 64);
        }
    }

    /// ACCC §14.5: lowering R3l below the running 4-bit HSYNC counter makes
    /// it overflow, so the HSYNC lasts until the counter reaches R3l again
    /// (16 - old + new chars from its start), not 256 chars.
    #[test]
    fn test_hsync_r3_lowered_during_hsync_overflows() {
        let mut crtc = Crtc::default();
        crtc.update_memory_address();
        while !crtc.hsync() {
            crtc.update_memory_address();
        }
        // let the counter run past the new value, then lower R3l below it
        for _ in 0..5 {
            crtc.update_memory_address();
        }
        assert!(crtc.hsync());
        crtc.regs[3] = (crtc.regs[3] & 0xf0) | 2;
        let mut extra = 0;
        while crtc.hsync() {
            extra += 1;
            assert!(extra <= 16, "HSYNC never ended");
            crtc.update_memory_address();
        }
        assert!(
            extra > 5,
            "HSYNC must overflow the 4-bit counter, got {extra}"
        );
    }

    /// ACCC §15.3.4: with R0=1, R2=0 and R3=6, C0=R2 comes back on the character the HSYNC ends.
    /// CRTC 1 starts it again without zeroing C3l, so an R3=1 written then does not stop it
    /// before the counter has come round (Shaker DH).
    #[test]
    fn test_crtc1_chained_hsync_keeps_its_counter() {
        let mut crtc = Crtc::from(CrtcType::Crtc1A);
        crtc.regs[0] = 1;
        crtc.regs[2] = 0;
        crtc.regs[3] = 6;
        while !crtc.hsync() {
            crtc.update_memory_address();
        }
        for _ in 0..6 {
            assert!(!crtc.core.hs_glitch);
            crtc.update_memory_address();
        }
        // the level sent to the pin is low, and the HSYNC runs again inside the chip
        assert!(crtc.hsync() && crtc.core.hs_glitch);
        assert_eq!(crtc.hsc, 6);
        crtc.regs[3] = 1;
        let mut more = 0;
        while crtc.hsync() && !(more > 0 && crtc.core.hs_glitch) {
            more += 1;
            assert!(more <= 16, "HSYNC never ended");
            crtc.update_memory_address();
        }
        assert_eq!(more, 11, "C3l goes from 6 round to 1");
    }

    /// ACCC §15.3.4/5: CRTC 2, 3 and 4 also keep C3l, but the Gate Array sees one HSYNC (Shaker
    /// AT E: R2 rewritten to R2+R3 during the HSYNC makes it 26 characters long, not 20).
    #[test]
    fn test_chained_hsync_of_the_others() {
        for kind in [CrtcType::Crtc2, CrtcType::Crtc3, CrtcType::Crtc4] {
            let mut crtc = Crtc::from(kind);
            crtc.regs[0] = 63;
            crtc.regs[2] = 11;
            crtc.regs[3] = 10;
            while !crtc.hsync() {
                crtc.update_memory_address();
            }
            crtc.regs[2] = 21;
            let mut length = 0;
            while crtc.hsync() {
                length += 1;
                assert!(!crtc.core.hs_glitch, "{kind:?}: the pin dropped");
                assert!(length <= 40, "{kind:?}: HSYNC never ended");
                crtc.update_memory_address();
            }
            assert_eq!(length, 26, "{kind:?}");
        }
    }

    /// An R1 written equal to C0 raises the BORDER at once, except on the ASICs, where it only
    /// reaches the comparators with the next character (ACCC 17.3, 17.5.2; Shaker AO H and I).
    #[test]
    fn test_r1_written_on_its_own_character() {
        for kind in [CrtcType::Crtc0, CrtcType::Crtc3, CrtcType::Crtc4] {
            let at_once = kind == CrtcType::Crtc0;
            for c0 in [0, 20] {
                let mut crtc = Crtc::from(kind);
                crtc.regs[0] = 63;
                crtc.regs[1] = 64;
                for _ in 0..64 {
                    crtc.update_memory_address();
                }
                while crtc.hcc != c0 {
                    crtc.update_memory_address();
                }
                crtc.do_write_register(1, c0);
                assert_eq!(crtc.r1_latch, at_once, "{kind:?}, R1={c0}");
                crtc.update_memory_address();
                assert_eq!(crtc.r1_latch, at_once, "{kind:?}, R1={c0}, next character");
            }
        }
    }

    /// CRTC 2, where R3l=0 stands for 16: writing it on the first character of an HSYNC does not
    /// stop it (ACCC 14.5.1; Shaker BI A).
    #[test]
    fn test_crtc2_r3_zero_on_the_first_character() {
        let mut crtc = Crtc::from(CrtcType::Crtc2);
        crtc.regs[3] = 14;
        while !crtc.hsync() {
            crtc.update_memory_address();
        }
        assert_eq!(crtc.hsc, 0);
        crtc.do_write_register(3, 0);
        let mut length = 0;
        while crtc.hsync() {
            length += 1;
            assert!(length <= 16, "HSYNC never ended");
            crtc.update_memory_address();
        }
        assert_eq!(length, 16);
    }

    /// ACCC 19.7.2/19.7.3: MID-VSYNC on even frames, except on the ASICs with R7=0, which go by
    /// the parity of the frame before (Shaker CO).
    #[test]
    fn test_mid_vsync_parity() {
        for kind in [CrtcType::Crtc0, CrtcType::Crtc3, CrtcType::Crtc4] {
            let mut crtc = Crtc::from(kind);
            crtc.regs[8] = 3;
            for (c4, odd) in [(0u8, false), (0, true), (30, false), (30, true)] {
                crtc.core.vcc = c4.into();
                crtc.core.parity_frame = odd;
                let swapped = c4 == 0 && kind != CrtcType::Crtc0;
                assert_eq!(
                    crtc.chip.mid_vsync(&crtc.core),
                    odd == swapped,
                    "{kind:?}, C4={c4}, odd={odd}"
                );
            }
        }
    }

    /// ACCC 18.2.3: CRTC 1 shows an R6=0 BORDER, and its end, where the write lands (Shaker AP J).
    #[test]
    fn test_crtc1_r6_zero_at_once() {
        let mut crtc = Crtc::from(CrtcType::Crtc1A);
        crtc.regs[0] = 63;
        crtc.regs[1] = 40;
        crtc.regs[6] = 25;
        crtc.regs[4] = 38;
        crtc.regs[9] = 7;
        // (past the first line, whose R6=0 latches the BORDER for the frame)
        for _ in 0..64 * 8 * 2 + 10 {
            crtc.update_memory_address();
        }
        assert!(crtc.get_pin(CrtcPin::DE));
        crtc.do_write_register(6, 0);
        assert!(!crtc.get_pin(CrtcPin::DE));
        crtc.do_write_register(6, 25);
        assert!(crtc.get_pin(CrtcPin::DE));
    }

    #[test]
    fn test_vsync() {
        let mut crtc = Crtc::default();

        crtc.update_memory_address();

        // ensure hsync is not present
        while !crtc.vsync() {
            crtc.update_memory_address();
        }

        for _i in 0..2 {
            let mut vsync_duration = 0;
            while crtc.vsync() {
                vsync_duration += 1;
                crtc.update_memory_address();
            }

            let mut vsync_wait = 0;
            while !crtc.vsync() {
                vsync_wait += 1;
                crtc.update_memory_address();
            }
            assert_eq!(vsync_duration + vsync_wait, 19968);
        }
    }

    fn crtc0() -> Crtc {
        Crtc::from(CrtcType::Crtc0)
    }

    fn step_until_hcc(crtc: &mut Crtc, hcc: u8) {
        for _ in 0..100_000 {
            crtc.update_memory_address();
            if crtc.hcc == hcc {
                return;
            }
        }
        panic!("C0 never reached {hcc}");
    }

    /// ACCC §17.3/§17.5: once the BORDER R1 has started on a line (here an
    /// R1=0 on C0=0), raising R1 does not bring the display back before the
    /// next line.
    #[test]
    fn test_crtc0_border_r1_is_latched_for_the_line() {
        let mut crtc = crtc0();
        step_until_hcc(&mut crtc, 0);
        crtc.do_write_register(1, 0);
        assert!(!crtc.get_pin(CrtcPin::DE));
        step_until_hcc(&mut crtc, 3);
        crtc.do_write_register(1, 40);
        step_until_hcc(&mut crtc, 8);
        assert!(
            !crtc.get_pin(CrtcPin::DE),
            "the border must stay until the next line"
        );
        step_until_hcc(&mut crtc, 2);
        assert!(crtc.get_pin(CrtcPin::DE), "the next line displays again");
    }

    /// ACCC §13.7.2.1: R0 enlarged out of 1 on C0=1 while C9=R9 overflows C4
    /// on C0=2, even if C4<>R4.
    #[test]
    fn test_crtc0_r0_enlarged_from_one_steps_c4() {
        let mut crtc = crtc0();
        crtc.do_write_register(9, 0);
        crtc.do_write_register(4, 100);
        crtc.do_write_register(0, 1);
        step_until_hcc(&mut crtc, 1);
        while crtc.vlc.value() != 0 {
            step_until_hcc(&mut crtc, 1);
        }
        let before = crtc.vcc.value();
        crtc.do_write_register(0, 63);
        crtc.update_memory_address();
        assert_eq!(crtc.hcc, 2);
        assert_eq!(crtc.vcc.value(), (before + 1) & 0x7f);
    }

    /// ACCC §13.2.4: R0=0 written on the C0=0 that has just updated the counters makes it the
    /// first C0=0 with R0=0 (C9<>R9: nothing more moves), then C9 and C4 are frozen (Shaker A7 and
    /// BCAPS B1 on the real CPC).
    #[test]
    fn test_crtc0_r0_zero_freezes_the_counters() {
        let mut crtc = crtc0();
        step_until_hcc(&mut crtc, 0);
        for _ in 0..3 * 64 {
            crtc.update_memory_address();
        }
        step_until_hcc(&mut crtc, 0);
        let (c4, c9) = (crtc.vcc.value(), crtc.vlc.value());
        assert!(c9 < 6, "need room to count");
        crtc.do_write_register(0, 0);
        for _ in 0..50 {
            crtc.update_memory_address();
        }
        assert_eq!(crtc.vcc.value(), c4);
        assert_eq!(crtc.vlc.value(), c9);
    }

    /// Shaker BU/E: with R0=0 the counters are frozen on the frame's first line; R6 written with the
    /// value of C4 (0) there, and then something else, leaves the BORDER on for the rest of the frame
    /// (the real CPC and AMSpiriT show nothing but border; with R0 not zero, R6=C4=0 on the first line
    /// only comes and goes).
    #[test]
    fn test_crtc0_r6_written_with_c4_while_r0_is_zero_keeps_the_border() {
        let mut crtc = crtc0();
        while !(crtc.vcc.value() == 0 && crtc.vlc.value() == 0 && crtc.hcc == 0) {
            crtc.update_memory_address();
        }
        crtc.do_write_register(0, 0);
        for _ in 0..8 {
            crtc.update_memory_address();
        }
        assert_eq!((crtc.vcc.value(), crtc.vlc.value()), (0, 0), "frozen on the first line");
        crtc.do_write_register(6, 0);
        for _ in 0..4 {
            crtc.update_memory_address();
        }
        crtc.do_write_register(6, 13);
        for _ in 0..4 {
            crtc.update_memory_address();
        }
        assert!(crtc.core.r6_border, "the BORDER is on");
        crtc.do_write_register(0, 63);
        for _ in 0..3 * 64 {
            crtc.update_memory_address();
            assert!(crtc.core.r6_border, "and stays on for the frame");
        }
        // a new frame displays again
        for _ in 0..16 * 12 * 64 {
            crtc.update_memory_address();
        }
        assert!(!crtc.core.r6_border || crtc.vcc.value() >= crtc.regs[6]);
    }

    /// One line of 64 characters
    fn run_line(crtc: &mut Crtc) {
        let ends = crtc.line_ends;
        while crtc.line_ends == ends {
            crtc.update_memory_address();
        }
    }

    /// CRTC 1, R4=0 and R5=8: an R4 or R9 raised before the last C0=R0 puts off the 8 lines of R5;
    /// on it, they start all the same. They show R12/R13, or VMA' after an R4 (ACCC 11.2.4; Shaker
    /// module E, test 2, which says so on its screens).
    #[test]
    fn test_crtc1_r4_r9_written_on_the_last_c0() {
        for (r, value, c0, lines, shows) in [
            (4, 1, 63, 16, 40),
            (9, 15, 63, 16, 0x100),
            (4, 1, 62, 24, 40),
            (9, 15, 62, 24, 0x100),
        ] {
            let mut crtc = crtc_with(
                CrtcType::Crtc1A,
                &[(0, 63), (1, 40), (4, 0), (9, 7), (6, 30), (7, 30), (12, 0)],
            );
            // (not on C0=R0, where a chip begins: a rupture for dummies)
            step_until_hcc(&mut crtc, 1);
            crtc.do_write_register(5, 8);
            let frame = |crtc: &mut Crtc| {
                while crtc.in_vertical_adjust || crtc.vcc != 0 || crtc.vlc != 0 {
                    run_line(crtc);
                }
            };
            frame(&mut crtc);
            let start = crtc.line_ends;
            while crtc.vlc != 7 {
                run_line(&mut crtc);
            }
            crtc.do_write_register(12, 1);
            step_until_hcc(&mut crtc, c0);
            crtc.do_write_register(r, value);
            run_line(&mut crtc);
            assert_eq!(crtc.crtc_vma, shows, "R{r}={value} on C0={c0}");
            frame(&mut crtc);
            assert_eq!(crtc.line_ends - start, lines, "R{r}={value} on C0={c0}");
        }
    }

    /// The VSYNC line counter is 4 bits: an R3 lowered below the count makes it
    /// go round.
    #[test]
    fn test_crtc0_vsync_counter_goes_round_when_r3_is_lowered() {
        let mut crtc = crtc0();
        while !crtc.vsync() {
            crtc.update_memory_address();
        }
        for _ in 0..4 {
            run_line(&mut crtc);
        }
        crtc.do_write_register(3, 0x20 | 0x0e);
        let mut more = 0;
        while crtc.vsync() {
            run_line(&mut crtc);
            more += 1;
        }
        assert_eq!(more, 16 - 4 + 2);
    }

    /// ACCC §11.2.2: on CRTC 0 C9 itself counts the additional lines, and goes
    /// out on RA.
    #[test]
    fn test_crtc0_c9_counts_the_additional_lines() {
        let mut crtc = crtc0();
        crtc.do_write_register(5, 3);
        let mut seen = Vec::new();
        for _ in 0..400 {
            run_line(&mut crtc);
            if crtc.vcc.value() == crtc.regs[4] + 1 {
                seen.push(crtc.c9());
            }
        }
        assert!(seen.starts_with(&[0, 1, 2]), "{seen:?}");
    }

    /// ACCC §16.4.1: a VSYNC triggered by R7 in the middle of a line does not
    /// count that line.
    #[test]
    fn test_crtc0_vsync_started_mid_line_lasts_one_line_more() {
        let mut crtc = crtc0();
        crtc.do_write_register(7, 99);
        while crtc.vcc.value() != 31 {
            run_line(&mut crtc);
        }
        step_until_hcc(&mut crtc, 20);
        crtc.do_write_register(7, 31);
        crtc.update_memory_address();
        assert!(crtc.vsync());
        let mut lines = 0;
        while crtc.vsync() {
            run_line(&mut crtc);
            lines += 1;
        }
        assert_eq!(lines, 1 + 8);
    }

    /// Steps character by character, with a bound so a missing VSYNC fails instead of hanging.
    fn step_while(crtc: &mut Crtc, vsync: bool) {
        for _ in 0..1_000_000 {
            if crtc.vsync() != vsync {
                return;
            }
            crtc.update_memory_address();
        }
        panic!("VSYNC stuck {}", if vsync { "high" } else { "low" });
    }

    /// (VSYNC length, VSYNC period) in scan lines, after a few frames to settle.
    fn vsync_and_frame_lines(crtc: &mut Crtc) -> (u64, u64) {
        for _ in 0..3 {
            step_while(crtc, false);
            step_while(crtc, true);
        }
        step_while(crtc, false);
        let start = crtc.line_ends;
        step_while(crtc, true);
        let high = crtc.line_ends - start;
        step_while(crtc, false);
        (high, crtc.line_ends - start)
    }

    fn crtc_with(kind: CrtcType, regs: &[(u8, u8)]) -> Crtc {
        let mut crtc = Crtc::from(kind);
        for &(r, v) in regs {
            crtc.do_write_register(r, v);
        }
        crtc
    }

    const ALL_TYPES: [CrtcType; 5] = [
        CrtcType::Crtc0,
        CrtcType::Crtc1A,
        CrtcType::Crtc2,
        CrtcType::Crtc3,
        CrtcType::Crtc4,
    ];

    /// A 6845 written releases its data pins (the Z80's byte stays on them); with a CRTC 1 an
    /// undriven bus then reads &7F, whatever the register (Shaker BS_CRTC1_A on a real 6128,
    /// see `Crtc1::left_on_the_bus_when_written`).
    #[test]
    fn only_the_crtc_1_leaves_a_byte_on_the_bus_when_its_registers_are_written() {
        for kind in ALL_TYPES {
            for selected in [31u8, 12] {
                let mut crtc = crtc_with(kind, &[]);
                crtc.core.ar = selected;
                // the write port: selected, RS high, R/W low; the Z80's byte on the pins
                crtc.set_pin(CrtcPin::CS, false);
                crtc.set_pin(CrtcPin::EN, false);
                crtc.set_pin(CrtcPin::RS, true);
                crtc.set_pin(CrtcPin::RW, false);
                crtc.set_data_on_pins(0x12);
                crtc.settle_data_pins();
                let expected = (kind == CrtcType::Crtc1A).then_some(0x7f);
                assert_eq!(crtc.bus_when_written(), expected, "{kind:?} R{selected}");
                assert_eq!(crtc.driven_byte(CrtcPin::D0), None, "{kind:?} R{selected}: not driven");
                assert_eq!(crtc.get_data_from_pins(), 0x12, "{kind:?} R{selected}: the Z80's byte");
                // the select port, a read, a chip not selected: nothing of the kind
                crtc.set_pin(CrtcPin::RS, false);
                assert_eq!(crtc.bus_when_written(), None, "{kind:?} R{selected}, select port");
                crtc.set_pin(CrtcPin::RS, true);
                crtc.set_pin(CrtcPin::RW, true);
                assert_eq!(crtc.bus_when_written(), None, "{kind:?} R{selected}, read");
                crtc.set_pin(CrtcPin::RW, false);
                crtc.set_pin(CrtcPin::CS, true);
                assert_eq!(crtc.bus_when_written(), None, "{kind:?} R{selected}, not selected");
            }
        }
    }

    /// The CURSOR pin is high on the character R14:R15 points to, on the lines R10 to R11 of
    /// its row (R10's bits 6-5 at 00: no blink): once a line, 4 lines a frame here.
    #[test]
    fn the_cursor_pin_is_high_on_its_character() {
        for kind in ALL_TYPES {
            let mut crtc = crtc_with(
                kind,
                &[
                    (0, 63), (1, 40), (2, 46), (3, 0x8e), (4, 38), (6, 25), (7, 30), (9, 7),
                    (12, 0x30), (13, 0), (10, 2), (11, 5), (14, 0x30), (15, 45),
                ],
            );
            // (a first frame for the chip to take its registers, then two counted)
            let frame = 64 * 8 * 39;
            let mut high = 0;
            let mut columns = std::collections::BTreeSet::new();
            for t in 0..3 * frame {
                crtc.pre_tick();
                if t >= frame && crtc.get_pin(CrtcPin::CURSOR) {
                    high += 1;
                    columns.insert(crtc.hcc);
                }
            }
            assert_eq!(high, 2 * 4, "{kind:?}");
            assert_eq!(columns.into_iter().collect::<Vec<_>>(), [5], "{kind:?}: &3000+45 is column 5 of row 1");
        }
    }

    /// C9 is a 5-bit counter: rows of 32 lines (R9=31) still end, on every CRTC
    /// (AMSpiriT Lite and CPCSE: 8 rows of 32 lines make a 256-line frame).
    #[test]
    fn test_rows_of_32_lines() {
        for kind in ALL_TYPES {
            let mut crtc = crtc_with(kind, &[(9, 31), (4, 7), (7, 2), (6, 6)]);
            let width = u64::from(crtc.vsync_height());
            assert_eq!(
                vsync_and_frame_lines(&mut crtc),
                (width, 8 * 32),
                "{kind:?}"
            );
        }
    }

    /// C4 is a 7-bit counter: with R4=127 the frame still ends after row 127 and
    /// takes its R5 lines (AMSpiriT Lite and CPCSE: 128 + 4 lines).
    #[test]
    fn test_r4_127_keeps_the_adjust_lines() {
        for kind in ALL_TYPES {
            let mut crtc = crtc_with(kind, &[(9, 0), (4, 127), (5, 4), (7, 100), (6, 50)]);
            assert_eq!(vsync_and_frame_lines(&mut crtc).1, 128 + 4, "{kind:?}");
        }
    }

    /// A VSYNC that ends while C4 still equals R7 does not start again on the
    /// same row (AMSpiriT Lite and CPCSE: R3=&1E gives 1 line, not the whole row).
    #[test]
    fn test_vsync_does_not_restart_on_the_same_row() {
        for kind in [CrtcType::Crtc0, CrtcType::Crtc3, CrtcType::Crtc4] {
            for (r3, lines) in [(0x1e, 1), (0x4e, 4)] {
                let mut crtc = crtc_with(kind, &[(3, r3)]);
                assert_eq!(
                    vsync_and_frame_lines(&mut crtc),
                    (lines, 39 * 8),
                    "{kind:?} R3={r3:#x}"
                );
            }
        }
        // rows longer than the 16 lines of a CRTC 1/2 VSYNC
        for kind in ALL_TYPES {
            let mut crtc = crtc_with(kind, &[(9, 31), (4, 7), (7, 2), (6, 6)]);
            let width = u64::from(crtc.vsync_height());
            assert_eq!(vsync_and_frame_lines(&mut crtc).0, width, "{kind:?}");
        }
    }

    /// One-row frames (R4=0): C4 stays 0, yet each frame has its VSYNC. On CRTC 3/4
    /// C4 also stays 0 for the R5 lines (ACCC §18.2.4), where a VSYNC starts again and
    /// runs on into the next frame's: 16 lines (AMSpiriT Lite and CPCSE).
    #[test]
    fn test_vsync_every_frame_of_a_single_row() {
        for kind in ALL_TYPES {
            let mut crtc = crtc_with(kind, &[(4, 0), (9, 31), (5, 8), (7, 0), (6, 0)]);
            let width = u64::from(crtc.vsync_height());
            let high = if matches!(kind, CrtcType::Crtc3 | CrtcType::Crtc4) {
                8 + width
            } else {
                width
            };
            assert_eq!(vsync_and_frame_lines(&mut crtc), (high, 32 + 8), "{kind:?}");
        }
    }

    /// A reset forgets the transient state of the previous run.
    #[test]
    fn test_reset_clears_the_vsync_state() {
        let mut crtc = crtc_with(CrtcType::Crtc0, &[(3, 0x1e)]);
        step_while(&mut crtc, false);
        step_while(&mut crtc, true);
        crtc.reset();
        assert!(
            !crtc.vsync_ended_on_r7
                && !crtc.chip.vsync_blocked()
                && !crtc.vsync_skips_first_line_end
        );
    }

    /// ACCC §13.2.2: a CRTC 0 line must reach C0=2 for the next C0=0 to start a
    /// VSYNC, so with R0=1 there is none (AMSpiriT Lite and CPCSE); CRTC 1 has it.
    #[test]
    fn test_crtc0_no_vsync_with_r0_1() {
        let regs = [(0, 1), (1, 1), (2, 1), (3, 0x81)];
        let mut crtc = crtc_with(CrtcType::Crtc0, &regs);
        for _ in 0..200_000 {
            crtc.update_memory_address();
            assert!(!crtc.vsync());
        }
        let mut crtc = crtc_with(CrtcType::Crtc1A, &regs);
        step_while(&mut crtc, false);
    }

    /// ACCC §16.4.3: on CRTC 2 a VSYNC condition met during the HSYNC (R0=31, the
    /// HSYNC of R2=24 runs past C0=0) is a GHOST VSYNC: it runs, the pin stays low
    /// (CPCSE). With R2=0 it is a real one.
    #[test]
    fn test_crtc2_ghost_vsync_during_hsync() {
        let mut crtc = crtc_with(CrtcType::Crtc2, &[(0, 31), (1, 20), (2, 24)]);
        let (ran, _) = vsync_and_frame_lines(&mut crtc);
        assert_eq!(ran, 16);
        for _ in 0..100_000 {
            crtc.update_memory_address();
            assert!(!crtc.core.vs_on);
        }
        let mut crtc = crtc_with(CrtcType::Crtc2, &[(0, 31), (1, 20), (2, 0)]);
        step_while(&mut crtc, false);
        assert!(crtc.core.vs_on);
        // the other chips have no ghost
        let mut crtc = crtc_with(CrtcType::Crtc0, &[(0, 31), (1, 20), (2, 24)]);
        step_while(&mut crtc, false);
        assert!(crtc.core.vs_on);
    }

    /// Interlace sync (R8=1, and R8=3 on CRTC 2): VSYNC every 312.5 lines, the
    /// half line alternating (AMSpiriT Lite and CPCSE), on CRTC 1 to 4.
    #[test]
    fn test_interlace_sync_on_crtc_1_to_4() {
        for kind in [
            CrtcType::Crtc1A,
            CrtcType::Crtc2,
            CrtcType::Crtc3,
            CrtcType::Crtc4,
        ] {
            for r8 in [1, 3] {
                if r8 == 3 && kind != CrtcType::Crtc2 {
                    continue; // interlace video: CRTC 1 has its own, CRTC 3/4 not emulated
                }
                let mut crtc = crtc_with(kind, &[(8, r8)]);
                vsync_and_frame_lines(&mut crtc);
                // characters between VSYNC starts: 312.5 lines of 64 on average
                let mut chars = Vec::new();
                for _ in 0..4 {
                    let mut n = 0u64;
                    while crtc.vsync() {
                        crtc.update_memory_address();
                        n += 1;
                    }
                    while !crtc.vsync() {
                        crtc.update_memory_address();
                        n += 1;
                    }
                    chars.push(n);
                }
                assert_eq!(
                    chars.iter().sum::<u64>(),
                    4 * 20000,
                    "{kind:?} R8={r8}: {chars:?}"
                );
            }
        }
    }

    /// CRTC 3/4 end the line as soon as R0 is lowered below C0; CRTC 0 lets C0 count on to
    /// 255 (AMSpiriT Lite and CPCSE, Shaker A5-A7: R0=3 ruptures).
    #[test]
    fn test_asic_line_ends_when_r0_is_lowered_below_c0() {
        for (kind, at_once) in [
            (CrtcType::Crtc4, true),
            (CrtcType::Crtc3, true),
            (CrtcType::Crtc0, false),
        ] {
            let mut crtc = crtc_with(kind, &[]);
            while crtc.hcc != 40 {
                crtc.update_memory_address();
            }
            let ends = crtc.line_ends;
            crtc.do_write_register(0, 10);
            crtc.update_memory_address();
            assert_eq!(crtc.line_ends == ends + 1, at_once, "{kind:?}");
            if !at_once {
                assert_eq!(crtc.hcc, 41);
            }
        }
    }

    /// CRTC 2 (ACCC §13.4): the frame starts at VMA', which takes R12/R13 at C0=R1 on the
    /// frame's last line. R12/R13 written after that only count from the frame after
    /// (AMSpiriT Lite and CPCSE: Shaker AO, R1>R0, starts every frame from the stale VMA').
    /// CRTC 0 takes R12/R13 at the frame's first line.
    #[test]
    fn test_crtc2_frame_starts_at_vma_prime() {
        for (kind, delayed) in [(CrtcType::Crtc2, true), (CrtcType::Crtc0, false)] {
            let mut crtc = crtc_with(kind, &[]);
            // the last line of the frame, past C0=R1
            while !(crtc.vcc == crtc.regs[4]
                && crtc.vlc == crtc.regs[9]
                && crtc.hcc == crtc.regs[1] + 2)
            {
                crtc.update_memory_address();
            }
            crtc.do_write_register(12, 0x10);
            while !(crtc.vcc == 0 && crtc.vlc == 0 && crtc.hcc == 1) {
                crtc.update_memory_address();
            }
            let expected = if delayed { 0x3000 } else { 0x1000 };
            assert_eq!(crtc.crtc_vma & 0x3fc0, expected, "{kind:?}");
        }
    }

    /// CRTC 1 stops a running HSYNC as soon as R3l=0 is written; CRTC 0 and 2 count on up
    /// to the 4-bit counter coming back to 0 (ACCC 14.5.2, Shaker AY A).
    #[test]
    fn test_r3_zero_written_during_hsync() {
        for (crtc_type, still_running) in [
            (CrtcType::Crtc0, true),
            (CrtcType::Crtc1A, false),
            (CrtcType::Crtc2, true),
        ] {
            let mut crtc = crtc_with(crtc_type, &[(3, 0x8a)]);
            while !(crtc.hsync() && crtc.hsc == 4) {
                crtc.update_memory_address();
            }
            crtc.do_write_register(3, 0x80);
            assert_eq!(crtc.hsync(), still_running, "{crtc_type:?}");
        }
    }

    /// A register write is taken a tick later by a CRTC 0 and 2 than by a CRTC 1; on the tick
    /// before the character clock (the IORQ of an `OUTI`) only the CRTC 0 waits.
    #[test]
    fn test_a_write_is_set_up() {
        for (kind, late, late_before_the_clock) in [
            (CrtcType::Crtc0, 1, 1),
            (CrtcType::Crtc1A, 0, 0),
            (CrtcType::Crtc2, 1, 0),
        ] {
            for first in 0..16 {
                let mut crtc = crtc_with(kind, &[]);
                let taken = (first..first + 2).position(|tick| {
                    for pin in [CrtcPin::CS, CrtcPin::EN, CrtcPin::RW] {
                        crtc.set_pin(pin, false);
                    }
                    crtc.set_phase_ticks(tick % 16);
                    crtc.must_execute_tick()
                });
                let expected = if first == 15 { late_before_the_clock } else { late };
                assert_eq!(taken, Some(expected), "{kind:?}, from the tick {first}");
            }
        }
    }

    /// The HS pin over one character, tick by tick, `write` being a register written on a
    /// tick of it.
    fn hs_of_character(crtc: &mut Crtc, write: Option<(u8, u8, u8)>) -> [bool; 16] {
        let mut levels = [false; 16];
        for (tick, level) in levels.iter_mut().enumerate() {
            crtc.set_phase_ticks(tick as u8);
            if tick == 0 {
                crtc.pre_tick();
            }
            if let Some((_, r, v)) = write.filter(|&(at, ..)| usize::from(at) == tick) {
                crtc.do_write_register(r, v);
                crtc.drive_pins();
            }
            *level = crtc.get_pin(CrtcPin::HS);
        }
        levels
    }

    /// The HS pin from the character C0=`from` on, for `characters` characters.
    fn hs_from(crtc: &mut Crtc, from: u8, characters: usize) -> Vec<bool> {
        while crtc.hcc.wrapping_add(1) != from {
            hs_of_character(crtc, None);
        }
        (0..characters)
            .flat_map(|_| hs_of_character(crtc, None))
            .collect()
    }

    /// `levels` as a string of `#` (high) and `.` (low).
    fn drawn(levels: &[bool]) -> String {
        levels.iter().map(|&high| if high { '#' } else { '.' }).collect()
    }

    /// An ordinary HSYNC is on the HS pin a tick after the chip starts it and ends it.
    #[test]
    fn test_crtc0_hs_pin_of_an_ordinary_hsync() {
        let mut crtc = crtc_with(CrtcType::Crtc0, &[(2, 11), (3, 0x83)]);
        let pin = hs_from(&mut crtc, 11, 4);
        assert_eq!(
            drawn(&pin),
            ".################################################..............."
        );
    }

    /// An HSYNC of two characters (R3l=2) is a plain pulse of 32 ticks on the HS pin of every
    /// chip, after the chip's own output delay: the CRTC 0 does nothing special with it
    /// (doc/R3-2-CRTC0.md).
    #[test]
    fn test_hs_pin_of_a_two_wide_hsync() {
        for (kind, delay) in [(CrtcType::Crtc0, 1), (CrtcType::Crtc1A, 2), (CrtcType::Crtc2, 0)] {
            let mut crtc = crtc_with(kind, &[(2, 11), (3, 0x82)]);
            let pin = hs_from(&mut crtc, 10, 4);
            let expected = format!(
                "{}{}{}",
                ".".repeat(16 + delay),
                "#".repeat(32),
                ".".repeat(16 - delay)
            );
            assert_eq!(drawn(&pin), expected, "{kind:?}");
        }
    }

    /// CRTC 0: R2 rewritten to the next character with R3l=2 gives the same plain pulse
    /// (Shaker AR B1).
    #[test]
    fn test_crtc0_two_wide_hsync_after_late_r2() {
        let mut crtc = crtc_with(CrtcType::Crtc0, &[(2, 40), (3, 0x82)]);
        while crtc.hcc != 9 {
            hs_of_character(&mut crtc, None);
        }
        let mut pin = hs_of_character(&mut crtc, Some((4, 2, 11))).to_vec();
        assert_eq!(crtc.hcc, 10);
        pin.extend(hs_from(&mut crtc, 11, 3));
        assert_eq!(
            drawn(&pin),
            format!("{}{}{}", ".".repeat(17), "#".repeat(32), ".".repeat(15))
        );
    }

    /// CRTC 0: an HSYNC that starts with R3l=2 and whose R3 is raised on its first character
    /// (HBL's main sync) is a plain pulse of the new length.
    #[test]
    fn test_crtc0_two_wide_hsync_made_wide() {
        let mut crtc = crtc_with(CrtcType::Crtc0, &[(2, 11), (3, 0x82)]);
        while crtc.hcc != 9 {
            hs_of_character(&mut crtc, None);
        }
        let mut pin = hs_of_character(&mut crtc, None).to_vec();
        pin.extend(hs_of_character(&mut crtc, Some((4, 3, 0x84))));
        for _ in 0..4 {
            pin.extend(hs_of_character(&mut crtc, None));
        }
        assert_eq!(
            drawn(&pin),
            format!("{}{}{}", ".".repeat(17), "#".repeat(64), ".".repeat(15))
        );
    }

    /// CRTC 0: R3l=2 written on the character before the HSYNC (HBL's panel) gives the same
    /// plain pulse of 32 ticks as an R3l=2 written long before.
    #[test]
    fn test_crtc0_hs_pin_of_a_two_wide_hsync_written_just_before() {
        let mut crtc = crtc_with(CrtcType::Crtc0, &[(2, 11), (3, 0x87)]);
        while crtc.hcc != 9 {
            hs_of_character(&mut crtc, None);
        }
        hs_of_character(&mut crtc, Some((4, 3, 0x82)));
        let pin = hs_from(&mut crtc, 11, 3);
        assert_eq!(
            drawn(&pin),
            format!(".{}{}", "#".repeat(32), ".".repeat(15))
        );
    }

    /// CRTC 0: R3l=2 written during the first character of an HSYNC (HBL's panel) makes it one
    /// of two characters, and nothing else moves on the pin, whenever it is written.
    #[test]
    fn test_crtc0_hs_pin_of_an_hsync_made_two_wide() {
        for written_on in [1, 4, 9] {
            let mut crtc = crtc_with(CrtcType::Crtc0, &[(2, 11), (3, 0x87)]);
            while crtc.hcc != 10 {
                hs_of_character(&mut crtc, None);
            }
            let mut pin = hs_of_character(&mut crtc, Some((written_on, 3, 0x82))).to_vec();
            pin.extend(hs_of_character(&mut crtc, None));
            pin.extend(hs_of_character(&mut crtc, None));
            assert_eq!(
                drawn(&pin),
                format!(".{}{}", "#".repeat(32), ".".repeat(15)),
                "R3 written on tick {written_on}"
            );
        }
    }

    /// ASICs: R2 is not delayed like most registers, and an R2 equal to the character that is
    /// ending is too late (Shaker AR A and B).
    #[test]
    fn test_asic_late_r2() {
        for kind in [CrtcType::Crtc3, CrtcType::Crtc4] {
            for (r2, expected) in [(10, 0), (11, 2)] {
                let mut crtc = crtc_with(kind, &[(3, 0x82)]);
                while !(crtc.hcc == 10 && !crtc.hsync()) {
                    crtc.update_memory_address();
                }
                assert!(!crtc.chip.queue_write(2, r2, false), "R2 is taken at once");
                crtc.do_write_register(2, r2);
                assert!(!crtc.hsync(), "not on the character that ends");
                let mut characters = 0;
                for _ in 0..8 {
                    crtc.update_memory_address();
                    characters += u32::from(crtc.hsync());
                }
                assert_eq!(characters, expected, "{kind:?} R2={r2}");
            }
        }
    }

    /// CRTC 0: an R2.JIT HSYNC with R3l=2 rises when R2 is written and ends where it would have:
    /// 28 ticks on the pin (Shaker AR A).
    #[test]
    fn test_crtc0_two_wide_r2_jit_stays_blanked() {
        let mut crtc = crtc_with(CrtcType::Crtc0, &[(2, 40), (3, 0x82)]);
        while crtc.hcc != 9 {
            hs_of_character(&mut crtc, None);
        }
        let mut pin = hs_of_character(&mut crtc, Some((4, 2, 10))).to_vec();
        assert_eq!(crtc.hcc, 10);
        pin.extend(hs_of_character(&mut crtc, None));
        pin.extend(hs_of_character(&mut crtc, None));
        assert_eq!(
            drawn(&pin),
            ".....############################..............."
        );
    }

    /// CRTC 0: an HSYNC whose counter goes round past 2 and meets R3l=2 later keeps its pin
    /// high to its end (Shaker AY C).
    #[test]
    fn test_crtc0_wrapped_hsync_ending_on_two() {
        let mut crtc = crtc_with(CrtcType::Crtc0, &[(2, 11), (3, 0x8a)]);
        while !(crtc.hsync() && crtc.hsc == 4) {
            hs_of_character(&mut crtc, None);
        }
        crtc.do_write_register(3, 0x82);
        let mut characters = 0;
        while crtc.hsync() {
            let pin = hs_of_character(&mut crtc, None);
            if crtc.hsync() {
                assert_eq!(pin, [true; 16], "{characters} characters on");
            }
            characters += 1;
        }
        assert_eq!(characters, 14);
    }

    /// The CPC+'s split on the last line of frames of one row whose C0 never comes to R1: the
    /// next frame's first line is from R12/R13, the others from SSA (Delirium Tremens' background).
    #[test]
    fn test_crtc3_split_on_a_last_line_that_does_not_reach_r1() {
        let registers = [(0, 15), (1, 63), (2, 63), (4, 0), (5, 0), (9, 3), (12, 0x30), (13, 0)];
        let mut crtc = crtc_with(CrtcType::Crtc3, &registers);
        // (the address each line of the next frame starts from)
        let next_frame = |crtc: &mut Crtc| {
            let frame = crtc.frames;
            while crtc.frames == frame {
                crtc.update_memory_address();
            }
            [0, 1, 2, 3].map(|line| {
                while crtc.vlc != line {
                    crtc.update_memory_address();
                }
                crtc.crtc_vma
            })
        };
        next_frame(&mut crtc);
        assert_eq!(next_frame(&mut crtc), [0x3000; 4]);
        for wave in [0x3020, 0x307f] {
            crtc.set_plus_split(Some((3, wave)));
            assert_eq!(next_frame(&mut crtc), [0x3000, wave, wave, wave]);
        }
        crtc.set_plus_split(Some((4, 0x3040)));
        assert_eq!(next_frame(&mut crtc), [0x3000; 4], "a line the frame has not");
    }

    /// The adjustment's lines (ACCC 11.2.1, with R4=10, R5=16, R9=3): CRTC 1 and 2 go on
    /// counting rows of R9+1 lines, C4 and the video pointer with them.
    #[test]
    fn test_crtc12_rows_go_on_in_the_vertical_adjustment() {
        for crtc_type in [CrtcType::Crtc1A, CrtcType::Crtc2] {
            let mut crtc = crtc_with(crtc_type, &[(4, 10), (9, 3), (6, 127), (7, 127)]);
            // a whole frame first, so that VMA' has been through a real last line
            for row in [5, 6, 5] {
                while crtc.vcc != row {
                    crtc.update_memory_address();
                }
            }
            // (written mid-frame: R5 on a frame's last line is CRTC 1's rupture for dummies)
            crtc.do_write_register(5, 16);
            while !crtc.in_vertical_adjust {
                crtc.update_memory_address();
            }
            let start = crtc.crtc_vma;
            assert_eq!(start, crtc.base_address() + 11 * 40, "{crtc_type:?}");
            for line in 0..16u16 {
                assert_eq!(
                    (u16::from(crtc.vcc.value()), u16::from(crtc.vlc.value())),
                    (11 + line / 4, line % 4),
                    "{crtc_type:?} line {line}"
                );
                assert_eq!(crtc.crtc_vma, start + line / 4 * 40, "{crtc_type:?} line {line}");
                for _ in 0..=crtc.regs[0] {
                    crtc.update_memory_address();
                }
            }
            assert!(!crtc.in_vertical_adjust);
        }
    }

    /// ACCC 11.6.1-11.6.2: a rupture for dummies (R5 raised from 0 on C0=R0, then back to 0) on
    /// row 2 of each frame. Its C9=R9 test uses the frame parity: on one frame of two it fails, VMA'
    /// is not updated and row 3 starts from R12/R13 again: the row repeats. With R5=#10 a CRTC 1B leaves the parity out of
    /// the test, so no row repeats; a 1A, or a 1B with another R5, still repeats.
    #[test]
    fn test_crtc1b_rfd_with_r5_10_leaves_the_parity_out() {
        for (crtc_type, r5, repeats) in [
            (CrtcType::Crtc1A, 0x10, true),
            (CrtcType::Crtc1B, 0x10, false),
            (CrtcType::Crtc1B, 0x01, true),
        ] {
            let mut crtc = crtc_with(crtc_type, &[(4, 10), (9, 7), (6, 127), (7, 127)]);
            let mut repeated = Vec::new();
            for _frame in 0..4 {
                while !(crtc.vcc == 2 && crtc.vlc == 0) {
                    crtc.update_memory_address();
                }
                let r0 = crtc.regs[0];
                step_until_hcc(&mut crtc, r0);
                crtc.do_write_register(5, r5);
                crtc.do_write_register(5, 0);
                while crtc.vcc != 3 {
                    crtc.update_memory_address();
                }
                // the RFD reloads R12/R13 on row 2's lines: row 3 follows on from there unless
                // the C9=R9 test failed and it starts from R12/R13 again
                repeated.push(crtc.crtc_vma == crtc.base_address());
            }
            let label = format!("{crtc_type:?} R5={r5:#x}: {repeated:?}");
            if repeats {
                assert_eq!(repeated.iter().filter(|r| **r).count(), 2, "{label}");
            } else {
                assert!(repeated.iter().all(|r| !r), "{label}");
            }
        }
    }

    /// ACCC 13.7.1.2, Shaker D9 on a real CRTC 1: R0 raised on C0=R0 of the frame's last line by
    /// an `OUT (C),r8`, then R9 and/or R4 moved so that it is not the last one any more, splits
    /// the screen. Returns, for four frames, whether the row after the lengthened line starts from R12/R13
    /// (`split`) and whether the one after it does too (`repeated`).
    fn crtc1_lengthened_last_line(
        r9: u8,
        r4: u8,
        ivm_on_off_row: Option<u8>,
        phase: u8,
    ) -> Vec<(bool, bool)> {
        let mut crtc = crtc_with(CrtcType::Crtc1A, &[(4, 7), (9, 7), (6, 127), (7, 127)]);
        let r0 = crtc.regs[0];
        let ivm_on_off = |crtc: &mut Crtc, row: u8| {
            while !(crtc.vcc == row && crtc.vlc == 0) {
                crtc.update_memory_address();
            }
            crtc.do_write_register(8, 3);
            crtc.do_write_register(8, 0);
        };
        let mut seen = Vec::new();
        for _frame in 0..4 {
            while crtc.vcc != 0 {
                crtc.update_memory_address();
            }
            if ivm_on_off_row == Some(0) {
                ivm_on_off(&mut crtc, 0);
            }
            while !(crtc.vcc == 7 && crtc.vlc == 7) {
                crtc.update_memory_address();
            }
            // the frame's rows follow one another up to there
            assert_eq!(crtc.crtc_vma, crtc.base_address() + 7 * u16::from(crtc.regs[1]));
            step_until_hcc(&mut crtc, r0);
            crtc.set_phase_ticks(phase);
            crtc.do_write_register(0, 127);
            step_until_hcc(&mut crtc, 80);
            crtc.do_write_register(9, r9);
            crtc.do_write_register(4, r4);
            step_until_hcc(&mut crtc, 0);
            crtc.do_write_register(0, r0);
            let split = crtc.crtc_vma == crtc.base_address();
            crtc.do_write_register(4, 20);
            while crtc.vcc == 7 {
                crtc.update_memory_address();
            }
            crtc.do_write_register(9, 7);
            if ivm_on_off_row == Some(10) {
                ivm_on_off(&mut crtc, 10);
            }
            while crtc.vcc != 11 {
                crtc.update_memory_address();
            }
            seen.push((split, crtc.crtc_vma == crtc.base_address()));
            while crtc.vcc != 0 {
                crtc.update_memory_address();
            }
            crtc.do_write_register(4, 7);
        }
        seen
    }

    #[test]
    fn test_crtc1_rfd_by_r0_on_the_last_line() {
        let count = |r9, r4, ivm, phase| {
            let seen = crtc1_lengthened_last_line(r9, r4, ivm, phase);
            (
                seen.iter().filter(|(split, _)| *split).count(),
                seen.iter().filter(|(_, repeated)| *repeated).count(),
            )
        };
        // R9 moved, with or without R4: every frame split, one of two repeats its row
        assert_eq!(count(14, 20, None, 4), (4, 2));
        assert_eq!(count(14, 7, None, 4), (4, 2));
        // the parity set before: every frame repeats; after: none does
        assert_eq!(count(14, 20, Some(0), 4), (4, 4));
        assert_eq!(count(14, 20, Some(10), 4).0, 4);
        // R4 alone: one frame of two is split, and repeats
        assert_eq!(count(7, 20, None, 4), (2, 2));
        assert_eq!(count(7, 20, Some(0), 4), (4, 4));
        // an `OUTI`, on the character's edge (13.7.1.1): nothing
        assert_eq!(count(14, 20, None, 0), (0, 0));
    }

    /// The adjustment's lines on CRTC 3 and 4 (ACCC 11.2.1, 11.2.6: R4=10, R5=16, R9=3): C4 stays on
    /// R4, C9 counts the lines (0 to 15, past R9) and every one starts from the same address.
    #[test]
    fn test_crtc34_c9_counts_the_vertical_adjustment() {
        for crtc_type in [CrtcType::Crtc3, CrtcType::Crtc4] {
            let mut crtc = crtc_with(crtc_type, &[(4, 10), (9, 3), (6, 127), (7, 127)]);
            for row in [5, 6, 5] {
                while crtc.vcc != row {
                    crtc.update_memory_address();
                }
            }
            crtc.do_write_register(5, 16);
            while !crtc.in_vertical_adjust {
                crtc.update_memory_address();
            }
            let start = crtc.crtc_vma;
            for line in 0..16u8 {
                assert_eq!(
                    (crtc.vcc.value(), crtc.vlc.value()),
                    (10, line),
                    "{crtc_type:?} line {line}"
                );
                assert_eq!(crtc.crtc_vma, start, "{crtc_type:?} line {line}");
                for _ in 0..=crtc.regs[0] {
                    crtc.update_memory_address();
                }
            }
            assert!(!crtc.in_vertical_adjust);
        }
    }

    /// CRTC 0 on the frame's last line (R4=10, R9=7, R5=`r5`), at C0=`c0`, writes `writes`;
    /// returns (C4, C9) of the lines that follow, up to the next frame.
    fn crtc0_last_line_writes(r5: u8, c0: u8, writes: &[(u8, u8)]) -> Vec<(u8, u8)> {
        let mut crtc = crtc_with(CrtcType::Crtc0, &[(4, 10), (9, 7), (6, 127), (7, 127)]);
        crtc.do_write_register(5, r5);
        while !(crtc.vcc == 10 && crtc.vlc == 7) {
            crtc.update_memory_address();
        }
        if crtc.hcc != c0 {
            step_until_hcc(&mut crtc, c0);
        }
        for &(r, v) in writes {
            crtc.do_write_register(r, v);
        }
        let mut seen = Vec::new();
        for _ in 0..40 {
            run_line(&mut crtc);
            seen.push((crtc.vcc.value(), crtc.c9()));
            if crtc.vcc.value() == 0 {
                break;
            }
        }
        seen
    }

    /// A CRTC restored in the middle of the frame's last line ends its frame there, as the one it
    /// comes from; an adjustment count no register gives is cut to its 5 bits.
    #[test]
    fn test_a_restored_last_line_ends_the_frame() {
        for kind in [CrtcType::Crtc0, CrtcType::Crtc1A, CrtcType::Crtc2, CrtcType::Crtc3, CrtcType::Crtc4] {
            for (r5, c0) in [(0, 0), (0, 10), (0, 60), (3, 10), (3, 60)] {
                let mut crtc = crtc_with(kind, &[(4, 10), (9, 7), (6, 9), (7, 9)]);
                crtc.do_write_register(5, r5);
                while !(crtc.vcc == 10 && crtc.vlc == 7) {
                    crtc.update_memory_address();
                }
                if crtc.hcc != c0 {
                    step_until_hcc(&mut crtc, c0);
                }
                let mut restored = Crtc::from(kind);
                restored.restore(&crtc.registers(), 0, Some(crtc.counters()));
                for _ in 0..12 {
                    run_line(&mut crtc);
                    run_line(&mut restored);
                    assert_eq!(
                        (restored.vcc.value(), restored.c9()),
                        (crtc.vcc.value(), crtc.c9()),
                        "{kind:?}, R5 {r5}, C0 {c0}"
                    );
                }
            }
        }
        let mut crtc = crtc0();
        let regs = crtc.registers();
        crtc.restore(&regs, 0, Some(CrtcCounters { vtac: 0xff, ..Default::default() }));
        assert_eq!(crtc.vtac, 0x1f);
    }

    /// ACCC 11.2.2, examples 1 to 3: the adjustment's C9 after a last line where R4 and R9 are
    /// left alone (C9 back to 0, C4 on, then up to R5), R4 is moved (C9 counts on up to R5) or
    /// R9 is moved (C4 stays, C9 counts on up to the new R9 first).
    #[test]
    fn test_crtc0_adjustment_counts_c9_against_r9_then_r5() {
        assert_eq!(crtc0_last_line_writes(3, 3, &[]), [(11, 0), (11, 1), (11, 2), (0, 0)]);
        assert_eq!(
            crtc0_last_line_writes(12, 3, &[(4, 20)]),
            [(10, 8), (10, 9), (10, 10), (10, 11), (0, 0)]
        );
        assert_eq!(
            crtc0_last_line_writes(4, 3, &[(9, 9)]),
            [(10, 8), (10, 9), (11, 0), (11, 1), (11, 2), (11, 3), (0, 0)]
        );
    }

    /// ACCC 10.3.1.2 / 12.2: R4 moved on C0==1 of a last line starts the adjustment even with
    /// R5=0: that line is its first one, and C9 counts on (round 31) until it equals R5.
    #[test]
    fn test_crtc0_last_line_undone_on_c0_1_starts_the_adjustment() {
        let seen = crtc0_last_line_writes(0, 1, &[(4, 20)]);
        let expected: Vec<(u8, u8)> =
            (8..32).map(|c9| (10, c9)).chain([(0, 0)]).collect();
        assert_eq!(seen, expected);
        // on C0==0 it only cancels the last line
        let seen = crtc0_last_line_writes(0, 0, &[(4, 20)]);
        assert_eq!(seen[0], (11, 0));
    }

    /// ACCC 10.3.1.2: R9 written on C0==R0 while C9 equalled it: C4 and C9 both step.
    #[test]
    fn test_crtc0_r9_written_on_r0_steps_c4_and_c9() {
        let mut crtc = crtc_with(CrtcType::Crtc0, &[(4, 10), (9, 7), (6, 127), (7, 127)]);
        while !(crtc.vcc == 3 && crtc.vlc == 7) {
            crtc.update_memory_address();
        }
        let r0 = crtc.regs[0];
        step_until_hcc(&mut crtc, r0);
        crtc.do_write_register(9, 9);
        run_line(&mut crtc);
        assert_eq!((crtc.vcc.value(), crtc.vlc.value()), (4, 8));
    }

    /// CRTC 1, an adjustment following C4=0: the video pointer still comes from R12/R13
    /// while C4=1 (ACCC 11.2.4).
    #[test]
    fn test_crtc1_adjustment_after_first_row_reads_r12_again() {
        let mut crtc = crtc_with(CrtcType::Crtc1A, &[(9, 7), (6, 127), (7, 127)]);
        while crtc.vcc != 5 {
            crtc.update_memory_address();
        }
        crtc.do_write_register(4, 0);
        crtc.do_write_register(5, 16);
        while !crtc.in_vertical_adjust {
            crtc.update_memory_address();
        }
        assert_eq!(crtc.vcc.value(), 1);
        assert_eq!(crtc.crtc_vma, crtc.base_address());
    }

    /// CRTC 2: a line that was the last one at C0=0 still loads R12/R13 into VMA' when R9 is
    /// raised before C0=R1 (Shaker B5, leaving a one-line split).
    #[test]
    fn test_crtc2_last_line_survives_r9_raised_before_r1() {
        let mut crtc = crtc_with(CrtcType::Crtc2, &[]);
        while !(crtc.vcc == crtc.regs[4] && crtc.vlc == crtc.regs[9] && crtc.hcc == 5) {
            crtc.update_memory_address();
        }
        crtc.do_write_register(12, 0x10);
        crtc.do_write_register(9, 31);
        while !(crtc.vcc == 0 && crtc.vlc == 0 && crtc.hcc == 0) {
            crtc.update_memory_address();
        }
        assert_eq!(crtc.crtc_vma, crtc.base_address());
    }

    /// CRTC 3 and 4, status 2 bit 3: it flips every 16 CRTC frames, VSYNC or not (ACCC
    /// 21.3.4.2, Shaker DU F).
    #[test]
    fn test_asic_status_2_timer_counts_frames_without_vsync() {
        let mut crtc = crtc_with(CrtcType::Crtc4, &[(4, 0), (9, 0), (7, 127)]);
        let line = |crtc: &mut Crtc| {
            for _ in 0..=crtc.regs[0] {
                crtc.update_memory_address();
            }
            crtc.core.ar = 11;
            crtc.chip.read_register(&<Crtc>::read_context(&mut crtc.core)) & 8
        };
        // (C4 starts past R4: let it go round)
        for _ in 0..256 {
            line(&mut crtc);
        }
        let bits: Vec<u8> = (0..64).map(|_| line(&mut crtc)).collect();
        let flips: Vec<usize> = (1..64).filter(|&i| bits[i] != bits[i - 1]).collect();
        assert!(flips.len() >= 3, "{flips:?}");
        assert!(flips.windows(2).all(|w| w[1] - w[0] == 16), "{flips:?}");
    }

    /// CRTC 3 and 4, status 2 bit 4 (Shaker DU B2, D, G27 and G31 on the real 6128+): 1 all the
    /// time with R5=0; with R5>0, 1 only on the last character of the last adjustment line.
    #[test]
    fn test_asic_status_2_bit_4_marks_the_end_of_the_adjustment() {
        for crtc_type in [CrtcType::Crtc3, CrtcType::Crtc4] {
            let mut crtc = crtc_with(crtc_type, &[(4, 10), (9, 3), (6, 127), (7, 127)]);
            let bit4 = |crtc: &mut Crtc| {
                crtc.core.ar = 11;
                crtc.chip.read_register(&<Crtc>::read_context(&mut crtc.core)) & 0x10
            };
            assert_eq!(bit4(&mut crtc), 0x10, "{crtc_type:?} R5=0");
            crtc.do_write_register(5, 3);
            let mut ones = Vec::new();
            for _ in 0..(64 * 4 * 300) {
                crtc.update_memory_address();
                if bit4(&mut crtc) != 0 {
                    ones.push((crtc.in_vertical_adjust, crtc.vtac, crtc.hcc));
                }
            }
            let r0 = crtc.regs[0];
            assert!(!ones.is_empty(), "{crtc_type:?}");
            assert!(ones.iter().all(|&o| o == (true, 2, r0)), "{crtc_type:?} {ones:?}");
        }
    }

    /// CRTC 2: written on C0=R1 of the frame's last line, R12/R13 are still taken (Shaker ACOPY on a
    /// real CPC); one character later they are not.
    #[test]
    fn test_crtc2_r12_written_on_c0_r1_is_in_time() {
        for (late, expected) in [(0, 0x1000), (1, 0x3000)] {
            let mut crtc = crtc_with(CrtcType::Crtc2, &[]);
            while !(crtc.vcc == crtc.regs[4]
                && crtc.vlc == crtc.regs[9]
                && crtc.hcc == crtc.regs[1] + late)
            {
                crtc.update_memory_address();
            }
            crtc.do_write_register(12, 0x10);
            while !(crtc.vcc == 0 && crtc.vlc == 0 && crtc.hcc == 1) {
                crtc.update_memory_address();
            }
            assert_eq!(crtc.crtc_vma & 0x3fc0, expected, "{late} characters after R1");
        }
    }

    /// CRTC 1: R6=0 is a live BORDER. Set on the last line, it is not latched by the
    /// next frame's C4=R6=0: R6 back to 25 brings the display back (Shaker A3,
    /// AMSpiriT Lite and CPCSE). Written on the first line of a frame it is final.
    #[test]
    fn test_crtc1_r6_zero_border_is_not_latched() {
        let mut crtc = crtc_with(CrtcType::Crtc1A, &[]);
        while !(crtc.vcc == crtc.regs[4] && crtc.vlc == crtc.regs[9]) {
            crtc.update_memory_address();
        }
        crtc.do_write_register(6, 0);
        while crtc.vcc != 1 {
            crtc.update_memory_address();
            assert!(
                !crtc.get_pin(CrtcPin::DE) || crtc.hcc >= crtc.regs[1] || crtc.vcc != 0,
                "R6=0: border"
            );
        }
        crtc.do_write_register(6, 25);
        while crtc.hcc != 5 {
            crtc.update_memory_address();
        }
        assert!(crtc.get_pin(CrtcPin::DE), "R6 back to 25: display");

        // R6=0 written on the first line of the frame: BORDER until the next frame
        while !(crtc.vcc == 0 && crtc.vlc == 0 && crtc.hcc == 5) {
            crtc.update_memory_address();
        }
        crtc.do_write_register(6, 0);
        while crtc.vcc != 1 {
            crtc.update_memory_address();
        }
        crtc.do_write_register(6, 25);
        while crtc.hcc != 5 {
            crtc.update_memory_address();
        }
        assert!(!crtc.get_pin(CrtcPin::DE), "R6=0 on C4=C9=0: final border");
    }

    /// ACCC 18.3.2, Shaker B7 I and AP: on the first line of a frame with R6=0, CRTC 0 and 2
    /// alternate BORDER and video bytes; CRTC 1, and the following lines, do not.
    #[test]
    fn test_r6_zero_conflict_on_the_first_line_of_a_frame() {
        for (crtc_type, conflicts) in [
            (CrtcType::Crtc0, true),
            (CrtcType::Crtc1A, false),
            (CrtcType::Crtc2, true),
        ] {
            let mut crtc = crtc_with(crtc_type, &[]);
            while !(crtc.vcc == crtc.regs[4] && crtc.vlc == crtc.regs[9]) {
                crtc.update_memory_address();
            }
            crtc.do_write_register(6, 0);
            while !(crtc.vcc == 0 && crtc.vlc == 0 && crtc.hcc == 5) {
                crtc.update_memory_address();
            }
            assert_eq!(
                crtc.r6_conflict_first_byte_is_border(),
                conflicts,
                "{crtc_type:?}, first line"
            );
            while !(crtc.vlc == 1 && crtc.hcc == 5) {
                crtc.update_memory_address();
            }
            assert!(
                !crtc.r6_conflict_first_byte_is_border(),
                "{crtc_type:?}, second line"
            );
        }
    }

    /// The CRTC Lab's trick (four real CPC 464 with a CRTC 0): on that line a display skew of 1 or 2 stops
    /// the alternation, from the character R8 is written on; R8=0 starts it again, R8=#30 is all BORDER.
    /// A CRTC 2 has no skew: R8 changes nothing there.
    #[test]
    fn test_the_skew_stops_the_r6_zero_conflict_on_crtc_0() {
        for (crtc_type, by_r8) in [(CrtcType::Crtc0, true), (CrtcType::Crtc2, false)] {
            let mut crtc = crtc_with(crtc_type, &[(1, 64)]);
            while !(crtc.vcc == crtc.regs[4] && crtc.vlc == crtc.regs[9]) {
                crtc.update_memory_address();
            }
            crtc.do_write_register(6, 0);
            // (what R8 is, how much of the character is video)
            for (at, r8, bytes) in [(5, 0x00, 1), (10, 0x10, 2), (15, 0x00, 1), (20, 0x20, 2), (25, 0x30, 0), (30, 0x10, 2)] {
                while !(crtc.vcc == 0 && crtc.vlc == 0 && crtc.hcc == at) {
                    crtc.update_memory_address();
                }
                crtc.do_write_register(8, r8);
                for _ in 0..3 {
                    let shown = 2 * u8::from(crtc.core.display) - u8::from(crtc.r6_conflict_first_byte_is_border());
                    assert_eq!(shown, if by_r8 { bytes } else { 1 }, "{crtc_type:?}, R8=#{r8:02X}, C0={}", crtc.hcc);
                    crtc.update_memory_address();
                }
            }
        }
    }

    /// ACCC 19.2.2 left it open; the CRTC Lab's job 46, on a real CRTC 0: a BORDER R6 reached while R8=#30
    /// makes all BORDER is still there after R8=#00, even with R6 put further.
    #[test]
    fn test_crtc0_border_r6_reached_under_border_on_stays() {
        let mut crtc = crtc_with(CrtcType::Crtc0, &[(6, 10)]);
        let to = |crtc: &mut Crtc, row| {
            while !(crtc.vcc == row && crtc.vlc == 2 && crtc.hcc == 5) {
                crtc.update_memory_address();
            }
        };
        to(&mut crtc, 0);
        to(&mut crtc, 7);
        assert!(crtc.core.display);
        crtc.do_write_register(8, 0x30);
        to(&mut crtc, 12);
        crtc.do_write_register(8, 0x00);
        assert!(!crtc.core.display, "C4=10 went by under R8=#30");
        crtc.do_write_register(6, 25);
        to(&mut crtc, 13);
        assert!(!crtc.core.display, "until the next frame");
        to(&mut crtc, 1);
        assert!(crtc.core.display);
    }

    /// The CRTC Lab's jobs 6 and 7, on a real CRTC 0: the interlace goes on with BORDER ON (R8=#31, #33);
    /// with R6 above R4 a parity stays what it is (ACCC 19.5.2 and 19.6.1, not the pseudo code of 19.8.1),
    /// a line more in every frame of the odd one; R6=R4+1 makes it even, whatever it was.
    #[test]
    fn test_crtc0_parity_with_r6_above_r4() {
        let lines_of_frames = |r8: u8, r6: u8, odd: bool| {
            let mut crtc = crtc_with(CrtcType::Crtc0, &[(6, r6)]);
            while !(crtc.vcc == 1 && crtc.vlc == 0 && crtc.hcc == 1) {
                crtc.update_memory_address();
            }
            crtc.do_write_register(8, r8);
            (crtc.core.parity_frame, crtc.core.parity_r6) = (odd, odd);
            let mut frames = Vec::new();
            for _ in 0..7 {
                let mut lines = 0;
                loop {
                    let row = crtc.vcc.value();
                    crtc.update_memory_address();
                    if crtc.hcc == 0 {
                        lines += 1;
                        if crtc.vcc == 0 && row != 0 {
                            break;
                        }
                    }
                }
                frames.push(lines);
            }
            frames.split_off(3)
        };
        let r4 = crtc_with(CrtcType::Crtc0, &[]).regs[4];
        let whole = 8 * (u32::from(r4) + 1);
        for r8 in [0x01, 0x31] {
            for odd in [false, true] {
                let frozen = whole + u32::from(odd);
                assert_eq!(lines_of_frames(r8, r4 + 5, odd), [frozen; 4], "R8=#{r8:02X}, odd {odd}: it stays");
                assert_eq!(lines_of_frames(r8, r4 + 1, odd), [whole; 4], "R8=#{r8:02X}, odd {odd}: made even");
                let mut two = lines_of_frames(r8, r4 - 5, odd)[..2].to_vec();
                two.sort_unstable();
                assert_eq!(two, [whole, whole + 1], "R8=#{r8:02X}, odd {odd}: one frame in two");
            }
        }
        for r6 in [r4 - 5, r4 + 1, r4 + 5] {
            assert_eq!(lines_of_frames(0x33, r6, true), lines_of_frames(0x03, r6, true), "R6={r6}");
        }
        assert_eq!(lines_of_frames(0, r4 + 5, true), [whole; 4], "no interlace");
    }

    /// ACCC 16.5.1 (Shaker CO): CRTC 0, IVM with R9=7: the VSYNC of R7=1 starts on the sixth line of
    /// the frame, on an odd frame (a row of 4 lines, and a line of wait) as on an even one.
    #[test]
    fn test_crtc0_ivm_vsync_waits_a_line_on_an_odd_row_of_an_odd_frame() {
        for odd in [false, true] {
            let mut crtc = crtc_with(CrtcType::Crtc0, &[(9, 7), (7, 1)]);
            while !(crtc.vcc == crtc.regs[4] && crtc.vlc == crtc.regs[9] && crtc.hcc == 5) {
                crtc.update_memory_address();
            }
            crtc.core.parity_r6 = odd;
            while !(crtc.vcc == 0 && crtc.vlc == 0 && crtc.hcc == 1) {
                crtc.update_memory_address();
            }
            crtc.do_write_register(8, 3);
            let mut lines = 0;
            while !crtc.core.vsync() {
                crtc.update_memory_address();
                if crtc.hcc == 0 {
                    lines += 1;
                }
            }
            assert_eq!(lines, 5, "odd frame: {odd}");
        }
    }

    /// ACCC 19.5.3 (Shaker CO): CRTC 1, IVM with R9 even: each frame's first row has the frame's
    /// parity, with an even number of rows as with an odd one.
    #[test]
    fn test_crtc1_ivm_first_row_has_the_frame_parity() {
        for r4 in [6, 7] {
            let mut crtc = crtc_with(CrtcType::Crtc1A, &[(9, 8), (4, r4), (7, 127)]);
            crtc.do_write_register(8, 3);
            for frame in 0..6 {
                while crtc.vcc == 0 {
                    crtc.update_memory_address();
                }
                while crtc.vcc != 0 {
                    crtc.update_memory_address();
                }
                if frame > 1 {
                    assert_eq!(
                        crtc.vlc.value(),
                        u8::from(crtc.core.parity_frame),
                        "R4={r4}, frame {frame}"
                    );
                }
            }
        }
    }

    /// ACCC 17.1: C0 back to 0 by a 255 -> 0 wrap (R0 lowered under C0) does not start the
    /// display again on CRTC 0 and 2: only a line start (C0=R0) does. CRTC 1 is not verified.
    #[test]
    fn test_c0_wrap_keeps_the_border() {
        for (kind, display) in [
            (CrtcType::Crtc0, false),
            (CrtcType::Crtc1A, true),
            (CrtcType::Crtc2, false),
        ] {
            let mut crtc = crtc_with(kind, &[]);
            while !(crtc.vcc == 2 && crtc.hcc == 50) {
                crtc.update_memory_address();
            }
            let lines = crtc.line_ends;
            crtc.do_write_register(0, 20);
            step_until_hcc(&mut crtc, 5);
            assert_eq!(crtc.line_ends, lines, "{kind:?}: no line end before the wrap");
            assert_eq!(crtc.get_pin(CrtcPin::DE), display, "{kind:?}");
            step_until_hcc(&mut crtc, 0);
            step_until_hcc(&mut crtc, 5);
            assert!(crtc.get_pin(CrtcPin::DE), "{kind:?}: the next line displays");
        }
    }

    /// ACCC 19.5.4 (1.12, Longshot on CPCWiki): with the parity frozen (R6 > R4), R6 written with
    /// the value of C4 in the middle of a line and put back before the line ends still sets
    /// ParityR6: the next frame has the other parity (CRTC 0 and 2).
    #[test]
    fn test_r6_written_with_c4_sets_the_parity() {
        for kind in [CrtcType::Crtc0, CrtcType::Crtc2] {
            let mut crtc = crtc_with(kind, &[(8, 1), (6, 50)]);
            let mut parities = vec![];
            for frame in 0..6 {
                while crtc.vcc == 0 {
                    crtc.update_memory_address();
                }
                if frame == 3 {
                    while !(crtc.vcc == 10 && crtc.hcc == 12) {
                        crtc.update_memory_address();
                    }
                    crtc.do_write_register(6, 10);
                    step_until_hcc(&mut crtc, 18);
                    crtc.do_write_register(6, 50);
                }
                while crtc.vcc != 0 {
                    crtc.update_memory_address();
                }
                parities.push(crtc.core.parity_frame);
            }
            // (each entry is the parity of the frame starting after that loop)
            let p = parities[2];
            assert_eq!(parities[1], p, "{kind:?}: frozen {parities:?}");
            assert_eq!(parities[3..], [!p, !p, !p], "{kind:?}: {parities:?}");
        }
    }

    /// ACCC 12.4.1 (Shaker C7 on the real CPC 2): R9 written with C9 on the row C4=R4, while the
    /// HSYNC runs, still makes the line the frame's last one.
    #[test]
    fn test_crtc2_r9_written_during_hsync_ends_the_frame() {
        let mut crtc = crtc_with(CrtcType::Crtc2, &[(4, 1)]);
        while !(crtc.vcc == 1 && crtc.vlc == 1 && crtc.hcc == crtc.regs[2] + 2) {
            crtc.update_memory_address();
        }
        assert!(crtc.hsync());
        crtc.do_write_register(9, 1);
        step_until_hcc(&mut crtc, 0);
        assert_eq!((crtc.vcc.value(), crtc.vlc.value()), (0, 0));
    }

    /// ACCC 12.4.1: on C0==0 of a CRTC 2 last line, R4 written with another value is in time for
    /// the evaluation: the line is not a last one, C4 goes on.
    #[test]
    fn test_crtc2_r4_written_on_c0_zero_undoes_the_last_line() {
        for (r4, c4_next) in [(38, 0), (10, 39)] {
            let mut crtc = crtc_with(CrtcType::Crtc2, &[]);
            while !(crtc.vcc == crtc.regs[4] && crtc.vlc == crtc.regs[9] && crtc.hcc == 0) {
                crtc.update_memory_address();
            }
            crtc.do_write_register(4, r4);
            step_until_hcc(&mut crtc, 1);
            step_until_hcc(&mut crtc, 0);
            assert_eq!(crtc.vcc.value(), c4_next, "R4={r4}");
        }
    }
}
