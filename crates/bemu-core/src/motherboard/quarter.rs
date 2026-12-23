//! The board stepped on the Z80's clock.
//!
//! [`Board::tick`] steps the whole machine at 16 MHz, a period of the Gate Array's sequencer at
//! a time: it is the reference. The stepper of this file runs the same chips, wired by the same
//! pins, a quarter of a microsecond at a time: the four ticks that start with a T-state of the
//! Z80. It must leave the board and its chips in the state the four ticks leave them in (see
//! `tests/precision.rs`, which runs the two side by side): what it saves is the work a tick
//! does to find out that nothing happens on it.
//!
//! An instruction starts on any of the four T-states of a microsecond, so the quarter is the
//! unit, not the microsecond.

use super::*;

/// How finely the board is stepped.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Precision {
    /// Every tick of the Gate Array (16 MHz): the reference.
    #[default]
    Ga,
    /// On the Z80's clock, a quarter of a microsecond at a time; the picture is made a NOP's
    /// worth at a time where ticks would show more.
    Nop,
    /// On the Z80's clock where that gives what the ticks give, on the ticks elsewhere.
    Auto,
}

impl Precision {
    /// The three, in the order a host lists them.
    pub const ALL: [Self; 3] = [Self::Auto, Self::Ga, Self::Nop];

    /// The name a host shows and reads (`--precision`, the status bar).
    pub fn name(self) -> &'static str {
        match self {
            Self::Ga => "ga",
            Self::Nop => "nop",
            Self::Auto => "auto",
        }
    }

    /// `BEMU_PRECISION`, for a machine the host gave no precision to (the test suites run so
    /// under each): read once.
    pub fn from_env() -> Self {
        static FROM_ENV: std::sync::OnceLock<Precision> = std::sync::OnceLock::new();
        *FROM_ENV.get_or_init(|| {
            std::env::var("BEMU_PRECISION").ok().map_or(Precision::default(), |name| {
                name.parse().unwrap_or_else(|e| {
                    eprintln!("BEMU_PRECISION: {e}");
                    Precision::default()
                })
            })
        })
    }
}

impl std::str::FromStr for Precision {
    type Err = String;

    fn from_str(name: &str) -> Result<Self, String> {
        Self::ALL
            .into_iter()
            .find(|precision| precision.name() == name)
            .ok_or_else(|| format!("no precision {name:?} (ga, nop or auto)"))
    }
}

impl std::fmt::Display for Precision {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.name())
    }
}

impl<V: VideoChips> Board<V> {
    /// How finely the board is stepped.
    pub fn precision(&self) -> Precision {
        self.precision
    }

    /// Step the board so from the next instruction on. The machine's state is the same under
    /// each: nothing of it changes here.
    pub fn set_precision(&mut self, precision: Precision) {
        self.precision = precision;
    }

