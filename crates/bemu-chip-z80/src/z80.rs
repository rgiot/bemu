//! The Z80: its pins, its registers and flags, and the chip a board clocks (one call per
//! T-state). What it does on those T-states is in the modules declared at the end of this file:
//! the bus cycles (`bus_cycles.rs`), what each instruction does (`execute.rs`), the end of an
//! instruction and the interrupts (`interrupts.rs`), MEMPTR (`memptr.rs`), a memory cycle in one
//! step where a board may (`whole_cycles.rs`). What an instruction is made of
//! comes from tables written at build time (`opcodes.rs`, `states.rs`, `tstates.rs`).

use bemu_base::shortcut::Shortcuts;
use bemu_base::chip::*;

use crate::arithmetic::set_bit;
use crate::opcodes::*;
use crate::registers::*;
use crate::registers_identifiers::*;
use crate::states::*;

use std::fmt::Debug;
use std::ops::BitAnd;

use super::alu;
use cpclib_asm::preamble::{FlagTest, Mnemonic};

/// The register a `Reg16` names, as a reference or as a mutable one (`mut`): one list for both.
macro_rules! reg16_select {
    ($cpu:ident, $register:expr $(, $mutable:tt)?) => {
        match $register {
            Reg16::Af => &$($mutable)? $cpu.af,
            Reg16::Hl => &$($mutable)? $cpu.hl,
            Reg16::De => &$($mutable)? $cpu.de,
            Reg16::Bc => &$($mutable)? $cpu.bc,
            Reg16::Wz => &$($mutable)? $cpu.wz,

            Reg16::Af2 => &$($mutable)? $cpu.af2,
            Reg16::Hl2 => &$($mutable)? $cpu.hl2,
            Reg16::De2 => &$($mutable)? $cpu.de2,
            Reg16::Bc2 => &$($mutable)? $cpu.bc2,

            Reg16::Ix => &$($mutable)? $cpu.ix,
            Reg16::Iy => &$($mutable)? $cpu.iy,
            Reg16::Pc => &$($mutable)? $cpu.pc,
            Reg16::Sp => &$($mutable)? $cpu.sp,
        }
    };
}

/// The 16-bit registers by their name: for each, the method that reads it and, when one is
/// given, the method that sets it.
macro_rules! reg16_accessors {
    ($($register:ident: $get:ident $(, $set:ident)?;)*) => {
        impl Z80 {$(
            #[inline]
            pub fn $get(&self) -> u16 {
                self.reg16(Reg16::$register).value()
            }
            $(
                #[inline]
                pub fn $set(&mut self, value: u16) {
                    self.reg16_mut(Reg16::$register).set(value)
                }
            )?
        )*}
    };
}

/// The 8-bit registers by their name: the method that reads each.
macro_rules! reg8_getters {
    ($($register:ident: $get:ident;)*) => {
        impl Z80 {$(
            #[inline]
            pub fn $get(&self) -> u8 {
                self.reg8(Reg8::$register).value()
            }
        )*}
    };
}

// http://www.z80.info/zinout.htm#Z80CPU
#[allow(non_camel_case_types)]
#[derive(Copy, Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
#[repr(u64)]
pub enum Z80Pin {
    A11 = 1 << 0,
    A12 = 1 << 1,
    A13 = 1 << 2,
    A14 = 1 << 3,
    A15 = 1 << 4,
    Neg_CLK = 1 << 5,
    /// Data bus in/out
    D4 = 1 << 6,
    /// Data bus in/out
    D3 = 1 << 7,
    /// Data bus in/out
    D5 = 1 << 8,
    /// Data bus in/out
    D6 = 1 << 9,
    VCC = 1 << 10,
    /// Data bus in/out
    D2 = 1 << 11,
    /// Data bus in/out
    D7 = 1 << 12,
    /// Data bus in/out
    D0 = 1 << 13,
    /// Data bus in/out
    D1 = 1 << 14,
    Neg_INT = 1 << 15,
    Neg_NMI = 1 << 16,
    Neg_HALT = 1 << 17,
    Neg_MREQ = 1 << 18,
    Neg_IORQ = 1 << 19,
    A10 = 1 << 20,
    A9 = 1 << 21,
    A8 = 1 << 22,
    A7 = 1 << 23,
    A6 = 1 << 24,
    A5 = 1 << 25,
    A4 = 1 << 26,
    A3 = 1 << 27,
    A2 = 1 << 28,
    A1 = 1 << 29,
    A0 = 1 << 30,
    GND = 1 << 31,
    Neg_RFSH = 1 << 32,
    Neg_M1 = 1 << 33,
    Neg_RESET = 1 << 34,
    Neg_BUSRQ = 1 << 35,
    Neg_WAIT = 1 << 36,
    Neg_BUSACK = 1 << 37,
    Neg_WR = 1 << 38,
    Neg_RD = 1 << 39,
}

