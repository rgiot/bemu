use std::marker::PhantomData;

use bemu_base::chip::*;

#[allow(non_camel_case_types)]
#[derive(Copy, Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
#[repr(u64)]
pub enum PpiPin {
    // Input
    D0 = 1 << 0,
    D1 = 1 << 1,
    D2 = 1 << 2,
    D3 = 1 << 3,
    D4 = 1 << 4,
    D5 = 1 << 5,
    D6 = 1 << 6,
    D7 = 1 << 7,

    Neg_CS = 1 << 8,
    InA1 = 1 << 9,
    InA0 = 1 << 10,
    Neg_RD = 1 << 11,
    Neg_WR = 1 << 12,

    B0 = 1 << 13, // VSYNC
    B1 = 1 << 14,
    B2 = 1 << 15,
    B3 = 1 << 16,
    B4 = 1 << 17,
    B5 = 1 << 18,
    B6 = 1 << 19,
    B7 = 1 << 20,

    // Output
    C0 = 1 << 30,
    C1 = 1 << 31,
    C2 = 1 << 32,
    C3 = 1 << 33,
    C4 = 1 << 34,
    C5 = 1 << 35,
    C6 = 1 << 36,
    C7 = 1 << 37,

    A0 = 1 << 40,
    A1 = 1 << 41,
    A2 = 1 << 42,
    A3 = 1 << 43,
    A4 = 1 << 44,
    A5 = 1 << 45,
    A6 = 1 << 46,
    A7 = 1 << 47,
}

impl From<PpiPin> for u64 {
    fn from(val: PpiPin) -> Self {
        val as u64
    }
}

impl From<&PpiPin> for u64 {
    fn from(val: &PpiPin) -> Self {
        *val as u64
    }
}

const PPI_PIN_DATA_BUS: [PpiPin; 8] = [
    PpiPin::D7,
    PpiPin::D6,
    PpiPin::D5,
    PpiPin::D4,
    PpiPin::D3,
    PpiPin::D2,
    PpiPin::D1,
    PpiPin::D0,
];

#[cfg(test)]
const PPI_PIN_DATA_A_BUS: [PpiPin; 8] = [
    PpiPin::A7,
    PpiPin::A6,
    PpiPin::A5,
    PpiPin::A4,
    PpiPin::A3,
    PpiPin::A2,
    PpiPin::A1,
    PpiPin::A0,
];

#[cfg(test)]
const PPI_PIN_DATA_B_BUS: [PpiPin; 8] = [
    PpiPin::B7,
    PpiPin::B6,
    PpiPin::B5,
    PpiPin::B4,
    PpiPin::B3,
    PpiPin::B2,
    PpiPin::B1,
    PpiPin::B0, // vsync
];

const PPI_BRAND_PIN: [PpiPin; 3] = [PpiPin::B3, PpiPin::B2, PpiPin::B1];

#[cfg(test)]
const PPI_PIN_DATA_C_BUS: [PpiPin; 8] = [
    PpiPin::C7,
    PpiPin::C6,
    PpiPin::C5,
    PpiPin::C4,
    PpiPin::C3,
    PpiPin::C2,
    PpiPin::C1,
    PpiPin::C0,
];

/// What port C's pins read as inputs on a CPC (a 6128, types 1 and 2: Kevin Thacker's acid test
/// notes "2f all the time"): the 74LS145 keyboard decoder's TTL inputs float high on bits 0-3,
/// the cassette write line on bit 5; the motor relay (bit 4) and the AY's BDIR/BC1 stay low.
const PORT_C_FLOATING: u8 = 0x2f;

#[derive(PartialEq, Clone, Copy, Default, serde::Serialize, serde::Deserialize)]
pub(crate) enum PpiMode {
    #[default]
    Mode0,
    Mode1,
    Mode2,
}

#[derive(PartialEq, Default, serde::Serialize, serde::Deserialize)]
pub(crate) enum PpiDirection {
    Input,
    #[default]
    Output,
}

/// The brand displayed by firmware
#[repr(u8)]
#[derive(Copy, Clone, Default, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum Brand {
    Lsp = 0,
    Triumph = 1,
    Saisho = 2,
    Solavox = 3,
    Awa = 4,
    Schneider = 5,
    Orion = 6,
    #[default]
    Amstrad = 7,
}

