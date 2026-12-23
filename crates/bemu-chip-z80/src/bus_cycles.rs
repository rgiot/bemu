//! The bus cycles of the Z80, one T-state at a time: the opcode fetch and the decoding that ends
//! it, the memory reads and writes, the inputs and outputs, the interrupt acknowledge; where
//! their address and their data come from, where the byte read goes, and which cycle follows.

use super::*;

impl Z80 {
    /// Whether the next T-state is one on which the Z80 looks at /WAIT: the T2 of an opcode
    /// fetch or of a memory cycle, the wait state an I/O cycle always has after its T2 (the `T3`
    /// of this model's I/O states), the second wait state of an interrupt acknowledge (its
    /// `T2`). It stays on it (TW) while the pin is low.
    pub(super) fn samples_wait(&self) -> bool {
        matches!(
            self.next_state,
            MCycle::FetchOpcode(TState::T2, _, _)
                | MCycle::InterruptM1(TState::T2)
                | MCycle::Read(TState::T2, _)
                | MCycle::Write(TState::T2, _)
                | MCycle::Input(TState::T3, _)
                | MCycle::Output(TState::T3, _)
        )
    }

    /// instruction is allowed if it is not conditional or if condition is met
    pub(super) fn is_condition_met(&self) -> bool {
        let info = self.opcode_information().unwrap();
        match info.flag_test {
            Some(f) => self.test_flag(f),
            None => true,
        }
    }

    /// Check if some operations has to be handled in the middle of the instructions (i.e. read / operation / write)
    fn must_execute_instruction_in_middle(&self) -> bool {
        self.opcode_information().unwrap().execute_in_middle
    }

    fn get_write_address_from_opcode_information(&self) -> u16 {
        self.get_address_from_address_source(
            &self.opcode_information.as_ref().unwrap().write_address,
        )
    }

    /// During the fetch cycle, the CPU collected the information to obtain the address to read/write
    /// This method obtains it
    fn get_read_address_from_opcode_information(&self) -> u16 {
        if self.im2_stage == 2 {
            return (u16::from(self.reg8(Reg8::I).get()) << 8)
                | u16::from(self.interrupt_vector.unwrap_or(0xff));
        }
        self.get_address_from_address_source(
            &self.opcode_information.as_ref().unwrap().read_address,
        )
    }

    /// src encodes the place where to find an address. This fonction directly returns the corresponding address
    fn get_address_from_address_source(&self, src: &AddressSource) -> u16 {
        match src {
            // Impossible case
            AddressSource::None => unreachable!(),
            // As already been loaded in Wz
            AddressSource::Immediate => self.reg16(Reg16::Wz).get(),
            AddressSource::PortN => ((self.a() as u16) << 8) + self.reg8(Reg8::Z).value() as u16,
            // Is stored withing a 16 bits register
            AddressSource::Register16(ref reg) | AddressSource::IndexRegister16(ref reg) => {
                self.reg16(*reg).get()
            }
            // Corresponds to an indexed address
            AddressSource::Indexed(ref reg) => {
                // by definition, delta is within the first byte
                let delta = self.reg8(Reg8::Z).get();
                let base = self.reg16(*reg).get();

                if delta & 1 << 7 != 0 {
                    let delta = (!delta).wrapping_add(1); // get positive delta
                    base.wrapping_sub(delta as _)
                } else {
                    base.wrapping_add(delta as _)
                }
            }
            // We want to make an operation on the stack
            AddressSource::Stack(delta) => {
                let stack = self.sp.value();
                match delta {
                    StackDelta::Zero => stack,
                    StackDelta::MinusTwo => stack.wrapping_sub(2),
                }
            }
        }
    }

    /// Returns the byte that needs to be written
    fn get_byte_to_write_from_opcode_information(&self, step: u8) -> u8 {
        self.get_byte_from_data_source(&self.opcode_information.as_ref().unwrap().write_data, step)
    }