impl From<&Z80Pin> for u64 {
    fn from(val: &Z80Pin) -> Self {
        *val as u64
    }
}

impl From<Z80Pin> for u64 {
    fn from(val: Z80Pin) -> Self {
        val as u64
    }
}

/// Set of Z80Pin for the data bus
const Z80_PIN_DATA_BUS: [Z80Pin; 8] = [
    Z80Pin::D7,
    Z80Pin::D6,
    Z80Pin::D5,
    Z80Pin::D4,
    Z80Pin::D3,
    Z80Pin::D2,
    Z80Pin::D1,
    Z80Pin::D0,
];

/// Set of Z80Pin for the address bus
const PIN_ADDRESS_BUS: [Z80Pin; 16] = [
    Z80Pin::A15,
    Z80Pin::A14,
    Z80Pin::A13,
    Z80Pin::A12,
    Z80Pin::A11,
    Z80Pin::A10,
    Z80Pin::A9,
    Z80Pin::A8,
    Z80Pin::A7,
    Z80Pin::A6,
    Z80Pin::A5,
    Z80Pin::A4,
    Z80Pin::A3,
    Z80Pin::A2,
    Z80Pin::A1,
    Z80Pin::A0,
];

#[repr(u8)]
#[derive(Copy, Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub enum Z80Flags {
    // Set if the 2-complement value is negative. It’s simply a copy of the most significant bit.
    S = 1 << 7,
    // Set if the result is zero.
    Z = 1 << 6,
    // A copy of bit 5 of the result
    Y = 1 << 5,
    // The half-carry of an addition/subtraction (from bit 3 to 4). Needed for BCD correctionwithDAA.
    H = 1 << 4,
    // A copy of bit 3 of the result
    X = 1 << 3,
    // This flag can either be the parity of the result (PF), or the2-compliment signed overflow (VF): set if 2-compliment value doesn’t fit in the register
    P = 1 << 2,
    // Shows whether the last operation was an addition (0) or an subtraction (1).  Thisinformation is needed forDAA.
    N = 1 << 1,
    // The carry flag, set if there was a carry after the most significant bit.
    C = 1 << 0,
}

impl BitAnd<Z80Flags> for u8 {
    type Output = u8;
    fn bitand(self, rhs: Z80Flags) -> Self::Output {
        self & rhs as u8
    }
}

impl Z80Flags {
    /// Properly set the flag to the given byte
    #[inline]
    pub fn set(&self, value: bool, byte: &mut u8) {
        let mask = *self as u8;

        if value {
            *byte |= mask;
        } else {
            *byte &= !mask;
        }
    }

    /// Check if the flag is set
    #[inline]
    pub fn is_on(&self, byte: u8) -> bool {
        let mask = *self as u8;

        byte & mask != 0
    }

    #[inline]
    pub fn is_off(&self, byte: u8) -> bool {
        !self.is_on(byte)
    }
}

#[derive(Debug, PartialEq, Clone, Copy, Default, serde::Serialize, serde::Deserialize)]
pub enum InterruptMode {
    Mode0,
    #[default]
    Mode1,
    Mode2,
}

#[derive(Default, Debug, serde::Serialize, serde::Deserialize)]
/// https://gist.github.com/drhelius/8497817
pub struct Z80 {
    /// Encoding of the 40 Z80Pin
    pins: PinsBuffer,
    /// State of the Z80 state-machine
    pub next_state: MCycle,