#[derive(Copy, Clone, serde::Serialize, serde::Deserialize)]
#[repr(u8)]
#[derive(Default)]
pub(crate) enum ScreenRefresh {
    #[default]
    FiftyHz = 1,
    // the jumper of the 60 Hz machines: no model of bemu is one yet
    #[allow(dead_code)]
    SixtyHz = 0,
}

/// Which PPI the board has: the CPC's Intel 8255 ([`I8255`]), or the clone inside the CPC+'s
/// ASIC ([`AsicPpi`]), which differs from it, bugs included. Each kind's behaviour is fixed at
/// compile time: a board's PPI is `Ppi<K>` for its kind.
pub trait PpiKind: 'static {
    /// The kind's name, for a debugger.
    const NAME: &'static str;
    /// A mode set (a control word with bit 7 set) clears the output latches, as an 8255 does.
    ///
    /// The ASIC's clone keeps them, port C included. The CPC's firmware, and many programs,
    /// select the PSG's register 14 (`OUT &F4,&0E` then `OUT &F6,&C0`, latch an address) and
    /// set port A as an input at once (`OUT &F7,&92`), counting on that mode set to put the PSG
    /// back to inactive (port C = 0). On a CPC+ the PSG stays in "latch an address" with the
    /// bus floating high: it latches &FF, no register, and reads of the keyboard (register 14)
    /// return nothing. The keyboard freezes (Barbarian, Super Cycle, Tornado Low Level), the
    /// VU meters of some demos stay still; the fixed versions write &00 to port C before the
    /// mode set. The CRTC detection programs also read port C back to tell a CPC+ so.
    const MODE_SET_CLEARS_LATCHES: bool;
    /// Port C's pins follow its two halves' directions, and a direct write reaches only the
    /// bits of the halves in mode 0, as on an 8255. The ASIC's clone drives all of port C, and
    /// takes a write of all its bits.
    const PORT_C_FOLLOWS_MODES: bool;
    /// A read of port B set as an output gives its output latch, as on an 8255 (OffseT's
    /// TestCRTC writes a value to it and reads it back). The ASIC's clone reads its inputs.
    const READS_PORT_B_LATCH: bool;
    /// What a read of the control register puts on the bus. An 8255 leaves the bus alone
    /// ("illegal").
    fn control_read(port_a_is_output: bool) -> Option<u8>;
}

/// The CPC's PPI: an Intel 8255 (or a second source).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct I8255;

impl PpiKind for I8255 {
    const NAME: &'static str = "8255";
    const MODE_SET_CLEARS_LATCHES: bool = true;
    const PORT_C_FOLLOWS_MODES: bool = true;
    const READS_PORT_B_LATCH: bool = true;
    fn control_read(_port_a_is_output: bool) -> Option<u8> {
        None
    }
}

/// The PPI inside the CPC+'s ASIC: a clone of the 8255 with its own behaviour (see the
/// constants of [`PpiKind`]).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct AsicPpi;

impl PpiKind for AsicPpi {
    const NAME: &'static str = "ASIC's PPI";
    const MODE_SET_CLEARS_LATCHES: bool = false;
    const PORT_C_FOLLOWS_MODES: bool = false;
    const READS_PORT_B_LATCH: bool = false;
    /// &00 while port A is an output, &FF while it is an input, whatever was written to the
    /// control register since (Kevin Thacker's acid test "ppi control r/w": the bit set/resets
    /// that follow a mode set leave what it reads as it was. His older "Extra CPC Plus Hardware
    /// Information" gives &FF after them, without saying how port A was).
    fn control_read(port_a_is_output: bool) -> Option<u8> {
        Some(if port_a_is_output { 0x00 } else { 0xff })
    }
}

/// What outside the board (a debugger, a snapshot, a test) sees of the PPI, whatever its kind.
pub trait PpiState {
    /// The kind's name (see [`PpiKind::NAME`]).
    fn kind_name(&self) -> &'static str;
    fn pin(&self, pin: PpiPin) -> bool;
    fn brand(&self) -> Brand;
    fn set_brand(&mut self, brand: Brand);
    fn control_word(&self) -> u8;
    fn port_a_is_output(&self) -> bool;
    fn port_a_latch(&self) -> u8;
    fn get_data_a_from_pins(&self) -> u8;
    fn get_data_b_from_pins(&self) -> u8;
    fn get_data_c_from_pins(&self) -> u8;
    /// Restore a snapshot's PPI (see [`Ppi::restore`]).
    fn restore(&mut self, control: u8, port_a: u8, port_c: u8);
    /// What the CPU reads from the port `port` (0: A, 1: B, 2: C, 3: control), as an `IN`
    /// selecting the chip would.
    fn cpu_read(&mut self, port: u8) -> u8;
}