    /// Returns the appropriate byte
    fn get_byte_from_data_source(&self, src: &DataSource, step: u8) -> u8 {
        // Retreive the 16 bits value
        let value = match src {
            DataSource::Register8(reg) => {
                debug_assert_eq!(step, 0);
                self.reg8(*reg).get() as u16
            }
            DataSource::Pins => {
                debug_assert_eq!(step, 0);
                self.get_data_from_pins() as u16
            }
            DataSource::Zero => 0,
            DataSource::Register16(reg) | DataSource::IndexRegister16(reg) => {
                self.reg16(*reg).value()
            }
            DataSource::Immediate => {
                if matches!(
                    self.opcode_information().unwrap().prefix,
                    OpcodePrefix::Dd | OpcodePrefix::Fd
                ) {
                    // LD (IX+d),n / LD (IY+d),n: the first operand byte
                    // (Z) is the displacement, the value to store is the
                    // second one (W). Using Z stored the displacement.
                    u16::from(self.reg8(Reg8::W).get())
                } else {
                    self.reg16(Reg16::Wz).value()
                }
            }
            _ => unimplemented!("{:?} / {:?}", src, self.opcode_information),
        };

        let mut first = (value & 0xff) as u8;
        let mut second = ((value & 0xff00) >> 8) as u8;

        if self.opcode_information().unwrap().write_on_stack() {
            std::mem::swap(&mut first, &mut second);
        }
        // And output the appropriate 8 bits one
        if step == 0 {
            first
        } else if step == 1 {
            second
        } else {
            unreachable!()
        }
    }

    /// CPU has read a value and must store it directly in the right registers
    /// Warning when the recipients are PC or SP, Wz is used instead
    fn store_currently_read_byte(&mut self, byte: u8, nb: u8) {
        let dst = self.opcode_information().unwrap().read_data;

        match dst {
            DataSource::Register8(reg) | DataSource::IndexRegister8(reg) => {
                debug_assert!(nb == 0);
                self.reg8_mut(reg).set(byte);

                //      dbg!(reg, self.reg8_mut(reg));
            }
            DataSource::Register16(reg) | DataSource::IndexRegister16(reg) => {
                let reg = if reg == Reg16::Pc /*|| reg == Reg16::Sp*/ {
                        Reg16::Wz
                    } else {
                        reg
                    };
                let reg = self.reg16_mut(reg);
                let reg = if nb == 0 {
                    reg.low_mut()
                } else {
                    reg.high_mut()
                };
                reg.set(byte);
            }
            DataSource::Pins => {
                debug_assert_eq!(nb, 0);
                self.reg8_mut(Reg8::Z).set(byte); // not sure if it is the case in real world, but at least it make work some instructions
            }

            _ => {
                unimplemented!("{:?}/ {:?}", dst, self.opcode_information)
            }
        }
    }

    /// The first bus cycle that follows the opcode and its operands, for an instruction that
    /// reads or writes: none for the others.
    ///
    /// ACCC 4.4.3: the read of IN r,(C) and INI/IND lands on the 4th microsecond (IN A,(n): the
    /// 3rd), so those wait one microsecond first.
    fn first_bus_cycle(info: &OpcodeInformation) -> Option<MCycle> {
        if info.expect_read() {
            Some(if !info.read_from_pins {
                MCycle::Read(TState::T1, 0)
            } else if info.late_input {
                MCycle::IoWait(TState::T1, false)
            } else {
                MCycle::Input(TState::T1, 0)
            })
        } else if info.expect_write() {
            Some(if info.write_to_pins {
                MCycle::Output(TState::T1, 0)
            } else {
                MCycle::Write(TState::T1, 0)
            })
        } else {
            None
        }
    }

    /// OUTI/OUTD/OTIR/OTDR
    fn is_block_output(&self) -> bool {
        self.opcode_information().is_some_and(|info| info.block_output)
    }

