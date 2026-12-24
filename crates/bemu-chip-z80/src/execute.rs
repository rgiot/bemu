//! What an instruction does once the Z80 has all it needs: its registers, its flags, the byte it
//! leaves on the data pins for the write that follows, the internal cycles it asks for. The
//! instruction and its operands come decoded from the opcode tables (`opcodes.rs`); the flags
//! are computed by the pure functions of `alu.rs`.

use super::*;

/// The 8-bit arithmetic and logic on the accumulator (ADD, ADC, SUB, SBC, AND, XOR, OR, CP):
/// A and F from A, the operand and F, by one of `alu`'s functions of that shape.
macro_rules! alu8 {
    ($cpu:ident, $operand:expr, $operation:path) => {{
        let right = $cpu.get_available_8bits_value($operand);
        let (result, flags) = $operation($cpu.a(), right, $cpu.flags());
        $cpu.reg8_mut(Reg8::A).set(result);
        $cpu.set_flags(flags);
    }};
}

/// The instructions on the accumulator alone (RLCA, RLA, RRCA, RRA, DAA, CPL, NEG): A and F
/// from A and F.
macro_rules! accumulator {
    ($cpu:ident, $operation:path) => {{
        let (result, flags) = $operation($cpu.a(), $cpu.flags());
        $cpu.reg8_mut(Reg8::A).set(result);
        $cpu.set_flags(flags);
    }};
}

/// The rotates and shifts of the CB page: the operand and F, from the operand and F. On
/// (IX+d) and (IY+d) they take 7 us, as RES and SET.
macro_rules! shift {
    ($cpu:ident, $operand:expr, $operation:path) => {{
        let (result, flags) = $operation($cpu.get_available_8bits_value($operand), $cpu.flags());
        $cpu.store_computed_8bits_value($operand, result);
        $cpu.set_flags(flags);
        if matches!($operand, Arg::Indexed(_)) {
            $cpu.expect_additional_fake_cycle = 1;
        }
    }};
}

/// INC and DEC: a register and F by `alu`'s function; a pair of registers by itself, with no
/// flag and one internal cycle; the byte read from (HL), (IX+d) or (IY+d), between its read and
/// its write, on the data pins.
macro_rules! inc_dec {
    ($cpu:ident, $operand:expr, $operation:path, $step:ident) => {{
        match $operand {
            Arg::Reg8(register) => {
                let (result, flags) = $operation($cpu.reg8(register).value(), $cpu.flags());
                $cpu.reg8_mut(register).set(result);
                $cpu.set_flags(flags);
            }
            Arg::Reg16(register) => {
                $cpu.reg16_mut(register).$step();
                $cpu.next_state = MCycle::new_fake(1);
            }
            Arg::MemReg16(_) | Arg::Indexed(_) => {
                debug_assert_eq!(
                    $cpu.opcode_information().unwrap().read_data,
                    DataDestination::Pins
                );
                debug_assert_eq!(
                    $cpu.opcode_information().unwrap().write_data,
                    DataDestination::Pins
                );
                let (result, flags) = $operation($cpu.get_data_from_pins(), $cpu.flags());
                $cpu.set_data_on_pins(result);
                $cpu.set_flags(flags);
                if matches!($operand, Arg::Indexed(_)) {
                    $cpu.expect_additional_fake_cycle = 1;
                }
            }
            _ => unreachable!(),
        }
    }};
}