    pub pc: Register16,
    pub sp: Register16,

    pub af: Register16,
    pub af2: Register16,

    pub hl: Register16,
    pub bc: Register16,
    pub de: Register16,

    pub(crate) hl2: Register16,
    pub(crate) bc2: Register16,
    pub(crate) de2: Register16,

    pub ix: Register16,
    pub iy: Register16,
    pub(crate) wz: Register16,
    /// MEMPTR, the internal address register as programs see it: through
    /// the X and Y flags of BIT n,(HL) (its high byte) and as the base CPI
    /// and CPD step. Kept apart from `wz`, which this core also uses to
    /// hold operands and data in the middle of an instruction; set by
    /// `memptr_on_read` and `memptr_after` from the instruction executed (`memptr.rs`).
    memptr: u16,

    pub i: Register8,
    pub r: Register8,

    /// Instruction Register / contains the opcode of interest
    pub ir: Register8,

    pub iff1: bool,
    pub iff2: bool,
    pub im: InterruptMode,

    /// Refresh adr
    /// XXX Not handled at all by the emulator
    pub(crate) refresh_addr: u16,

    /// Information for the current opcode - Setup after fetching the very first byte
    #[serde(with = "crate::states::opcode_key")]
    pub(crate) opcode_information: Option<&'static OpcodeInformation>,

    /// Some instruction using ix and read & write need to have a correction of timing
    /// Note that it is un unrealistic workaround as the lost timing appears BEFORE the read
    expect_additional_fake_cycle: u8,

    /// CPU has received an interruption (remember GA send it only during 1.4ms but an instruction can take 6 nops)
    interruption_received: bool,

    /// An interrupt cannot be taken right after EI (ACCC 27.3.3): the
    /// instruction following it always runs. Counts the instruction ends
    /// still shadowed.
    ei_shadow: u8,

    /// The instruction ending is `LD A,I` or `LD A,R`: on the NMOS Z80, an interrupt accepted
    /// right after it leaves P/V at 0 instead of IFF2 (Kevin Thacker's acid test
    /// "ld a,r/ld a,i p/v int test", on a CPC).
    ld_a_ir_ending: bool,

    /// Q: the flags the previous instruction wrote, 0 when it wrote none (SCF and CCF of a Zilog Z80
    /// take their X and Y from it). `flags_written` tells that the running instruction writes some.
    q: u8,
    flags_written: bool,

    /// An interrupt is being answered: from its acknowledge to the start of the next
    /// instruction (its M1 has a fifth T-state, see `internal_after_cycle`).
    interrupt_response: bool,

    /// IM 2 response: 0 = none, 1 = the return address is being pushed, 2 = the
    /// vector is being read (address `I<<8 | #FF`, the data bus being pulled up).
    im2_stage: u8,

    /// A non-maskable interrupt is waiting for the end of the instruction.
    nmi_pending: bool,
    /// The interrupt being answered is an NMI: its M1 is an ordinary read (no acknowledge), and
    /// it calls &0066.
    nmi_in_progress: bool,
    /// The low byte of the IM 2 table entry, put on the bus by the device that interrupts (a
    /// Z80 CTC); none, the data bus floats at &FF as on a bare CPC.
    interrupt_vector: Option<u8>,

