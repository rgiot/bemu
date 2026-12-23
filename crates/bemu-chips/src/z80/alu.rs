//! The arithmetic and logic of the Z80, as pure functions on values and
//! flag bytes: every function returns the result and the new F register,
//! undocumented X/Y bits included. Nothing here touches the CPU, so the
//! flag rules are tested (and read) in one place.
//!
//! Checked against a reference core by `tests/z80_reference.rs`, and by `tests/z80test.rs`
//! (the flags and MEMPTR of every instruction).

pub const S: u8 = 0x80;
pub const Z: u8 = 0x40;
pub const Y: u8 = 0x20;
pub const H: u8 = 0x10;
pub const X: u8 = 0x08;
pub(crate) const PV: u8 = 0x04;
pub const N: u8 = 0x02;
pub const C: u8 = 0x01;

/// The flags every 8-bit result sets the same way: sign, zero and the two
/// undocumented bits copied from the result.
#[inline]
const fn szxy(result: u8) -> u8 {
    (result & (S | Y | X)) | if result == 0 { Z } else { 0 }
}

#[inline]
const fn parity(value: u8) -> u8 {
    if value.count_ones().is_multiple_of(2) {
        PV
    } else {
        0
    }
}

/// `a + b + carry`: ADD and ADC.
#[inline]
pub(crate) const fn add8(a: u8, b: u8, carry: bool) -> (u8, u8) {
    let sum = a as u16 + b as u16 + carry as u16;
    let result = sum as u8;
    let mut flags = szxy(result);
    if (a ^ b ^ result) & 0x10 != 0 {
        flags |= H;
    }
    // overflow: operands of the same sign, result of the other
    if (a ^ result) & (b ^ result) & 0x80 != 0 {
        flags |= PV;
    }
    if sum > 0xff {
        flags |= C;
    }
    (result, flags)
}

/// `a - b - carry`: SUB, SBC, and CP (whose caller takes X/Y from `b`).
#[inline]
pub(crate) const fn sub8(a: u8, b: u8, carry: bool) -> (u8, u8) {
    let difference = (a as u16).wrapping_sub(b as u16).wrapping_sub(carry as u16);
    let result = difference as u8;
    let mut flags = szxy(result) | N;
    if (a ^ b ^ result) & 0x10 != 0 {
        flags |= H;
    }
    // overflow: operands of different signs, result of the sign of b
    if (a ^ b) & (a ^ result) & 0x80 != 0 {
        flags |= PV;
    }
    if difference > 0xff {
        flags |= C;
    }
    (result, flags)
}

/// CP: SUB whose result is dropped and whose X/Y come from the operand.
#[inline]
pub(crate) const fn cp8(a: u8, b: u8) -> u8 {
    let (_, flags) = sub8(a, b, false);
    (flags & !(X | Y)) | (b & (X | Y))
}

/// INC r / INC (HL): carry is untouched, P/V is the overflow.
#[inline]
pub(crate) const fn inc8(value: u8, flags: u8) -> (u8, u8) {
    let result = value.wrapping_add(1);
    let mut new = szxy(result) | (flags & C);
    if value & 0x0f == 0x0f {
        new |= H;
    }
    if value == 0x7f {
        new |= PV;
    }
    (result, new)
}

/// DEC r / DEC (HL).
#[inline]
pub(crate) const fn dec8(value: u8, flags: u8) -> (u8, u8) {
    let result = value.wrapping_sub(1);
    let mut new = szxy(result) | N | (flags & C);
    if value & 0x0f == 0 {
        new |= H;
    }
    if value == 0x80 {
        new |= PV;
    }
    (result, new)
}

/// ADD HL,rr (and ADD IX,rr): S, Z and P/V are untouched, H is the carry
/// out of bit 11, X/Y come from the high byte of the result.
#[inline]
pub(crate) const fn add16(left: u16, right: u16, flags: u8) -> (u16, u8) {
    let sum = left as u32 + right as u32;
    let result = sum as u16;
    let mut new = flags & (S | Z | PV);
    new |= ((result >> 8) as u8) & (Y | X);
    if (left ^ right ^ result) & 0x1000 != 0 {
        new |= H;
    }
    if sum > 0xffff {
        new |= C;
    }
    (result, new)
}