impl Z80 {
    /// Execute the instruction ; all necessary stuffs has already been collected
    pub(super) fn execute_step(&mut self) {
        debug_assert!(
            !matches!(self.next_state, MCycle::Fake(_, _)),
            "We never call execute_state after fake timing"
        );

        // The instruction and its operands, decoded once for the table from the opcode bits (see
        // `decoder.rs`), the DD/FD opcodes that execute as their unprefixed form and the
        // undefined ED opcodes (e.g. those SSM repurposes as screenshot-request codes, see
        // SSM-STANDARD-EN.pdf), which are NOPs, included. The operand bytes are in Z and W.
        let info = self.opcode_information.unwrap();
        debug_assert_eq!(info.opcode, self.ir.get(), "the entry is the one of the opcode");
        let (mnemonic, arg1, arg2) = (info.mnemonic, info.arg1, info.arg2);
        let before = self.memptr_inputs(mnemonic, arg1);
        self.execute_opcode(mnemonic, arg1, arg2);
        self.memptr_after(mnemonic, arg1, arg2, before);
        self.copy_indexed_cb_result(info.prefix);

        // reset the various buffers
        let write_follows = info.execute_in_middle && info.nb_bytes_to_write != 0;
        if !info.execute_in_middle {
            self.opcode_information = None;
        }

        if write_follows {
            // Read-modify-write (e.g. DEC (HL)): only the compute step
            // happened here, the write M-cycle is still to come. The
            // instruction retires at the end of that write cycle (see
            // the `Write`/`Output` T4 handler) - accepting a pending
            // interrupt now would drop the write.
        } else if matches!(self.next_state, MCycle::Fake(TState::T1, _)) {
            // we do nothing because it is not the end of an instruction
            // indeed we have artificially added time
        } else {
            // here it is the normal behavior
            // so we can test if there is an interruption
            self.instruction_finished();
        }
    }

