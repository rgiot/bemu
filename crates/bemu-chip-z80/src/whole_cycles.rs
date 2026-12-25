//! The memory cycles of the Z80 in one step each, and its internal T-states, for a board that
//! knows beforehand how long /WAIT holds them and what /INT is through them.

use super::*;
use bemu_base::shortcut::Shortcuts;

/// A memory cycle about to start, which can be one step.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MemoryCycle {
    /// The fetch of an opcode, of a prefix or of an operand. An M1 cycle has four T-states, an
    /// operand's is a memory read.
    Fetch { m1: bool },
    /// A memory read.
    Read,
    /// A memory write.
    Write,
}

impl MemoryCycle {
    /// Its T-states after its T2 (the one /WAIT holds it on).
    #[inline(always)]
    pub fn t_states_after_t2(self) -> u8 {
        match self {
            Self::Fetch { m1: true } => 2,
            Self::Fetch { m1: false } | Self::Read | Self::Write => 1,
        }
    }
}

impl Z80 {
    /// The internal T-states to come, before a bus cycle or the end of the instruction.
    ///
    /// SHORTCUT: only at the precision of a NOP, never on the ticks.
    #[inline(always)]
    pub fn shortcut_internal_t_states(&self, _permit: Shortcuts) -> u8 {
        self.idle_t
    }

    /// The internal T-states to come, all of them, with /INT at `int_n` through them.
    ///
    /// SHORTCUT: only at the precision of a NOP, never on the ticks.
    #[inline(always)]
    pub fn shortcut_idle(&mut self, _permit: Shortcuts, int_n: bool) {
        debug_assert!(self.idle_t > 0 && !self.late_int && !self.output_ending && !self.input_ending);
        self.interruption_received |= !int_n && !self.next_state.is_interruption();
        self.idle_t = 0;
        if std::mem::take(&mut self.finish_pending) {
            self.finish_now();
        }
    }

    /// The memory cycle whose T1 is the T-state to come, with /INT at `int_n` through it. None
    /// where that T-state is another one: an internal one, one of an I/O cycle or of an
    /// interrupt's acknowledge, one that may take an interrupt (see `late_int`).
    ///
    /// SHORTCUT: only at the precision of a NOP, never on the ticks.
    #[inline(always)]
    pub fn shortcut_cycle_to_come(&self, _permit: Shortcuts, int_n: bool) -> Option<MemoryCycle> {
        if self.idle_t != 0 || self.output_ending || self.input_ending || (self.late_int && !int_n) {
            return None;
        }
        match self.next_state {
            MCycle::FetchOpcode(TState::T1, ..) => Some(MemoryCycle::Fetch { m1: self.is_m1() }),
            MCycle::Read(TState::T1, _) => Some(MemoryCycle::Read),
            MCycle::Write(TState::T1, _) => Some(MemoryCycle::Write),
            _ => None,
        }
    }

    /// What `execute_tick` does before the first T-state of a memory cycle, and of /INT
    /// (`int_n`) on all of them.
    ///
    /// SHORTCUT: only at the precision of a NOP, never on the ticks.
    #[inline(always)]
    fn shortcut_cycle_starts(&mut self, _permit: Shortcuts, int_n: bool) {
        self.interruption_received |= !int_n;
        self.late_int = false;
        if self.next_state.is_new_opcode() {
            self.interrupt_response = false;
            self.bus_cycles = 0;
            self.decoded = false;
        }
    }

    /// The whole fetch cycle to come ([`Self::shortcut_cycle_to_come`]): `byte` is what the
    /// memory has at the PC.
    ///
    /// SHORTCUT: only at the precision of a NOP, never on the ticks.
    #[inline(always)]
    pub fn shortcut_fetch(&mut self, permit: Shortcuts, int_n: bool, byte: u8) {
        self.shortcut_cycle_starts(permit, int_n);
        self.fetch_started();
        let MCycle::FetchOpcode(_, nb, prefix) = self.next_state else {
            unreachable!("a fetch is to come");
        };
        self.take_fetched(byte, nb);
        // (the pins as its last T-state leaves them: the controls are high before and after)
        self.set_data_on_pins(byte);
        self.set_address_on_pins(self.refresh_addr);
        debug_assert!(self.get_pin(Z80Pin::Neg_MREQ) && self.get_pin(Z80Pin::Neg_RD));
        debug_assert!(self.get_pin(Z80Pin::Neg_M1) && self.get_pin(Z80Pin::Neg_RFSH));
        self.next_state = MCycle::FetchOpcode(TState::T4, nb, prefix);
        self.fetch_ends(nb, prefix);
    }

    /// T1 of the memory read or write to come ([`Self::shortcut_cycle_to_come`]), then its T2,
    /// the one /WAIT lets go on, then its T3: the board does its part between them, once per
    /// cycle.
    ///
    /// SHORTCUT: only at the precision of a NOP, never on the ticks.
    #[inline]
    pub fn shortcut_cycle_t1(&mut self, permit: Shortcuts, int_n: bool) {
        self.shortcut_cycle_starts(permit, int_n);
        self.run_state();
    }

    /// See [`Self::shortcut_cycle_t1`].
    ///
    /// SHORTCUT: only at the precision of a NOP, never on the ticks.
    #[inline]
    pub fn shortcut_cycle_goes_on(&mut self, _permit: Shortcuts) {
        self.run_state();
    }
}