/// ADC HL,rr.
#[inline]
pub(crate) const fn adc16(left: u16, right: u16, carry: bool) -> (u16, u8) {
    let sum = left as u32 + right as u32 + carry as u32;
    let result = sum as u16;
    let mut flags = ((result >> 8) as u8) & (S | Y | X);
    if result == 0 {
        flags |= Z;
    }
    if (left ^ right ^ result) & 0x1000 != 0 {
        flags |= H;
    }
    if (left ^ result) & (right ^ result) & 0x8000 != 0 {
        flags |= PV;
    }
    if sum > 0xffff {
        flags |= C;
    }
    (result, flags)
}

/// SBC HL,rr.
#[inline]
pub(crate) const fn sbc16(left: u16, right: u16, carry: bool) -> (u16, u8) {
    let difference = (left as u32)
        .wrapping_sub(right as u32)
        .wrapping_sub(carry as u32);
    let result = difference as u16;
    let mut flags = (((result >> 8) as u8) & (S | Y | X)) | N;
    if result == 0 {
        flags |= Z;
    }
    if (left ^ right ^ result) & 0x1000 != 0 {
        flags |= H;
    }
    if (left ^ right) & (left ^ result) & 0x8000 != 0 {
        flags |= PV;
    }
    if difference > 0xffff {
        flags |= C;
    }
    (result, flags)
}

/// CPL.
#[inline]
pub const fn cpl(a: u8, flags: u8) -> (u8, u8) {
    let result = !a;
    (
        result,
        (flags & (S | Z | PV | C)) | H | N | (result & (Y | X)),
    )
}

/// SCF. `q` is the flags the previous instruction wrote (0 when it wrote none): on a Zilog Z80 the
/// undocumented flags X and Y come from `(q ^ flags) | a`, not from `a` alone as on a NEC (the real
/// CPCs' Z80s are Zilog's: CLAUDESTRAD's Z80TYPE reads &28 with Q=0, A=0, F=&28).
#[inline]
pub const fn scf(a: u8, flags: u8, q: u8) -> u8 {
    (flags & (S | Z | PV)) | C | (((q ^ flags) | a) & (Y | X))
}

/// CCF: H receives the old carry (X and Y as for [`scf`]).
#[inline]
pub const fn ccf(a: u8, flags: u8, q: u8) -> u8 {
    (flags & (S | Z | PV))
        | (if flags & C != 0 { H } else { C })
        | (((q ^ flags) | a) & (Y | X))
}

/// DAA.
#[inline]
pub const fn daa(a: u8, flags: u8) -> (u8, u8) {
    let subtraction = flags & N != 0;
    let carry = flags & C != 0;
    let half = flags & H != 0;

    // Adjust each nibble that is not a decimal digit (or that carried); the
    // high one also sets the carry.
    let mut correction = 0;
    if half || a & 0x0f > 9 {
        correction |= 0x06;
    }
    if carry || a > 0x99 {
        correction |= 0x60;
    }
    let result = if subtraction {
        a.wrapping_sub(correction)
    } else {
        a.wrapping_add(correction)
    };

    let mut new = szxy(result) | parity(result) | (flags & N);
    if carry || a > 0x99 {
        new |= C;
    }
    let half_carry = if subtraction {
        half && a & 0x0f < 6
    } else {
        a & 0x0f > 9
    };
    if half_carry {
        new |= H;
    }
    (result, new)
}

// The 8-bit operations on the accumulator, all of one shape: (A, the operand, F) gives the
// new A and the new F.

/// ADD A,s
#[inline]
pub(crate) const fn add(a: u8, b: u8, _flags: u8) -> (u8, u8) {
    add8(a, b, false)
}

/// ADC A,s
#[inline]
pub(crate) const fn adc(a: u8, b: u8, flags: u8) -> (u8, u8) {
    add8(a, b, flags & C != 0)
}

/// SUB s
#[inline]
pub(crate) const fn sub(a: u8, b: u8, _flags: u8) -> (u8, u8) {
    sub8(a, b, false)
}