    /// Check how many bytes have to be read yet and set up appropriately the next state
    fn decode_step(&mut self) -> bool {
        // Check if current opcode is a prefix or a real one
        // In case it is a prefix, we redo a Fetch state from scratch
        let current_prefix = self.next_state.prefix();
        let ir = self.ir.get();
        // A prefix opens a page: the fetch starts again from scratch for it.
        let page = match (current_prefix, ir) {
            (OpcodePrefix::None, 0xdd) => Some(OpcodePrefix::Dd),
            (OpcodePrefix::None, 0xfd) => Some(OpcodePrefix::Fd),
            (OpcodePrefix::None, 0xcb) => Some(OpcodePrefix::Cb),
            (OpcodePrefix::None, 0xed) => Some(OpcodePrefix::Ed),
            (OpcodePrefix::Dd, 0xcb) => Some(OpcodePrefix::DdCb),
            (OpcodePrefix::Fd, 0xcb) => Some(OpcodePrefix::FdCb),
            // A DD/FD prefix followed by another prefix: the first one was only its own M1 (4
            // T-states), the new one starts afresh - `FD DD 21 nn nn` is `LD IX,nnnn`, `DD ED
            // 44` is `NEG` (Zilog's Z80 user manual; RE-WIRED's loader starts with `FD DD 21`).
            (OpcodePrefix::Dd | OpcodePrefix::Fd, 0xdd) => Some(OpcodePrefix::Dd),
            (OpcodePrefix::Dd | OpcodePrefix::Fd, 0xfd) => Some(OpcodePrefix::Fd),
            (OpcodePrefix::Dd | OpcodePrefix::Fd, 0xed) => Some(OpcodePrefix::Ed),
            _ => None,
        };
        if let Some(page) = page {
            let after_index_prefix = matches!(current_prefix, OpcodePrefix::Dd | OpcodePrefix::Fd);
            // A non-ED first byte breaks a pending SSM pair (see SSM-STANDARD-EN.pdf). ED itself
            // does not, as the first byte: it may open the second half of the pair.
            if ir != 0xed || after_index_prefix {
                self.pending_ssm_low = None;
            }
            // (after DD or FD, the cycles of the instruction are counted from the new prefix)
            if after_index_prefix && ir != 0xcb {
                self.bus_cycles = 0;
            }
            self.next_state = MCycle::FetchOpcode(TState::T1, 0, page);
            return false;
        }

        // SSM (ScreenShot Management) detection: an ED-prefixed
        // suffix feeds the ED/ED pair detector; any other fully
        // decoded instruction (no ED prefix at all) breaks a
        // pending pair. See SSM-STANDARD-EN.pdf.
        if current_prefix == OpcodePrefix::Ed {
            self.detect_ssm(self.ir.get());
        } else {
            self.pending_ssm_low = None;
        }

        // Indexed opcodes  need to be exchanged
        if current_prefix.is_for_indexed_opcode() {
            let z = self.reg8(Reg8::Z).value();
            let ir = self.ir.value();
            self.reg8_mut(Reg8::Z).set(ir);
            self.ir.set(z);
        }

        // Get the number of additional bytes to read as well as the information for the next cycles
        self.instr_prefix = current_prefix;
        self.instr_op = self.ir.get();
        self.opcode_information = Some(current_prefix.opcode_information(self.ir.get()));
        let opcode_information = self.opcode_information.as_ref().unwrap();
        self.decoded = true;
        self.branch_taken = match opcode_information.flag_test {
            Some(flag) => self.test_flag(flag),
            None => true,
        };

        //dbg!(opcode_information);

        if opcode_information.fetch_finished() || current_prefix.is_for_indexed_opcode() {
            if let (true, Some(test)) =
                (opcode_information.conditional_ret, opcode_information.flag_test)
            {
                self.branch_taken = self.test_flag(test);
                if !self.test_flag(test) {
                    self.next_state = MCycle::new_fake(1);
                    return false;
                } else {
                    self.next_state = MCycle::Read(TState::T1, 0);
                    return false;
                }
            }

            match Self::first_bus_cycle(opcode_information) {
                Some(cycle) => {
                    self.next_state = cycle;
                    false
                }
                None => {
                    // Start a new opcode
                    self.next_state = MCycle::NEW_OPCODE;
                    true
                }
            }
        } else {
            // continue to read the bytes for the current opcode
            self.next_state = MCycle::FetchOpcode(TState::T1, 1, current_prefix);
            false
        }
    }