#[derive(serde::Serialize, serde::Deserialize)]
#[serde(bound = "")]
pub struct Ppi<K: PpiKind = I8255> {
    pins: PinsBuffer,
    brand: Brand,
    refresh: ScreenRefresh,

    mode_a: PpiMode,
    mode_b: PpiMode,
    mode_c_lower: PpiMode,
    mode_c_upper: PpiMode,

    direction_a: PpiDirection,
    /// What the CPU last wrote to port A (the output latch): it drives the pins only when port A is
    /// an output, and the PSG reading the shared bus must not overwrite it
    port_a_latch: u8,
    /// Port C's output latch: a write reaches the pins of its output nibbles only.
    port_c_latch: u8,
    direction_b: PpiDirection,
    /// What the CPU last wrote to port B: its pins are the CPC's signals (VSYNC, the jumpers...),
    /// never driven, but a real 8255 reads this latch back while port B is an output (OffseT's
    /// TestCRTC tells the CPC+'s ASIC, which reads its inputs, from it so).
    port_b_latch: u8,
    direction_c_lower: PpiDirection,
    direction_c_upper: PpiDirection,

    #[serde(skip)]
    kind: PhantomData<K>,
}

impl<K: PpiKind> Default for Ppi<K> {
    fn default() -> Self {
        let mut ppi = Self {
            pins: Default::default(),
            brand: Brand::default(),
            refresh: Default::default(),

            mode_a: Default::default(),
            mode_b: Default::default(),
            mode_c_lower: Default::default(),
            mode_c_upper: Default::default(),

            direction_a: Default::default(),
            port_a_latch: 0,
            port_c_latch: 0,
            direction_b: PpiDirection::Input, // no idea if it is the best choice, but it allows to directly test vsync
            port_b_latch: 0,
            direction_c_lower: Default::default(),
            direction_c_upper: Default::default(),
            kind: PhantomData,
        };
        ppi.reset();
        ppi
    }
}

impl<K: PpiKind> Ppi<K> {
    /// The same PPI as one of another kind (the board moves to another machine: the CPC+'s
    /// ASIC, or back), its latches and pins kept.
    pub fn into_kind<L: PpiKind>(self) -> Ppi<L> {
        let Ppi {
            pins,
            brand,
            refresh,
            mode_a,
            mode_b,
            mode_c_lower,
            mode_c_upper,
            direction_a,
            port_a_latch,
            port_c_latch,
            direction_b,
            port_b_latch,
            direction_c_lower,
            direction_c_upper,
            kind: _,
        } = self;
        Ppi {
            pins,
            brand,
            refresh,
            mode_a,
            mode_b,
            mode_c_lower,
            mode_c_upper,
            direction_a,
            port_a_latch,
            port_c_latch,
            direction_b,
            port_b_latch,
            direction_c_lower,
            direction_c_upper,
            kind: PhantomData,
        }
    }

    pub(crate) fn is_port_a_addressed(&self) -> bool {
        !self.get_pin(PpiPin::InA1) && !self.get_pin(PpiPin::InA0)
    }

    pub fn is_port_b_addressed(&self) -> bool {
        !self.get_pin(PpiPin::InA1) && self.get_pin(PpiPin::InA0)
    }

    pub(crate) fn is_port_c_addressed(&self) -> bool {
        self.get_pin(PpiPin::InA1) && !self.get_pin(PpiPin::InA0)
    }

    pub(crate) fn is_control_addressed(&self) -> bool {
        self.get_pin(PpiPin::InA1) && self.get_pin(PpiPin::InA0)
    }

    /// The CPC's RESET line on the 8255: every port an input in mode 0, the latches cleared (the
    /// tape motor, the PSG's control and the keyboard row all released). The hardwired port B
    /// bits (the brand, 50/60 Hz) stay.
    pub fn reset_line(&mut self) {
        let (brand, refresh) = (self.brand, self.refresh);
        *self = Self::default();
        self.brand = brand;
        self.refresh = refresh;
        self.drive_hardwired_port_b_bits();
    }

    /// Set which manufacturer's name the firmware reads back from port B
    /// bits 1-3 (and therefore which one appears in the boot banner).
    pub fn brand(&self) -> Brand {
        self.brand
    }

    pub fn set_brand(&mut self, brand: Brand) {
        self.brand = brand;
        self.drive_hardwired_port_b_bits();
    }

