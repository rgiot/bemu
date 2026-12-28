//! The end of an instruction and what may follow it instead of the next one: the internal
//! T-states after each bus cycle, the T-states the last microsecond leaves idle, the maskable
//! interrupt and its three modes, the NMI.

use super::*;
use crate::tstates;
use bemu_base::shortcut::Shortcuts;

/// Everything that is related to interruptions
impl Z80 {
    #[doc(hidden)]
    pub fn force_interruption_received(&mut self, val: bool) {
        self.interruption_received = val;
    }

    /// The instruction has done its last bus cycle: it ends with the T-state under way, or
    /// after the internal T-states it still has (see `cycle_done`).
    pub(super) fn instruction_finished(&mut self) {
        self.finish_pending = true;
    }

    /// The bus cycle under way is over: the states that stood for whole microseconds without
    /// a bus cycle are passed, and the internal T-states the real instruction has here are
    /// counted. The instruction ends on the last of them when it has asked to.
    ///
    /// True when the instruction ended with this very cycle and took no interrupt it could have
    /// taken (see `finish_now`).
    pub(super) fn cycle_done(&mut self) -> bool {
        self.bus_cycles += 1;
        loop {
            match self.next_state {
                MCycle::Fake(_, _) => {
                    self.instruction_finished();
                    break;
                }
                MCycle::IoWait(_, true) => self.next_state = MCycle::Output(TState::T1, 0),
                MCycle::IoWait(_, false) => self.next_state = MCycle::Input(TState::T1, 0),
                MCycle::InterruptWait(_, _) => self.next_state = MCycle::Write(TState::T1, 0),
                MCycle::InterruptLead(_) => self.next_state = MCycle::InterruptM1(TState::T1),
                _ => break,
            }
        }
        self.idle_t = self.internal_after_cycle();
        self.idle_t == 0 && std::mem::take(&mut self.finish_pending) && self.finish_now()
    }

    /// Internal T-states that follow the bus cycle just done.
    fn internal_after_cycle(&self) -> u8 {
        if self.interrupt_response {
            // the M1 of an interrupt's response has a fifth T-state (as an RST's)
            return u8::from(self.bus_cycles == 1);
        }
        if !self.decoded {
            return 0;
        }
        let (prefix, op) = (self.instr_prefix, self.instr_op);
        let repeat = prefix == OpcodePrefix::Ed
            && matches!(op, 0xb0..=0xb3 | 0xb8..=0xbb)
            && self.pc.get() == self.instr_start_pc;
        tstates::internal_after(prefix, op, self.branch_taken, repeat, self.bus_cycles)
    }

    /// The falling edge of the clock: an input's T3 latches the data bus on it, and the
    /// cycle ends (/IORQ and /RD go up with the next rising edge).
    pub fn falling_edge(&mut self) {
        if !std::mem::take(&mut self.input_ending) {
            return;
        }
        if let MCycle::Input(TState::T4, nb) = self.next_state {
            self.read_cycle_end(nb);
            self.cycle_done();
        }
    }

    /// Whether the T-state to come is one of a memory cycle, an internal one, or the T1 of an
    /// I/O cycle (which only puts the address, and an output's byte, on the pins: /IORQ falls
    /// with its T2): no I/O cycle and no interrupt acknowledge is under way or ending, so
    /// /IORQ stays high through it. (An interrupt taken with that T-state starts its
    /// acknowledge there: /IORQ only falls later in it.)
    ///
    /// SHORTCUT: only at the precision of a NOP, never on the ticks (the chip is asked what its
    /// pins will say).
    #[inline]
    pub fn shortcut_no_io_in_next_t_state(&self, _permit: Shortcuts) -> bool {
        let state = &self.next_state;
        !(matches!(state, MCycle::Input(t, _) | MCycle::Output(t, _) if *t != TState::T1)
            || state.is_interruption()
            || self.output_ending
            || self.input_ending)
    }

    /// Whether no interrupt acknowledge is under way or starts with the T-state to come (what
    /// [`Self::shortcut_no_io_in_next_t_state`] leaves of an I/O cycle is then an input or an
    /// output).
    ///
    /// SHORTCUT: only at the precision of a NOP, never on the ticks.
    #[inline]
    pub fn shortcut_no_acknowledge(&self, _permit: Shortcuts) -> bool {
        !self.next_state.is_interruption()
            && (self.get_pin(Z80Pin::Neg_M1) || self.get_pin(Z80Pin::Neg_IORQ))
    }

    /// Whether the Z80 is about to start an instruction (its opcode fetch's T1 comes next).
    pub fn at_instruction_start(&self) -> bool {
        self.next_state.is_new_opcode() && self.idle_t == 0 && !self.finish_pending
    }

