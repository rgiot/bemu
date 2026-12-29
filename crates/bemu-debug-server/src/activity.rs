//! What the program does, while a window shows it (Debug > Access map and profile, Events): the
//! addresses the CPU runs, reads and writes, and who wrote each last; the routines called, their
//! time and their callers; the I/O accesses and the interrupts with the beam's position.
//!
//! The addresses are the CPU's, whatever was paged in there.

use std::collections::{BTreeMap, VecDeque};

use bemu_core::motherboard::{BusAccess, BusAccessKind};

const ADDRESSES: usize = 0x1_0000;

/// The events kept: some frames of a program that writes to the chips all the time.
const EVENTS: usize = 32_768;

/// The calls followed at once: a program that never returns loses the oldest.
const DEPTH: usize = 256;

/// T-states of a NOP.
const T_STATES: usize = 4;

/// What happened at a place of the frame.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum EventKind {
    Read,
    Write,
    /// The CPU took an interrupt.
    Interrupt,
}

/// An I/O access, or an interrupt.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Event {
    pub kind: EventKind,
    /// The frame, as the recorder counts them.
    pub frame: usize,
    /// Where the beam was, when known: the line and the NOP in it.
    pub beam: Option<(u16, u8)>,
    /// The instruction that made it (for an interrupt, the one that would have run).
    pub pc: u16,
    /// The port; for an interrupt, the address of its routine.
    pub port: u16,
    pub value: u8,
    /// The CRTC's register then selected, or the Gate Array's pen.
    pub selected: u8,
}

/// A routine called.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Routine {
    pub calls: u32,
    /// The NOPs of its own instructions.
    pub own: u64,
    /// The NOPs from its calls to their returns, what it called included.
    pub total: u64,
    /// The longest call.
    pub longest: u64,
    /// Where it was called from, and how many times (the interrupts: the entry `None`).
    pub callers: BTreeMap<Option<u16>, u32>,
}

/// A call under way.
struct Call {
    entry: u16,
    /// Where it returns to, and the stack once it has.
    back: u16,
    sp: u16,
    start: usize,
}

/// An instruction that has just run.
#[derive(Clone, Copy, Debug)]
pub struct Ran {
    pub pc: u16,
    pub bytes: [u8; 4],
    /// The T-states it started and ended at.
    pub start: usize,
    pub end: usize,
    /// What it left.
    pub next: u16,
    pub sp: u16,
    /// The word on the stack.
    pub top: u16,
}

pub struct Activity {
    executed: Vec<u32>,
    read: Vec<u32>,
    written: Vec<u32>,
    /// The PC of the last write of each address, by the ones written.
    writer: Vec<u16>,
    /// The NOPs of the instructions at each address.
    cost: Vec<u32>,
    routines: BTreeMap<u16, Routine>,
    calls: Vec<Call>,
    /// The NOPs of what no call seen is running.
    outside: u64,
    events: VecDeque<Event>,
    frame: usize,
    /// The T-states followed.
    ran: usize,
    until: usize,
    last_sp: Option<u16>,
    crtc: u8,
    pen: u8,
}

impl Default for Activity {
    fn default() -> Self {
        Self {
            executed: vec![0; ADDRESSES],
            read: vec![0; ADDRESSES],
            written: vec![0; ADDRESSES],
            writer: vec![0; ADDRESSES],
            cost: vec![0; ADDRESSES],
            routines: BTreeMap::new(),
            calls: Vec::new(),
            outside: 0,
            events: VecDeque::new(),
            frame: 0,
            ran: 0,
            until: 0,
            last_sp: None,
            crtc: 0,
            pen: 0,
        }
    }
}

fn count(counts: &mut [u32], at: u16) {
    let count = &mut counts[usize::from(at)];
    *count = count.saturating_add(1);
}

/// Whether `bytes` are a return: RET, RET cc, RETI, RETN.
fn returns(bytes: [u8; 4]) -> bool {
    match bytes[0] {
        0xc9 => true,
        0xed => bytes[1] & 0xc7 == 0x45,
        opcode => opcode & 0xc7 == 0xc0,
    }
}