    /// One T-state of the bus cycle under way.
    pub(super) fn run_state(&mut self) {
        match self.next_state {
            // First state of the fetch process
            MCycle::FetchOpcode(TState::T1, _, _) | MCycle::InterruptM1(TState::T1) => {
                if self.next_state.is_interruption() {
                    // an interrupt acknowledge: /M1 on T1, /IORQ only on the first of the two
                    // wait states the Z80 adds after T2 (an NMI: an ordinary opcode fetch)
                    if !self.nmi_in_progress && self.ack_t < 2 {
                        if self.ack_t == 0 {
                            self.set_address_on_pins(self.pc.get());
                            self.set_pin(Z80Pin::Neg_M1, false);
                        }
                        self.ack_t += 1;
                        return;
                    }
                    self.ack_t = 0;
                    self.bus_cycles = 0;
                }
                self.expect_additional_fake_cycle = 0;

                // Every M1 cycle - an opcode or a prefix byte, or the
                // interrupt acknowledge - is followed by a refresh cycle that
                // counts in R; the operand bytes of an instruction, and the
                // displacement and opcode of DD CB / FD CB, are ordinary
                // reads and do not.
                let is_m1 = match self.next_state {
                    MCycle::FetchOpcode(_, nb, prefix) => {
                        nb == 0 && !prefix.is_for_indexed_opcode()
                    }
                    _ => true,
                };
                if is_m1 {
                    let r = self.r.get();
                    self.r.set((r & 0x80) | (r.wrapping_add(1) & 0x7f));
                }

                self.set_address_on_pins(self.pc.get());
                if matches!(
                    self.next_state,
                    MCycle::FetchOpcode(_, 0, OpcodePrefix::None)
                ) {
                    self.instr_start_pc = self.pc.get();
                }
                // pc is incremented in T2 in a real CPU
                if !self.next_state.is_interruption() {
                    self.pc.inc();
                }

                let request = self.m1_request_pin();
                self.set_pin(request, false);
                // (an interrupt acknowledge is /M1 with /IORQ: /RD stays high, no chip is read)
                if request != Z80Pin::Neg_IORQ {
                    self.set_pin(Z80Pin::Neg_RD, false);
                }
                // the operand bytes are ordinary reads: /M1 stays high (Z80 peripherals, such as
                // a CTC watching for RETI, tell the opcodes by it)
                bemu_base::set_pins!(self, Z80Pin; Neg_M1 => !is_m1, Neg_RFSH => true);

                self.next_state.inc_state();
            }
            MCycle::InterruptM1(TState::T2) => {
                if !self.nmi_in_progress {
                    // the byte the interrupting device put on the bus (pulled up to &FF when
                    // nothing drives it): the low byte of an IM 2 vector, an IM 0 instruction
                    self.interrupt_vector = Some(self.get_data_from_pins());
                }
                let request = self.m1_request_pin();
                self.set_pin(request, true);
                bemu_base::set_pins!(self, Z80Pin; Neg_RD => true, Neg_M1 => true, Neg_RFSH => false);
                self.set_address_on_pins(self.refresh_addr);
                self.next_state.inc_state();
            }
            // Second step / may be delayed if wait is activated
            MCycle::FetchOpcode(TState::T2, nb, _) => {
                // (an opcode fetch requests with /MREQ)
                bemu_base::set_pins!(self, Z80Pin; Neg_RD => true, Neg_MREQ => true, Neg_M1 => true);

                let byte = self.get_data_from_pins();
                match nb {
                    0 => {
                        self.ir.set(byte);
                    }
                    1 => {
                        self.reg8_mut(Reg8::Z).set(byte);
                    }
                    2 => {
                        self.reg8_mut(Reg8::W).set(byte);
                    }
                    _ => {
                        unreachable!()
                    }
                }

                self.set_pin(Z80Pin::Neg_RFSH, false);
                self.set_address_on_pins(self.refresh_addr);
                self.next_state.inc_state();
            }

            MCycle::FetchOpcode(TState::T3, _, _) | MCycle::InterruptM1(TState::T3) => {
                // we do nothing here
                // but, IRL, the decoding appears there
                let m1 = match self.next_state {
                    MCycle::FetchOpcode(_, nb, prefix) => {
                        nb == 0 && !prefix.is_for_indexed_opcode()
                    }
                    _ => true,
                };
                self.next_state.inc_state();
                self.set_pin(Z80Pin::Neg_MREQ, false); // is it normal there ?
                if !m1 {
                    // an operand byte: a memory read, three T-states
                    self.run_state();
                }
            }

            MCycle::InterruptM1(TState::T4) => {
                // /M1 is only low during T1-T2 (already released in T2)
                bemu_base::set_pins!(self, Z80Pin; Neg_MREQ => true, Neg_M1 => true, Neg_RFSH => true);
                match self.interrupt_vector {
                    // IM 0: the byte on the bus is an instruction, executed where the program
                    // is. One without operand nor memory access runs there (the CPC+'s ASIC
                    // drives its vector in every mode: &04, INC B, or &06 with IVR at 0, so an IM 0
                    // interrupt does not go to &38 there, as on the real 6128+ and ACE-DL:
                    // Roudoudou's atboot prints "IM 00"). An RST (&FF on a plain CPC, where the
                    // pull-ups give it) is a call, below; the other instructions too, still.
                    Some(byte)
                        if self.im == InterruptMode::Mode0
                            && !self.nmi_in_progress
                            && byte & 0xc7 != 0xc7
                            && !matches!(byte, 0xcb | 0xdd | 0xed | 0xfd | 0x76)
                            && {
                                let info = OpcodePrefix::None.opcode_information(byte);
                                info.nb_additional_opcode_bytes == 0
                                    && info.nb_bytes_to_read == 0
                                    && info.nb_bytes_to_write == 0
                            } =>
                    {
                        self.ir.set(byte);
                        self.next_state = MCycle::FetchOpcode(TState::T4, 0, OpcodePrefix::None);
                        if self.decode_step() {
                            self.execute_step();
                        }
                    }
                    _ => self.simulate_call_0x38_after_fetch(),
                }
                self.cycle_done();
            }

            MCycle::FetchOpcode(TState::T4, nb, prefix) => {
                // /M1 is only low during T1-T2 (already released in T2): it
                // used to be driven low again here and stay low through the
                // instruction's following memory/I-O cycles.
                bemu_base::set_pins!(self, Z80Pin; Neg_MREQ => true, Neg_M1 => true, Neg_RFSH => true);

                if (nb == 0 && !prefix.is_for_indexed_opcode())
                    || (nb == 1 && prefix.is_for_indexed_opcode())
                {
                    let execute = self.decode_step(); // setup next state
                                                      // by definition there is no conditional instruction there
                    if execute {
                        // nothing is required for the execution
                        // TODO check if input or memory cycle is required
                        self.execute_step();
                    } else {
                        // nothing to do ; the cpu is already in the right state
                    }
                } else if prefix.is_for_indexed_opcode() {
                    self.next_state = MCycle::FetchOpcode(TState::T1, nb + 1, prefix);
                } else {
                    let opcode_information = self.opcode_information.as_ref().unwrap();

                    if nb == opcode_information.nb_additional_opcode_bytes {
                        // We have finished to read the opcode
                        if !self.is_condition_met() {
                            // nothing happens there we can read the next instruction without executing anything
                            // serve for call/jp/jr
                            // TODO check if it must serve for loop based instruction
                            // JP cc,nn and CALL cc,nn set MEMPTR to nn, taken or not
                            if opcode_information.jp_or_call {
                                self.memptr = self.wz.value();
                            }
                            self.instruction_finished();
                        } else if let Some(cycle) = Self::first_bus_cycle(opcode_information) {
                            self.next_state = cycle;
                        } else {
                            // go back for a new instruction
                            self.execute_step();
                        }
                    } else {
                        // we still need to read something
                        self.next_state = MCycle::FetchOpcode(TState::T1, nb + 1, prefix);
                    }
                }
                self.cycle_done();
            }

            MCycle::Read(TState::T1, nb) | MCycle::Input(TState::T1, nb) => {
                let address = self
                    .get_read_address_from_opcode_information()
                    .wrapping_add(nb as u16);
                self.set_address_on_pins(address);
                if nb == 0 {
                    self.memptr_on_read(address);
                }

                //  dbg!("READ ADDR={:x}", address);

                debug_assert!(self.get_pin(self.next_state.read_pin_type().unwrap()));
                debug_assert!(self.get_pin(Z80Pin::Neg_RD));
                debug_assert!(self.get_pin(Z80Pin::Neg_WR));

                // (an input: /IORQ and /RD on T2)
                if !self.next_state.is_input() {
                    bemu_base::set_pins!(self, Z80Pin; Neg_MREQ => false, Neg_RD => false);
                }
                self.next_state.inc_state();
            }
            MCycle::Read(TState::T2, nb) => {
                let byte = self.get_data_from_pins();
                //  dbg!("DATA={:x}", byte);
                self.store_currently_read_byte(byte, nb);

                bemu_base::set_pins!(self, Z80Pin; Neg_MREQ => true, Neg_RD => true);
                self.next_state.inc_state();
            }
            // an input holds IORQ and /RD until the data bus is latched, at the end of its T3
            MCycle::Input(TState::T2, _) => {
                bemu_base::set_pins!(self, Z80Pin; Neg_IORQ => false, Neg_RD => false);
                self.next_state.inc_state();
            }
            // the wait state of an I/O cycle (see `samples_wait`)
            MCycle::Input(TState::T3, _nb) => {
                self.next_state.inc_state();
            }
            // T3 of a memory read: the cycle ends with it
            MCycle::Read(TState::T3, nb) => {
                self.next_state.inc_state();
                self.read_cycle_end(nb);
                self.cycle_done();
            }
            // T3 of an input: the bus is latched when it ends (see `execute_tick`)
            MCycle::Input(TState::T4, _nb) => {
                self.input_ending = true;
            }
            MCycle::Read(TState::T4, _nb) => unreachable!("a memory read has three T-states"),

            MCycle::Write(TState::T1, nb) | MCycle::Output(TState::T1, nb) => {
                self.write_cycle_start(nb);
            }
            MCycle::Write(TState::T2, _nb) => {
                self.off(Z80Pin::Neg_WR);
                self.next_state.inc_state();
            }
            MCycle::Output(TState::T2, _nb) => {
                bemu_base::set_pins!(self, Z80Pin; Neg_IORQ => false, Neg_WR => false);
                self.next_state.inc_state();
            }
            // the wait state of an I/O cycle
            MCycle::Output(TState::T3, _nb) => {
                self.next_state.inc_state();
            }
            // T3 of a memory write: the cycle ends with it
            MCycle::Write(TState::T3, nb) => {
                self.next_state.inc_state();
                self.write_cycle_end(nb);
                // (see `late_int`: the instruction may end on this T3)
                self.late_int = self.cycle_done() && self.looks_at_int_after_its_write();
            }
            // T3 of an output: /IORQ and /WR are let go when it ends (see `execute_tick`)
            MCycle::Output(TState::T4, nb) => {
                self.output_ending = true;
                self.write_cycle_end(nb);
                self.cycle_done();
            }
            MCycle::Write(TState::T4, _nb) => unreachable!("a memory write has three T-states"),

            MCycle::InterruptWait(_, _)
            | MCycle::InterruptLead(_)
            | MCycle::IoWait(_, _)
            | MCycle::Fake(_, _) => unreachable!("passed in `cycle_done`"),
        }
    }