    /// Handle interruption if any, on the last T-state of an instruction.
    ///
    /// True when no interrupt was taken though one could have been (no NMI, and not the
    /// instruction that follows an EI): what `late_int` is made of.
    pub(super) fn finish_now(&mut self) -> bool {
        if !self.next_state.is_interruption() {
            self.record_idle_tail();
        }
        // manage the flipflip for interruption

        if self.interruption_received {
            // dbg!("z80 received interrupt request", &self.iff1, &self.iff2, &self.next_state, self.pc());
        }
        let ld_a_ir = std::mem::take(&mut self.ld_a_ir_ending);
        let shadowed = self.ei_shadow > 0;
        if shadowed {
            self.ei_shadow -= 1;
        }
        if std::mem::take(&mut self.nmi_pending) {
            // NMI: not maskable; IFF2 keeps IFF1 for the RETN that ends it
            self.iff1 = false;
            self.nmi_in_progress = true;
            self.next_state = MCycle::new_interruption(false);
            return false;
        }
        if self.interruption_received && self.iff1 && !shadowed
        /*
        && matches!(
            self.next_state,
            MCycle::NEW_OPCODE
        )*/ /* this test was a nonsense and wrong, it is up to the caller to be sure to call it at the right time*/
        {
            //dbg!("z80 treat interrupt request");
            if ld_a_ir {
                self.set_flag_off(Z80Flags::P);
            }
            self.take_interrupt();
            false
        } else {
            self.next_state = Default::default();
            // /INT is a level, looked at again by every instruction: a request the gate array
            // took back meanwhile (RMR bit 4 while interrupts were disabled) must not
            // come back as an interrupt when EI is executed
            if !shadowed {
                self.interruption_received = false;
            }
            !shadowed
        }
    }

    /// The instruction that just ended on a memory write is one of those `late_int` is for:
    /// the ones without an index register (the stores, PUSH, CALL, RST, INC, DEC and LD (HL),n,
    /// the rotations, SET and RES on (HL), LD (nn),rr).
    ///
    /// FITTED, with `late_int`: this is the list the Z80 of whole microseconds had. The
    /// instructions on (IX+d) and (IY+d), RLD, RRD, INI and IND end on a write's T3 just the
    /// same, on the same T-state of the microsecond, and are left out: with them, Shaker's
    /// DI A reads #40 for `SET n,(IX+n')` on a CRTC 1 where it read #44 (its "1-2/16 MHz"
    /// column, where the other tests put a CRTC 1), and DI B6 changes. No photograph of a
    /// real machine tells an indexed store from a plain one here; the list is kept for the
    /// pictures to stay what they were.
    pub(super) fn looks_at_int_after_its_write(&self) -> bool {
        match self.instr_prefix {
            OpcodePrefix::None | OpcodePrefix::Cb => true,
            OpcodePrefix::Ed => matches!(self.instr_op, 0x43 | 0x53 | 0x63 | 0x73),
            OpcodePrefix::Dd | OpcodePrefix::Fd | OpcodePrefix::DdCb | OpcodePrefix::FdCb => false,
        }
    }

    /// The maskable interrupt is accepted: its acknowledge cycle comes next.
    ///
    /// In IM 0 the interrupting device puts an instruction on the bus; nothing does on a CPC
    /// (the gate array only pulls the interrupt line down), so the pull-ups give &FF, RST &38:
    /// the same thing as IM 1. IM 2's vector is read after the acknowledge
    /// (`simulate_call_0x38_after_fetch`).
    ///
    /// ACCC 27.3.1 and 27.7.1: the acknowledge cycle (/M1 with /IORQ) follows the Z80A's own
    /// last T-state of the interrupted instruction. The Z80 does it on its pins: the Gate Array
    /// only sees /M1 and /IORQ go down, it is not told how the instruction ended.
    pub(super) fn take_interrupt(&mut self) {
        self.iff1 = false;
        self.iff2 = false;
        self.interruption_received = false;
        self.next_state = MCycle::InterruptM1(TState::T1);
    }