    /// Execute the end of the instruction  (everything related to memory or ports has already been handled for most instruction except for thouse that read and write from memory).
    /// Here we take care of registers modifications and flags configuration
    /// We can consider that here we play the latest t-state
    fn execute_opcode(&mut self, mnemonic: Mnemonic, arg1: Arg, arg2: Arg) {
        match mnemonic {
            Mnemonic::Nop => {}

            Mnemonic::Adc => match arg1 {
                Arg::Reg16(Reg16::Hl) => {
                    let left = self.hl.value();
                    let right = self.get_available_16bits_value(arg2);
                    let (result, flags) = alu::adc16(left, right, self.flag(Z80Flags::C));
                    self.wz.set(left.wrapping_add(1));
                    self.hl.set(result);
                    self.set_flags(flags);
                    self.next_state = MCycle::new_fake(2);
                }
                _ => alu8!(self, arg2.or(arg1), alu::adc),
            },

            Mnemonic::Add => {
                let involve_indexes =
                    matches!(arg1, Arg::Indexed(_)) | matches!(arg2, Arg::Indexed(_));

                match arg1 {
                    Arg::None | Arg::Reg8(Reg8::A) => alu8!(self, arg2.or(arg1), alu::add),

                    Arg::Reg16(reg) => {
                        let left = self.reg16(reg).value();
                        let right = self.get_available_16bits_value(arg2);
                        let (result, flags) = alu::add16(left, right, self.flags());
                        self.wz.set(left.wrapping_add(1));
                        self.reg16_mut(reg).set(result);
                        self.set_flags(flags);

                        let extra_cycles = 2;
                        self.next_state = MCycle::new_fake(extra_cycles);
                    }

                    _ => unimplemented!(),
                }

                if involve_indexes {
                    self.next_state = MCycle::new_fake(1);
                }
            }

            Mnemonic::And => alu8!(self, arg2.or(arg1), alu::and),

            Mnemonic::Bit => {
                let val = self.get_available_8bits_value(arg2);
                // Z is set when the tested bit is *clear*; P/V is a copy
                // of Z; S is set when bit 7 is the tested bit and is set.
                // X/Y come from the tested register; for a memory operand
                // real hardware takes them from the high byte of the
                // internal address register (WZ).
                let xy_source: u8 = if matches!(arg2, Arg::Reg8(_)) {
                    val
                } else {
                    (self.memptr >> 8) as u8
                };
                let flags = alu::bit(val, arg1.constant() & 7, xy_source, self.flags());
                self.set_flags(flags);

                if matches!(arg2, Arg::Indexed(_)) {
                    self.next_state = MCycle::new_fake(1);
                }
            }

            Mnemonic::Call => {
                #[cfg(test)]
                {
                    // conditional call where condition is not met MUST not arrive there
                    if arg1 != Arg::None {
                        debug_assert!(self.is_condition_met());
                    }
                }

                let addr = match arg2 {
                    Arg::Word => self.wz.value(),

                    _ => unreachable!(),
                };

                self.pc.set(addr);
                self.sp.dec();
                self.sp.dec();
            }

            Mnemonic::Ccf => {
                let flags = alu::ccf(self.a(), self.flags(), self.q);
                self.set_flags(flags);
            }

            Mnemonic::Cp => alu8!(self, arg2.or(arg1), alu::cp),

            Mnemonic::Cpi | Mnemonic::Cpd | Mnemonic::Cpir | Mnemonic::Cpdr => {
                let value = self.get_data_from_pins();
                let (result, compared) = alu::sub8(self.a(), value, false);

                if matches!(mnemonic, Mnemonic::Cpi | Mnemonic::Cpir) {
                    self.hl.inc();
                } else {
                    self.hl.dec();
                }
                self.bc.dec();

                // S, Z, H as for CP; N set; C untouched; P/V tells BC is
                // not 0; X and Y come from the result minus the half carry
                let adjusted = result.wrapping_sub(u8::from(compared & alu::H != 0));
                let mut flags =
                    (compared & (alu::S | alu::Z | alu::H | alu::N)) | (self.flags() & alu::C);
                if self.bc() != 0 {
                    flags |= alu::PV;
                }
                if adjusted & 0x08 != 0 {
                    flags |= alu::X;
                }
                if adjusted & 0x02 != 0 {
                    flags |= alu::Y;
                }
                self.set_flags(flags);

                let repeat = matches!(mnemonic, Mnemonic::Cpir | Mnemonic::Cpdr)
                    && self.bc() != 0
                    && flags & alu::Z == 0;
                if repeat {
                    self.next_state = MCycle::new_fake(2);
                    self.go_round_again();
                } else {
                    self.next_state = MCycle::new_fake(1);
                }
            }

            Mnemonic::Cpl => accumulator!(self, alu::cpl),

            Mnemonic::Daa => accumulator!(self, alu::daa),

            Mnemonic::Dec => inc_dec!(self, arg1, alu::dec8, dec),

            Mnemonic::Di => {
                self.iff1 = false;
                self.iff2 = false;
            }

            Mnemonic::Djnz => {
                self.reg8_mut(Reg8::B).dec();
                self.branch_taken = self.reg8(Reg8::B).value() != 0;
                if self.reg8(Reg8::B).value() != 0 {
                    // Same reasoning as JR above: use the raw fetched
                    // displacement byte rather than re-evaluating the
                    // disassembled expression, which encodes the
                    // displacement biased by +2 for its own "$"-relative
                    // display convention (and, for a self-referencing
                    // jump, as a bare "$" symbol that isn't numerically
                    // evaluable at all without a PC to resolve it
                    // against).
                    let displacement = self.reg8(Reg8::Z).value() as i8;
                    self.pc.add(displacement as i16 as u16); // sign-extended, wrapping (-128 included)
                    self.next_state = MCycle::new_fake(2);
                } else {
                    self.next_state = MCycle::new_fake(1);
                }
            }

            Mnemonic::Ei => {
                self.iff1 = true;
                self.iff2 = true;
                self.ei_shadow = 1;
            }

            Mnemonic::ExAf => {
                std::mem::swap(&mut self.af, &mut self.af2);
            }

            Mnemonic::ExHlDe => {
                std::mem::swap(&mut self.hl, &mut self.de);
            }

            Mnemonic::ExMemSp => {
                let Arg::Reg16(reg) = arg1 else {
                    unimplemented!()
                };
                let val = self.wz.value();
                self.reg16_mut(reg).set(val);
                self.next_state = MCycle::new_fake(1);
            }

            Mnemonic::Exx => {
                std::mem::swap(&mut self.bc, &mut self.bc2);
                std::mem::swap(&mut self.de, &mut self.de2);
                std::mem::swap(&mut self.hl, &mut self.hl2);
            }

            Mnemonic::Halt => {
                if (self.interruption_received && self.iff1) || self.nmi_pending {
                    // Nothing more to do here: instruction_finished(),
                    // called right after this for every instruction
                    // alike, independently checks interruption_received
                    // && iff1 and vectors to RST 38h on its own. PC is
                    // already one past this HALT (from its own fetch),
                    // which is the correct return address for the
                    // RETI that ends the interrupt handler.
                } else {
                    self.pc.dec(); // wait and restart
                }
            }

            Mnemonic::In => {
                match arg1 {
                    // `IN A,(n)` is 3 us on a CPC; every `IN r,(C)` form -
                    // `IN A,(C)` included - is 4 us, the extra microsecond
                    // being waited *before* the port is read (see
                    // `input_start_state`)
                    Arg::Reg8(_) | Arg::Const(_) => {}
                    _ => unreachable!(),
                }

                // `IN A,(n)` (the fixed-port form) affects no flags at
                // all. Every `IN r,(C)` form - including `IN A,(C)`,
                // which the previous code silently skipped entirely -
                // sets S/Z/P/X/Y from the byte just read, resets H/N,
                // and leaves C untouched. Leaving `IN A,(C)` a flags
                // no-op broke the extremely common real-world idiom of
                // polling a hardware status bit with `IN A,(C)` then
                // `JR Z`/`JR NZ`, which would branch on a stale flag
                // from whatever instruction last set one instead.
                if arg2 != Arg::PortN {
                    // IN F,(C) (ED 70) reads for the flags only
                    let val = match arg1 {
                        Arg::Reg8(_) => self.get_available_8bits_value(arg1),
                        _ => self.get_data_from_pins(),
                    };
                    let flags = alu::input(val, self.flags());
                    self.set_flags(flags);
                }
            }

            Mnemonic::Inc => inc_dec!(self, arg1, alu::inc8, inc),

            Mnemonic::Jp => {
                let do_jump = match arg1 {
                    Arg::None => true,
                    Arg::Cond(flag_test) => self.test_flag(flag_test),
                    _ => unreachable!(),
                };

                if do_jump {
                    let adr = match arg2 {
                        Arg::Word => self.wz.value(),

                        // JP (HL), JP (IX), JP (IY): the register itself
                        Arg::MemReg16(reg) => self.reg16(reg).value(),

                        _ => unreachable!(),
                    };

                    self.pc.set(adr);
                }
            }

            Mnemonic::Jr => {
                let do_jump = match arg1 {
                    Arg::None => true,
                    Arg::Cond(flag_test) => self.test_flag(flag_test),
                    _ => unreachable!(),
                };

                if do_jump {
                    // JR semantics depend on the fetched immediate displacement byte.
                    // Using the raw byte avoids ambiguities in symbolic disassembly forms.
                    let displacement = self.reg8(Reg8::Z).value() as i8;

                    self.pc.add(displacement as i16 as u16); // sign-extended, wrapping (-128 included)
                }

                self.next_state = MCycle::new_fake(1);
            }

            Mnemonic::Im => match arg1.constant() {
                0 => self.im = InterruptMode::Mode0,
                1 => self.im = InterruptMode::Mode1,
                2 => self.im = InterruptMode::Mode2,
                _ => unreachable!(),
            },

            // HL only moves now (see post_read_action): the write
            // just completed used the address from before this move.
            Mnemonic::Ini | Mnemonic::Inir | Mnemonic::Ind | Mnemonic::Indr => {
                let up = matches!(mnemonic, Mnemonic::Ini | Mnemonic::Inir);
                let data = self.get_data_from_pins();
                let c = self.reg8(Reg8::C).value();
                self.inner_block_io_flags(data, if up { c.wrapping_add(1) } else { c.wrapping_sub(1) });
                if up {
                    self.hl.inc();
                } else {
                    self.hl.dec();
                }
                if matches!(mnemonic, Mnemonic::Inir | Mnemonic::Indr) {
                    self.block_io_repeat(data);
                }
            }

            Mnemonic::Ld => {
                // dbg!(self.opcode_information());

                let from_memory = arg2.is_memory();
                let to_memory = arg1.is_memory();

                let involve_indexes =
                    matches!(arg1, Arg::Indexed(_)) | matches!(arg2, Arg::Indexed(_));

                let involve_special_reg = matches!(arg1, Arg::Reg8(Reg8::I | Reg8::R))
                    | matches!(arg2, Arg::Reg8(Reg8::I | Reg8::R));

                // only LD SP,HL/IX/IY has an internal cycle (6 T-states): LD SP,nn
                // (3 us on a CPC) and LD SP,(nn) (5 us) do not
                let involve_sp = matches!(
                    (arg1, arg2),
                    (Arg::Reg16(Reg16::Sp), Arg::Reg16(Reg16::Hl | Reg16::Ix | Reg16::Iy))
                );

                if !(from_memory | to_memory) {
                    match arg1 {
                        // (I and R included)
                        Arg::Reg8(reg) => {
                            let val = self.get_available_8bits_value(arg2);
                            self.reg8_mut(reg).set(val);
                        }
                        Arg::Reg16(reg) => {
                            let val = self.get_available_16bits_value(arg2);
                            self.reg16_mut(reg).set(val);
                        }

                        _ => unimplemented!("{:?}", arg1),
                    }
                }

                // needed for the addition ?
                if involve_indexes | involve_special_reg | involve_sp {
                    self.next_state = MCycle::new_fake(1);
                }

                if matches!(arg2, Arg::Reg8(Reg8::I | Reg8::R)) {
                    // (P/V is IFF2)
                    let flags = alu::ld_a_ir(self.a(), self.iff2, self.flags());
                    self.set_flags(flags);
                    self.ld_a_ir_ending = true;
                }
            }

            Mnemonic::Ldi | Mnemonic::Ldir | Mnemonic::Ldd | Mnemonic::Lddr => {
                if matches!(mnemonic, Mnemonic::Ldi | Mnemonic::Ldir) {
                    self.hl.inc();
                    self.de.inc();
                } else {
                    self.hl.dec();
                    self.de.dec();
                }
                self.bc.dec();
                let flags = alu::block_load(
                    self.a(),
                    self.get_data_from_pins(),
                    self.bc() != 0,
                    self.flags(),
                );
                self.set_flags(flags);

                // LDIR and LDDR go round again while BC is not 0
                let again = matches!(mnemonic, Mnemonic::Ldir | Mnemonic::Lddr) && self.bc() != 0;
                if again {
                    self.go_round_again();
                }
                self.next_state = MCycle::new_fake(if again { 2 } else { 1 });
            }

            Mnemonic::Neg => accumulator!(self, alu::neg),

            Mnemonic::Or => alu8!(self, arg2.or(arg1), alu::or),

            Mnemonic::Out => {
                if arg1 != Arg::PortN {
                    self.next_state = MCycle::new_fake(1);
                }
            }

            // OUTI/OUTD write the port on the 5th microsecond (an IoWait is
            // inserted before the output): nothing is idle afterwards, except
            // the extra microsecond of a repeating iteration
            Mnemonic::Outi | Mnemonic::Otir | Mnemonic::Outd | Mnemonic::Otdr => {
                // registers modification already done (see post_read_action)
                let data = self.get_data_from_pins();
                self.inner_block_io_flags(data, self.reg8(Reg8::L).value());
                if matches!(mnemonic, Mnemonic::Otir | Mnemonic::Otdr) {
                    self.block_io_repeat(data);
                }
            }

            Mnemonic::Push => {
                self.sp.dec();
                self.sp.dec();
                self.next_state = MCycle::new_fake(1);
            }

            Mnemonic::Pop => {
                self.sp.inc();
                self.sp.inc();
            }

            Mnemonic::Res => {
                let mut val = self.get_available_8bits_value(arg2);
                val &= !(1 << arg1.constant());
                self.store_computed_8bits_value(arg2, val);

                if matches!(arg2, Arg::Indexed(_)) {
                    self.expect_additional_fake_cycle = 1;
                }
            }

            Mnemonic::Ret | Mnemonic::Reti | Mnemonic::Retn => {
                self.pc = self.wz;
                if mnemonic == Mnemonic::Ret && self.im2_stage == 2 {
                    // end of an IM 2 response: the vector is not on the stack
                    self.im2_stage = 0;
                } else {
                    self.sp.inc();
                    self.sp.inc();
                }

                match mnemonic {
                    // conditional ret is far slower
                    Mnemonic::Ret if arg1 != Arg::None => self.next_state = MCycle::new_fake(1),
                    // the end of an NMI handler: interrupts as they were before it. RETI does it
                    // too: to the Z80 the two only differ for the peripherals that read the
                    // opcode ("The Undocumented Z80 Documented", 5.3)
                    Mnemonic::Retn | Mnemonic::Reti => self.iff1 = self.iff2,
                    _ => {}
                }
            }

            Mnemonic::Rlc => shift!(self, arg1, alu::rlc),
            Mnemonic::Rrc => shift!(self, arg1, alu::rrc),
            Mnemonic::Rl => shift!(self, arg1, alu::rl),
            Mnemonic::Rr => shift!(self, arg1, alu::rr),
            Mnemonic::Sla => shift!(self, arg1, alu::sla),
            Mnemonic::Sra => shift!(self, arg1, alu::sra),
            Mnemonic::Sl1 => shift!(self, arg1, alu::sl1),
            Mnemonic::Srl => shift!(self, arg1, alu::srl),

            // (the accumulator's own rotates keep S, Z and P/V)
            Mnemonic::Rlca => accumulator!(self, alu::rlca),
            Mnemonic::Rla => accumulator!(self, alu::rla),
            Mnemonic::Rrca => accumulator!(self, alu::rrca),
            Mnemonic::Rra => accumulator!(self, alu::rra),

            Mnemonic::Rld => {
                let (a, memory, flags) =
                    alu::rld(self.a(), self.get_data_from_pins(), self.flags());
                self.set_a(a);
                self.set_data_on_pins(memory);
                self.set_flags(flags);
                self.expect_additional_fake_cycle = 1;
            }

            Mnemonic::Rrd => {
                let (a, memory, flags) =
                    alu::rrd(self.a(), self.get_data_from_pins(), self.flags());
                self.set_a(a);
                self.set_data_on_pins(memory);
                self.set_flags(flags);
                self.expect_additional_fake_cycle = 1;
            }

            Mnemonic::Scf => {
                let flags = alu::scf(self.a(), self.flags(), self.q);
                self.set_flags(flags);
            }

            Mnemonic::Rst => {
                self.sp.dec();
                self.sp.dec();

                // The decoder gives the target address (opcode bits 5-3 * 8).
                let addr = u16::from(arg1.constant());
                debug_assert!(addr & !0x38 == 0, "RST {addr:#x}");
                self.pc.set(addr);
                self.next_state = MCycle::new_fake(1);
            }

            Mnemonic::Set => {
                let bit = arg1.constant();

                match arg2 {
                    Arg::Reg8(reg8) => {
                        self.reg8_mut(reg8).set_bit(bit);
                    }

                    Arg::MemReg16(_) | Arg::Indexed(_) => {
                        // data is on the pins
                        let mut data = self.get_data_from_pins();
                        set_bit(&mut data, bit);
                        self.set_data_on_pins(data);
                    }

                    other => {
                        unimplemented!("{:?}", other);
                    }
                }

                if matches!(arg2, Arg::Indexed(_)) {
                    self.expect_additional_fake_cycle = 1;
                }
            }

            Mnemonic::Sbc => {
                match (arg1, arg2) {
                    // (hl by definition)
                    (Arg::Reg16(reg1), Arg::Reg16(reg2)) => {
                        let left = self.reg16(reg1).value();
                        let right = self.reg16(reg2).value();
                        let (result, flags) = alu::sbc16(left, right, self.flag(Z80Flags::C));
                        self.wz.set(left.wrapping_add(1));
                        self.reg16_mut(reg1).set(result);
                        self.set_flags(flags);

                        let extra_cycles = 2;
                        self.next_state = MCycle::new_fake(extra_cycles);
                    }

                    (Arg::None, _) | (Arg::Reg8(Reg8::A), _) => {
                        alu8!(self, arg2.or(arg1), alu::sbc)
                    }

                    _ => unimplemented!("{:?}, {:?}", arg1, arg2),
                }
            }

            Mnemonic::Sub => alu8!(self, arg2.or(arg1), alu::sub),

            Mnemonic::Xor => alu8!(self, arg2.or(arg1), alu::xor),

            _ => unimplemented!("{:?}, {:?}, {:?}", mnemonic, arg1, arg2),
        }

        // the internal cycle of the 8 bits ALU instructions on (IX+d)/(IY+d)
        // (ADD has its own above): 19 T-states, 5 us on a CPC
        if matches!(
            mnemonic,
            Mnemonic::Adc
                | Mnemonic::And
                | Mnemonic::Cp
                | Mnemonic::Or
                | Mnemonic::Sbc
                | Mnemonic::Sub
                | Mnemonic::Xor
        ) && matches!(arg2.or(arg1), Arg::Indexed(_))
        {
            self.next_state = MCycle::new_fake(1);
        }
    }

