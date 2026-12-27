//! The PlayCity, and the Play2CPC (the feature `play2cpc`) made of the same parts.
//!
//! The PlayCity: two more AY chips and a Z80 CTC, on the expansion port.
//!
//! It works from the port's pins, as the real card does.
//!
//! The PlayCity sits on the expansion port; as its documentation and the emulators that have it
//! (CPCEC, MAME) wire it:
//! - the CTC at &F880-&F883, clocked by CLK4, its /INT on the port's /INT (the IM 2 vector on the
//!   data bus during the interrupt acknowledge, RETI decoded from the bus) and channel 1's ZC/TO
//!   on /NMI;
//! - channel 0's ZC/TO, halved by a flip-flop, clocks the two YMZ294: a count of n of CLK4 gives
//!   4 MHz / n / 2 (2 MHz, CLK4 halved, while channel 0 does not run);
//! - channel 1's trigger is the CRTC's CURSOR: R14/R15 and R10/R11 place the NMIs on the screen;
//! - channel 2's trigger is CLK4 too, and its ZC/TO triggers channel 3: two 8-bit counters or one of
//!   16 bits;
//! - the right AY: select at &F984, data at &F884; the left one: &F988 and &F888;
//! - &F8FF resets the card (the CTC and both AYs).

#[cfg(feature = "play2cpc")]
mod opn3;
#[cfg(feature = "play2cpc")]
mod play2cpc;

#[cfg(feature = "play2cpc")]
pub use play2cpc::Play2Cpc;

use std::any::Any;

use bemu_base::chip::Chip;
use bemu_base::shortcut::Shortcuts;
use bemu_chips::expansion_port::{ExpansionDevice, ExpansionPin, ExpansionPort, Rested};
use bemu_chips::psg::Psg;

#[derive(Clone, Debug, Default, serde::Serialize, serde::Deserialize)]
struct CtcChannel {
    control: u8,
    /// 1-256 (a written 0 is 256).
    time_constant: u16,
    counter: u16,
    /// Clocks left before the next count, in timer mode.
    prescaler: u16,
    /// Counting (a time constant was given, and in triggered timer mode the trigger came).
    running: bool,
    /// The next byte written is the time constant.
    expects_constant: bool,
    interrupt_pending: bool,
    in_service: bool,
    /// The trigger input's level, for its edges.
    trigger: bool,
}

impl CtcChannel {
    fn interrupt_enabled(&self) -> bool {
        self.control & 0x80 != 0
    }

    fn counter_mode(&self) -> bool {
        self.control & 0x40 != 0
    }

    fn prescale(&self) -> u16 {
        if self.control & 0x20 != 0 {
            256
        } else {
            16
        }
    }

    fn rising_edge(&self) -> bool {
        self.control & 0x10 != 0
    }

    /// It counts, or its trigger may start it (a timer whose constant waits for it).
    fn counts_or_may(&self) -> bool {
        self.running || (!self.counter_mode() && self.control & 0x08 != 0 && self.time_constant != 0)
    }

    /// The counter reached 0: reload, interrupt; true for the ZC/TO pulse.
    fn count(&mut self) -> bool {
        self.counter = self.counter.saturating_sub(1);
        if self.counter == 0 {
            self.counter = self.time_constant;
            if self.interrupt_enabled() {
                self.interrupt_pending = true;
            }
            return true;
        }
        false
    }
}

/// A CTC channel as a debugger shows it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CtcChannelState {
    /// The control word last written.
    pub control: u8,
    /// 1-256.
    pub time_constant: u16,
    pub counter: u16,
    pub running: bool,
    /// Counter mode (counts its CLK/TRG edges), else timer mode (the system clock, prescaled).
    pub counter_mode: bool,
    /// 16 or 256, in timer mode.
    pub prescale: u16,
    pub interrupt_enabled: bool,
    pub interrupt_pending: bool,
    pub in_service: bool,
}

/// What the CTC follows of the bus.
#[derive(Clone, Debug, Default, serde::Serialize, serde::Deserialize)]
struct BusWatch {
    in_acknowledge: bool,
    /// The vector given during this acknowledge.
    vector: Option<u8>,
    /// The last opcode fetched while an interrupt is in service (0 otherwise): the RETI that
    /// ends it is made of two.
    last_opcode: u8,
}