    /// Where the instruction being executed started, and what it is - to know
    /// where its last T-state falls (see `tstates`).
    instr_start_pc: u16,
    instr_prefix: OpcodePrefix,
    instr_op: u8,
    /// T-states left idle at the end of the last microsecond of the last
    /// executed instruction (0 to 3).
    last_idle_t: u8,
    /// Internal T-states still to run before the next bus cycle, or before the instruction
    /// ends: the Z80 does nothing on its pins during them.
    #[serde(default)]
    idle_t: u8,
    /// The instruction ends with the T-state under way, or with the last of `idle_t`.
    #[serde(default)]
    finish_pending: bool,
    /// Bus cycles the instruction has done so far (opcode fetches, memory and I/O cycles).
    #[serde(default)]
    bus_cycles: u8,
    /// The instruction under way is decoded: `instr_prefix` and `instr_op` are its own.
    #[serde(default)]
    decoded: bool,
    /// Its condition holds: the jump, the call or the return is taken (DJNZ: B is not 0).
    #[serde(default)]
    branch_taken: bool,
    /// T-states of an interrupt acknowledge done before /IORQ falls: its T1 and T2.
    #[serde(default)]
    ack_t: u8,
    /// The instruction that just ended did so on the T3 of a memory write, and took no
    /// interrupt: /INT is looked at once more, on the T-state that follows.
    ///
    /// FITTED, to the photographs of CLAUDESTRAD's INTPOS3 and INTREP on a real 6128. The Gate
    /// Array's /INT falls on the same T-state of a microsecond every time, and what a loop of
    /// one instruction does with it tells where that instruction looked at /INT:
    ///
    /// | instruction | its last T-state               | an /INT of its last microsecond |
    /// |-------------|--------------------------------|---------------------------------|
    /// | `NOP`       | T4 of the fetch (4th of the us)| taken                           |
    /// | `LD A,(nn)` | T3 of a read (3rd)             | missed                          |
    /// | `INC HL`    | 2nd internal T-state (2nd)     | missed                          |
    /// | `LD A,R`    | the internal T-state (1st)     | missed                          |
    /// | `LD (HL),A` | T3 of the write (3rd)          | taken                           |
    ///
    /// A read and a write end on the same T-state of the microsecond, and only the write takes
    /// the interrupt. The data sheet's rule (/INT sampled on the rising edge of the last
    /// T-state, whatever the cycle) gives `LD (HL),A` the answer of `LD A,(nn)`; why the real
    /// Z80A differs is not known to us. So the rule here is the smallest one that gives the
    /// five answers: after a memory write that ends an instruction, /INT is looked at one
    /// T-state more, and an interrupt taken there starts its acknowledge on that T-state, as
    /// one taken on the write's T3 does.
    ///
    /// Only `LD (HL),A` was photographed. The rule is applied to the instructions without an
    /// index register that end on a write's T3, as the Z80 of whole microseconds did, and not
    /// to the others (see `Z80::looks_at_int_after_its_write`).
    #[serde(default)]
    late_int: bool,
    /// An input's T3 has run: the data bus is latched and /IORQ let go when it ends, as the
    /// next T-state starts.
    #[serde(default)]
    input_ending: bool,
    /// An output's T3 has run: /IORQ and /WR are let go when it ends.
    #[serde(default)]
    output_ending: bool,

    /// Low byte of a not-yet-completed SSM (ScreenShot Management) pair:
    /// set when an "ED <neutral>" instruction is executed and we're
    /// waiting to see whether the very next instruction is also
    /// "ED <neutral>" (see SSM-STANDARD-EN.pdf).
    pending_ssm_low: Option<u8>,

    /// SSM codes detected since the last call to `take_ssm_codes`.
    ssm_codes: Vec<u16>,
}

/// Flags related code
impl Z80 {
    /// Check if the flag test is successfull
    #[inline]
    pub fn test_flag(&self, flag_test: FlagTest) -> bool {
        let flag = self.reg8(Reg8::F).value();
        match flag_test {
            FlagTest::NZ => Z80Flags::Z.is_off(flag),
            FlagTest::Z => Z80Flags::Z.is_on(flag),

            FlagTest::NC => Z80Flags::C.is_off(flag),
            FlagTest::C => Z80Flags::C.is_on(flag),

            FlagTest::PO => Z80Flags::P.is_off(flag),
            FlagTest::PE => Z80Flags::P.is_on(flag),

            FlagTest::P => Z80Flags::S.is_off(flag),
            FlagTest::M => Z80Flags::S.is_on(flag),
        }
    }

    #[inline]
    pub fn get_flag(&self, flag: Z80Flags) -> bool {
        let f = self.reg8(Reg8::F).value();
        flag.is_on(f)
    }

