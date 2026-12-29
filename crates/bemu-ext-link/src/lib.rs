//! Links between CPCs through their printer ports, to play together: Wizcat's Virtual Net 96
//! ([`Vn96`], one wire for any number of CPCs) and the crossed cable between two of them
//! ([`CableEnd`]).
//!
//! # The Virtual Net 96
//!
//! By Hage and Steve of Wizcat (1996): each CPC has a small device on its printer port, and the
//! devices are chained by a cable of two wires (the data wire and the ground).
//!
//! The device, from the diagram of Wizcat's documentation (v1.0, 12.03.1997): a BC 547C
//! transistor, its base on /STROBE (pin 1) through 10k, its emitter on the ground, its collector
//! on BUSY (pin 11) and, through the device's switch, on the data wire.
//!
//! - /STROBE is bit 7 of the byte written to &EFxx, inverted by the CPC: with bit 7 at 0 the pin
//!   is high, the transistor conducts and pulls the wire to zero; with bit 7 at 1 it lets the wire
//!   go. `OUT &EF00,128` is the documentation's "data wire to one".
//! - Nothing but BUSY's pull-ups drives the wire high: it is at one when no CPC pulls it, at zero
//!   as soon as one does, the same for all (a wired AND). After a reset the latch holds 0: the CPC
//!   pulls the wire, which is why the switch is to be off until a program of the network runs.
//! - BUSY is bit 6 of the PPI's port B (&F5xx): 1 with the wire at one.
//! - With its switch off the device is off the wire: BUSY follows its own transistor alone.
//!
//! # The crossed cable
//!
//! Three wires between two printer ports: D0 (pin 2) of each CPC to BUSY (pin 11) of the other,
//! and the ground. Andreas Stroiczek's "CPC Connection" (Power Tetris, CPC Amstrad International,
//! 1990) and Rubik's Race are wired so. A CPC reads on bit 6 of &F5xx the bit 0 of the byte the
//! other one last wrote to &EFxx; with nothing at the other end BUSY is at one (its pull-up).
//!
//! # The time
//!
//! The programs send their bits themselves, the interrupts off: one every 11 microseconds for
//! Power Tetris, 23 for Wizcat's, a millisecond for Rubik's Race.
//! So a line is counted by the microsecond: each device tells it when its output changes, on the
//! clock of its own CPC, and reads what the others did at that same time. CPCs run in turn, tick
//! by tick, from [`Wire::align`] (or [`Cable::align`]) on see one another as on real wires; one
//! that is ahead of the others sees them as they were last.

use std::any::Any;
use std::collections::VecDeque;
use std::sync::{Arc, Mutex, MutexGuard};

use bemu_base::chip::Chip;
use bemu_chips::expansion_port::{DeviceState, PrinterDevice, PrinterPin, PrinterPort};

/// The changes of a device kept at most: far more than the CPCs run in turn are apart.
const KEPT: usize = 4096;

/// What a device does to its line (it pulls the Virtual Net's wire, it holds its D0 of the cable
/// high), on the line's clock.
#[derive(Default)]
struct Node {
    /// The microseconds its CPC has counted.
    clock: u64,
    /// Whether it pulls the wire to zero (or holds its D0 high) now.
    pulls: bool,
    /// Its last changes, the oldest first: the microsecond, and what it does from then on.
    changes: VecDeque<(u64, bool)>,
    /// What it did before the oldest of them.
    before: bool,
    /// Its device is gone: the place is free.
    free: bool,
}

impl Node {
    /// What it did before the microsecond `clock`.
    fn pulled_before(&self, clock: u64) -> bool {
        let later = self.changes.partition_point(|(at, _)| *at < clock);
        match later.checked_sub(1) {
            Some(last) => self.changes[last].1,
            None => self.before,
        }
    }

    fn change(&mut self, pulls: bool) {
        if pulls == self.pulls {
            return;
        }
        self.pulls = pulls;
        self.changes.push_back((self.clock, pulls));
        if self.changes.len() > KEPT {
            self.before = self.changes.pop_front().is_some_and(|(_, pulled)| pulled);
        }
    }
}

