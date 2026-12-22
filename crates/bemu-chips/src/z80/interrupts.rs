//! The end of an instruction and what may follow it instead of the next one: the internal
//! T-states after each bus cycle, the T-states the last microsecond leaves idle, the maskable
//! interrupt and its three modes, the NMI.

use super::*;
use crate::z80::tstates;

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
    pub(super) fn cycle_done(&mut self) {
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
        if self.idle_t == 0 && std::mem::take(&mut self.finish_pending) {
            self.finish_now();
        }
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

    /// Whether the Z80 is about to start an instruction (its opcode fetch's T1 comes next).
    pub fn at_instruction_start(&self) -> bool {
        self.next_state.is_new_opcode() && self.idle_t == 0 && !self.finish_pending
    }

    /// Handle interruption if any, on the last T-state of an instruction
    pub(super) fn finish_now(&mut self) {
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
            return;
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
            self.iff1 = false;
            self.iff2 = false;
            self.interruption_received = false;

            // In IM 0 the interrupting device puts an instruction on the
            // bus; nothing does on a CPC (the gate array only pulls the
            // interrupt line down), so the pull-ups give &FF, RST &38: the
            // same thing as IM 1. IM 2's vector is read after the acknowledge
            // (simulate_call_0x38_after_fetch).

            // ACCC §27.3.1/§27.7.1: the acknowledge cycle (/M1 with /IORQ) follows the Z80A's
            // own last T-state of the interrupted instruction. Here every instruction is padded
            // to whole microseconds. One that ends with 2 idle T-states or more really ended
            // inside its last microsecond: its acknowledge starts at once. The others end with
            // the microsecond: theirs starts a microsecond later (SHAKER BR/A on a real CPC, and
            // the same rule in CPCSyntaxError's timing).
            //
            // The Z80 does this wait itself, on its pins: the Gate Array only sees /M1 and /IORQ
            // go down, it is not told how the instruction ended. The whole response keeps its
            // length (see `simulate_call_0x38_after_fetch`).
            self.next_state = MCycle::InterruptM1(TState::T1);
        //      dbg!(&self.next_state);
        } else {
            self.next_state = Default::default();
            // /INT is a level, looked at again by every instruction: a request the gate array
            // took back meanwhile (RMR bit 4 while interrupts were disabled) must not
            // come back as an interrupt when EI is executed
            if !shadowed {
                self.interruption_received = false;
            }
        }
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
