//! Advanced breakpoints - execution, memory or IO; read, write or both;
//! stopping or only watching - as the rasm and basm `BREAKPOINT` directives
//! and ACE describe them, and as the REMU snapshot chunk stores them
//! (`acebreak` entries, see `cpclib-sna`'s `AdvancedRemuBreakPoint`).
//!
//! Matching: an access hits when its address, compared through `mask`, is
//! within `address..address + size` (also through `mask`), its direction is
//! one `access` covers and - when `value_mask` is not 0 - its value, through
//! `value_mask`, equals `value`. Memory breakpoints watch data accesses
//! (see [`bemu_core::motherboard::BusAccess`]); execution ones the instruction
//! fetched at PC.
//!
//! A breakpoint may carry a [`Condition`] (an expression on the registers,
//! memory and the access): it then only fires while the condition holds. Its
//! `step` N raises it from its N-th match on, the N - 1 before let pass
//! ([`AdvancedBreakpoint::after`]; 0 or 1: from the first), as cpclib's
//! breakpoint manager and an editor's hit count N mean it.

use bemu_core::motherboard::{BoardEvent, BusAccess, BusAccessKind};

pub use crate::condition::{Condition, ConditionContext, Constant};
use crate::counters::CounterBank;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BreakpointKind {
    Exec,
    Memory,
    Io,
    /// Something the board sees (a VSYNC starts, the beam starts a line...), wherever the program
    /// is: no address, no access.
    Event(BoardEvent),
}

