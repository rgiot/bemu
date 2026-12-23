//! The Z80 alone on a test bench: a RAM, a port, and a /WAIT that is high one T-state in four,
//! as the Gate Array's READY is. For every instruction, the T-states on which each bus event
//! falls are compared with a recorded list (`bus_events.txt`), so that a change to how the Z80
//! sequences its cycles shows at once, without running the whole machine.
//!
//! `BEMU_Z80_EVENTS=write cargo test -p bemu-chip-z80 bus_events` records the list again.

use super::*;
use bemu_base::chip::*;

/// The T-state of each four on which /WAIT is high: the T2 of a fetch started on T-state 0.
const FREE: u32 = 1;

struct Bench {
    cpu: Z80,
    ram: Vec<u8>,
    t: u32,
    events: String,
    /// /INT is pulled from this T-state until it is acknowledged
    int_from: Option<u32>,
    boundaries: u32,
}

impl Bench {
    fn new(program: &[u8]) -> Self {
        let mut cpu = Z80::default();
        for pin in [
            Z80Pin::Neg_MREQ,
            Z80Pin::Neg_RD,
            Z80Pin::Neg_WR,
            Z80Pin::Neg_M1,
            Z80Pin::Neg_RFSH,
            Z80Pin::Neg_IORQ,
            Z80Pin::Neg_INT,
            Z80Pin::Neg_NMI,
            Z80Pin::Neg_WAIT,
        ] {
            cpu.set_pin(pin, true);
        }
        cpu.pc.set(0x4000);
        cpu.sp.set(0x9000);
        cpu.hl.set(0x8000);
        cpu.de.set(0x8040);
        cpu.ix.set(0x8100);
        cpu.iy.set(0x8200);
        cpu.i.set(0x80);
        let mut ram = vec![0; 0x10000];
        ram[0x4000..0x4000 + program.len()].copy_from_slice(program);
        Self {
            cpu,
            ram,
            t: 0,
            events: String::new(),
            int_from: None,
            boundaries: 0,
        }
    }

    /// One T-state: the bench answers the Z80's pins, clocks it, and notes what its pins do.
    fn t_state(&mut self) {
        use std::fmt::Write;
        let cpu = &mut self.cpu;
        let low = |cpu: &Z80, pin| !cpu.get_pin(pin);
        if matches!(cpu.next_state, MCycle::FetchOpcode(TState::T1, 0, OpcodePrefix::None)) {
            self.boundaries += 1;
            let _ = write!(self.events, " N{}", self.t);
        }
        cpu.set_pin(Z80Pin::Neg_WAIT, self.t % 4 == FREE);
        if let Some(from) = self.int_from {
            cpu.set_pin(Z80Pin::Neg_INT, self.t < from);
        }
        let before = (
            low(cpu, Z80Pin::Neg_RD),
            low(cpu, Z80Pin::Neg_M1),
            low(cpu, Z80Pin::Neg_MREQ),
            low(cpu, Z80Pin::Neg_IORQ),
        );
        if before.0 {
            let byte = if before.2 {
                self.ram[usize::from(cpu.get_address_from_pins())]
            } else {
                0x5a
            };
            cpu.set_data_on_pins(byte);
        } else if before.1 && before.3 {
            cpu.set_data_on_pins(0xff);
        }
        cpu.set_pin(Z80Pin::Neg_CLK, false);
        cpu.save_pins_state();
        cpu.set_pin(Z80Pin::Neg_CLK, true);
        cpu.tick();
        let t = self.t;
        // the end of a read: /RD up again, or /IORQ for an input (the next cycle's /RD may
        // come down on the same clock)
        if before.0 && before.3 && !before.1 {
            if !low(cpu, Z80Pin::Neg_IORQ) {
                let _ = write!(self.events, " I{t}");
            }
        } else if before.0 && !low(cpu, Z80Pin::Neg_RD) {
            let kind = if before.1 { 'F' } else { 'R' };
            let _ = write!(self.events, " {kind}{t}");
        }
        if low(cpu, Z80Pin::Neg_WR) {
            let (address, data) = (cpu.get_address_from_pins(), cpu.get_data_from_pins());
            if low(cpu, Z80Pin::Neg_MREQ) {
                self.ram[usize::from(address)] = data;
                let _ = write!(self.events, " W{t}:{address:04x}={data:02x}");
            } else if low(cpu, Z80Pin::Neg_IORQ) {
                let _ = write!(self.events, " O{t}:{address:04x}={data:02x}");
            }
        }
        if low(cpu, Z80Pin::Neg_M1) && low(cpu, Z80Pin::Neg_IORQ) {
            let _ = write!(self.events, " A{t}");
            self.int_from = None;
            cpu.set_pin(Z80Pin::Neg_INT, true);
        }
        self.t += 1;
    }