/// The length of `bytes`, if they are a call: CALL, CALL cc, RST.
fn call_length(bytes: [u8; 4]) -> Option<u16> {
    match bytes[0] {
        0xcd => Some(3),
        opcode if opcode & 0xc7 == 0xc4 => Some(3),
        opcode if opcode & 0xc7 == 0xc7 => Some(1),
        _ => None,
    }
}

/// Whether `bytes` are a PUSH.
fn pushes(bytes: [u8; 4]) -> bool {
    let opcode = if matches!(bytes[0], 0xdd | 0xfd) { bytes[1] } else { bytes[0] };
    opcode & 0xcf == 0xc5
}

impl Activity {
    /// Followed until that T-state.
    pub(crate) fn follow_until(&mut self, until: usize) {
        self.until = until;
    }

    /// Whether it is still followed at `now` (`lease`: the longest it is asked for; past it, the
    /// clock was put elsewhere).
    pub(crate) fn followed(&self, now: usize, lease: usize) -> bool {
        now <= self.until && self.until - now <= lease
    }

    /// The instructions until now were not seen: the calls under way are unknown.
    pub(crate) fn interrupted(&mut self) {
        self.calls.clear();
        self.last_sp = None;
    }

    pub(crate) fn frame_completed(&mut self) {
        self.frame += 1;
    }

    pub(crate) fn instruction(&mut self, ran: Ran, accesses: &[BusAccess], beam: Option<(u16, u8)>) {
        let nops = (ran.end.saturating_sub(ran.start) / T_STATES) as u64;
        self.ran += ran.end.saturating_sub(ran.start);
        let pushed = self.last_sp.is_some_and(|sp| ran.sp == sp.wrapping_sub(2));
        self.last_sp = Some(ran.sp);
        let length = call_length(ran.bytes).filter(|length| {
            pushed && ran.top == ran.pc.wrapping_add(*length) && ran.next != ran.top
        });
        // the CPU went elsewhere, what it was about to run on the stack
        let halted = ran.bytes[0] == 0x76;
        let interrupt = length.is_none()
            && pushed
            && !pushes(ran.bytes)
            && (ran.top == ran.pc || (halted && ran.top == ran.pc.wrapping_add(1)));
        let event = |kind, port, value, selected| Event {
            kind,
            frame: self.frame,
            beam,
            pc: ran.pc,
            port,
            value,
            selected,
        };
        let mut happened = Vec::new();
        if interrupt {
            happened.push(event(EventKind::Interrupt, ran.next, 0, 0));
        } else {
            count(&mut self.executed, ran.pc);
            let cost = &mut self.cost[usize::from(ran.pc)];
            *cost = cost.saturating_add(nops as u32);
        }
        for access in accesses {
            let at = access.address;
            match access.kind {
                BusAccessKind::MemoryRead => count(&mut self.read, at),
                BusAccessKind::MemoryWrite => {
                    count(&mut self.written, at);
                    self.writer[usize::from(at)] = ran.pc;
                }
                BusAccessKind::IoRead | BusAccessKind::IoWrite => {
                    let write = access.kind == BusAccessKind::IoWrite;
                    let (crtc, gate_array) = (at & 0x4000 == 0, at & 0xc000 == 0x4000);
                    if write && crtc && at & 0x0300 == 0 {
                        self.crtc = access.value;
                    }
                    if write && gate_array && access.value & 0xc0 == 0 {
                        self.pen = access.value & 0x1f;
                    }
                    let selected = if crtc { self.crtc } else { self.pen };
                    let kind = if write { EventKind::Write } else { EventKind::Read };
                    happened.push(event(kind, at, access.value, selected));
                }
            }
        }
        for event in happened {
            if self.events.len() == EVENTS {
                self.events.pop_front();
            }
            self.events.push_back(event);
        }
        // the instruction's time is its routine's, a call's the caller's
        match self.calls.last() {
            Some(call) => self.routines.entry(call.entry).or_default().own += nops,
            None => self.outside += nops,
        }
        if interrupt || length.is_some() {
            let routine = self.routines.entry(ran.next).or_default();
            routine.calls = routine.calls.saturating_add(1);
            *routine.callers.entry((!interrupt).then_some(ran.pc)).or_default() += 1;
            if self.calls.len() == DEPTH {
                self.calls.remove(0);
            }
            self.calls.push(Call {
                entry: ran.next,
                back: ran.top,
                sp: ran.sp.wrapping_add(2),
                start: ran.end,
            });
        } else if returns(ran.bytes) {
            // the call it ends, and those whose return address was thrown away
            let ended = self.calls.iter().rposition(|call| call.sp == ran.sp && call.back == ran.next);
            while ended.is_some_and(|ended| self.calls.len() > ended) {
                let Some(call) = self.calls.pop() else { break };
                let time = (ran.end.saturating_sub(call.start) / T_STATES) as u64;
                let nested = self.calls.iter().any(|outer| outer.entry == call.entry);
                let routine = self.routines.entry(call.entry).or_default();
                routine.longest = routine.longest.max(time);
                // a routine that calls itself: counted once
                if !nested {
                    routine.total += time;
                }
            }
        }
    }