    #[inline]
    pub fn set_flag(&mut self, flag: Z80Flags, val: bool) {
        self.flags_written = true;
        let f = &mut self.reg8_mut(Reg8::F).val;
        flag.set(val, f);
    }

    #[inline]
    pub fn set_flag_on(&mut self, flag: Z80Flags) {
        self.set_flag(flag, true);
    }

    #[inline]
    pub fn set_flag_off(&mut self, flag: Z80Flags) {
        self.set_flag(flag, false);
    }

    #[inline]
    pub fn flag(&self, flag: Z80Flags) -> bool {
        let flags = self.reg8(Reg8::F).value();
        flag.is_on(flags)
    }

    /// The F register.
    #[inline]
    fn flags(&self) -> u8 {
        self.reg8(Reg8::F).value()
    }

    #[inline]
    fn set_flags(&mut self, flags: u8) {
        self.flags_written = true;
        self.reg8_mut(Reg8::F).set(flags);
    }
}

impl Z80 {
    /// Check if at the next tick the CPU will start the very beginning of an instruction
    pub fn is_aligned_with_new_instruction(&self) -> bool {
        self.at_instruction_start()
    }

    /// Provide the information for the current instruction to execute
    fn opcode_information(&self) -> Option<&OpcodeInformation> {
        self.opcode_information
    }
    /// Get the appropriate (inner) 16bits register in a mutable state
    pub fn reg16_mut(&mut self, reg: Reg16) -> &mut Register16 {
        reg16_select!(self, reg, mut)
    }

    pub fn reg16(&self, reg: Reg16) -> &Register16 {
        reg16_select!(self, reg)
    }

    pub fn reg8_mut(&mut self, reg: Reg8) -> &mut Register8 {
        match reg {
            Reg8::I => &mut self.i,
            Reg8::R => &mut self.r,
            _ => {
                let r16 = self.reg16_mut(reg.full());
                if reg.is_high() {
                    r16.high_mut()
                } else {
                    r16.low_mut()
                }
            }
        }
    }

    pub fn reg8(&self, reg: Reg8) -> &Register8 {
        match reg {
            Reg8::I => &self.i,
            Reg8::R => &self.r,
            _ => {
                let r16 = self.reg16(reg.full());
                if reg.is_high() {
                    r16.high()
                } else {
                    r16.low()
                }
            }
        }
    }
}

impl Z80 {
    pub fn next_state(&self) -> &MCycle {
        &self.next_state
    }
}

/// Get registers value
impl Z80 {
    /// The last instruction (the one an interrupt is taken after) is a single byte with no memory
    /// access: no prefix, no operand, nothing read or written (HALT, NOP, INC A...). The CPC+'s
    /// vectored interrupt bug spares them.
    pub fn last_instruction_is_one_byte_without_memory_access(&self) -> bool {
        let info = OpcodePrefix::None.opcode_information(self.instr_op);
        self.instr_prefix == OpcodePrefix::None
            && info.nb_additional_opcode_bytes == 0
            && info.nb_bytes_to_read == 0
            && info.nb_bytes_to_write == 0
    }

    pub fn iff1(&self) -> bool {
        self.iff1
    }

    pub fn iff2(&self) -> bool {
        self.iff2
    }

    /// Force both interrupt flip-flops.
    pub fn set_iffs(&mut self, iff1: bool, iff2: bool) {
        self.iff1 = iff1;
        self.iff2 = iff2;
    }

    pub fn im(&self) -> InterruptMode {
        self.im
    }

    /// Force the interrupt mode (e.g. when restoring a snapshot, which
    /// records it directly rather than as the `IM n` that set it).
    pub fn set_im(&mut self, im: InterruptMode) {
        self.im = im;
    }

    /// Force I and R (the refresh counter) directly - as opposed to how
    /// they're normally reached, through `LD A,I`/`LD A,R`/`LD I,A`/`LD R,A`
    /// or the M1-cycle refresh itself.
    pub fn set_i_and_r(&mut self, i: u8, r: u8) {
        self.reg8_mut(Reg8::I).set(i);
        self.reg8_mut(Reg8::R).set(r);
    }
}