    /// The end of a memory read or of an input: the byte is taken, and the next cycle chosen.
    pub(super) fn read_cycle_end(&mut self, nb: u8) {
        if self.next_state.is_input() {
            let byte = self.get_data_from_pins();
            self.store_currently_read_byte(byte, nb);
            bemu_base::set_pins!(self, Z80Pin; Neg_IORQ => true, Neg_RD => true);
        }
        self.post_read_action();

        let opcode_info = self.opcode_information.unwrap();
        if nb + 1 == opcode_info.nb_bytes_to_read {
            if 0 != opcode_info.nb_bytes_to_write {
                if self.must_execute_instruction_in_middle() {
                    // compute only: `execute_step()` doesn't retire
                    // the instruction here, the write still follows
                    self.execute_step();
                }
                if opcode_info.write_to_pins {
                    // OUTI/OUTD: the port is written on the 5th microsecond
                    self.next_state = if self.is_block_output() {
                        MCycle::IoWait(TState::T1, true)
                    } else {
                        MCycle::Output(TState::T1, 0)
                    };
                } else {
                    self.next_state = MCycle::Write(TState::T1, 0);
                }
            } else {
                self.execute_step();

                // `execute_step()` -> `instruction_finished()` may
                // have just accepted a pending interrupt, setting
                // `next_state` to `MCycle::new_interruption()`
                // (and clearing iff1 as a side effect of doing so).
                // That must be preserved here exactly like the
                // `Fake(T1, _)` case already is - otherwise the
                // interrupt is silently swallowed: iff1 stays
                // cleared forever, since the CPU never actually
                // reaches the &0038 vector to run the handler that
                // would `ei` again.
                if !matches!(self.next_state, MCycle::Fake(TState::T1, _))
                    && !self.next_state.is_interruption()
                {
                    self.next_state = MCycle::NEW_OPCODE;
                    // go back for a new instruction
                }
            }
        } else {
            // go to read the next byte
            if self.next_state.is_input() {
                self.next_state = MCycle::Input(TState::T1, nb + 1);
            } else {
                self.next_state = MCycle::Read(TState::T1, nb + 1);
            }
        }
    }