/// SBC A,s
#[inline]
pub(crate) const fn sbc(a: u8, b: u8, flags: u8) -> (u8, u8) {
    sub8(a, b, flags & C != 0)
}

/// AND s: H is set.
#[inline]
pub(crate) const fn and(a: u8, b: u8, _flags: u8) -> (u8, u8) {
    let result = a & b;
    (result, szxy(result) | parity(result) | H)
}

/// XOR s
#[inline]
pub(crate) const fn xor(a: u8, b: u8, _flags: u8) -> (u8, u8) {
    let result = a ^ b;
    (result, szxy(result) | parity(result))
}

/// OR s
#[inline]
pub(crate) const fn or(a: u8, b: u8, _flags: u8) -> (u8, u8) {
    let result = a | b;
    (result, szxy(result) | parity(result))
}

/// CP s: A is left as it is.
#[inline]
pub(crate) const fn cp(a: u8, b: u8, _flags: u8) -> (u8, u8) {
    (a, cp8(a, b))
}

/// NEG
#[inline]
pub(crate) const fn neg(a: u8, _flags: u8) -> (u8, u8) {
    sub8(0, a, false)
}

// The rotates and shifts of the CB page, all of one shape: (the value, F) gives the result and
// the new F. S, Z, P/V, X and Y come from the result, C is the bit that went out, H and N are
// reset.

#[inline]
const fn shifted(result: u8, carry: u8) -> (u8, u8) {
    (result, szxy(result) | parity(result) | carry)
}

/// RLC
#[inline]
pub(crate) const fn rlc(value: u8, _flags: u8) -> (u8, u8) {
    shifted(value.rotate_left(1), value >> 7)
}

/// RRC
#[inline]
pub(crate) const fn rrc(value: u8, _flags: u8) -> (u8, u8) {
    shifted(value.rotate_right(1), value & 1)
}

/// RL: through the carry.
#[inline]
pub(crate) const fn rl(value: u8, flags: u8) -> (u8, u8) {
    shifted(value << 1 | (flags & C), value >> 7)
}

/// RR: through the carry.
#[inline]
pub(crate) const fn rr(value: u8, flags: u8) -> (u8, u8) {
    shifted(value >> 1 | (flags & C) << 7, value & 1)
}

/// SLA
#[inline]
pub(crate) const fn sla(value: u8, _flags: u8) -> (u8, u8) {
    shifted(value << 1, value >> 7)
}

/// SRA: bit 7 stays.
#[inline]
pub(crate) const fn sra(value: u8, _flags: u8) -> (u8, u8) {
    shifted(value >> 1 | (value & 0x80), value & 1)
}

/// SL1 (the undocumented SLL): a 1 comes in.
#[inline]
pub(crate) const fn sl1(value: u8, _flags: u8) -> (u8, u8) {
    shifted(value << 1 | 1, value >> 7)
}

/// SRL
#[inline]
pub(crate) const fn srl(value: u8, _flags: u8) -> (u8, u8) {
    shifted(value >> 1, value & 1)
}

/// The rotates of the accumulator alone keep S, Z and P/V: only C, and X and Y from the new A.
#[inline]
const fn rotated_a(rotated: (u8, u8), flags: u8) -> (u8, u8) {
    let (result, new) = rotated;
    (result, (flags & (S | Z | PV)) | (result & (Y | X)) | (new & C))
}

/// RLCA
#[inline]
pub(crate) const fn rlca(a: u8, flags: u8) -> (u8, u8) {
    rotated_a(rlc(a, flags), flags)
}

/// RLA
#[inline]
pub(crate) const fn rla(a: u8, flags: u8) -> (u8, u8) {
    rotated_a(rl(a, flags), flags)
}

/// RRCA
#[inline]
pub(crate) const fn rrca(a: u8, flags: u8) -> (u8, u8) {
    rotated_a(rrc(a, flags), flags)
}

/// RRA
#[inline]
pub(crate) const fn rra(a: u8, flags: u8) -> (u8, u8) {
    rotated_a(rr(a, flags), flags)
}