reg16_accessors! {
    Pc: pc, set_pc;
    Sp: sp, set_sp;
    Af: af, set_af;
    Af2: af2;
    Bc: bc, set_bc;
    De: de, set_de;
    Hl: hl, set_hl;
    Ix: ix, set_ix;
    Iy: iy, set_iy;
}

reg8_getters! {
    A: a;
    B: b;
    D: d;
    H: h;
    Ixh: ixh;
    Iyh: iyh;
    C: c;
    E: e;
    L: l;
    Ixl: x;
    Iyl: y;
}

impl Z80 {
    pub(crate) fn set_a(&mut self, value: u8) {
        self.reg16_mut(Reg16::Af).high_mut().set(value)
    }
}

impl AddressChip for Z80 {
    fn pins_address() -> &'static [Self::PinType; 16] {
        &PIN_ADDRESS_BUS
    }
}

impl DataChip for Z80 {
    fn pins_data() -> &'static [Self::PinType; 8] {
        &Z80_PIN_DATA_BUS
    }
}

// The buses in one operation each, instead of a pin at a time: the pins are numbered as on the
// package, so A15-A11 are bits 4-0 of the pin word in that order, A10-A0 bits 20-30 in the
// reverse order, and the data bus bits 6-14 around VCC (bit 10).
const ADDRESS_HIGH_PINS: u64 = 0x1f;
const ADDRESS_LOW_PINS: u64 = 0x7ff << 20;
const DATA_PINS: u64 = 0x7bc0;

/// The pins of a bus, as one mask.
const fn pins_mask<const N: usize>(pins: &[Z80Pin; N]) -> u64 {
    let mut mask = 0;
    let mut i = 0;
    while i < N {
        mask |= pins[i] as u64;
        i += 1;
    }
    mask
}
const _: () = assert!(pins_mask(&PIN_ADDRESS_BUS) == ADDRESS_HIGH_PINS | ADDRESS_LOW_PINS);
const _: () = assert!(pins_mask(&Z80_PIN_DATA_BUS) == DATA_PINS);
const _: () = assert!(Z80Pin::A11 as u64 == 1 << 0 && Z80Pin::A15 as u64 == 1 << 4);
const _: () = assert!(Z80Pin::A10 as u64 == 1 << 20 && Z80Pin::A0 as u64 == 1 << 30);

impl WriteAddressChip for Z80 {
    #[inline]
    fn set_address_on_pins(&mut self, addr: u16) {
        // (reversed over 32 bits, A0 is bit 31 and A10 bit 21: one too high)
        let low = u64::from(u32::from(addr).reverse_bits() >> 1) & ADDRESS_LOW_PINS;
        let pins = &mut self.pins.1;
        *pins = (*pins & !(ADDRESS_HIGH_PINS | ADDRESS_LOW_PINS)) | u64::from(addr >> 11) | low;
    }
}

impl ReadAddressChip for Z80 {
    #[inline]
    fn get_address_from_pins(&self) -> u16 {
        let pins = self.pins.1 as u32;
        let high = ((pins & ADDRESS_HIGH_PINS as u32) as u16) << 11;
        high | ((pins << 1).reverse_bits() as u16 & 0x7ff)
    }
}

impl WriteDataChip for Z80 {
    #[inline]
    fn set_data_on_pins(&mut self, data: u8) {
        let d = u64::from(data);
        let bits = (d & 0x03) << 13 // D0, D1
            | (d & 0x04) << 9 // D2
            | (d & 0x08) << 4 // D3
            | (d & 0x10) << 2 // D4
            | (d & 0x60) << 3 // D5, D6
            | (d & 0x80) << 5; // D7
        let pins = &mut self.pins.1;
        *pins = (*pins & !DATA_PINS) | bits;
    }
}

impl ReadDataChip for Z80 {
    #[inline]
    fn get_data_from_pins(&self) -> u8 {
        let p = self.pins.1;
        ((p >> 13) & 0x03
            | (p >> 9) & 0x04
            | (p >> 4) & 0x08
            | (p >> 2) & 0x10
            | (p >> 3) & 0x60
            | (p >> 5) & 0x80) as u8
    }
}