    /// (Re-)assert the port B bits that are hardwired to external signals
    /// rather than driven by the CPU: B1-B3 (manufacturer jumpers), B4
    /// (screen refresh rate strap) and B6, the printer's BUSY, which reads 1
    /// with no printer to pull it down (a Digiblaster only uses the data
    /// lines): Shaker A4 prints port B as #5E/#5F on a real 6128 and on a
    /// CRTC 4 machine, where we read #1E/#1F. Must be called after anything
    /// that clears port B's pins, since those pins are never CPU outputs here.
    fn drive_hardwired_port_b_bits(&mut self) {
        self.set_value_in_pins(self.brand as u8, &PPI_BRAND_PIN);
        self.set_pin(PpiPin::B4, self.refresh as u8 != 0);
        self.set_pin(PpiPin::B6, true);
    }

    /// Whether port A is an output (the debugger shows it; the board reads
    /// [`Ppi::port_a_driven`]).
    pub fn port_a_is_output(&self) -> bool {
        self.direction_a == PpiDirection::Output
    }

    /// What port A's pins drive on the data bus shared with the PSG: the byte the CPU last
    /// wrote while the port is an output, nothing (high impedance) while it is an input.
    pub fn port_a_driven(&self) -> Option<u8> {
        self.drives(PpiPin::A0).then_some(self.port_a_latch)
    }

    /// The control word that set the ports' modes and directions (the inverse of a mode set).
    pub fn control_word(&self) -> u8 {
        let input = |direction: &PpiDirection| u8::from(*direction == PpiDirection::Input);
        let mode_a = match self.mode_a {
            PpiMode::Mode0 => 0,
            PpiMode::Mode1 => 1,
            PpiMode::Mode2 => 2,
        };
        0x80 | mode_a << 5
            | input(&self.direction_a) << 4
            | input(&self.direction_c_upper) << 3
            | u8::from(self.mode_b == PpiMode::Mode1) << 2
            | input(&self.direction_b) << 1
            | input(&self.direction_c_lower)
    }

    /// Restore a snapshot's PPI: the control word's modes and directions (without the clearing
    /// of a mode set), port A's output latch and port C.
    pub fn restore(&mut self, control: u8, port_a: u8, port_c: u8) {
        self.set_control_configuration(control | 0x80);
        self.port_a_latch = port_a;
        if self.port_a_is_output() {
            self.set_data_a_on_pins(port_a);
        }
        self.port_c_latch = port_c;
        // (the nibbles that are inputs float)
        self.drive_port_c();
    }

    /// The pins of port C its output nibbles drive (a real 8255: the CPC+'s ASIC drives them
    /// all).
    fn port_c_output_mask(&self) -> u8 {
        if !K::PORT_C_FOLLOWS_MODES {
            return 0xff;
        }
        let upper = if self.direction_c_upper == PpiDirection::Output {
            0xf0
        } else {
            0
        };
        let lower = if self.direction_c_lower == PpiDirection::Output {
            0x0f
        } else {
            0
        };
        upper | lower
    }

    /// The bits of port C a direct write reaches (a real 8255): the groups in mode 0 only, the
    /// others going through bit set/reset (Kevin Thacker's acid test "mode 1: port A mode 1 ...,
    /// port C bits output": "this write only effects 2,1,0").
    fn port_c_writable_mask(&self) -> u8 {
        if !K::PORT_C_FOLLOWS_MODES {
            return 0xff;
        }
        let upper = if self.mode_a == PpiMode::Mode0 {
            0xf8
        } else {
            0
        };
        let lower = if self.mode_b == PpiMode::Mode0 {
            0x07
        } else {
            0
        };
        upper | lower
    }

    /// Port C's pins from its latch: the output nibbles drive it, the input ones float to what
    /// the CPC's wiring pulls them to.
    fn drive_port_c(&mut self) {
        let mask = self.port_c_output_mask();
        self.set_data_c_on_pins(self.port_c_latch & mask | PORT_C_FLOATING & !mask);
    }

    /// The port A output latch (what the CPU last wrote), for a snapshot (the board reads
    /// [`Ppi::port_a_driven`]).
    pub fn port_a_latch(&self) -> u8 {
        self.port_a_latch
    }