    pub fn executed(&self, at: u16) -> u32 {
        self.executed[usize::from(at)]
    }

    pub fn read(&self, at: u16) -> u32 {
        self.read[usize::from(at)]
    }

    pub fn written(&self, at: u16) -> u32 {
        self.written[usize::from(at)]
    }

    /// The instruction that wrote `at` last, since it is followed.
    pub fn writer(&self, at: u16) -> Option<u16> {
        (self.written(at) > 0).then(|| self.writer[usize::from(at)])
    }

    /// The NOPs of the instructions at `at`.
    pub fn cost(&self, at: u16) -> u32 {
        self.cost[usize::from(at)]
    }

    /// The routines called, by their entry.
    pub fn routines(&self) -> &BTreeMap<u16, Routine> {
        &self.routines
    }

    /// The NOPs run in no routine whose call was seen.
    pub fn outside(&self) -> u64 {
        self.outside
    }

    /// The NOPs followed.
    pub fn nops(&self) -> u64 {
        (self.ran / T_STATES) as u64
    }

    /// The I/O accesses and the interrupts, the oldest first.
    pub fn events(&self) -> &VecDeque<Event> {
        &self.events
    }

    /// The frame being drawn, as [`Event::frame`] counts them.
    pub fn frame(&self) -> usize {
        self.frame
    }
}

/// The chip `port` reaches on a CPC, and what the access does there.
pub fn describe(event: &Event) -> (&'static str, String) {
    let Event { kind, port, value, selected, .. } = *event;
    if kind == EventKind::Interrupt {
        return ("Interrupt", format!("to 0x{port:04X}"));
    }
    let write = kind == EventKind::Write;
    let plain = format!("0x{value:02X}");
    if port & 0xc000 == 0x4000 && write {
        return (
            "Gate Array",
            match value >> 6 {
                0 if value & 0x10 != 0 => "select the border".to_owned(),
                0 => format!("select pen {}", value & 0x0f),
                1 if selected & 0x10 != 0 => format!("border ink {}", value & 0x1f),
                1 => format!("pen {selected} ink {}", value & 0x1f),
                2 => format!(
                    "mode {}, lower ROM {}, upper ROM {}{}",
                    value & 3,
                    if value & 4 == 0 { "on" } else { "off" },
                    if value & 8 == 0 { "on" } else { "off" },
                    if value & 0x10 != 0 { ", counter reset" } else { "" }
                ),
                _ => format!("RAM configuration {}", value & 0x3f),
            },
        );
    }
    if port & 0x4000 == 0 {
        let what = match (port >> 8) & 3 {
            0 => format!("select R{value}"),
            1 => format!("R{selected} = {value} ({plain})"),
            2 => format!("status {plain}"),
            _ => format!("R{selected} is {value} ({plain})"),
        };
        return ("CRTC", what);
    }
    if port & 0x2000 == 0 && write {
        return ("ROM select", format!("upper ROM {value}"));
    }
    if port & 0x1000 == 0 {
        return ("Printer", plain);
    }
    if port & 0x0800 == 0 {
        let what = ["port A", "port B", "port C", "control"][usize::from((port >> 8) & 3)];
        return ("PPI", format!("{what} {plain}"));
    }
    if port & 0x0580 == 0 {
        return ("FDC", format!("motor {}", if value & 1 != 0 { "on" } else { "off" }));
    }
    if port & 0x0580 == 0x0100 {
        return ("FDC", format!("{} {plain}", if port & 1 == 0 { "status" } else { "data" }));
    }
    ("Expansion", plain)
}