    /// Why the board is stepped on the ticks whatever its precision says, if it is: a card on
    /// the expansion port (the cards are clocked on every tick).
    pub fn ticks_forced_by(&self) -> Option<&'static str> {
        self.expansion_port.is_some().then_some("card")
    }

    /// T-states stepped on the Z80's clock since the machine was built: the others were stepped
    /// on the ticks.
    pub fn quarters_run(&self) -> u64 {
        self.quarters_run
    }

    /// Whether the instruction that starts is stepped on the Z80's clock: the precision asks
    /// for it, nothing forces the ticks, and the next tick is a T-state of the Z80 (it is at
    /// every instruction boundary but the first one after a reset).
    #[inline]
    pub(super) fn quarters_fit(&self) -> bool {
        self.precision != Precision::Ga
            && self.expansion_port.is_none()
            && self.cpu.is_activated()
    }

    /// One instruction, a quarter of a microsecond at a time: what the loop of ticks of
    /// `execute_next_opcode_internal` does, which looks for the instruction's end after each
    /// tick. Only a T-state and the fall of the Z80's clock move the Z80, the first and the
    /// third tick of a quarter, and an instruction ends where the next tick is a T-state: the
    /// end is looked for once per quarter.
    #[inline]
    pub(super) fn instruction_in_quarters<F>(&mut self, on_tick: &mut F)
    where
        F: FnMut((RgbLevels, Sync)),
    {
        self.psg_bus_as_the_host_left_it();
        let mut started = false;
        loop {
            started |= self.quarter(on_tick);
            debug_assert!(self.cpu.is_activated(), "a quarter ends before a T-state");
            if started && self.cpu.at_instruction_start() {
                break;
            }
        }
    }

    /// A quarter of a microsecond: the T-state of the Z80 and the three ticks after it. True
    /// when the T-state left the Z80 inside an instruction.
    #[inline]
    fn quarter<F>(&mut self, on_tick: &mut F) -> bool
    where
        F: FnMut((RgbLevels, Sync)),
    {
        self.quarters_run += 1;
        on_tick(self.tick_of_quarter::<0>());
        let inside = !self.cpu.at_instruction_start();
        on_tick(self.tick_of_quarter::<1>());
        on_tick(self.tick_of_quarter::<2>());
        on_tick(self.tick_of_quarter::<3>());
        inside
    }

    /// The tick `AT` of a quarter (0: the Z80's T-state, 2: the fall of its clock): what
    /// [`Board::tick`] does, in its order, less what cannot happen on that tick or does
    /// nothing on it. Each thing left out says why below.
    #[inline(always)]
    fn tick_of_quarter<const AT: u8>(&mut self) -> (RgbLevels, Sync) {
        // (no card: see `quarters_fit`)
        debug_assert!(self.expansion_port.is_none());

        // A write of the Z80: `serve_write` with /WR high only clears what a write left, and
        // there is nothing to clear on most ticks.
        self.video.asic_clock();
        if !self.cpu.get_pin(Z80Pin::Neg_WR)
            || self.io_write_serviced
            || self.memory_written.is_some()
            || (V::IS_PLUS && self.write_pending.is_some())
        {
            self.serve_write();
        }

        self.video.crtc_mut().clock_ticked();
        if self.video.crtc().is_activated() {
            self.microsecond();
        } else {
            let crtc = self.video.crtc_mut();
            if crtc.must_execute_tick() {
                crtc.execute_tick();
            }
        }
        let io_cycle = !self.cpu.get_pin(Z80Pin::Neg_IORQ);
        if io_cycle {
            self.ppi.tick();
        }
        self.sync_psg_when_due(io_cycle);
        if let Some(printer) = &mut self.printer_port {
            let cpu = &self.cpu;
            printer.set_byte_on_pins(PrinterPin::BUS_D0, cpu.get_data_from_pins());
            let clk = cpu.get_pin(Z80Pin::Neg_IORQ) || cpu.get_pin(Z80Pin::Neg_WR) || cpu.get_pin(Z80Pin::A12);
            printer.set_pin(PrinterPin::CLK, clk);
            printer.tick();
        }
        self.video.watch_z80_acknowledge(&self.cpu);
        if self.ram_banking {
            self.pal.tick();
        }
        if let Some(expansion) = &mut self.large_ram_expansion {
            expansion.tick();
        }
        if io_cycle {
            self.rom_selector.tick();
        }

        // A read of the Z80: with /RD and /IORQ high there is no memory read, no input and no
        // acknowledge, and `handle_read_access` only forgets the read it served, if any.
        if io_cycle || !self.cpu.get_pin(Z80Pin::Neg_RD) || self.memory_read_served {
            self.handle_read_access();
        }

        let input = (self.bus_log.is_some() && self.cpu_reads_io())
            .then(|| (self.cpu.get_address_from_pins(), self.cpu.get_data_from_pins()));
        // The Z80's clock is the Gate Array's: it falls before the third tick of a quarter and
        // rises before the first, and at no other.
        debug_assert_eq!(self.cpu.is_downfront(Z80::clock_pin()), AT == 2);
        debug_assert_eq!(self.cpu.is_activated(), AT == 0);
        if AT == 2 {
            self.cpu.falling_edge();
        }
        if AT == 0 {
            self.cpu.tick();
            self.video.watch_z80_clock(&self.cpu);
            self.t_state_counter.inc();
            if self.t_state_counter.value() % 4 == 1 {
                self.nops_counter.inc();
            }
        }
        if let Some((addr, byte)) = input.filter(|_| !self.cpu_reads_io()) {
            self.log_bus(BusAccessKind::IoRead, addr, byte);
        }

        let ga_output = (self.video.rgb_levels(), self.video.sync());

        // The Gate Array has the Z80's control pins already but on the two ticks the Z80
        // moves them on.
        self.clock_gate_array(AT == 0 || AT == 2);

        self.sync_chips_pins();

        ga_output
    }

    /// What the PSG's bus is made of (see `sync_psg`): the PPI's port C, its port A when it
    /// drives it, the level on port A's pins, the keyboard's line.
    #[inline]
    fn psg_bus_inputs(&self) -> (u8, Option<u8>, u8, u8) {
        let port_c = self.ppi.get_data_c_from_pins();
        (
            port_c,
            self.ppi.port_a_driven(),
            self.ppi.get_data_a_from_pins(),
            self.keyboard.line(port_c & 0x0f),
        )
    }

    /// [`Board::sync_psg`] on the ticks it can do something on.
    ///
    /// The tick does it every time. It reads the PPI's ports A and C, the keyboard's line and
    /// the Gate Array's 1 MHz clock, puts them on the PSG's pins, lets the PSG act if a pin
    /// moved, and gives port A what is on the bus. With the same inputs as the time before,
    /// and that time having left them as it found them, it sets every pin to the level it has:
    /// nothing moves, and the PSG, which acts on a pin that moved, does not act.
    ///
    /// The inputs move with an I/O cycle (the PPI is written or read), with the clock, and
    /// from the host between two instructions (a key, a state restored: each instruction
    /// starts from the pins as they are, see `psg_bus_as_the_host_left_it`). On a CPC+ the ASIC drives the
    /// PSG too, and a device on the joystick port answers by the time: the tick's way then.
    #[inline(always)]
    fn sync_psg_when_due(&mut self, io_cycle: bool) {
        if !V::IS_PLUS
            && !io_cycle
            && self.psg_bus.settled
            && self.joystick_port.is_none()
            && self.video.ga_cclk() == self.psg.get_pin(PsgPin::CLOCK)
        {
            debug_assert_eq!(self.psg_bus.inputs, self.psg_bus_inputs(), "the PSG's bus moved");
            return;
        }
        self.sync_psg();
        let inputs = self.psg_bus_inputs();
        self.psg_bus.settled = !io_cycle && inputs == self.psg_bus.inputs;
        self.psg_bus.inputs = inputs;
    }

    /// As an instruction starts: whether `sync_psg` would leave the machine as it is, worked
    /// out from the pins themselves and not from what the stepper remembers (the host may have
    /// pressed a key, restored a state, written a register since the last instruction).
    ///
    /// It would when every pin it sets has its level already (the keyboard's line on the PSG's
    /// port A, BDIR, BC1 and the clock, the bus on DA0-DA7), no pin of the PSG waits to be
    /// acted on, and the PPI's port A has what the bus gives it. While the PSG drives the bus
    /// (a register is being read) the answer is no: the tick's way, until it settles.
    #[inline]
    fn psg_bus_as_the_host_left_it(&mut self) {
        let inputs = self.psg_bus_inputs();
        let (port_c, driven, bus, line) = inputs;
        let psg = &self.psg;
        self.psg_bus.inputs = inputs;
        self.psg_bus.settled = !psg.any_pin_changed()
            && psg.driven_byte(PsgPin::DA0).is_none()
            && psg.byte_on_pins(PsgPin::IOA0) == line
            && psg.get_pin(PsgPin::BDIR) == (port_c & 1 << 7 != 0)
            && psg.get_pin(PsgPin::BC1) == (port_c & 1 << 6 != 0)
            && psg.byte_on_pins(PsgPin::DA0) == driven.unwrap_or(bus)
            && bus == driven.unwrap_or(0xff);
    }
}

/// The inputs of the PSG's bus the last time `sync_psg` ran under the stepper, and whether it
/// left them as it found them (it then does nothing until one moves).
#[derive(Debug, Clone, Copy, Default)]
pub(super) struct PsgBus {
    inputs: (u8, Option<u8>, u8, u8),
    settled: bool,
}