impl Chip for Z80 {
    type PinType = Z80Pin;

    #[inline(always)]
    fn pins_buffer_mut(&mut self) -> &mut PinsBuffer {
        &mut self.pins
    }
    #[inline(always)]
    fn pins_buffer(&self) -> &PinsBuffer {
        &self.pins
    }

    fn must_execute_tick(&self) -> bool {
        self.get_pin(Z80Pin::Neg_CLK)
            && (self.get_pin(Z80Pin::Neg_WAIT) || !self.samples_wait())
    }

    fn tick(&mut self) {
        if self.get_pin(Z80Pin::Neg_CLK) {
            self.t_state(self.get_pin(Z80Pin::Neg_WAIT));
        }
    }

    fn execute_tick(&mut self) {
        // the end of an I/O cycle's T3: this clock's edge
        if std::mem::take(&mut self.output_ending) {
            bemu_base::set_pins!(self, Z80Pin; Neg_IORQ => true, Neg_WR => true);
        }
        // (a clock driven without its falling edge, as the unit tests do: the input ends here)
        if std::mem::take(&mut self.input_ending) {
            if let MCycle::Input(TState::T4, nb) = self.next_state {
                self.read_cycle_end(nb);
                self.cycle_done();
            }
        }
        // /INT is looked at on every T-state; the last one of the instruction decides
        if !self.get_pin(Z80Pin::Neg_INT) && !self.next_state.is_interruption() {
            self.interruption_received |= true;
        }
        // (FITTED: one T-state more after an instruction that ended on a write, see `late_int`)
        if std::mem::take(&mut self.late_int) && self.interruption_received && self.iff1 {
            self.take_interrupt();
        }
        if self.idle_t == 0 && self.next_state.is_new_opcode() {
            self.interrupt_response = false;
            self.bus_cycles = 0;
            self.decoded = false;
        }
        if self.idle_t > 0 {
            self.idle_t -= 1;
            if self.idle_t == 0 && std::mem::take(&mut self.finish_pending) {
                self.finish_now();
            }
            return;
        }
        self.run_state();
    }

    fn reset(&mut self) {
        self.reset_chip();
    }
}

impl Z80 {
    /// A T-state, the clock high, with the level of /WAIT: the one the bus cycle has next, or
    /// the wait state it stays on while /WAIT is low where it looks at it.
    #[inline(always)]
    fn t_state(&mut self, wait_n: bool) {
        if wait_n || !self.samples_wait() {
            self.execute_tick();
        } else if matches!(self.next_state, MCycle::Write(TState::T2, _)) {
            // a write's T2 with /WAIT low: /WR goes down all the same, the cycle only goes on
            // to its T3 when /WAIT lets it
            self.off(Z80Pin::Neg_WR);
        }
    }

    /// A T-state with /WAIT and /INT as given, put on the pins: what [`Chip::tick`] does with
    /// the clock pin high, which a board that steps the Z80 by its T-states does not move.
    ///
    /// SHORTCUT: only at the precision of a NOP, never on the ticks.
    #[inline(always)]
    pub fn shortcut_t_state(&mut self, _permit: Shortcuts, wait_n: bool, int_n: bool) {
        debug_assert!(self.get_pin(Z80Pin::Neg_CLK), "the clock pin is high");
        bemu_base::set_pins!(self, Z80Pin; Neg_WAIT => wait_n, Neg_INT => int_n);
        self.t_state(wait_n);
    }