#[cfg(test)]
mod test {
    use super::*;

    /// `bytes` run at `pc` in 4 T-states, `next` and `sp` after it, `top` on the stack.
    fn run(activity: &mut Activity, pc: u16, bytes: [u8; 4], next: u16, sp: u16, top: u16) {
        let start = activity.ran;
        activity.instruction(Ran { pc, bytes, start, end: start + 4, next, sp, top }, &[], None);
    }

    #[test]
    fn a_routine_has_its_time_and_its_callers() {
        let mut activity = Activity::default();
        run(&mut activity, 0x100, [0; 4], 0x101, 0xc000, 0);
        // CALL 0x200, which calls 0x300, which throws its return address away
        run(&mut activity, 0x101, [0xcd, 0, 2, 0], 0x200, 0xbffe, 0x104);
        run(&mut activity, 0x200, [0; 4], 0x201, 0xbffe, 0x104);
        run(&mut activity, 0x201, [0xcd, 0, 3, 0], 0x300, 0xbffc, 0x204);
        run(&mut activity, 0x300, [0xe1, 0, 0, 0], 0x301, 0xbffe, 0x104);
        run(&mut activity, 0x301, [0xc9, 0, 0, 0], 0x104, 0xc000, 0);
        let outer = &activity.routines()[&0x200];
        assert_eq!((outer.calls, outer.own, outer.total, outer.longest), (1, 2, 4, 4));
        assert_eq!(outer.callers, BTreeMap::from([(Some(0x101), 1)]));
        let inner = &activity.routines()[&0x300];
        assert_eq!((inner.calls, inner.own, inner.total), (1, 2, 2));
        assert_eq!((activity.outside(), activity.nops()), (2, 6));
        assert!(activity.calls.is_empty());
    }

    #[test]
    fn an_interrupt_is_no_call_of_the_program() {
        let mut activity = Activity::default();
        run(&mut activity, 0x100, [0; 4], 0x101, 0xc000, 0);
        // taken in place of the instruction at 0x101
        run(&mut activity, 0x101, [0x78, 0, 0, 0], 0x38, 0xbffe, 0x101);
        assert_eq!(activity.executed(0x101), 0);
        assert_eq!(activity.events()[0].kind, EventKind::Interrupt);
        assert_eq!(activity.routines()[&0x38].callers, BTreeMap::from([(None, 1)]));
        // a PUSH of its own address is none
        run(&mut activity, 0x38, [0xe5, 0, 0, 0], 0x39, 0xbffc, 0x38);
        assert_eq!(activity.events().len(), 1);
    }

    #[test]
    fn an_access_says_its_chip() {
        let event = |kind, port, value, selected| Event {
            kind, frame: 0, beam: None, pc: 0, port, value, selected,
        };
        for (port, value, selected, chip, what) in [
            (0x7f00, 0x54, 1, "Gate Array", "pen 1 ink 20"),
            (0x7f00, 0x8d, 0, "Gate Array", "mode 1, lower ROM off, upper ROM off"),
            (0xbd00, 0x30, 12, "CRTC", "R12 = 48 (0x30)"),
            (0xdf00, 7, 0, "ROM select", "upper ROM 7"),
            (0xf600, 0x40, 0, "PPI", "port C 0x40"),
            (0xfa7e, 1, 0, "FDC", "motor on"),
            (0xfb7f, 6, 0, "FDC", "data 0x06"),
        ] {
            let said = describe(&event(EventKind::Write, port, value, selected));
            assert_eq!(said, (chip, what.to_owned()), "0x{port:04X}");
        }
    }
}