    /// Port A's pins take the data bus's level (the PSG, whose data bus *is* port A on real
    /// hardware - see `psg.rs`, the PPI's own drive, or both fighting). `Motherboard` calls this
    /// right after a PSG bus cycle so the byte is already sitting on port A by the time the
    /// CPU's `IN A,(C)` reaches `execute_tick()`.
    pub fn set_port_a_input(&mut self, value: u8) {
        self.set_data_a_on_pins(value);
    }
}

impl<K: PpiKind> Ppi<K> {
    // (a port's eight pins are in a row, as the data bus's: one mask each, the board reads ports
    // A and C on every tick)
    #[inline(always)]
    fn set_data_a_on_pins(&mut self, value: u8) {
        self.set_byte_on_pins(PpiPin::A0, value)
    }
    #[inline(always)]
    pub fn get_data_a_from_pins(&self) -> u8 {
        self.byte_on_pins(PpiPin::A0)
    }

    #[inline(always)]
    pub fn get_data_b_from_pins(&self) -> u8 {
        self.byte_on_pins(PpiPin::B0)
    }

    #[inline(always)]
    fn set_data_c_on_pins(&mut self, value: u8) {
        self.set_byte_on_pins(PpiPin::C0, value)
    }
    #[inline(always)]
    pub fn get_data_c_from_pins(&self) -> u8 {
        self.byte_on_pins(PpiPin::C0)
    }
}

impl<K: PpiKind> Ppi<K> {
    fn set_control_configuration(&mut self, byte: u8) {
        self.direction_c_lower = if byte & 1 << 0 != 0 {
            PpiDirection::Input
        } else {
            PpiDirection::Output
        };

        self.direction_b = if byte & 1 << 1 != 0 {
            PpiDirection::Input
        } else {
            PpiDirection::Output
        };

        let mode = if byte & 1 << 2 != 0 {
            PpiMode::Mode1
        } else {
            PpiMode::Mode0
        };
        self.mode_b = mode;
        self.mode_c_lower = mode;

        self.direction_c_upper = if byte & 1 << 3 != 0 {
            PpiDirection::Input
        } else {
            PpiDirection::Output
        };

        self.direction_a = if byte & 1 << 4 != 0 {
            PpiDirection::Input
        } else {
            PpiDirection::Output
        };

        let mode = match (byte & 1 << 6 != 0, byte & 1 << 5 != 0) {
            (false, false) => PpiMode::Mode0,
            (false, true) => PpiMode::Mode1,
            (true, false) => PpiMode::Mode2,
            (true, true) => PpiMode::Mode0,
        };
        self.mode_a = mode;
        self.mode_c_upper = mode;
    }
}

impl<K: PpiKind> Chip for Ppi<K> {
    type PinType = PpiPin;

    /// D0-D7 while the CPU reads it; port A while an output (port A's pins then keep the
    /// bus fight's level with the PSG, see [`Ppi::set_port_a_input`]: the byte it drives is its
    /// latch, [`Ppi::port_a_driven`]); ports B and C (B is wired as inputs on a CPC, which only
    /// reads its pins).
    #[inline(always)]
    fn driven_pins(&self) -> u64 {
        const D: u64 = 0xff;
        const A: u64 = 0xff << 40;
        let reading = !self.get_pin(PpiPin::Neg_CS) && !self.get_pin(PpiPin::Neg_RD);
        !(D | A) | if reading { D } else { 0 } | if self.port_a_is_output() { A } else { 0 }
    }

    fn must_execute_tick(&self) -> bool {
        !self.get_pin(PpiPin::Neg_CS)
            & (!self.get_pin(PpiPin::Neg_RD) | !self.get_pin(PpiPin::Neg_WR))
    }