/// The devices of a line and what each does to it, shared by them.
#[derive(Clone, Default)]
struct Line(Arc<Mutex<Vec<Node>>>);

impl Line {
    fn nodes(&self) -> MutexGuard<'_, Vec<Node>> {
        // (a device that panicked leaves the line as it was)
        self.0
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    /// The time of the CPC that is the furthest.
    fn furthest(nodes: &[Node]) -> u64 {
        nodes
            .iter()
            .filter(|node| !node.free)
            .map(|node| node.clock)
            .max()
            .unwrap_or(0)
    }

    /// A place on the line, at the time of the CPC that is the furthest.
    fn join(&self) -> usize {
        let mut nodes = self.nodes();
        let node = Node {
            clock: Self::furthest(&nodes),
            ..Node::default()
        };
        match nodes.iter().position(|node| node.free) {
            Some(place) => {
                nodes[place] = node;
                place
            }
            None => {
                nodes.push(node);
                nodes.len() - 1
            }
        }
    }

    /// The device of `place` is gone.
    fn leave(&self, place: usize) {
        self.nodes()[place] = Node {
            free: true,
            ..Node::default()
        };
    }

    /// The device of `place` pulls (or holds high), or not.
    fn change(&self, place: usize, pulls: bool) {
        self.nodes()[place].change(pulls);
    }

    /// A microsecond passes for the CPC of `place`.
    fn advance_us(&self, place: usize) {
        let mut nodes = self.nodes();
        nodes[place].clock += 1;
        // (what every CPC is past is no longer asked)
        if nodes[place].changes.len() > 1 {
            let past = nodes
                .iter()
                .filter(|node| !node.free)
                .map(|node| node.clock)
                .min()
                .unwrap_or(0);
            for node in nodes.iter_mut() {
                while node.changes.len() > 1 && node.changes[1].0 < past {
                    node.before = node.changes.pop_front().is_some_and(|(_, pulled)| pulled);
                }
            }
        }
    }

    /// The CPC of `place` is at the microsecond `clock` of the line, and did there before what it
    /// does now.
    fn start_at(&self, place: usize, clock: u64) {
        let node = &mut self.nodes()[place];
        node.clock = clock;
        node.changes.clear();
        node.before = node.pulls;
    }

    fn devices(&self) -> usize {
        self.nodes().iter().filter(|node| !node.free).count()
    }

    /// Whether another device than the one of `place` pulled (or held high) before the
    /// microsecond that one is at.
    fn another_before(&self, place: usize) -> bool {
        let nodes = self.nodes();
        let clock = nodes[place].clock;
        nodes
            .iter()
            .enumerate()
            .any(|(other, node)| other != place && !node.free && node.pulled_before(clock))
    }

    /// Whether a device pulls (or holds high) now.
    fn any(&self) -> bool {
        self.nodes().iter().any(|node| !node.free && node.pulls)
    }

    fn align(&self) {
        let mut nodes = self.nodes();
        let clock = Self::furthest(&nodes);
        for node in nodes.iter_mut() {
            node.clock = clock;
            node.changes.clear();
            node.before = node.pulls;
        }
    }

    fn is(&self, other: &Line) -> bool {
        Arc::ptr_eq(&self.0, &other.0)
    }
}

/// The data wire of a Virtual Net 96, and what each device on it does to it. Cloned, it is the
/// same wire: [`Vn96::on`] puts a device on it.
#[derive(Clone, Default)]
pub struct Wire(Line);

impl Wire {
    /// How many devices are on the wire, their switch on or not.
    pub fn devices(&self) -> usize {
        self.0.devices()
    }

    /// The wire now, as its devices last left it: `true` at one (nobody pulls it).
    pub fn level(&self) -> bool {
        !self.0.any()
    }