    fn reset_chip(&mut self) {
        self.pins = (0, 0).into();

        bemu_base::set_pins!(self, Z80Pin;
            Neg_MREQ => true, Neg_IORQ => true, Neg_WR => true,
            Neg_RD => true, Neg_M1 => true, Neg_RFSH => true,
        );

        self.next_state = MCycle::NEW_OPCODE;
        self.idle_t = 0;
        self.finish_pending = false;
        self.bus_cycles = 0;
        self.decoded = false;
        self.ack_t = 0;
        self.late_int = false;
        self.input_ending = false;
        self.output_ending = false;

        self.sp.set(0xffff);
        self.pc.set(0x0000);
        self.af.set(0xffff);
        self.i.set(0);
        self.r.set(0);
        self.iff1 = false;
        self.iff2 = false;
        // what the instruction before was about to do is over
        self.ei_shadow = 0;
        self.interruption_received = false;
        self.interrupt_response = false;
        self.im2_stage = 0;
        self.nmi_pending = false;
        self.nmi_in_progress = false;
        self.ld_a_ir_ending = false;
        self.expect_additional_fake_cycle = 0;
        self.pending_ssm_low = None;
        // Real Z80 hardware always resets into Interrupt Mode 0 - firmware
        // explicitly executes `IM 1` as one of its first instructions
        // (the whole CPC interrupt architecture depends on IM1's constant
        // 0x0038 vector). Defaulting the reset state to Mode1 skipped that
        // and hid whatever a real machine's Mode 0 window would do if an
        // interrupt happened to land before firmware got there.
        self.im = InterruptMode::Mode0;
    }
}

/// SSM (ScreenShot Management) support - see SSM-STANDARD-EN.pdf.
///
/// SSM repurposes the 177 "neutral" ED-prefixed suffix bytes that don't
/// correspond to any real Z80A instruction: two of them executed back to
/// back (ED <LL> immediately followed by ED <HH>) form a 16-bit request
/// code (HH*256+LL) that an SSM-aware emulator can react to (e.g. saving a
/// screenshot or a snapshot). Any other fully-decoded instruction in
/// between - including a real (non-neutral) ED instruction - cancels the
/// pending pair.
impl Z80 {
    /// Whether `byte`, used as an ED-prefix suffix, is one of the codes the
    /// SSM standard reserves as "neutral" and therefore eligible to take
    /// part in an SSM request. The ranges are the standard's, not simply
    /// "every undefined ED opcode": #FE/#FF are deliberately excluded from
    /// this pool since they're reserved to build the FFxx meta-codes.
    fn is_ssm_neutral_ed_suffix(byte: u8) -> bool {
        matches!(byte,
            0x00..=0x3F
            | 0x7F..=0x9F
            | 0xA4..=0xA7
            | 0xAC..=0xAF
            | 0xB4..=0xB7
            | 0xBC..=0xBF
            | 0xC0..=0xFD
        )
    }

    /// Feed one just-decoded ED-prefix suffix byte through the SSM pair
    /// detector.
    fn detect_ssm(&mut self, suffix: u8) {
        if Self::is_ssm_neutral_ed_suffix(suffix) {
            match self.pending_ssm_low.take() {
                Some(low) => {
                    let code = (suffix as u16) << 8 | low as u16;
                    self.ssm_codes.push(code);
                }
                None => {
                    self.pending_ssm_low = Some(suffix);
                }
            }
        } else {
            // A real ED instruction breaks a pending pair too.
            self.pending_ssm_low = None;
        }
    }

    /// How many codes [`Self::take_ssm_codes`] would return.
    #[inline(always)]
    pub fn ssm_codes_waiting(&self) -> usize {
        self.ssm_codes.len()
    }

    /// Drain and return every SSM code detected since the last call.
    pub fn take_ssm_codes(&mut self) -> Vec<u16> {
        std::mem::take(&mut self.ssm_codes)
    }
}

impl Activable for Z80 {
    fn clock_pin() -> Self::PinType {
        Z80Pin::Neg_CLK
    }
}

// The rest of the Z80, by concern. Modules of this one: they see its fields.
#[path = "bus_cycles.rs"]
mod bus_cycles;
#[path = "execute.rs"]
mod execute;
#[path = "interrupts.rs"]
mod interrupts;
#[path = "memptr.rs"]
mod memptr;
#[path = "whole_cycles.rs"]
mod whole_cycles;
pub use whole_cycles::MemoryCycle;

#[cfg(test)]
#[allow(non_snake_case)] // the tests are named after the states they go through (FetchOpcode...)
#[path = "tests.rs"]
mod test;