    fn execute_tick(&mut self) {
        //  dbg!(self.is_port_a_addressed() , self.is_port_b_addressed() , self.is_port_c_addressed());
        if self.is_port_a_addressed() {
            // Same reasoning as Port C below: a plain write/read of Port
            // A's *own* address always hits its output latch/pins
            // verbatim regardless of `mode_a` - Mode 1/2 only changes what
            // Port C's handshake bits do, never whether a direct Port A
            // access reaches the latch. Gating this on `mode_a ==
            // PpiMode::Mode0` incorrectly sent any Port A write made while
            // Group A was in Mode 1/2 (e.g. the CPC Booster communication
            // probe HBL.DSK's `DS_PRIVATE_CPCBOOSTER_INIT_COMMUNICATION`
            // runs during its "AMSDOS leaving" sequence, which uses
            // strobed I/O on Port A) into the `unimplemented!()` catch-all
            // below instead of actually writing the byte.
            if !self.get_pin(PpiPin::Neg_WR) {
                // Writing to an input-configured port still updates the
                // internal output latch on a real 8255 (it just isn't
                // driven onto the external pins) - see the read-side
                // comment just below for why this doesn't need
                // `direction_a` either.
                let byte = self.get_data_from_pins();
                self.port_a_latch = byte;
                if self.port_a_is_output() {
                    self.set_data_a_on_pins(byte);
                }
            } else if !self.get_pin(PpiPin::Neg_RD) {
                // Reading an input-configured port returns the live input
                // pins; reading an output-configured one returns the
                // output latch (last written value) - on the real 8255,
                // both are valid, so this doesn't need `direction_a` at all.
                let byte = self.get_data_a_from_pins();
                self.set_data_on_pins(byte);
            } else {
                unimplemented!()
            }
        } else if self.is_port_b_addressed() {
            if !self.get_pin(PpiPin::Neg_WR) {
                // Unlike port A/C, port B's pins (B0=VSYNC, B1-B3=brand,
                // B4=refresh rate) are hardwired to real external signals on
                // the real board - not a CPU-driven latch the chip can
                // actually drive out. Amstrad simply never wired an output
                // path from the 8255 onto these pins, so it doesn't matter
                // what mode/direction the CPU has configured Group B for
                // (real firmware always leaves it Mode 0/Input, but nothing
                // stops a program from doing otherwise, e.g. a demo
                // reconfiguring Group B to Mode 1/Output for an unrelated
                // effect): a write here is a genuine no-op on real hardware
                // regardless, since there's nothing for it to reach.
                // Silently discarding the byte is correct; overwriting
                // B0-B7 the way port A/C's write does would corrupt VSYNC/
                // brand/refresh with whatever the CPU happened to write.
                // Only the 8255's latch takes it (read back below).
                self.port_b_latch = self.get_data_from_pins();
            } else if !self.get_pin(PpiPin::Neg_RD)
                && self.direction_b == PpiDirection::Output
                && K::READS_PORT_B_LATCH
            {
                // A real 8255 reads an output port's latch: TestCRTC writes a value to port B set
                // as an output and reads it back; the CPC+'s ASIC (below) reads its inputs.
                self.set_data_on_pins(self.port_b_latch);
            } else if !self.get_pin(PpiPin::Neg_RD) {
                // Same reasoning as the write side, mirrored: reading
                // always returns the live hardwired pins, regardless of
                // Group B's configured mode/direction - there is no output
                // latch on the real board it could ever read back instead.
                // (This used to be gated on `self.mode_b ==
                // PpiMode::Mode0`, which silently fell through to whatever
                // was last left on the data bus - usually the low byte of
                // the port address itself, from an earlier access - the
                // moment a program touched Group B's mode for any other
                // purpose, e.g. a demo using Mode 2 on Group A for a
                // printer-port effect and picking Mode 1 for Group B along
                // the way even though it makes no electrical difference:
                // the standard firmware `wait_vsync` polling loop would
                // then spin forever, never once seeing VSYNC change.)
                let byte = self.get_data_b_from_pins();
                self.set_data_on_pins(byte);

                assert_eq!(byte, self.get_data_from_pins());
            } else {
                unimplemented!()
            }
        } else if self.is_port_c_addressed() {
            // Unlike the branch dispatch itself (which real Mode 1/2 wiring
            // does change - see the port A/B comments), a plain write/read
            // of Port C's *own* address always hits its output latch/pins
            // verbatim, whatever mode Group B/C_lower or Group A/C_upper is
            // configured for (datasheet confirms, below) - so this doesn't
            // need `mode_c_lower`/`mode_c_upper` gating it like the
            // `is_control_addressed` dispatch below does. Getting this
            // wrong previously sent any Port C write made while Group
            // C_lower was still in Mode 1 (e.g. left there since boot/an
            // earlier effect) into the Bit-Set/Reset branch below instead,
            // silently dropping the intended byte - reproduced via
            // HBL.DSK's own firmware keyboard-scan routine (0x0883+)
            // writing the PSG's LatchAddress(14) control byte to Port C
            // right before Group C_lower got reset to Mode 0 a few
            // instructions later: the byte never landed, the PSG kept
            // whatever register a completely unrelated earlier write had
            // selected, and the scan read back stale PSG data instead of
            // the keyboard matrix, which HBL's own checksum self-test
            // (correctly) treated as a hardware fault and cold-reset on.
            if !self.get_pin(PpiPin::Neg_WR) {
                // the latch takes it, only the output nibbles' pins follow (Kevin Thacker's acid
                // test "mode 0: port c read": port C set as an input reads the same after writes)
                let byte = self.get_data_from_pins();
                let writable = self.port_c_writable_mask();
                self.port_c_latch = self.port_c_latch & !writable | byte & writable;
                self.drive_port_c();
            } else if !self.get_pin(PpiPin::Neg_RD) {
                // See the port A comment: valid regardless of
                // direction_c_lower/direction_c_upper - e.g. the Madram/
                // AmsLive CRTC-type detection deliberately reads Port C
                // right after configuring it as Output, to check whether
                // the mode-set write cleared its output latch to 0 (real
                // PPI) or not (CPC+'s buggy PPI clone).
                let byte = self.get_data_c_from_pins();
                self.set_data_on_pins(byte);
            } else {
                unimplemented!()
            }
        } else if self.is_control_addressed() && !self.get_pin(PpiPin::Neg_RD) {
            // Reading the control register: "illegal" on an 8255, which leaves the bus alone (see
            // `PpiKind::control_read`)
            if let Some(byte) = K::control_read(self.port_a_is_output()) {
                self.set_data_on_pins(byte);
            }
        } else if self.is_control_addressed() {
            // Per the datasheet's "Bit Set/Reset Function" section (e.g.
            // `doc/ppi.82c55a.oki.pdf`): writes to the control register's
            // own address are mode-set commands when D7=1, and Bit-Set/
            // Reset commands (set or clear exactly one Port C output bit,
            // D3-D1 select which, D0 is the new value) when D7=0. This is
            // the *only* real access path to Bit-Set/Reset - it has
            // nothing to do with which mode Port C's own address write
            // dispatch above is in.
            let byte = self.get_data_from_pins();
            if byte & (1 << 7) != 0 {
                self.set_control_configuration(byte);

                // (see `PpiKind::MODE_SET_CLEARS_LATCHES`: the CPC+'s ASIC keeps them)
                if K::MODE_SET_CLEARS_LATCHES {
                    self.port_a_latch = 0;
                    self.port_b_latch = 0;
                    self.set_data_a_on_pins(0);
                    // Real 8255 hardware clears port B's output latch to 0 on a
                    // mode-set write, but in this emulator B0/B1-B3/B4 aren't CPU
                    // output latches - they're hardwired to VSYNC, the manufacturer
                    // jumpers and the refresh-rate strap. Zeroing them here would
                    // wipe out the brand the firmware is about to read back.
                    self.drive_hardwired_port_b_bits();
                    self.port_c_latch = 0;
                    self.drive_port_c();
                }
            } else {
                let bit = byte & 1 << 0 != 0;
                let pin = [
                    PpiPin::C0,
                    PpiPin::C1,
                    PpiPin::C2,
                    PpiPin::C3,
                    PpiPin::C4,
                    PpiPin::C5,
                    PpiPin::C6,
                    PpiPin::C7,
                ][((byte & 0b1110) >> 1) as usize];
                let mask = 1 << ((byte & 0b1110) >> 1);
                self.port_c_latch = if bit {
                    self.port_c_latch | mask
                } else {
                    self.port_c_latch & !mask
                };
                if self.port_c_output_mask() & mask != 0 {
                    self.set_pin(pin, bit)
                }
            }
        } else {
            unimplemented!()
        }
    }