/// BIT n: Z and P/V tell the bit is clear, S is the bit itself when it is bit 7, H is set, C
/// kept. X and Y come from `xy`: the value tested for a register, the high byte of MEMPTR for
/// (HL) and (IX+d).
#[inline]
pub(crate) const fn bit(value: u8, number: u8, xy: u8, flags: u8) -> u8 {
    let tested = value & (1 << number);
    (flags & C) | H | (tested & S) | (if tested == 0 { Z | PV } else { 0 }) | (xy & (Y | X))
}

/// IN r,(C), and the A that RLD and RRD leave: S, Z, P/V, X and Y from the value, H and N
/// reset, C kept.
#[inline]
pub(crate) const fn input(value: u8, flags: u8) -> u8 {
    (flags & C) | szxy(value) | parity(value)
}

/// RLD: the low digit of A, then the two digits of (HL), rotate to the left. Gives A, the byte
/// for (HL) and F.
#[inline]
pub(crate) const fn rld(a: u8, memory: u8, flags: u8) -> (u8, u8, u8) {
    let result = (a & 0xf0) | (memory >> 4);
    (result, (memory << 4) | (a & 0x0f), input(result, flags))
}

/// RRD: the same to the right.
#[inline]
pub(crate) const fn rrd(a: u8, memory: u8, flags: u8) -> (u8, u8, u8) {
    let result = (a & 0xf0) | (memory & 0x0f);
    (result, (a << 4) | (memory >> 4), input(result, flags))
}

/// LD A,I and LD A,R: S, Z, X and Y from A, P/V is IFF2, H and N reset, C kept.
#[inline]
pub(crate) const fn ld_a_ir(a: u8, iff2: bool, flags: u8) -> u8 {
    (flags & C) | szxy(a) | if iff2 { PV } else { 0 }
}

/// LDI and LDD: P/V tells BC is not 0 (once decremented), X is bit 3 of A plus the byte moved,
/// Y its bit 1; H and N reset; S, Z and C kept.
#[inline]
pub(crate) const fn block_load(a: u8, data: u8, bc_not_zero: bool, flags: u8) -> u8 {
    let sum = a.wrapping_add(data);
    (flags & (S | Z | C)) | (if bc_not_zero { PV } else { 0 }) | (sum & X) | ((sum & 0x02) << 4)
}

#[cfg(test)]
mod test {
    use super::*;

    /// The Z80 used to write the flags of the instructions below one at a time, with these.
    /// Each function above is compared with the chain of calls it replaces, for every input.
    mod flag_by_flag {
        use super::super::{C, H, N, PV, S, X, Y, Z};

        pub fn set(f: &mut u8, flag: u8, on: bool) {
            if on {
                *f |= flag;
            } else {
                *f &= !flag;
            }
        }

        /// `Z80::auto_update_flags_x_y`
        pub fn auto_x_y(f: &mut u8, value: u8) {
            set(f, X, value & 1 << 3 != 0);
            set(f, Y, value & 1 << 5 != 0);
        }

        /// `Z80::auto_update_flags`
        pub fn auto(f: &mut u8, value: u8) {
            set(f, S, value & 1 << 7 != 0);
            set(f, Z, value == 0);
            set(f, PV, value.count_ones().is_multiple_of(2));
            auto_x_y(f, value);
        }

        /// AND, OR, XOR
        pub fn logic(f: &mut u8, result: u8, half: bool) {
            auto(f, result);
            set(f, H, half);
            set(f, N, false);
            set(f, C, false);
            auto_x_y(f, result);
        }

        /// The rotates and shifts of the CB page
        pub fn shift(f: &mut u8, result: u8, carry: bool) {
            set(f, H, false);
            set(f, N, false);
            set(f, C, carry);
            auto(f, result);
            auto_x_y(f, result);
        }

        /// RLCA, RLA, RRCA, RRA
        pub fn rotate_a(f: &mut u8, result: u8, carry: bool) {
            set(f, H, false);
            set(f, N, false);
            set(f, C, carry);
            auto_x_y(f, result);
        }