    /// Runs to the start of the third instruction (or `limit` T-states), and gives the events
    /// and the registers.
    fn run(mut self, limit: u32) -> String {
        // (a few T-states into the third: where an instruction starts is not an event, only
        // what its cycles do is, and a fetch waits for /WAIT wherever it began)
        let mut left = 6;
        while self.t < limit && left > 0 {
            self.t_state();
            if self.boundaries >= 3 {
                left -= 1;
            }
        }
        let end = self.t;
        let c = &self.cpu;
        format!(
            "{} E{end} | {:04x} {:04x} {:04x} {:04x} {:04x} {:04x} {:04x} {:04x}",
            self.events.trim_start(),
            c.pc.get(),
            c.sp.get(),
            c.af.get(),
            c.bc.get(),
            c.de.get(),
            c.hl.get(),
            c.ix.get(),
            c.iy.get()
        )
    }
}

fn programs() -> Vec<Vec<u8>> {
    let mut all = Vec::new();
    for op in 0..=255u8 {
        if !matches!(op, 0xcb | 0xdd | 0xed | 0xfd) {
            all.push(vec![op, 0x10, 0x80]);
        }
        all.push(vec![0xcb, op]);
        all.push(vec![0xed, op, 0x10, 0x80]);
        for index in [0xdd, 0xfd] {
            if !matches!(op, 0xcb | 0xdd | 0xed | 0xfd) {
                all.push(vec![index, op, 0x05, 0x80]);
            }
            all.push(vec![index, 0xcb, 0x05, op]);
        }
    }
    all
}

fn record() -> String {
    use std::fmt::Write;
    let mut out = String::new();
    {
        for program in programs() {
            for variant in 0..2 {
                let mut bench = Bench::new(&program);
                let (f, bc) = if variant == 0 { (0x00, 0x0102) } else { (0xff, 0x0001) };
                bench.cpu.set_af(0x1200 | f);
                bench.cpu.bc.set(bc);
                let name: String = program.iter().map(|b| format!("{b:02x}")).collect();
                let _ = writeln!(out, "{name} {variant}: {}", bench.run(200));
            }
        }
    }
    // an interrupt asked on each T-state of a few instructions, in the two modes
    let interrupted: [&[u8]; 7] = [
        &[0x00],
        &[0x2b],
        &[0xed, 0x57],
        &[0xed, 0x79],
        &[0xe3],
        &[0x76],
        &[0x36, 0x55],
    ];
    for program in interrupted {
        for mode in [InterruptMode::Mode1, InterruptMode::Mode2] {
            for from in 0..14 {
                let mut bench = Bench::new(program);
                bench.cpu.set_iffs(true, true);
                bench.cpu.set_im(mode);
                bench.cpu.bc.set(0x7f10);
                bench.int_from = Some(from);
                let name: String = program.iter().map(|b| format!("{b:02x}")).collect();
                let _ = writeln!(out, "int {name} {mode:?} {from}: {}", bench.run(120));
            }
        }
    }
    out
}

/// The last T-state on which /INT may fall and still be answered right after the first
/// instruction of `program` (started on T-state 0), none other being run before.
fn last_t_of_int(program: &[u8]) -> u32 {
    // opcode fetches done before the acknowledge
    let fetches = |from: u32| {
        let mut bench = Bench::new(program);
        bench.cpu.set_iffs(true, true);
        bench.cpu.set_im(InterruptMode::Mode1);
        bench.int_from = Some(from);
        let events = bench.run(120);
        let before = events.split(' ').take_while(|e| !e.starts_with('A'));
        before.filter(|e| e.starts_with('F')).count()
    };
    let alone = fetches(0);
    (0..40).take_while(|&from| fetches(from) == alone).last().unwrap()
}