    /// The buffer that encodes the current state of the pin (previous, current) (writeable)
    #[inline(always)]
    fn pins_buffer_mut(&mut self) -> &mut PinsBuffer {
        &mut self.pins
    }
    /// The buffer that encodes the current state of the pin (previous, current) (readable)
    #[inline(always)]
    fn pins_buffer(&self) -> &PinsBuffer {
        &self.pins
    }

    /// Reset pins and counter
    fn reset(&mut self) {
        self.pins = Default::default();

        self.drive_hardwired_port_b_bits();
    }
}

impl<K: PpiKind> DataChip for Ppi<K> {
    /// Returns the ordered list of pins that contains the data
    fn pins_data() -> &'static [Self::PinType; 8] {
        &PPI_PIN_DATA_BUS
    }
}

impl<K: PpiKind> ReadDataChip for Ppi<K> {
    #[inline(always)]
    fn get_data_from_pins(&self) -> u8 {
        self.byte_on_pins(PpiPin::D0)
    }
}
impl<K: PpiKind> WriteDataChip for Ppi<K> {
    #[inline(always)]
    fn set_data_on_pins(&mut self, byte: u8) {
        self.set_byte_on_pins(PpiPin::D0, byte)
    }
}

impl<K: PpiKind> Activable for Ppi<K> {
    fn clock_pin() -> Self::PinType {
        PpiPin::Neg_CS
    }