    /// Work out how many T-states the instruction that just ended left idle
    /// in its last microsecond.
    fn record_idle_tail(&mut self) {
        self.q = if self.flags_written { self.flags() } else { 0 };
        self.flags_written = false;
        let (prefix, op) = (self.instr_prefix, self.instr_op);
        let pc = self.pc.get();
        let start = self.instr_start_pc;
        let sequential_len: Option<u16> = if prefix == OpcodePrefix::None {
            match op {
                0x10 | 0x20 | 0x28 | 0x30 | 0x38 => Some(2),
                0xc0 | 0xc8 | 0xd0 | 0xd8 | 0xe0 | 0xe8 | 0xf0 | 0xf8 => Some(1),
                _ if op >= 0xc0 && op & 7 == 4 && op != 0xcd => Some(3),
                _ => None,
            }
        } else {
            None
        };
        let taken = sequential_len.is_some_and(|len| pc != start.wrapping_add(len));
        let repeat =
            prefix == OpcodePrefix::Ed && matches!(op, 0xb0..=0xb3 | 0xb8..=0xbb) && pc == start;
        self.last_idle_t = tstates::idle_tail(prefix, op, taken, repeat);
    }

    /// Sets Q, the flags the previous instruction wrote (0 when it wrote none), for a test that
    /// starts a core from a given state.
    pub fn set_q(&mut self, q: u8) {
        self.q = q;
    }

    /// T-states the last executed instruction left idle in its last microsecond.
    pub fn last_idle_t(&self) -> u8 {
        self.last_idle_t
    }

    /// The pin an M1 cycle requests with: IORQ for an interrupt acknowledge, MREQ for an
    /// opcode fetch and for an NMI's (an ordinary read of the opcode, then ignored).
    pub(super) fn m1_request_pin(&self) -> Z80Pin {
        if self.nmi_in_progress {
            Z80Pin::Neg_MREQ
        } else {
            self.next_state.read_pin_type().unwrap()
        }
    }

    /// Request a non-maskable interrupt (the falling edge of /NMI): taken at the end of the
    /// instruction, whatever IFF1 says.
    pub fn trigger_nmi(&mut self) {
        self.nmi_pending = true;
    }

    /// The level of the /NMI pin: its falling edge is latched, the NMI taken at the end of the
    /// instruction. (The pin's input, not `set_pin`: the Z80's NMI flip-flop is set by the edge
    /// itself, between its clocks too, so the latch is done as the level arrives; one taken on
    /// the T-states would miss a pulse shorter than a T-state.)
    pub fn set_nmi_line(&mut self, level: bool) {
        if !level && self.get_pin(Z80Pin::Neg_NMI) {
            self.nmi_pending = true;
        }
        self.set_pin(Z80Pin::Neg_NMI, level);
    }

    /// The instruction that just ended was followed by the answer to an interrupt (maskable or
    /// not): the return address is on the stack and PC is the handler's. Told from the end of
    /// the answer to the first T-state of the handler.
    #[inline]
    pub fn answered_interrupt(&self) -> bool {
        self.interrupt_response
    }

    /// Handcraft a call to let the CPU jump in 0x38
    pub(super) fn simulate_call_0x38_after_fetch(&mut self) {
        self.interrupt_response = true;
        self.opcode_information = Some(OpcodePrefix::None.opcode_information(0xcd));
        self.ir.set(0xcd);
        if std::mem::take(&mut self.nmi_in_progress) {
            // NMI: a call to &0066 right after its M1 (11 T-states: 3 us here)
            self.wz.set(0x66);
            self.im2_stage = 0;
            self.next_state = MCycle::Write(TState::T1, 0);
            return;
        }
        let im2 = self.im == InterruptMode::Mode2;
        // IM 0: the RST on the bus (&FF, RST &38, without a device driving it)
        let rst = match (self.im, self.interrupt_vector) {
            (InterruptMode::Mode0, Some(byte)) if byte & 0xc7 == 0xc7 => u16::from(byte & 0x38),
            _ => 0x38,
        };
        self.wz.set(if im2 { 0 } else { rst });
        self.im2_stage = u8::from(im2);
        // the response of an IM 1 interrupt lasts 5 us (ACCC 27.4), two more
        // than the M1 and the two pushes
        // ...but one microsecond less when the instruction left 2 or more idle
        // T-states in its last one: the acknowledge starts inside it
        // IM 2 reads the vector in two more microseconds: 6 us in all (ACCC
        // 27.5, CPCSyntaxError's 19 T-states), so the wait is shorter
        // (IM 2 answers one microsecond later than ACCC's 6 us on the user's real 6128: INTLAT,
        // the loop counts of 11 of its 12 instructions fit that, to 1 count)
        //
        // One of the two microseconds was waited before the acknowledge cycle, when the
        // instruction left less than 2 idle T-states (`MCycle::InterruptLead`): one is left here
        // in every case.
        let extra: u8 = 1;
        self.next_state = if extra == 0 {
            MCycle::Write(TState::T1, 0)
        } else {
            MCycle::InterruptWait(TState::T1, extra)
        };
    }
}