    /// The CPCs on the wire are run together from now on, a tick each in turn: they are at the
    /// same time, whatever each ran alone before (one started after the other, one that was
    /// stopped).
    pub fn align(&self) {
        self.0.align();
    }

    /// Whether both are the same wire.
    pub fn is(&self, other: &Wire) -> bool {
        self.0.is(&other.0)
    }
}

/// The device of one CPC: its transistor and its switch.
pub struct Vn96 {
    /// The switch: on the wire.
    on: bool,
    /// /STROBE is high: the transistor conducts.
    conducts: bool,
    wire: Wire,
    /// Its place on the wire.
    node: usize,
}

impl Default for Vn96 {
    fn default() -> Self {
        Self::on(&Wire::default())
    }
}

impl Drop for Vn96 {
    fn drop(&mut self) {
        self.wire.0.leave(self.node);
    }
}

impl Vn96 {
    pub const NAME: &'static str = "Virtual Net 96";

    /// A device on `wire`, its switch off.
    pub fn on(wire: &Wire) -> Self {
        Self {
            on: false,
            conducts: false,
            wire: wire.clone(),
            node: wire.0.join(),
        }
    }

    /// The wire it is on.
    pub fn wire(&self) -> &Wire {
        &self.wire
    }

    /// Moves the device to `wire` (the cable plugged elsewhere), as it is.
    pub fn move_to(&mut self, wire: &Wire) {
        if !self.wire.is(wire) {
            let (on, conducts) = (self.on, self.conducts);
            *self = Self::on(wire);
            (self.on, self.conducts) = (on, conducts);
            self.tell();
        }
    }

    /// Its CPC is at the microsecond `clock` of the wire from now on (see [`Wire::align`], for
    /// CPCs that are not all at the same one).
    pub fn start_at(&mut self, clock: u64) {
        self.wire.0.start_at(self.node, clock);
    }

    pub fn is_on(&self) -> bool {
        self.on
    }

    /// The switch.
    pub fn set_on(&mut self, on: bool) {
        self.on = on;
        self.tell();
    }

    /// Whether its transistor conducts (the CPC wrote a byte with bit 7 at 0 to its printer port).
    pub fn conducts(&self) -> bool {
        self.conducts
    }

    /// How many other devices share its wire.
    pub fn others(&self) -> usize {
        self.wire.devices() - 1
    }

    /// What the CPC reads on BUSY: `true` with the wire at one. The wire is the one of its own
    /// time: what the others did before the microsecond it is at.
    pub fn level(&self) -> bool {
        if self.conducts {
            return false;
        }
        !self.on || !self.wire.0.another_before(self.node)
    }

    /// The wire is told what the transistor does to it.
    fn tell(&mut self) {
        self.wire.0.change(self.node, self.on && self.conducts);
    }
}

/// The switch and the transistor (the wire is not the CPC's).
#[derive(serde::Serialize, serde::Deserialize)]
struct Vn96State {
    on: bool,
    conducts: bool,
}

impl DeviceState for Vn96 {
    fn state_code(&self) -> [u8; 4] {
        *b"VN96"
    }

    fn save_state(&self) -> Vec<u8> {
        bemu_chips::expansion_port::encode_state(&Vn96State {
            on: self.on,
            conducts: self.conducts,
        })
    }

    fn restore_state(&mut self, state: &[u8]) -> Result<(), String> {
        let Vn96State { on, conducts } = bemu_chips::expansion_port::decode_state(state)?;
        (self.on, self.conducts) = (on, conducts);
        self.tell();
        Ok(())
    }

    /// Alone on its wire, the CPC run again does the same; with others, what they did is not
    /// kept.
    fn replayable(&self) -> Result<(), String> {
        match self.others() {
            0 => Ok(()),
            _ => Err("the Virtual Net 96 is wired to other CPCs".to_owned()),
        }
    }
}

impl PrinterDevice for Vn96 {
    bemu_chips::device_state_hooks!();