    /// Return the value for this data access
    /// - Inside a register / straightworard to obtain
    /// - In memory / the cpu has read it and stored it in XXX
    /// - In chip / the cpu has read it and stored it in XXX
    pub(crate) fn get_available_8bits_value(&self, data: Arg) -> u8 {
        match data {
            Arg::Reg8(reg) => self.reg8(reg).get(),
            // Here we do not care at all of which register is used for memory reading
            // Because the CPU has already read the information
            Arg::MemReg16(_) | Arg::Indexed(_) | Arg::MemWord => self.reg8(Reg8::Z).get(),
            // the operand bytes, as they were fetched
            Arg::Byte0 => self.reg8(Reg8::Z).get(),
            Arg::Byte1 => self.reg8(Reg8::W).get(),
            Arg::Const(value) => value,
            _ => {
                panic!("{:?} unhandled", data);
            }
        }
    }

    /// "Store" the currently compted value. When it is somewhere in memory, it is stored in the data pins
    /// This function is mainly usefull for the
    pub(crate) fn store_computed_8bits_value(&mut self, data: Arg, val: u8) {
        match data {
            Arg::Reg8(reg) => {
                self.reg8_mut(reg).set(val);
            }
            Arg::MemReg16(_) | Arg::Indexed(_) | Arg::MemWord => {
                self.set_data_on_pins(val);
            }
            _ => {
                panic!("{:?} unhandled", data);
            }
        }
    }