/// A Z80 CTC (Z84C30): four counter/timer channels.
#[derive(Clone, Debug, Default, serde::Serialize, serde::Deserialize)]
pub struct Ctc {
    channels: [CtcChannel; 4],
    vector: u8,
    zc_to: [bool; 4],
    bus: BusWatch,
}

impl Ctc {
    pub fn write(&mut self, channel: usize, value: u8) {
        let ch = &mut self.channels[channel];
        if ch.expects_constant {
            ch.expects_constant = false;
            ch.time_constant = if value == 0 { 256 } else { u16::from(value) };
            if !ch.running && (ch.counter_mode() || ch.control & 0x08 == 0) {
                ch.counter = ch.time_constant;
                ch.prescaler = ch.prescale();
                ch.running = true;
            } else if !ch.running {
                // a timer started by its trigger: the constant waits
                ch.counter = ch.time_constant;
            }
            return;
        }
        if value & 1 == 0 {
            // an interrupt vector, bits 7-3: only channel 0 takes it
            if channel == 0 {
                self.vector = value & 0xf8;
            }
            return;
        }
        ch.control = value;
        if value & 0x02 != 0 {
            // software reset: stops, until a new time constant
            ch.running = false;
            ch.interrupt_pending = false;
        }
        if value & 0x80 == 0 {
            ch.interrupt_pending = false;
        }
        ch.expects_constant = value & 0x04 != 0;
    }

    /// The down-counter's value.
    pub fn read(&self, channel: usize) -> u8 {
        self.channels[channel].counter as u8
    }

    /// Channel `channel` (0-3) as a debugger shows it.
    pub fn channel_state(&self, channel: usize) -> CtcChannelState {
        let ch = &self.channels[channel];
        CtcChannelState {
            control: ch.control,
            time_constant: ch.time_constant,
            counter: ch.counter,
            running: ch.running,
            counter_mode: ch.counter_mode(),
            prescale: ch.prescale(),
            interrupt_enabled: ch.interrupt_enabled(),
            interrupt_pending: ch.interrupt_pending,
            in_service: ch.in_service,
        }
    }

    /// The interrupt vector (bits 7-3; the channel's number makes bits 2-1).
    pub fn vector(&self) -> u8 {
        self.vector
    }

    /// Whether channel `channel` counts (a time constant was given, and a triggered timer got
    /// its trigger).
    pub(crate) fn is_running(&self, channel: usize) -> bool {
        self.channels[channel].running
    }

    /// Whether the chip pulls no /INT, answers no interrupt and awaits none, whatever its clocks
    /// and its triggers do: no channel counts nor may start to, but channel 0, which may count
    /// with its interrupt off.
    fn is_quiet(&self) -> bool {
        !self.bus.in_acknowledge
            && self.zc_to[1..].iter().all(|&pulse| !pulse)
            && self.channels.iter().enumerate().all(|(channel, ch)| {
                let still = if channel == 0 { !ch.interrupt_enabled() } else { !ch.counts_or_may() };
                still && !ch.interrupt_pending && !ch.in_service
            })
    }

    /// ZC/TO of channel `channel`: high for half a clock when the channel's count reaches 0
    /// (channel 3's is internal: the chip has no pin for it).
    pub(crate) fn zc_to(&self, channel: usize) -> bool {
        self.zc_to[channel]
    }

    /// An edge of the system clock: the ZC/TO pulses end; on a rising one the timers'
    /// prescalers count.
    pub(crate) fn clock_edge(&mut self, rising: bool) {
        self.zc_to = [false; 4];
        if !rising {
            return;
        }
        for (channel, ch) in self.channels.iter_mut().enumerate() {
            if !ch.running || ch.counter_mode() {
                continue;
            }
            ch.prescaler = ch.prescaler.saturating_sub(1);
            if ch.prescaler == 0 {
                ch.prescaler = ch.prescale();
                self.zc_to[channel] |= ch.count();
            }
        }
    }

    /// The level of channel `channel`'s CLK/TRG input: an active edge counts (counter mode)
    /// or starts a triggered timer.
    pub fn trigger(&mut self, channel: usize, level: bool) {
        let ch = &mut self.channels[channel];
        let previous = std::mem::replace(&mut ch.trigger, level);
        let edge = if ch.rising_edge() {
            level && !previous
        } else {
            !level && previous
        };
        if !edge {
            return;
        }
        if ch.counter_mode() && ch.running {
            self.zc_to[channel] |= ch.count();
        } else if !ch.counter_mode()
            && !ch.running
            && ch.control & 0x08 != 0
            && ch.time_constant != 0
        {
            ch.running = true;
            ch.prescaler = ch.prescale();
        }
    }