        // The shifts themselves, as `arithmetic.rs` had them.
        pub fn rla(byte: &mut u8, c: bool) -> bool {
            let bit7 = *byte & 1 << 7 != 0;
            *byte <<= 1;
            if c {
                *byte |= 1;
            }
            bit7
        }
        pub fn rlc(byte: &mut u8) -> bool {
            let bit7 = *byte & 1 << 7 != 0;
            *byte <<= 1;
            if bit7 {
                *byte |= 1;
            }
            bit7
        }
        pub fn rr(byte: &mut u8, c: bool) -> bool {
            let bit0 = *byte & 1 << 0 != 0;
            *byte >>= 1;
            if c {
                *byte |= 1 << 7;
            }
            bit0
        }
        pub fn rrc(byte: &mut u8) -> bool {
            let bit0 = *byte & 1 != 0;
            *byte >>= 1;
            if bit0 {
                *byte |= 1 << 7;
            }
            bit0
        }
        pub fn sl1(byte: &mut u8) -> bool {
            let bit7 = *byte & 1 << 7 != 0;
            *byte <<= 1;
            *byte |= 1;
            bit7
        }
        pub fn sla(byte: &mut u8) -> bool {
            let bit7 = *byte & 1 << 7 != 0;
            *byte <<= 1;
            bit7
        }
        pub fn srl(byte: &mut u8) -> bool {
            let bit0 = *byte & 1 << 0 != 0;
            *byte >>= 1;
            bit0
        }
        pub fn sra(byte: &mut u8) -> bool {
            let bit0 = *byte & 1 << 0 != 0;
            let bit7 = *byte & 1 << 7;
            *byte >>= 1;
            *byte |= bit7;
            bit0
        }
    }
    use flag_by_flag::set;

    #[test]
    fn the_logic_operations_are_their_flag_by_flag_chains() {
        for a in 0..=255u8 {
            for b in 0..=255u8 {
                for before in [0x00, 0xff] {
                    let mut f = before;
                    flag_by_flag::logic(&mut f, a & b, true);
                    assert_eq!(and(a, b, before), (a & b, f), "AND {a:#04x} {b:#04x}");
                    let mut f = before;
                    flag_by_flag::logic(&mut f, a | b, false);
                    assert_eq!(or(a, b, before), (a | b, f), "OR {a:#04x} {b:#04x}");
                    let mut f = before;
                    flag_by_flag::logic(&mut f, a ^ b, false);
                    assert_eq!(xor(a, b, before), (a ^ b, f), "XOR {a:#04x} {b:#04x}");
                }
            }
        }
    }

    #[test]
    fn the_arithmetic_on_the_accumulator_takes_its_carry_from_the_flags() {
        for a in 0..=255u8 {
            for b in 0..=255u8 {
                for before in 0..=255u8 {
                    let carry = before & C != 0;
                    assert_eq!(add(a, b, before), add8(a, b, false));
                    assert_eq!(adc(a, b, before), add8(a, b, carry));
                    assert_eq!(sub(a, b, before), sub8(a, b, false));
                    assert_eq!(sbc(a, b, before), sub8(a, b, carry));
                    assert_eq!(cp(a, b, before), (a, cp8(a, b)));
                }
            }
            assert_eq!(neg(a, 0xff), sub8(0, a, false));
        }
    }