    /// Retreive the 16 bits that corresponds to the data choice
    pub(crate) fn get_available_16bits_value(&self, data: Arg) -> u16 {
        match data {
            Arg::Reg16(reg) => self.reg16(reg).get(),
            // the operand word, as it was fetched
            Arg::Word | Arg::MemWord => self.reg16(Reg16::Wz).get(),
            _ => {
                panic!("Cannot be used / it is done directly during cpu execution");
            }
        }
    }

    /// Manage the specific treatment after the read_instruction
    /// TODO check if it does not belong to another Cycle (I'm pretty sure of that) !!!
    pub(crate) fn post_read_action(&mut self) {
        match self.opcode_information.unwrap().post_read {
            // OUTD/OTDR/OUTI/OTIR read FROM (HL): by the time this runs
            // (right after that read) HL's old value has already served
            // its purpose, so adjusting it immediately is safe.
            PostRead::DecHlDecB => {
                self.reg16_mut(Reg16::Hl).dec();
                self.reg8_mut(Reg8::B).dec();
            }
            PostRead::IncHlDecB => {
                self.reg16_mut(Reg16::Hl).inc();
                self.reg8_mut(Reg8::B).dec();
            }
            // IND/INDR/INI/INIR instead write TO (HL): that write is still
            // to come, as the Read/Input M-cycle's own Write follow-up,
            // and it addresses (HL) using whatever HL holds at that time.
            // Adjusting HL here - before the write - would target the
            // wrong byte (off by one), so only B changes now; HL is
            // adjusted by the Ini/Ind/Inir/Indr handlers in
            // execute_opcode, which run once the write has already
            // latched its address (see MCycle::Write's T1 handler).
            PostRead::DecB => {
                self.reg8_mut(Reg8::B).dec();
            }

            PostRead::Nothing => {
                // by default, there is nothing to
            }
        }
    }