    /// Whether the CTC pulls /INT: a pending interrupt with none of higher priority in
    /// service.
    pub fn interrupt(&self) -> Option<u8> {
        for (channel, ch) in self.channels.iter().enumerate() {
            if ch.in_service {
                return None;
            }
            if ch.interrupt_pending {
                return Some(self.vector | (channel as u8) << 1);
            }
        }
        None
    }

    /// The CPU acknowledges the interrupt: the channel that asks is in service; its vector.
    pub fn acknowledge(&mut self) -> Option<u8> {
        let vector = self.interrupt()?;
        let ch = &mut self.channels[usize::from(vector >> 1 & 3)];
        ch.interrupt_pending = false;
        ch.in_service = true;
        Some(vector)
    }

    /// A RETI: the channel in service is done.
    pub(crate) fn return_from_interrupt(&mut self) {
        if let Some(ch) = self.channels.iter_mut().find(|ch| ch.in_service) {
            ch.in_service = false;
        }
    }

    /// The Z80 bus, as a Z80 peripheral watches it: during an interrupt acknowledge the CTC
    /// puts its vector on the data bus; the opcodes fetched (at the end of each M1) spell the
    /// RETI that ends the interrupt in service.
    pub fn watch_bus(&mut self, port: &mut ExpansionPort) {
        if port.interrupt_acknowledge() {
            if !self.bus.in_acknowledge {
                self.bus.in_acknowledge = true;
                self.bus.vector = self.acknowledge();
            }
            if let Some(vector) = self.bus.vector {
                port.drive_data(vector);
            }
        }
        if port.m1_ends() {
            if std::mem::take(&mut self.bus.in_acknowledge) {
                self.bus.vector = None;
            } else {
                let opcode = port.data();
                if self.bus.last_opcode == 0xed && opcode == 0x4d {
                    self.return_from_interrupt();
                }
                let serving = self.channels.iter().any(|ch| ch.in_service);
                self.bus.last_opcode = if serving { opcode } else { 0 };
            }
        }
    }

    pub fn reset(&mut self) {
        *self = Self::default();
    }
}

/// The PlayCity card.
#[derive(serde::Serialize, serde::Deserialize)]
pub struct PlayCity {
    pub(crate) ctc: Ctc,
    /// Right then left.
    ays: [Psg; 2],
    /// The flip-flop halving the AYs' clock.
    ay_clock: bool,
    /// The level of the source of [`Self::ay_clock`], for its edges.
    ay_clock_source: bool,
}

impl Default for PlayCity {
    fn default() -> Self {
        // Its two chips are YMZ294s, YM2149 compatibles: their DAC is the YM's, not the
        // CPC's AY.
        let ymz294 = || Psg::default().with_dac(bemu_chips::psg::Dac::Ym2149);
        Self {
            ctc: Ctc::default(),
            ays: [ymz294(), ymz294()],
            ay_clock: false,
            ay_clock_source: false,
        }
    }
}

impl PlayCity {
    /// A write of the CPU at `port`; false when not the card's.
    pub fn write(&mut self, port: u16, value: u8) -> bool {
        match port {
            0xf880..=0xf883 => self.ctc.write(usize::from(port & 3), value),
            0xf884 => {
                self.ays[0].bus_cycle(bemu_chips::psg::BusControl::Write, value);
                self.ays[0].bus_cycle(bemu_chips::psg::BusControl::Inactive, 0);
            }
            0xf888 => {
                self.ays[1].bus_cycle(bemu_chips::psg::BusControl::Write, value);
                self.ays[1].bus_cycle(bemu_chips::psg::BusControl::Inactive, 0);
            }
            0xf984 => {
                self.ays[0].bus_cycle(bemu_chips::psg::BusControl::LatchAddress, value);
            }
            0xf988 => {
                self.ays[1].bus_cycle(bemu_chips::psg::BusControl::LatchAddress, value);
            }
            0xf8ff => self.reset_card(),
            _ => return false,
        }
        true
    }

    pub fn read(&self, port: u16) -> Option<u8> {
        match port {
            0xf880..=0xf883 => Some(self.ctc.read(usize::from(port & 3))),
            _ => None,
        }
    }

    fn reset_card(&mut self) {
        self.ctc.reset();
        for ay in &mut self.ays {
            ay.reset();
        }
    }