    fn activated_at_up_front() -> bool {
        false
    }
}

impl<K: PpiKind> PpiState for Ppi<K> {
    fn kind_name(&self) -> &'static str {
        K::NAME
    }
    fn pin(&self, pin: PpiPin) -> bool {
        self.get_pin(pin)
    }
    fn brand(&self) -> Brand {
        Ppi::brand(self)
    }
    fn set_brand(&mut self, brand: Brand) {
        Ppi::set_brand(self, brand)
    }
    fn control_word(&self) -> u8 {
        Ppi::control_word(self)
    }
    fn port_a_is_output(&self) -> bool {
        Ppi::port_a_is_output(self)
    }
    fn port_a_latch(&self) -> u8 {
        Ppi::port_a_latch(self)
    }
    fn get_data_a_from_pins(&self) -> u8 {
        Ppi::get_data_a_from_pins(self)
    }
    fn get_data_b_from_pins(&self) -> u8 {
        Ppi::get_data_b_from_pins(self)
    }
    fn get_data_c_from_pins(&self) -> u8 {
        Ppi::get_data_c_from_pins(self)
    }
    fn restore(&mut self, control: u8, port_a: u8, port_c: u8) {
        Ppi::restore(self, control, port_a, port_c)
    }
    fn cpu_read(&mut self, port: u8) -> u8 {
        self.off(PpiPin::Neg_CS);
        self.on(PpiPin::Neg_WR);
        self.off(PpiPin::Neg_RD);
        self.set_pin(PpiPin::InA0, port & 1 != 0);
        self.set_pin(PpiPin::InA1, port & 2 != 0);
        self.execute_tick();
        let byte = self.get_data_from_pins();
        self.on(PpiPin::Neg_RD);
        self.on(PpiPin::Neg_CS);
        byte
    }
}

#[cfg(test)]
mod test {
    use super::*;

    /// The ports and the data bus written and read in one operation are the pins the generic,
    /// pin by pin helpers give, the other pins kept.
    #[test]
    fn ports_in_one_operation() {
        const PORT_B: u64 = 0xff << 13;
        for others in [0, !0_u64] {
            let mut ppi = Ppi::<I8255>::default();
            let mut generic = Ppi::<I8255>::default();
            for byte in 0..=u8::MAX {
                ppi.pins_buffer_mut().1 = others;
                generic.pins_buffer_mut().1 = others;
                ppi.set_data_a_on_pins(byte);
                generic.set_value_in_pins(byte, &PPI_PIN_DATA_A_BUS);
                ppi.set_data_c_on_pins(!byte);
                generic.set_value_in_pins(!byte, &PPI_PIN_DATA_C_BUS);
                ppi.set_data_on_pins(byte ^ 0x5a);
                generic.set_value_in_pins(byte ^ 0x5a, &PPI_PIN_DATA_BUS);
                // (port B is only read: the same pins on both)
                generic.set_value_in_pins(byte ^ 0xc3, &PPI_PIN_DATA_B_BUS);
                ppi.pins_buffer_mut().1 =
                    ppi.pins_buffer().1 & !PORT_B | generic.pins_buffer().1 & PORT_B;
                assert_eq!(ppi.pins_buffer().1, generic.pins_buffer().1);
                assert_eq!(ppi.get_data_a_from_pins(), byte);
                assert_eq!(ppi.get_data_b_from_pins(), byte ^ 0xc3);
                assert_eq!(ppi.get_data_c_from_pins(), !byte);
                assert_eq!(ppi.get_data_from_pins(), byte ^ 0x5a);
                assert_eq!(generic.get_8bit_value_from_pins(&PPI_PIN_DATA_A_BUS), byte);
                assert_eq!(generic.get_8bit_value_from_pins(&PPI_PIN_DATA_B_BUS), byte ^ 0xc3);
                assert_eq!(generic.get_8bit_value_from_pins(&PPI_PIN_DATA_C_BUS), !byte);
                assert_eq!(generic.get_8bit_value_from_pins(&PPI_PIN_DATA_BUS), byte ^ 0x5a);
            }
        }
    }
}