    /// T1 of a memory write or of an output: the address and the data.
    fn write_cycle_start(&mut self, nb: u8) {
        let opcode_information = self.opcode_information().unwrap();

        if !opcode_information.compute_between_read_write {
            // Get the real address to put on the pins
            let address = if opcode_information.write_on_stack() {
                let base = self.get_write_address_from_opcode_information();
                match nb {
                    0 => base.wrapping_add(1),
                    1 => base,
                    _ => unreachable!(),
                }
            } else {
                self.get_write_address_from_opcode_information()
                    .wrapping_add(nb as u16)
            };
            if nb == 0
                && matches!(
                    self.opcode_information().unwrap().write_address,
                    AddressSource::Indexed(_)
                )
            {
                self.memptr = address;
            }
            //eprintln!("Write in 0x{:x}", address);
            self.set_address_on_pins(address);
        } else {
            // address is already at the right place
            // to compute it once again will provide false information
        }

        debug_assert!(self.get_pin(self.next_state.write_pin_type().unwrap()));
        debug_assert!(self.get_pin(Z80Pin::Neg_RD));
        debug_assert!(self.get_pin(Z80Pin::Neg_WR));

        // For memory writes, MREQ becomes active one T-state before WR.
        // I/O writes assert IORQ and WR together on T1: the effect of an
        // OUT lands on the start of the 3rd (OUT (C),r8 / OUT (n),A) or
        // 5th (OUTI/OUTD) microsecond of the instruction (ACCC 4.4.3).
        if !self.next_state.is_output() {
            self.off(self.next_state.write_pin_type().unwrap());
        }

        // Preload the data bus before WR is asserted.
        let byte = self.get_byte_to_write_from_opcode_information(nb);
        self.set_data_on_pins(byte);

        self.next_state.inc_state();
    }