    /// The levels of the card's clocks: CLK4 is the CTC's system clock and the CLK/TRG of channels 0 and 2
    /// (`edge`: it just moved), the CRTC's CURSOR channel 1's.
    fn clocks(&mut self, clk4: bool, edge: bool, cursor: bool) {
        if edge {
            self.ctc.clock_edge(clk4);
            self.ctc.trigger(0, clk4);
            self.ctc.trigger(2, clk4);
        }
        self.ctc.trigger(1, cursor);
        self.ctc.trigger(3, self.ctc.zc_to(2));

        // the AYs' clock: channel 0's ZC/TO (CLK4 while it does not count), halved
        let source = if self.ctc.is_running(0) {
            self.ctc.zc_to(0)
        } else {
            clk4
        };
        self.clock_ays(source);
    }

    /// The level of what clocks the AYs, before the flip-flop that halves it.
    #[inline]
    fn clock_ays(&mut self, source: bool) {
        if source && !self.ay_clock_source {
            self.ay_clock = !self.ay_clock;
            if self.ay_clock {
                for ay in &mut self.ays {
                    ay.clock();
                }
            }
        }
        self.ay_clock_source = source;
    }

    /// The card between two accesses of the Z80: its clocks, and the lines it pulls.
    pub(crate) fn run(&mut self, port: &mut ExpansionPort) {
        self.ctc.watch_bus(port);

        let edge = port.is_upfront(ExpansionPin::CLK4) || port.is_downfront(ExpansionPin::CLK4);
        self.clocks(port.get_pin(ExpansionPin::CLK4), edge, port.get_pin(ExpansionPin::CURSOR));

        if self.ctc.interrupt().is_some() {
            port.assert(ExpansionPin::Neg_INT);
        }
        if self.ctc.zc_to(1) {
            port.assert(ExpansionPin::Neg_NMI);
        }
    }

    /// The state of `saved`; the AYs keep their sound output (see [`Psg::restore`]).
    pub(crate) fn restore(&mut self, mut saved: PlayCity) {
        for (mine, saved) in self.ays.iter_mut().zip(&mut saved.ays) {
            mine.restore(std::mem::take(saved));
        }
        self.ctc = saved.ctc;
        self.ay_clock = saved.ay_clock;
        self.ay_clock_source = saved.ay_clock_source;
    }

    /// The two AYs, right then left.
    pub fn ays(&self) -> &[Psg; 2] {
        &self.ays
    }

    /// The CTC, for a debugger.
    pub fn ctc(&self) -> &Ctc {
        &self.ctc
    }

    /// The AYs' clock, in Hz: CLK4 halved (2 MHz) while channel 0 does not count, else channel
    /// 0's ZC/TO halved (4 MHz / prescale / time constant / 2 in timer mode, 4 MHz / time
    /// constant / 2 in counter mode, CLK4 being its trigger).
    pub fn ay_clock_hz(&self) -> f64 {
        let channel = self.ctc.channel_state(0);
        if !channel.running {
            return 2_000_000.0;
        }
        let divider = f64::from(channel.time_constant.max(1))
            * if channel.counter_mode { 1.0 } else { f64::from(channel.prescale) };
        4_000_000.0 / divider / 2.0
    }

    /// The two AYs' sound, right then left, 0..1 each.
    pub fn levels(&self) -> [f32; 2] {
        let mono = |ay: &Psg| ay.heard_levels().iter().sum::<f32>() / 3.0;
        [mono(&self.ays[0]), mono(&self.ays[1])]
    }
}

impl bemu_chips::expansion_port::DeviceState for PlayCity {
    fn state_code(&self) -> [u8; 4] {
        *b"PLAY"
    }

    fn save_state(&self) -> Vec<u8> {
        bemu_chips::expansion_port::encode_state(self)
    }

    fn restore_state(&mut self, state: &[u8]) -> Result<(), String> {
        self.restore(bemu_chips::expansion_port::decode_state(state)?);
        Ok(())
    }
}