    /// Flags of the block I/O instructions (INI, IND, OUTI, OUTD and their
    /// repeating forms). `data` is the byte transferred, `counter` the value
    /// that is added to it to find the carry and half carry (C+1 for INI,
    /// C-1 for IND, L after the increment or decrement for OUTI and OUTD).
    /// B must already be decremented.
    fn inner_block_io_flags(&mut self, data: u8, counter: u8) {
        let b = self.b();
        let k = u16::from(data) + u16::from(counter);

        let mut flags = (b & (alu::S | alu::Y | alu::X)) | if b == 0 { alu::Z } else { 0 };
        if data & 0x80 != 0 {
            flags |= alu::N;
        }
        if k > 0xff {
            flags |= alu::H | alu::C;
        }
        if ((k as u8 & 7) ^ b).count_ones().is_multiple_of(2) {
            flags |= alu::PV;
        }
        self.set_flags(flags);
    }

    /// A repeating block instruction goes round again: PC back on it, X and Y then PC's bits 11
    /// and 13 (David Banks's measurements of the undocumented flags on real Z80s). Only an
    /// interrupt taken between two iterations lets a program see them.
    fn go_round_again(&mut self) {
        self.pc.dec();
        self.pc.dec();
        let xy = alu::X | alu::Y;
        self.set_flags((self.flags() & !xy) | ((self.pc.value() >> 8) as u8 & xy));
    }