    /// The end of a memory write or of an output: the next cycle is chosen.
    fn write_cycle_end(&mut self, nb: u8) {
        if !self.next_state.is_output() {
            bemu_base::set_pins!(self, Z80Pin; Neg_MREQ => true, Neg_WR => true);
        }

        if nb == self.opcode_information.as_ref().unwrap().nb_bytes_to_write - 1 {
            // TODO take into account those that do a write after the read (if that exists)
            if !self.must_execute_instruction_in_middle() {
                self.execute_step();
            } else {
                // Read-modify-write: the compute step already ran
                // after the read, and this write was the last
                // M-cycle - the instruction retires now.
                self.opcode_information = None;
                // ...unless an internal cycle still follows (RLD,
                // (IX+d) rotates, RES, SET): a pending interrupt is
                // only accepted once that cycle is over
                if self.expect_additional_fake_cycle == 0 {
                    self.instruction_finished();
                }
            }
            if self.im2_stage == 1 {
                // IM 2: the return address is pushed, now fetch the
                // handler address at I<<8 | #FF (a RET that reads
                // there instead of the stack)
                self.im2_stage = 2;
                self.opcode_information = Some(OpcodePrefix::None.opcode_information(0xc9));
                self.ir.set(0xc9);
                self.next_state = MCycle::Read(TState::T1, 0);
                // (the response goes on: it ends after the two reads)
                self.finish_pending = false;
            }
            // See the matching comment in the `Read`/`Input` T4
            // handler: `execute_step()` may have just accepted a
            // pending interrupt via `instruction_finished()`, and
            // that must not be overwritten here either.
            if self.im2_stage != 2
                && !matches!(self.next_state, MCycle::Fake(TState::T1, _))
                && !self.next_state.is_interruption()
            {
                if self.expect_additional_fake_cycle > 0 {
                    self.next_state = MCycle::new_fake(self.expect_additional_fake_cycle);
                } else {
                    self.next_state = MCycle::NEW_OPCODE;
                }
            }

            // go back for a new instruction
        } else {
            // go to write the next byte
            if self.next_state.is_output() {
                self.next_state = MCycle::Output(TState::T1, nb + 1);
            } else {
                self.next_state = MCycle::Write(TState::T1, nb + 1);
            }
        }
    }
}