impl ExpansionDevice for PlayCity {
    fn name(&self) -> &'static str {
        "PlayCity"
    }

    bemu_chips::device_state_hooks!();

    fn tick(&mut self, port: &mut ExpansionPort) {
        // the CPU's accesses
        if let Some((address, value)) = port.io_write_started() {
            self.write(address, value);
        }
        if let Some(value) = port.io_read().and_then(|address| self.read(address)) {
            port.drive_data(value);
        }
        self.run(port);
    }

    /// No memory cycle does anything to it, and while its CTC is quiet it pulls no line.
    ///
    /// SHORTCUT: only at the precision of a NOP, never on the ticks.
    fn shortcut_rests(&self, _permit: Shortcuts, _upper_rom: bool) -> bool {
        self.ctc.is_quiet()
    }

    /// Its clocks, edge by edge: nothing moves between two.
    ///
    /// SHORTCUT: only at the precision of a NOP, never on the ticks.
    fn shortcut_rested(&mut self, _permit: Shortcuts, time: Rested) {
        if self.ctc.channels[0].counts_or_may() {
            for _ in 0..time.clocks {
                self.clocks(true, true, time.cursor);
                self.clocks(false, true, time.cursor);
            }
        } else {
            // (no channel counts: the edges only clock the AYs)
            for _ in 0..time.clocks {
                self.clock_ays(true);
                self.clock_ays(false);
            }
            self.ctc.zc_to = [false; 4];
            self.ctc.trigger(0, false);
            self.ctc.trigger(2, false);
            self.ctc.trigger(3, false);
        }
        self.ctc.trigger(1, time.cursor);
    }

    fn reset(&mut self) {
        self.reset_card();
    }

    fn has_sound(&self) -> bool {
        true
    }

    fn sound(&self) -> [f32; 2] {
        let [right, left] = self.levels();
        [left * 0.5, right * 0.5]
    }

    fn sound_chips(&mut self) -> Vec<(&'static str, &mut Psg)> {
        let [right, left] = &mut self.ays;
        vec![("right", right), ("left", left)]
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
    use bemu_chips::expansion_port::CpcSide;

    /// The bus at rest, CLK4 at `clk4`.
    fn idle(clk4: bool) -> CpcSide {
        CpcSide {
            mreq: true,
            m1: true,
            rfsh: true,
            iorq: true,
            rd: true,
            wr: true,
            halt: true,
            busak: true,
            romen: true,
            ramrd: true,
            clk4,
            ..Default::default()
        }
    }

    fn port_with_playcity() -> ExpansionPort {
        let mut port = ExpansionPort::default();
        port.plug(Box::new(PlayCity::default()));
        port
    }

    /// An OUT, as the port sees it: a few ticks of /IORQ and /WR low.
    fn out(port: &mut ExpansionPort, address: u16, value: u8) {
        for tick in 0..4 {
            port.tick_with(CpcSide {
                address,
                data: value,
                iorq: false,
                wr: false,
                ..idle(tick & 2 != 0)
            });
        }
        port.tick_with(idle(false));
    }

    #[test]
    fn a_ctc_timer_interrupts_with_its_vector() {
        let mut ctc = Ctc::default();
        ctc.write(0, 0x40); // vector &40
                            // channel 2: timer, prescaler 16, interrupts, a constant follows
        ctc.write(2, 0x85);
        ctc.write(2, 10);
        assert_eq!(ctc.interrupt(), None);
        // 16 * 10 clocks
        let mut pulses = 0;
        for _ in 0..160 {
            ctc.clock_edge(true);
            pulses += usize::from(ctc.zc_to(2));
            ctc.clock_edge(false);
        }
        assert_eq!(pulses, 1);
        assert_eq!(ctc.interrupt(), Some(0x44));
        assert_eq!(ctc.acknowledge(), Some(0x44));
        assert_eq!(ctc.interrupt(), None, "in service");
        ctc.return_from_interrupt();
        assert_eq!(ctc.interrupt(), None);
    }

    #[test]
    fn the_ctc_answers_the_acknowledge_and_watches_for_reti() {
        let mut port = port_with_playcity();
        out(&mut port, 0xf880, 0x20); // vector &20
        out(&mut port, 0xf880, 0x85); // channel 0: timer, interrupts, a constant
        out(&mut port, 0xf880, 1);
        let mut tick = 0;
        while port.get_pin(ExpansionPin::Neg_INT) {
            port.tick_with(idle(tick & 2 != 0));
            tick += 1;
            assert!(tick < 1000, "no interrupt");
        }
        // the acknowledge: /M1 and /IORQ low, the vector on the bus
        port.tick_with(CpcSide {
            m1: false,
            iorq: false,
            rd: false,
            ..idle(false)
        });
        assert_eq!(port.driven_byte(ExpansionPin::D0), Some(0x20));
        port.tick_with(idle(false));
        assert!(
            port.get_pin(ExpansionPin::Neg_INT),
            "in service: /INT released"
        );
        assert!(port.device::<PlayCity>().unwrap().ctc.channels[0].in_service);
        // ED 4D fetched: RETI
        for opcode in [0xed, 0x4d] {
            port.tick_with(CpcSide {
                m1: false,
                mreq: false,
                rd: false,
                ..idle(false)
            });
            port.tick_with(CpcSide {
                data: opcode,
                ..idle(false)
            });
        }
        assert!(
            !port.device::<PlayCity>().unwrap().ctc.channels[0].in_service,
            "RETI ends it"
        );
    }

    #[test]
    fn channels_2_and_3_count_clk4_on_16_bits() {
        let mut port = port_with_playcity();
        // both in counter mode, rising edges, a constant: 10 clocks, 5 times
        for (address, constant) in [(0xf882, 10), (0xf883, 5)] {
            out(&mut port, address, 0x57);
            out(&mut port, address, constant);
        }
        let channel = |port: &ExpansionPort, channel| {
            port.device::<PlayCity>().unwrap().ctc().channel_state(channel).counter
        };
        let start = (channel(&port, 2), channel(&port, 3));
        // (4 ticks a clock)
        for clocks in [1, 10, 39] {
            for tick in 0..clocks * 4 {
                port.tick_with(idle(tick & 2 != 0));
            }
            if clocks == 1 {
                assert_eq!(channel(&port, 2), if start.0 == 1 { 10 } else { start.0 - 1 });
            }
            if clocks == 10 {
                assert_ne!(channel(&port, 3), start.1, "channel 2's count clocks channel 3");
            }
        }
        assert_eq!((channel(&port, 2), channel(&port, 3)), start, "50 clocks: once round");
    }

    #[test]
    fn only_channel_0_takes_the_vector() {
        let mut ctc = Ctc::default();
        ctc.write(0, 0x40);
        ctc.write(1, 0x80);
        assert_eq!(ctc.vector(), 0x40);
    }

    #[test]
    fn channel_1_counts_the_cursor_to_an_nmi() {
        let mut port = port_with_playcity();
        // counter mode, rising edges, a constant: every 4 cursors
        out(&mut port, 0xf881, 0x57);
        out(&mut port, 0xf881, 4);
        let mut nmis = 0;
        for tick in 0..16 * 64 * 16 {
            let cursor = tick % (64 * 16) < 16;
            port.tick_with(CpcSide {
                cursor,
                ..idle(tick & 2 != 0)
            });
            nmis += usize::from(port.is_downfront(ExpansionPin::Neg_NMI));
        }
        assert_eq!(nmis, 4);
    }

    #[test]
    fn the_ays_play_their_registers() {
        let mut port = port_with_playcity();
        // left AY: channel A's tone off, volume 15
        for (reg, value) in [(7u8, 0x3f), (8, 15)] {
            out(&mut port, 0xf988, reg);
            out(&mut port, 0xf888, value);
        }
        for tick in 0..64 * 16 {
            port.tick_with(idle(tick & 2 != 0));
        }
        let [right, left] = port.device::<PlayCity>().unwrap().levels();
        assert_eq!(right, 0.0);
        assert!(left > 0.2, "one channel of three at full volume: {left}");
    }

    #[test]
    fn the_debugger_sees_the_registers_and_the_ays_clock() {
        let mut port = port_with_playcity();
        fn card(port: &ExpansionPort) -> &PlayCity {
            port.device::<PlayCity>().unwrap()
        }
        assert_eq!(card(&port).ay_clock_hz(), 2_000_000.0, "CLK4 halved");
        // channel 0: timer, prescaler 16, a constant of 2
        out(&mut port, 0xf880, 0x05);
        out(&mut port, 0xf880, 2);
        out(&mut port, 0xf988, 8);
        out(&mut port, 0xf888, 15);
        let card = card(&port);
        let channel = card.ctc().channel_state(0);
        assert!(channel.running && !channel.counter_mode);
        assert_eq!((channel.prescale, channel.time_constant), (16, 2));
        assert_eq!(card.ay_clock_hz(), 4_000_000.0 / 32.0 / 2.0);
        let [right, left] = card.ays();
        assert_eq!((left.register(8), right.register(8)), (15, 0));
    }
}