/// Where each kind of instruction stops looking at /INT, as CLAUDESTRAD's INTPOS3 shows it on
/// a real 6128 (see `Z80::late_int`): on its last T-state, and one T-state later when that
/// last T-state is the T3 of a memory write.
#[test]
fn int_is_looked_at_one_t_state_more_after_a_write() {
    // NOP: 4 T-states
    assert_eq!(last_t_of_int(&[0x00]), 3);
    // INC HL: 6
    assert_eq!(last_t_of_int(&[0x23]), 5);
    // LD A,R: 9
    assert_eq!(last_t_of_int(&[0xed, 0x5f]), 8);
    // LD A,(&8010): 13, and a wait state in each of its last two reads
    assert_eq!(last_t_of_int(&[0x3a, 0x10, 0x80]), 14);
    // LD (HL),A: 7, its write's T3 is T-state 6
    assert_eq!(last_t_of_int(&[0x77]), 7);
    // PUSH HL: 11, and wait states in its two writes (the second one's T3 is T-state 14)
    assert_eq!(last_t_of_int(&[0xe5]), 15);
    // LD (nn),HL through ED: 20, and a wait state in three of its cycles: its second write's
    // T3 is T-state 22
    assert_eq!(last_t_of_int(&[0xed, 0x63, 0x10, 0x80]), 23);
    // LD (IX+5),A and LD A,(IX+5): 19 both, a write and a read ending on the same T-state.
    // The indexed instructions are left out of the rule (Shaker DI A on a CRTC 1)
    let stored = last_t_of_int(&[0xdd, 0x77, 0x05]);
    let loaded = last_t_of_int(&[0xdd, 0x7e, 0x05]);
    assert_eq!(stored, loaded);
    // SET 0,(IX+5): 23, left out too
    assert_eq!(last_t_of_int(&[0xdd, 0xcb, 0x05, 0xc6]), 26);
    // SET 0,(HL): 15, its write's T3 is T-state 14
    assert_eq!(last_t_of_int(&[0xcb, 0xc6]), 15);
}

/// The instruction after an EI is run whatever /INT does, a write's extra T-state included.
#[test]
fn no_late_int_right_after_ei() {
    // EI; LD (HL),A; NOP...: /INT falls on the T-state after the write's T3
    for from in 0..16 {
        let mut bench = Bench::new(&[0xfb, 0x77]);
        bench.int_from = Some(from);
        let events = bench.run(120);
        let before = events.split(' ').take_while(|e| !e.starts_with('A'));
        assert!(before.filter(|e| e.starts_with('F')).count() >= 2, "{from}: {events}");
    }
}

/// A recorded line without what may differ: the T-states instructions start on (`N`), and the
/// events after the earlier of two runs' ends (compared by the caller on the common part).
fn comparable(line: &str) -> (String, Vec<(u32, String)>, String) {
    let (head, rest) = line.split_once(": ").unwrap();
    let (events, registers) = rest.split_once(" | ").unwrap();
    let events = events
        .split(' ')
        .filter(|e| !e.is_empty() && !e.starts_with('N') && !e.starts_with('E'))
        .map(|e| {
            let digits: String = e[1..].chars().take_while(char::is_ascii_digit).collect();
            (digits.parse().unwrap(), e.to_string())
        })
        .collect();
    (head.to_string(), events, registers.to_string())
}

#[test]
fn bus_events_are_where_they_were_recorded() {
    let path = concat!(env!("CARGO_MANIFEST_DIR"), "/src/bus_events.txt");
    let now = record();
    if std::env::var_os("BEMU_Z80_EVENTS").is_some_and(|v| v == "write") {
        std::fs::write(path, &now).unwrap();
        return;
    }
    if let Some(to) = std::env::var_os("BEMU_Z80_EVENTS_DUMP") {
        std::fs::write(to, &now).unwrap();
    }
    let recorded = std::fs::read_to_string(path).unwrap();
    let mut differing = 0;
    for (a, b) in now.lines().zip(recorded.lines()) {
        if comparable(a) != comparable(b) {
            if differing < 20 {
                eprintln!("now      {a}\nrecorded {b}");
            }
            differing += 1;
        }
    }
    assert_eq!(differing, 0, "instructions whose bus events moved");
    assert_eq!(now.lines().count(), recorded.lines().count());
}