    #[test]
    fn the_shifts_are_their_flag_by_flag_chains() {
        type Shift = fn(u8, u8) -> (u8, u8);
        type Reference = fn(&mut u8, bool) -> bool;
        // (the function, the shift `arithmetic.rs` had, given the value and the carry)
        let shifts: [(&str, Shift, Reference); 8] = [
            ("RLC", rlc, |v, _| flag_by_flag::rlc(v)),
            ("RRC", rrc, |v, _| flag_by_flag::rrc(v)),
            ("RL", rl, flag_by_flag::rla),
            ("RR", rr, flag_by_flag::rr),
            ("SLA", sla, |v, _| flag_by_flag::sla(v)),
            ("SRA", sra, |v, _| flag_by_flag::sra(v)),
            ("SL1", sl1, |v, _| flag_by_flag::sl1(v)),
            ("SRL", srl, |v, _| flag_by_flag::srl(v)),
        ];
        for (name, shift, reference) in shifts {
            for value in 0..=255u8 {
                for before in 0..=255u8 {
                    let mut result = value;
                    let carry = reference(&mut result, before & C != 0);
                    let mut f = before;
                    flag_by_flag::shift(&mut f, result, carry);
                    assert_eq!(shift(value, before), (result, f), "{name} {value:#04x} {before:#04x}");
                }
            }
        }
        // the accumulator's own: RLCA and RRCA through `Register8::rlc` and `rrc`, RLA and RRA
        // through the carry
        let rotates: [(&str, Shift, Reference); 4] = [
            ("RLCA", rlca, |v, _| flag_by_flag::rlc(v)),
            ("RLA", rla, flag_by_flag::rla),
            ("RRCA", rrca, |v, _| flag_by_flag::rrc(v)),
            ("RRA", rra, flag_by_flag::rr),
        ];
        for (name, rotate, reference) in rotates {
            for a in 0..=255u8 {
                for before in 0..=255u8 {
                    let mut result = a;
                    let carry = reference(&mut result, before & C != 0);
                    let mut f = before;
                    flag_by_flag::rotate_a(&mut f, result, carry);
                    assert_eq!(rotate(a, before), (result, f), "{name} {a:#04x} {before:#04x}");
                }
            }
        }
    }

    #[test]
    fn bit_is_its_flag_by_flag_chain() {
        for value in 0..=255u8 {
            for number in 0..8u8 {
                for xy in 0..=255u8 {
                    for before in [0x00, 0xff, 0x01, 0xfe, 0xd7, 0x28] {
                        let bit_set = value & (1 << number) != 0;
                        let mut f = before;
                        set(&mut f, H, true);
                        set(&mut f, Z, !bit_set);
                        set(&mut f, PV, !bit_set);
                        set(&mut f, S, number == 7 && bit_set);
                        set(&mut f, N, false);
                        flag_by_flag::auto_x_y(&mut f, xy);
                        assert_eq!(
                            bit(value, number, xy, before),
                            f,
                            "BIT {number},{value:#04x} xy {xy:#04x} F {before:#04x}"
                        );
                    }
                }
            }
        }
    }

    #[test]
    fn input_and_the_digit_rotates_are_their_flag_by_flag_chains() {
        for value in 0..=255u8 {
            for before in 0..=255u8 {
                // IN r,(C)
                let mut f = before;
                flag_by_flag::auto(&mut f, value);
                flag_by_flag::auto_x_y(&mut f, value);
                set(&mut f, H, false);
                set(&mut f, N, false);
                assert_eq!(input(value, before), f, "IN {value:#04x} F {before:#04x}");
            }
        }
        for a in 0..=255u8 {
            for memory in 0..=255u8 {
                for before in [0x00, 0xff, 0x01, 0xfe] {
                    // RLD
                    let a_low = a & 0x0f;
                    let pin_low = memory & 0x0f;
                    let pin_high = (memory & 0xf0) >> 4;
                    let new_a = (a & 0xf0) | pin_high;
                    let mut f = before;
                    flag_by_flag::auto(&mut f, new_a);
                    set(&mut f, H, false);
                    set(&mut f, N, false);
                    assert_eq!(
                        rld(a, memory, before),
                        (new_a, (pin_low << 4) | a_low, f),
                        "RLD {a:#04x} {memory:#04x}"
                    );
                    // RRD
                    let new_a = (a & 0xf0) | pin_low;
                    let mut f = before;
                    flag_by_flag::auto(&mut f, new_a);
                    set(&mut f, H, false);
                    set(&mut f, N, false);
                    assert_eq!(
                        rrd(a, memory, before),
                        (new_a, (a << 4) | pin_high, f),
                        "RRD {a:#04x} {memory:#04x}"
                    );
                }
            }
        }
    }