    fn update(&mut self, port: &PrinterPort) {
        self.conducts = port.get_pin(PrinterPin::Neg_STROBE);
        self.tell();
    }

    fn busy(&self) -> Option<bool> {
        Some(self.level())
    }

    fn advance_us(&mut self) {
        self.wire.0.advance_us(self.node);
    }

    fn device_name(&self) -> &'static str {
        Self::NAME
    }

    fn has_sound(&self) -> bool {
        false
    }

    fn as_any(&self) -> &dyn Any {
        self
    }

    fn as_any_mut(&mut self) -> &mut dyn Any {
        self
    }
}

/// A crossed cable between two printer ports: D0 of each CPC on BUSY of the other. Cloned, it
/// is the same cable: [`CableEnd::on`] takes one of its two ends.
#[derive(Clone, Default)]
pub struct Cable(Line);

impl Cable {
    /// How many of its ends are plugged in a CPC.
    pub fn ends(&self) -> usize {
        self.0.devices()
    }

    /// The two CPCs are run together from now on, a tick each in turn (see [`Wire::align`]).
    pub fn align(&self) {
        self.0.align();
    }

    /// Whether both are the same cable.
    pub fn is(&self, other: &Cable) -> bool {
        self.0.is(&other.0)
    }
}

/// One end of the crossed cable, in a CPC's printer port.
pub struct CableEnd {
    /// The CPC's D0.
    d0: bool,
    cable: Cable,
    /// Its place on the cable.
    node: usize,
}

impl Default for CableEnd {
    fn default() -> Self {
        Self::on(&Cable::default()).expect("a new cable has its two ends free")
    }
}

impl Drop for CableEnd {
    fn drop(&mut self) {
        self.cable.0.leave(self.node);
    }
}

impl CableEnd {
    pub const NAME: &'static str = "Link cable";

    /// An end of `cable`, if both are not taken.
    pub fn on(cable: &Cable) -> Option<Self> {
        (cable.ends() < 2).then(|| Self {
            d0: false,
            cable: cable.clone(),
            node: cable.0.join(),
        })
    }

    /// The cable it is an end of.
    pub fn cable(&self) -> &Cable {
        &self.cable
    }

    /// Moves the end to `cable` (the other end is in another CPC), what the CPC writes on it kept:
    /// `false` when both ends of that one are taken.
    pub fn move_to(&mut self, cable: &Cable) -> bool {
        if self.cable.is(cable) {
            return true;
        }
        let Some(mut end) = Self::on(cable) else {
            return false;
        };
        end.d0 = self.d0;
        *self = end;
        self.cable.0.change(self.node, self.d0);
        true
    }

    /// Its CPC is at the microsecond `clock` of the cable from now on (see [`Vn96::start_at`]).
    pub fn start_at(&mut self, clock: u64) {
        self.cable.0.start_at(self.node, clock);
    }

    /// The bit 0 of what the CPC last wrote to its printer port: what the other one reads.
    pub fn d0(&self) -> bool {
        self.d0
    }

    /// Whether the other end is in a CPC.
    pub fn is_linked(&self) -> bool {
        self.cable.ends() == 2
    }

    /// What the CPC reads on BUSY: the other one's D0 before the microsecond it is at, and one
    /// (the pull-up) with nothing at the other end.
    pub fn level(&self) -> bool {
        !self.is_linked() || self.cable.0.another_before(self.node)
    }
}

/// Its D0 (the cable is not the CPC's).
#[derive(serde::Serialize, serde::Deserialize)]
struct CableState {
    d0: bool,
}

impl DeviceState for CableEnd {
    fn state_code(&self) -> [u8; 4] {
        *b"LNKC"
    }

    fn save_state(&self) -> Vec<u8> {
        bemu_chips::expansion_port::encode_state(&CableState { d0: self.d0 })
    }

    fn restore_state(&mut self, state: &[u8]) -> Result<(), String> {
        let CableState { d0 } = bemu_chips::expansion_port::decode_state(state)?;
        self.d0 = d0;
        self.cable.0.change(self.node, d0);
        Ok(())
    }