impl BreakpointKind {
    pub fn event(self) -> Option<BoardEvent> {
        match self {
            BreakpointKind::Event(event) => Some(event),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BreakpointAccess {
    Read,
    Write,
    ReadWrite,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RunMode {
    /// Pause the emulation.
    Stop,
    /// Only report the hit, keep running.
    Watch,
    /// Neither stop nor report: only act on the counters (see
    /// [`AdvancedBreakpoint::counters`]) and count the hit.
    Count,
}

/// What a hit does to one of the debugger's named NOP counters.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CounterAction {
    /// Start counting (creating the counter if needed).
    Start,
    /// Stop counting.
    Stop,
    /// Back to 0 (creating the counter if needed), running or not as it was.
    Reset,
}

impl CounterAction {
    pub fn name(&self) -> &'static str {
        match self {
            CounterAction::Start => "start",
            CounterAction::Stop => "stop",
            CounterAction::Reset => "reset",
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct AdvancedBreakpoint {
    pub kind: BreakpointKind,
    pub access: BreakpointAccess,
    pub run: RunMode,
    pub address: u16,
    pub mask: u16,
    pub size: u16,
    pub value: u8,
    pub value_mask: u8,
    pub name: Option<String>,
    pub condition: Option<Condition>,
    /// Counters to act on at each hit (debugger extension), in order.
    pub counters: Vec<(CounterAction, String)>,
    /// Hits ignored before it acts (a pass count): 0 acts on the first.
    pub after: u64,
    /// Hits so far (its condition holding), counted by the debugger.
    pub hits: u64,
    /// Kept, and crossed with nothing done (the monitor's `disable`).
    pub disabled: bool,
    /// A line of the monitor run each time it acts (the monitor's `command`).
    pub command: Option<String>,
}

impl AdvancedBreakpoint {
    /// An execution breakpoint stopping on one address.
    pub fn exec(address: u16) -> Self {
        Self {
            kind: BreakpointKind::Exec,
            access: BreakpointAccess::ReadWrite,
            run: RunMode::Stop,
            address,
            mask: 0xffff,
            size: 1,
            value: 0,
            value_mask: 0,
            name: None,
            condition: None,
            counters: Vec::new(),
            after: 0,
            hits: 0,
            disabled: false,
            command: None,
        }
    }

    /// Whether `address` is one it watches (its mask and size).
    pub fn covers(&self, address: u16) -> bool {
        (address & self.mask).wrapping_sub(self.address & self.mask) < self.size.max(1)
    }

    /// Whether executing the instruction at `pc` hits.
    pub fn hit_by_execution(&self, pc: u16) -> bool {
        !self.disabled && self.kind == BreakpointKind::Exec && self.covers(pc)
    }

    /// Whether the bus access hits.
    pub fn hit_by_access(&self, access: &BusAccess) -> bool {
        if self.disabled {
            return false;
        }
        let (kind, write) = match access.kind {
            BusAccessKind::MemoryRead => (BreakpointKind::Memory, false),
            BusAccessKind::MemoryWrite => (BreakpointKind::Memory, true),
            BusAccessKind::IoRead => (BreakpointKind::Io, false),
            BusAccessKind::IoWrite => (BreakpointKind::Io, true),
        };
        let direction = match self.access {
            BreakpointAccess::Read => !write,
            BreakpointAccess::Write => write,
            BreakpointAccess::ReadWrite => true,
        };
        self.kind == kind
            && direction
            && self.covers(access.address)
            && (access.value & self.value_mask) == (self.value & self.value_mask)
    }

    /// Parse the description of a REMU `acebreak` entry, as rasm and basm
    /// write it: `MEM,W,STOP,addr=49152,mask=65535,size=1,value=0,
    /// valmask=0,name="imported",condition=,step=`. Positional fields and
    /// `key=value` ones may come in any order; missing ones take their
    /// defaults (EXEC, RW, STOP, mask 0xFFFF, size 1).
    pub fn parse_remu(text: &str) -> Result<Self, String> {
        Self::parse_remu_with(text, &CounterBank::default())
    }

    /// As [`Self::parse_remu`], its condition reading the counters and variables of `bank` too.
    pub fn parse_remu_with(text: &str, bank: &CounterBank) -> Result<Self, String> {
        use cpclib_chunks::{
            AdvancedRemuBreakPoint, RemuBreakPointAccessMode, RemuBreakPointRunMode,
            RemuBreakPointType,
        };
        // cpclib's reading, the one basm's writing goes with
        let remu: AdvancedRemuBreakPoint = text.parse()?;
        let mut brk = Self::exec(remu.addr);
        brk.kind = match remu.brk_type {
            RemuBreakPointType::Exec => BreakpointKind::Exec,
            RemuBreakPointType::Mem => BreakpointKind::Memory,
            RemuBreakPointType::IO => BreakpointKind::Io,
        };
        brk.access = match remu.access_mode {
            RemuBreakPointAccessMode::Read => BreakpointAccess::Read,
            RemuBreakPointAccessMode::Write => BreakpointAccess::Write,
            RemuBreakPointAccessMode::ReadWrite => BreakpointAccess::ReadWrite,
        };
        brk.run = match remu.run_mode {
            RemuBreakPointRunMode::Stop => RunMode::Stop,
            RemuBreakPointRunMode::Watch => RunMode::Watch,
        };
        brk.mask = remu.mask;
        brk.size = remu.size;
        brk.value = remu.value;
        brk.value_mask = remu.val_mask;
        brk.name = remu.name.map(|name| name.as_ref().to_owned());
        brk.condition = remu
            .condition
            .map(|condition| Condition::parse_with(condition.as_ref(), bank))
            .transpose()?;
        // raised from its N-th match on
        brk.after = remu.step.map_or(0, |step| u64::from(step.saturating_sub(1)));
        Ok(brk)
    }
}

/// A number as assemblers write it (see [`bemu_base::numbers`]).
pub fn parse_number(text: &str) -> Option<u32> {
    bemu_base::numbers::parse(text)
}

#[cfg(test)]
mod test {
    use super::*;

    fn access(kind: BusAccessKind, address: u16, value: u8) -> BusAccess {
        BusAccess {
            kind,
            address,
            value,
            previous: value,
        }
    }

    #[test]
    fn parses_what_cpclib_writes() {
        // The text of `AdvancedRemuBreakPoint`'s Display, as stored in REMU.
        let brk = AdvancedBreakpoint::parse_remu(
            r#"MEM,W,WATCH,addr=49152,mask=65535,size=16,value=0,valmask=0,name="screen",condition=,step="#
        )
        .unwrap();
        assert_eq!(brk.kind, BreakpointKind::Memory);
        assert_eq!(brk.access, BreakpointAccess::Write);
        assert_eq!(brk.run, RunMode::Watch);
        assert_eq!(
            (brk.address, brk.size, brk.name.as_deref()),
            (0xc000, 16, Some("screen"))
        );
        let conditional =
            AdvancedBreakpoint::parse_remu(r#"EXEC,RW,STOP,addr=1,condition="A==2,B==3""#);
        assert!(
            conditional.is_err(),
            "commas inside the quoted condition are not separators: A==2,B==3 is invalid"
        );
        let conditional =
            AdvancedBreakpoint::parse_remu(r#"EXEC,RW,STOP,addr=1,condition="A==2 && B==3""#)
                .unwrap();
        assert_eq!(conditional.condition.unwrap().source(), "A==2 && B==3");
        // as rasm writes it: the directive's own single quotes, step=0
        let rasm = AdvancedBreakpoint::parse_remu(
            "MEM,WRITE,STOP,addr=16385,mask=65535,size=32,value=0,valmask=0,name='isobuffer, overflow',condition='A=5 AND B<>2',step=0",
        )
        .unwrap();
        assert_eq!(rasm.name.as_deref(), Some("isobuffer, overflow"));
        assert_eq!(rasm.condition.unwrap().source(), "A=5 AND B<>2");
        assert_eq!((rasm.kind, rasm.access, rasm.size, rasm.after), (BreakpointKind::Memory, BreakpointAccess::Write, 32, 0));
        // rasm's default name, unquoted, and an unquoted condition
        let plain = AdvancedBreakpoint::parse_remu("EXEC,RW,STOP,addr=1,name=imported,condition=A=5,step=0").unwrap();
        assert_eq!((plain.name, plain.condition.unwrap().source().to_owned()), (None, "A=5".to_owned()));
        // step N: raised from the N-th match on, the N - 1 before let pass
        assert_eq!(AdvancedBreakpoint::parse_remu("EXEC,addr=1,step=3").unwrap().after, 2);
        assert_eq!(AdvancedBreakpoint::parse_remu("EXEC,addr=1,step=1").unwrap().after, 0);
        assert_eq!(AdvancedBreakpoint::parse_remu("EXEC,addr=1,step=0").unwrap().after, 0);
        assert_eq!(AdvancedBreakpoint::parse_remu("EXEC,addr=1,step=").unwrap().after, 0);
        assert!(AdvancedBreakpoint::parse_remu("BOGUS").is_err());
    }

    #[test]
    fn memory_accesses_through_mask_size_and_value() {
        let brk =
            AdvancedBreakpoint::parse_remu("MEM,W,STOP,addr=#C000,size=0x10,value=#80,valmask=#80")
                .unwrap();
        assert!(brk.hit_by_access(&access(BusAccessKind::MemoryWrite, 0xc00f, 0xff)));
        assert!(!brk.hit_by_access(&access(BusAccessKind::MemoryWrite, 0xc010, 0xff)));
        assert!(!brk.hit_by_access(&access(BusAccessKind::MemoryWrite, 0xc000, 0x7f)));
        assert!(!brk.hit_by_access(&access(BusAccessKind::MemoryRead, 0xc000, 0xff)));
        assert!(!brk.hit_by_access(&access(BusAccessKind::IoWrite, 0xc000, 0xff)));
        // A mask ignoring the high bits: every 16K window.
        let mirrored =
            AdvancedBreakpoint::parse_remu("MEM,RW,STOP,addr=0x0100,mask=0x3fff").unwrap();
        assert!(mirrored.hit_by_access(&access(BusAccessKind::MemoryRead, 0x4100, 0)));
    }

    #[test]
    fn io_ports_with_the_usual_partial_decoding() {
        // The gate array answers whenever A15=0, A14=1.
        let brk = AdvancedBreakpoint::parse_remu("IO,W,STOP,addr=0x7f00,mask=0xc000").unwrap();
        assert!(brk.hit_by_access(&access(BusAccessKind::IoWrite, 0x7f8d, 0x8d)));
        assert!(brk.hit_by_access(&access(BusAccessKind::IoWrite, 0x7fff, 0)));
        assert!(!brk.hit_by_access(&access(BusAccessKind::IoWrite, 0xbc00, 0)));
    }

    #[test]
    fn execution_ranges() {
        let brk = AdvancedBreakpoint::parse_remu("EXEC,addr=0x4000,size=3").unwrap();
        assert!(
            brk.hit_by_execution(0x4002)
                && !brk.hit_by_execution(0x4003)
                && !brk.hit_by_execution(0x3fff)
        );
    }
}