    #[test]
    fn ld_a_ir_and_the_block_loads_are_their_flag_by_flag_chains() {
        for a in 0..=255u8 {
            for before in 0..=255u8 {
                for iff2 in [false, true] {
                    let mut f = before;
                    flag_by_flag::auto(&mut f, a);
                    set(&mut f, N, false);
                    set(&mut f, H, false);
                    set(&mut f, PV, iff2);
                    assert_eq!(ld_a_ir(a, iff2, before), f, "LD A,I {a:#04x} {iff2} F {before:#04x}");
                }
            }
            for data in 0..=255u8 {
                for before in [0x00, 0xff, 0xc1, 0x3e, 0x28, 0xd7] {
                    for bc_not_zero in [false, true] {
                        let mut f = before;
                        set(&mut f, H, false);
                        set(&mut f, N, false);
                        set(&mut f, PV, bc_not_zero);
                        let tmp = a.wrapping_add(data);
                        set(&mut f, X, tmp & 1 << 3 != 0);
                        set(&mut f, Y, tmp & 1 << 1 != 0);
                        assert_eq!(
                            block_load(a, data, bc_not_zero, before),
                            f,
                            "LDI {a:#04x} {data:#04x} {bc_not_zero} F {before:#04x}"
                        );
                    }
                }
            }
        }
    }

    #[test]
    fn add_sets_half_carry_and_overflow() {
        assert_eq!(add8(0x7f, 0x01, false), (0x80, S | H | PV));
        assert_eq!(add8(0xff, 0x01, false), (0x00, Z | H | C));
        assert_eq!(add8(0x0f, 0x00, true), (0x10, H));
        // the carry in takes part in the half carry
        assert_eq!(add8(0x0f, 0x0f, true).1 & H, H);
    }

    #[test]
    fn sub_borrows_and_overflows() {
        assert_eq!(sub8(0x00, 0x01, false), (0xff, S | Y | X | H | N | C));
        assert_eq!(sub8(0x80, 0x01, false), (0x7f, Y | X | H | PV | N));
        assert_eq!(sub8(0x10, 0x00, true).1 & H, H);
    }

    #[test]
    fn compare_takes_x_and_y_from_its_operand() {
        // A = B: zero, N; X/Y from B (0x28)
        assert_eq!(cp8(0x28, 0x28), Z | N | X | Y);
        assert_eq!(cp8(0x28, 0x00) & (X | Y), 0);
    }

    #[test]
    fn inc_and_dec_keep_the_carry() {
        assert_eq!(inc8(0x7f, C), (0x80, S | H | PV | C));
        assert_eq!(dec8(0x80, 0), (0x7f, Y | X | H | PV | N));
        assert_eq!(dec8(0x01, C), (0x00, Z | N | C));
    }

    #[test]
    fn sixteen_bit_addition_flags() {
        // ADD keeps S/Z/PV and reads the half carry at bit 11
        assert_eq!(add16(0x0fff, 0x0001, S | Z | PV), (0x1000, S | Z | PV | H));
        assert_eq!(add16(0xffff, 0x0001, 0), (0x0000, H | C));
        // ADC/SBC compute everything
        assert_eq!(adc16(0x7fff, 0x0000, true), (0x8000, S | H | PV));
        assert_eq!(sbc16(0x0000, 0x0000, true), (0xffff, S | Y | X | H | N | C));
    }

    #[test]
    fn daa_adjusts_bcd() {
        // 0x15 + 0x27 = 0x3c -> 0x42
        let (sum, flags) = add8(0x15, 0x27, false);
        assert_eq!(daa(sum, flags).0, 0x42);
        // 0x99 + 0x01 = 0x9a -> 0x00 with carry
        let (sum, flags) = add8(0x99, 0x01, false);
        let (result, flags) = daa(sum, flags);
        assert_eq!(result, 0x00);
        assert_eq!(flags & (C | Z), C | Z);
    }

    #[test]
    fn flag_only_instructions() {
        assert_eq!(cpl(0x00, 0), (0xff, H | N | Y | X));
        assert_eq!(scf(0x00, S | Z | PV | H | N, S | Z | PV | H | N), S | Z | PV | C);
        // Q=0: X and Y of F come through (Zilog), or A's
        assert_eq!(scf(0x00, X | Y, 0), X | Y | C);
        assert_eq!(scf(0x00, X | Y, X | Y), C);
        assert_eq!(scf(X, 0, 0), X | C);
        assert_eq!(ccf(0x00, C, C), H);
        assert_eq!(ccf(0x00, 0, 0), C);
    }
}