    /// With nothing at the other end, the CPC run again does the same; what another CPC did is
    /// not kept.
    fn replayable(&self) -> Result<(), String> {
        match self.is_linked() {
            false => Ok(()),
            true => Err("the link cable goes to another CPC".to_owned()),
        }
    }
}

impl PrinterDevice for CableEnd {
    bemu_chips::device_state_hooks!();

    fn update(&mut self, port: &PrinterPort) {
        self.d0 = port.get_pin(PrinterPin::D0);
        self.cable.0.change(self.node, self.d0);
    }

    fn busy(&self) -> Option<bool> {
        Some(self.level())
    }

    fn advance_us(&mut self) {
        self.cable.0.advance_us(self.node);
    }

    fn device_name(&self) -> &'static str {
        Self::NAME
    }

    fn has_sound(&self) -> bool {
        false
    }

    fn as_any(&self) -> &dyn Any {
        self
    }

    fn as_any_mut(&mut self) -> &mut dyn Any {
        self
    }
}

#[cfg(test)]
mod test {
    use super::*;

    fn port(wire: &Wire, on: bool) -> PrinterPort {
        let mut port = PrinterPort::default();
        let mut device = Vn96::on(wire);
        device.set_on(on);
        port.plug(Box::new(device));
        port
    }

    fn busy(port: &mut PrinterPort) -> bool {
        port.advance_us();
        port.get_pin(PrinterPin::BUSY)
    }

    /// After a reset the latch holds 0: the CPC pulls its BUSY, and the wire with its switch on.
    #[test]
    fn a_cpc_alone_reads_what_it_writes() {
        let wire = Wire::default();
        let mut cpc = port(&wire, true);
        assert!(!busy(&mut cpc) && !wire.level(), "pulled by the latch at 0");
        cpc.out(0x80);
        assert!(busy(&mut cpc) && wire.level());
        cpc.out(0x7f);
        assert!(!busy(&mut cpc) && !wire.level(), "bit 7 alone counts");
    }

    /// Zero wins: the wire is at one when every CPC lets it go.
    #[test]
    fn the_wire_is_at_one_when_nobody_pulls_it() {
        let wire = Wire::default();
        let mut cpcs = [port(&wire, true), port(&wire, true), port(&wire, true)];
        let all = |cpcs: &mut [PrinterPort; 3]| cpcs.each_mut().map(busy);
        assert_eq!(all(&mut cpcs), [false; 3]);
        cpcs[0].out(0x80);
        cpcs[1].out(0x80);
        assert_eq!(all(&mut cpcs), [false; 3], "the third still pulls");
        cpcs[2].out(0x80);
        assert_eq!(all(&mut cpcs), [true; 3]);
        cpcs[1].out(0x00);
        assert_eq!(all(&mut cpcs), [false; 3]);
        assert_eq!(wire.devices(), 3);
    }

    /// Switched off, a device neither pulls the wire nor reads it: BUSY is its transistor's.
    #[test]
    fn the_switch_takes_the_device_off_the_wire() {
        let wire = Wire::default();
        let (mut one, mut other) = (port(&wire, true), port(&wire, false));
        one.out(0x80);
        assert!(busy(&mut one), "the other pulls, but off the wire");
        assert!(!busy(&mut other), "its own transistor");
        other.out(0x80);
        one.out(0x00);
        assert!(busy(&mut other), "it does not read the wire either");
        other.device_as_mut::<Vn96>().unwrap().set_on(true);
        assert!(!busy(&mut other));
    }