    /// INIR, INDR, OTIR and OTDR go round again while B is not 0, a microsecond longer. That
    /// microsecond goes over the flags once more (the same measurements): H and P/V follow B
    /// counted down, up or left alone, by the carry and the sign of the byte transferred.
    fn block_io_repeat(&mut self, data: u8) {
        let b = self.b();
        if b == 0 {
            return;
        }
        self.go_round_again();
        let mut flags = self.flags();
        let counted = if flags & alu::C == 0 {
            b
        } else {
            let (counted, borrow_or_carry) = if data & 0x80 != 0 {
                (b.wrapping_sub(1), b & 0x0f == 0)
            } else {
                (b.wrapping_add(1), b & 0x0f == 0x0f)
            };
            flags &= !alu::H;
            if borrow_or_carry {
                flags |= alu::H;
            }
            counted
        };
        if (counted & 7).count_ones() % 2 != 0 {
            flags ^= alu::PV;
        }
        self.set_flags(flags);
        self.next_state = MCycle::new_fake(1);
    }

    /// DD CB d op / FD CB d op with op & 7 != 6, BIT apart: the undocumented
    /// forms (`RLC (IX+d),B`, `SET 0,(IX+d),A`...) also copy the byte they
    /// write to memory into r[op & 7] - H and L, not IXH and IXL (z80test's
    /// "SRO (XY),R", "SET N,(XY),R" and "RES N,(XY),R").
    fn copy_indexed_cb_result(&mut self, prefix: OpcodePrefix) {
        let op = self.ir.get();
        if !matches!(prefix, OpcodePrefix::DdCb | OpcodePrefix::FdCb) || op >> 6 == 1 {
            return;
        }
        let register = match op & 7 {
            0 => Reg8::B,
            1 => Reg8::C,
            2 => Reg8::D,
            3 => Reg8::E,
            4 => Reg8::H,
            5 => Reg8::L,
            7 => Reg8::A,
            _ => return,
        };
        let result = self.get_data_from_pins();
        self.reg8_mut(register).set(result);
    }
}