    /// A CPC sees the others as they were at its own time: one that was run ahead does not hide
    /// from the one behind what it did meanwhile.
    #[test]
    fn each_cpc_reads_the_wire_of_its_own_time() {
        let wire = Wire::default();
        let (mut ahead, mut behind) = (port(&wire, true), port(&wire, true));
        ahead.out(0x80);
        behind.out(0x80);
        for _ in 0..10 {
            ahead.advance_us();
        }
        // at its microsecond 10 to 14, the one ahead pulls the wire
        ahead.out(0x00);
        for _ in 0..5 {
            ahead.advance_us();
        }
        ahead.out(0x80);
        for _ in 0..5 {
            ahead.advance_us();
        }
        let seen: Vec<bool> = (0..20).map(|_| busy(&mut behind)).collect();
        let pulled: Vec<usize> = (1..=20).filter(|us| !seen[us - 1]).collect();
        assert_eq!(
            pulled,
            [11, 12, 13, 14, 15],
            "seen from the microsecond after the change"
        );
    }

    /// CPCs that ran alone are not at the same time: aligned, each sees what the other does
    /// now.
    #[test]
    fn cpcs_run_together_are_aligned_first() {
        let wire = Wire::default();
        let (mut early, mut late) = (port(&wire, true), port(&wire, true));
        early.out(0x80);
        late.out(0x80);
        for _ in 0..1000 {
            late.advance_us();
        }
        late.out(0x00);
        assert!(busy(&mut early), "what the other does a millisecond later");
        wire.align();
        assert!(!busy(&mut early));
        late.out(0x80);
        assert!(busy(&mut late) && busy(&mut early));
    }

    /// A device taken off leaves the wire; its place is given again.
    #[test]
    fn a_device_unplugged_lets_the_wire_go() {
        let wire = Wire::default();
        let (mut one, mut other) = (port(&wire, true), port(&wire, true));
        one.out(0x80);
        assert!(!busy(&mut one));
        drop(other.unplug());
        assert!(busy(&mut one));
        assert_eq!(wire.devices(), 1);
        let third = port(&wire, true);
        assert_eq!(wire.devices(), 2);
        assert!(!busy(&mut one), "the new one pulls: its latch holds 0");
        drop(third);
    }

    /// The cable is crossed: each CPC reads the other's D0, and one with nothing at the other
    /// end. It has two ends.
    #[test]
    fn the_cable_gives_each_cpc_the_other_s_d0() {
        let cable = Cable::default();
        let end = |cable: &Cable| {
            let mut port = PrinterPort::default();
            port.plug(Box::new(CableEnd::on(cable).unwrap()));
            port
        };
        let mut one = end(&cable);
        assert!(busy(&mut one), "nothing at the other end");
        let mut other = end(&cable);
        assert!(CableEnd::on(&cable).is_none(), "both ends are taken");
        assert!(!busy(&mut one) && !busy(&mut other), "the latches hold 0");
        one.out(0x01);
        assert!(busy(&mut other) && !busy(&mut one));
        other.out(0xff);
        one.out(0xfe);
        assert!(!busy(&mut other) && busy(&mut one), "bit 0 alone counts");
        let state = one.device_as::<CableEnd>().unwrap().save_state();
        assert!(one.device_as::<CableEnd>().unwrap().replayable().is_err());
        drop(other.unplug());
        assert!(busy(&mut one) && one.device_as::<CableEnd>().unwrap().replayable().is_ok());
        one.out(0x01);
        one.device_as_mut::<CableEnd>()
            .unwrap()
            .restore_state(&state)
            .unwrap();
        assert!(!one.device_as::<CableEnd>().unwrap().d0());
    }

    /// The state is the switch and the transistor; with others on the wire a run is not one to
    /// play again.
    #[test]
    fn its_state_is_the_switch_and_the_transistor() {
        let wire = Wire::default();
        let mut one = Vn96::on(&wire);
        one.set_on(true);
        one.conducts = true;
        let state = one.save_state();
        let mut other = Vn96::default();
        other.restore_state(&state).unwrap();
        assert!(other.is_on() && other.conducts() && !other.wire().level());
        assert_eq!(one.replayable(), Ok(()));
        other.move_to(&wire);
        assert!(one.replayable().is_err());
        assert_eq!((one.others(), wire.devices()), (1, 2));
    }
}
