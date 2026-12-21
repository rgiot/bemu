//! The Amstrad Gate Array 40010 as its schematic draws it: every flip-flop, latch and counter of
//! Gerald's reverse engineering of the die (`doc/40010-simplified_V03.pdf`, sheet and gate numbers
//! are quoted along the code), stepped at 16 MHz and talking through its pins only.
//!
//! The sequencer's sixteen states are numbered as the periods of Gerald's measured chronogram
//! (`doc/gerald/GA_Timings.png`): RAS rises on period 0. On that scale:
//!
//! | signal            | high during periods                     |
//! |-------------------|-----------------------------------------|
//! | PHI (Z80 clock)   | 1-2, 5-6, 9-10, 13-14                   |
//! | CCLK              | 6-10                                    |
//! | /CPU              | 0-9                                     |
//! | READY             | 12.5-16.5                               |
//! | /RAS              | 0-1, 10-11                              |
//! | /CAS              | 1-3.5, 6-7.5, 11-13.5                   |
//!
//! A video byte is latched when /CAS rises on periods 6 and 11, loaded in the shift register on
//! periods 8 and 0, and its first pixel is on the RGB pins on periods 10 and 2.
//!
//! How time is cut: the pins are given once per period ([`Ga::pins`]: what moved since the
//! period before, the asynchronous parts of the chip react at once), then the clock runs one
//! period ([`Ga::clock`]: the rising edge every flip-flop takes, then the falling edge that
//! READY and /CASAD take half a period later).
//!
//! Not drawn here: the RESET pin (it only presets the border, the ROM bits and the mode).
//!
//! The schematic is the 40010's. The other Gate Arrays (the 40007 and 40008, and those inside
//! the ASICs of the cost-down CPC and of the CPC+) are this chip with a [`GaVariant`]: each hook
//! a variant changes is FITTED, not drawn on the schematic, and says where its value comes from.

use std::marker::PhantomData;

/// What a Gate Array changes to the 40010 of the schematic (FITTED: none of it is drawn).
pub trait GaVariant:
    Clone + Copy + Default + std::fmt::Debug + PartialEq + Eq + Send + Sync + 'static
{
    /// The mode is taken a fall of CCLK after the monitor's HSYNC ended, or when the HSYNC ends
    /// if sooner, not when the monitor's HSYNC ends: the ASICs of the CPC+ and of the cost-down
    /// CPC (CRTC 3 and 4) take it a microsecond later than the 40010 (Shaker AE on those
    /// machines has the write of "marker 08" still taken, see `ASIC_MODE_LATCH_CAP_TICKS` in
    /// `ga.rs`).
    const MODE_TAKEN_LATE: bool = false;
}

/// The 40010: the schematic as drawn.
#[derive(Clone, Copy, Default, Debug, PartialEq, Eq)]
pub struct Ga40010;
impl GaVariant for Ga40010 {}

/// The 40007 and the 40008.
#[derive(Clone, Copy, Default, Debug, PartialEq, Eq)]
pub struct Ga40007_8;
impl GaVariant for Ga40007_8 {}

/// The Gate Array inside the ASIC of the cost-down CPC (whose CRTC is called 4).
#[derive(Clone, Copy, Default, Debug, PartialEq, Eq)]
pub struct CostDownAsicGa;
impl GaVariant for CostDownAsicGa {
    const MODE_TAKEN_LATE: bool = true;
}

/// The Gate Array inside the ASIC of the CPC+ (whose CRTC is called 3).
#[derive(Clone, Copy, Default, Debug, PartialEq, Eq)]
pub struct PlusAsicGa;
impl GaVariant for PlusAsicGa {
    const MODE_TAKEN_LATE: bool = true;
}

/// The input pins. The control lines are levels: `true` is the high (inactive) level of an
/// active-low line.
#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct Pins {
    pub m1_n: bool,
    pub iorq_n: bool,
    pub rd_n: bool,
    pub mreq_n: bool,
    pub a15: bool,
    pub a14: bool,
    pub d: u8,
    pub hsync: bool,
    pub vsync: bool,
    pub dispen: bool,
}

impl Default for Pins {
    fn default() -> Self {
        Self {
            m1_n: true,
            iorq_n: true,
            rd_n: true,
            mreq_n: true,
            a15: true,
            a14: true,
            d: 0xff,
            hsync: false,
            vsync: false,
            dispen: false,
        }
    }
}

/// The states of the sequencer in their order (sheet 2): a Johnson counter, S0 is bit 0.
const SEQUENCE: [u8; 16] = [
    0xff, 0xfe, 0xfc, 0xf8, 0xf0, 0xe0, 0xc0, 0x80, 0x00, 0x01, 0x03, 0x07, 0x0f, 0x1f, 0x3f, 0x7f,
];

/// The registers of sheet 4 are latches, open while the sequencer is on this period with a
/// register write on the bus.
pub const REGISTER_PERIOD: u8 = 0;

#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(bound = "")]
pub struct Ga<V: GaVariant> {
    /// The pins as last given.
    p: Pins,
    /// The period of the sequencer: an index in [`SEQUENCE`].
    period: u8,

    // sheet 3: sequencer to output decoder
    phi_n: bool,
    ras_n: bool,
    casad_n: bool,
    ready: bool,

    // sheet 7: CAS generation
    /// /M1 as the last rising edge of /PHI saw it (U705).
    m1_seen: bool,
    /// Low from the end of an opcode fetch to the end of its refresh /MREQ (U708): the refresh
    /// must not strobe the RAM.
    not_refresh: bool,
    /// The /CAS of the video accesses (U706), and the same half a period later (U709).
    video_cas: bool,
    video_cas_late: bool,
    /// Keeps /CAS high until the Z80 asks for memory (U711/U712).
    cpu_cas_wait: bool,
    cas_n: bool,

    // sheet 4 and 5: registers
    pen: u8,
    border: u8,
    inks: [u8; 16],
    upper_rom_off: bool,
    lower_rom_off: bool,
    mode: u8,
    irq_reset: bool,

    // sheet 8: sync and interrupt
    /// The six bits of the interrupt counter (U815..U835), clocked by the fall of HSYNC.
    int_count: u8,
    /// Holds the counter at zero from its 52nd HSYNC to the next (U811/U816).
    int_clear_52: bool,
    /// The five ripple bits that count HSYNCs after a VSYNC (U809..U829): not a binary count,
    /// see [`Ga::lines_after_vsync`].
    vcount: u8,
    /// The four ripple bits that count CCLKs in an HSYNC (U808..U824).
    hcount: u8,
    /// VSYNC as the last fall of CCLK saw it (U803).
    vsync_seen: bool,
    /// The monitor's VSYNC as the last fall of CCLK saw it (U812).
    monitor_vsync_seen: bool,
    /// The Z80 acknowledges the interrupt (U819/U823/U827).
    int_ack: bool,
    int_n: bool,

    // sheet 9: video data buffer
    buffer_clock: bool,
    video: u8,
    dispen: bool,

    // sheet 10: video control
    /// The mode the pixels are decoded in (U1003/U1004), taken when the monitor's HSYNC ends.
    shown_mode: u8,
    mode_sync: bool,
    /// The fall of CCLK after the monitor's HSYNC ended in a running HSYNC has come (see
    /// [`GaVariant::MODE_TAKEN_LATE`]).
    #[serde(default)]
    hcount_over: bool,
    load: bool,
    /// DISPEN as the last load saw it (U1005/U1008).
    dispen_loaded: bool,
    /// The 8 MHz clock aligned on the loads (U1013), and PHI one period late (U1007).
    half_rate: bool,
    phi_late: bool,
    colour_keep: bool,
    ink_sel: bool,
    border_sel: bool,
    shift: bool,
    keep: bool,

    // sheet 11: shift register; sheet 13: colour; sheet 18: RGB
    shifter: u8,
    colour: u8,
    /// Red, green, blue: 0, 1 (the pin is not driven: half level) or 2.
    rgb: [u8; 3],
    /// The colour number the RGB flip-flops were loaded from; `None` while they are held reset.
    shown_colour: Option<u8>,
    /// The colour number the RGB flip-flops were clocked with, held reset or not.
    loaded_colour: u8,
    #[serde(skip)]
    variant: PhantomData<V>,
}

impl<V: GaVariant> Default for Ga<V> {
    fn default() -> Self {
        Self {
            p: Pins::default(),
            period: 8,
            phi_n: false,
            ras_n: true,
            casad_n: true,
            ready: false,
            m1_seen: true,
            not_refresh: true,
            video_cas: false,
            video_cas_late: false,
            cpu_cas_wait: false,
            cas_n: true,
            pen: 0,
            border: 0x10,
            inks: [0; 16],
            upper_rom_off: false,
            lower_rom_off: false,
            mode: 1,
            irq_reset: false,
            int_count: 0,
            int_clear_52: false,
            vcount: 0b11100,
            hcount: 0,
            vsync_seen: false,
            monitor_vsync_seen: false,
            int_ack: false,
            int_n: true,
            buffer_clock: false,
            video: 0,
            dispen: false,
            shown_mode: 1,
            mode_sync: true,
            hcount_over: false,
            load: false,
            dispen_loaded: false,
            half_rate: false,
            phi_late: false,
            colour_keep: false,
            ink_sel: false,
            border_sel: false,
            shift: false,
            keep: false,
            shifter: 0,
            colour: 0,
            rgb: [0; 3],
            shown_colour: None,
            loaded_colour: 0,
            variant: PhantomData,
        }
    }
}

/// One bit of a ripple counter toggles; says whether it fell.
fn toggle(bits: &mut u8, bit: u8) -> bool {
    *bits ^= 1 << bit;
    *bits & (1 << bit) == 0
}

impl<V: GaVariant> Ga<V> {
    fn s(&self, bit: u8) -> bool {
        SEQUENCE[self.period as usize] & (1 << bit) != 0
    }

    // ---- outputs ----

    /// The period of the sequencer, on the scale of the module's table.
    pub fn period(&self) -> u8 {
        self.period
    }

    /// The Z80's clock (the pin carries its inverse to the inverter of the board).
    pub fn phi(&self) -> bool {
        !self.phi_n
    }

    /// The CRTC's clock (U306).
    pub fn cclk(&self) -> bool {
        !(self.s(2) || self.s(5))
    }

    /// Low while the Z80 owns the RAM address (U305).
    pub fn cpu_n(&self) -> bool {
        !(self.s(1) && !self.s(7))
    }

    pub fn ready(&self) -> bool {
        self.ready
    }

    pub fn ras_n(&self) -> bool {
        self.ras_n
    }

    pub fn cas_n(&self) -> bool {
        self.cas_n
    }

    pub fn casad_n(&self) -> bool {
        self.casad_n
    }

    /// The RAM's write strobe (U307).
    pub fn mwe_n(&self) -> bool {
        !(self.s(0) && self.s(5) && self.p.rd_n)
    }

    /// Low when the 74LS244 puts the Z80's data on the RAM's side of the bus (U308).
    pub fn e244_n(&self) -> bool {
        !(self.s(2) && self.s(3) && !self.p.iorq_n)
    }

    pub fn int_n(&self) -> bool {
        self.int_n
    }

    /// The monitor's HSYNC: from the 2nd to the 6th fall of CCLK in the CRTC's HSYNC.
    pub fn monitor_hsync(&self) -> bool {
        self.hcount & 4 != 0
    }

    /// The monitor's VSYNC: from the 2nd to the 6th HSYNC after the CRTC's VSYNC rose (U806).
    pub fn monitor_vsync(&self) -> bool {
        self.vcount & 0b11100 == 0b00100
    }

    /// The composite sync pin (U828/U822).
    pub fn sync_n(&self) -> bool {
        !(self.monitor_vsync() ^ self.monitor_hsync())
    }

    /// Red, green, blue: 0, 1 (half level) or 2.
    pub fn rgb(&self) -> [u8; 3] {
        self.rgb
    }

    fn rom(&self) -> bool {
        (!self.lower_rom_off && !self.p.a15 && !self.p.a14)
            || (!self.upper_rom_off && self.p.a15 && self.p.a14)
    }

    /// Whether the lower and the upper ROMs are paged in (the RMR's bits 2 and 3, as latched).
    pub fn roms_paged(&self) -> (bool, bool) {
        (!self.lower_rom_off, !self.upper_rom_off)
    }

    /// Sets the two ROM bits of the RMR without a write of the Z80 (reset of the board, a
    /// snapshot, the debugger).
    pub fn load_roms_paged(&mut self, lower: Option<bool>, upper: Option<bool>) {
        if let Some(lower) = lower {
            self.lower_rom_off = !lower;
        }
        if let Some(upper) = upper {
            self.upper_rom_off = !upper;
        }
    }

    pub fn romen_n(&self) -> bool {
        !self.rom() || self.p.mreq_n || self.p.rd_n
    }

    pub fn ramrd_n(&self) -> bool {
        self.rom() || self.p.mreq_n || self.p.rd_n
    }

    /// The colour number on the RGB pins (the pins only carry its three levels per gun); `None`
    /// for the black of the HSYNC and of the vertical blanking.
    pub fn shown_colour(&self) -> Option<u8> {
        self.shown_colour
    }

    /// The colour number the RGB flip-flops were last clocked with, as if no reset held them
    /// (for a board that blanks them itself, see `GateArray::clock_schematic`).
    pub fn loaded_colour(&self) -> u8 {
        self.loaded_colour
    }

    /// The vertical blanking: the RGB flip-flops held reset for the lines after a VSYNC.
    pub fn vertical_blanking(&self) -> bool {
        self.lines_after_vsync()
    }

    /// The sixteen inks then the border, as colour numbers (the five bits written to the chip).
    pub fn palette(&self) -> [u8; 17] {
        std::array::from_fn(|pen| if pen < 16 { self.inks[pen] } else { self.border })
    }

    /// The mode the pixels are decoded in.
    pub fn shown_mode(&self) -> u8 {
        self.shown_mode
    }

    /// The vertical blanking: black for 26 HSYNCs after the CRTC's VSYNC rose (U802).
    fn lines_after_vsync(&self) -> bool {
        self.vcount & 0b11100 != 0b11100
    }

    /// The byte on the data bus goes in the register its two top bits name (sheet 4).
    fn write(&mut self, d: u8) {
        match d >> 6 {
            0 => self.pen = d & 0x1f,
            1 if self.pen & 0x10 != 0 => self.border = d & 0x1f,
            1 => self.inks[(self.pen & 0x0f) as usize] = d & 0x1f,
            2 => {
                self.upper_rom_off = d & 8 != 0;
                self.lower_rom_off = d & 4 != 0;
                self.mode = d & 3;
                self.irq_reset = d & 0x10 != 0;
            }
            _ => {}
        }
    }

    /// A register as a snapshot or a debugger sets it, by no pin: the byte an `OUT` would
    /// have written. The mode is shown at once (no HSYNC to wait for), and the interrupt
    /// counter is left alone (see [`Self::load_interrupt_count`]).
    pub fn load_register(&mut self, d: u8) {
        self.write(d);
        self.irq_reset = false;
        if d >> 6 == 2 {
            self.shown_mode = self.mode;
        }
    }

    /// The count of HSYNCs since the last interrupt (0-51), as a snapshot holds it.
    pub fn load_interrupt_count(&mut self, count: u8) {
        self.int_count = count & 0x3f;
    }

    // ---- the pins move ----

    /// The input pins as they are now: the parts of the chip no clock drives react at once.
    pub fn pins(&mut self, pins: Pins) {
        let old = std::mem::replace(&mut self.p, pins);
        if old.hsync && !pins.hsync {
            self.hsync_fell();
        }
        // U708 is clocked by the end of /MREQ, unless U707 holds it low
        if !old.mreq_n && pins.mreq_n && (!pins.m1_n || self.m1_seen) {
            self.not_refresh = true;
        }
        self.settle();
    }

    /// The fall of HSYNC clocks the interrupt counter and the count of lines after a VSYNC.
    fn hsync_fell(&mut self) {
        let held = self.int_clear_52 || self.vsync_clear() || self.irq_reset;
        if !held {
            self.count_interrupt_line();
        }
        // U809: bit 0, then each bit clocks the next; bit 2 counts the rises of bit 1
        if self.lines_after_vsync() && toggle(&mut self.vcount, 0) {
            let rose = !toggle(&mut self.vcount, 1);
            if rose && toggle(&mut self.vcount, 2) && toggle(&mut self.vcount, 3) {
                toggle(&mut self.vcount, 4);
            }
        }
    }

    fn count_interrupt_line(&mut self) {
        let before = self.int_count;
        self.int_count = (self.int_count + 1) & 0x3f;
        if self.int_ack {
            self.int_count &= 0x1f;
        }
        if before & 0x20 != 0 && self.int_count & 0x20 == 0 {
            self.interrupt();
        }
    }

    /// Bit 5 of the counter fell: this clocks the interrupt's flip-flop (U836).
    fn interrupt(&mut self) {
        if !(self.irq_reset || self.int_ack) {
            self.int_n = false;
        }
    }

    /// U817: from the rise of the monitor's VSYNC to the next fall of CCLK.
    fn vsync_clear(&self) -> bool {
        self.monitor_vsync() && !self.monitor_vsync_seen
    }

    /// Everything gates, latches and asynchronous resets do, until nothing moves any more.
    ///
    /// One pass goes down the chain of what depends on what. The only way back up is /INT, which
    /// the acknowledge latch at the top of the pass reads: a second pass when it moved.
    fn settle(&mut self) {
        let int_n = self.int_n;
        self.settle_once();
        if self.int_n != int_n {
            self.settle_once();
        }
    }

    fn settle_once(&mut self) {
        let p = self.p;

        // sheet 8, U819/U823/U827: set by INT, IORQ and M1 low together, kept until M1 rises
        self.int_ack = !p.m1_n && (self.int_ack || !(self.int_n || p.iorq_n));

        // sheet 4: the registers are open latches while U401 is high
        let selected =
            p.m1_n && p.a14 && !p.a15 && !p.iorq_n && self.period == REGISTER_PERIOD;
        self.irq_reset = false;
        if selected {
            self.write(p.d);
        }

        // sheet 7: U707 resets U708 between the rise of /M1 and the next rise of /PHI
        if p.m1_n && !self.m1_seen {
            self.not_refresh = false;
        }
        // U710: the Z80 asks for memory on period 13; U711/U712 keep /CAS high until then
        let cpu_wants = self.not_refresh && !p.mreq_n && self.s(4) && !self.s(5);
        self.cpu_cas_wait =
            !cpu_wants && self.s(2) && (self.video_cas || self.cpu_cas_wait);
        self.cas_n = self.cpu_cas_wait || self.video_cas || self.video_cas_late;

        // sheet 9: the buffer takes the data bus and DISPEN when S3 | /CAS rises
        let buffer_clock = self.s(3) || self.cas_n;
        if buffer_clock && !self.buffer_clock {
            self.video = p.d;
            self.dispen = p.dispen;
        }
        self.buffer_clock = buffer_clock;

        // sheet 8: the VSYNC's rise resets the count of lines, bit 0 apart (U810), until the
        // next fall of CCLK; the count stops on its last state by holding bit 0 low (U805)
        if p.vsync && !self.vsync_seen {
            self.vcount &= 1;
        }
        if !self.lines_after_vsync() {
            self.vcount &= !1;
        }

        // the interrupt counter's resets (U831, U833)
        if p.hsync {
            self.int_clear_52 = false;
        } else if self.int_count & 0x34 == 0x34 {
            self.int_clear_52 = true;
        }
        let clear = self.int_clear_52 || self.vsync_clear() || self.irq_reset;
        if clear || self.int_ack {
            let fell = self.int_count & 0x20 != 0;
            self.int_count = if clear { 0 } else { self.int_count & 0x1f };
            if fell {
                self.interrupt();
            }
        }
        if self.irq_reset || self.int_ack {
            self.int_n = true;
        }

        // the count of CCLKs in an HSYNC: reset out of the HSYNC, its first three bits also
        // once the fourth is set (U804)
        if !p.hsync {
            self.hcount = 0;
        } else if self.hcount & 8 != 0 {
            self.hcount = 8;
        }
        // sheet 10: the mode is taken when the monitor's HSYNC ends
        // (FITTED, the ASICs: a CCLK later when the HSYNC still runs)
        let late = V::MODE_TAKEN_LATE && self.hcount == 8 && !self.hcount_over;
        let mode_sync = !self.monitor_hsync() && !late;
        if mode_sync && !self.mode_sync {
            self.shown_mode = self.mode;
        }
        self.mode_sync = mode_sync;

        // sheet 18: the RGB flip-flops are held reset in the HSYNC and the vertical blanking
        if p.hsync || self.lines_after_vsync() {
            self.rgb = [0; 3];
            self.shown_colour = None;
        }
    }

    // ---- the clock ----

    /// One period of the 16 MHz clock: its rising edge, then its falling edge.
    pub fn clock(&mut self) {
        let p = self.p;
        let (s1, s3, s5, s6, s7) = (self.s(1), self.s(3), self.s(5), self.s(6), self.s(7));
        let cclk = self.cclk();

        // sheet 18: colour number to RGB (unless held reset)
        self.loaded_colour = self.colour;
        if !(p.hsync || self.lines_after_vsync()) {
            self.rgb = rgb_of(self.colour);
            self.shown_colour = Some(self.colour);
        }

        // sheet 13: the colour of the pixel
        let (mode_0, mode_2) = (self.shown_mode == 0, self.shown_mode == 2);
        let x = self.shifter;
        let pen = (x >> 7 & 1)
            | if mode_2 { 0 } else { (x >> 3 & 1) << 1 }
            | if mode_0 { (x >> 5 & 1) << 2 | (x >> 1 & 1) << 3 } else { 0 };
        self.colour = if self.colour_keep { self.colour } else { 0 }
            | if self.border_sel { self.border } else { 0 }
            | if self.ink_sel { self.inks[pen as usize] } else { 0 };

        // sheet 11: the shift register
        self.shifter = if self.shift { x << 1 } else { 0 }
            | if self.load { self.video } else { 0 }
            | if self.keep { x } else { 0 };

        // sheet 10: video control
        let dispen = if self.load { self.dispen } else { self.dispen_loaded };
        let advance = mode_2
            || (self.shown_mode == 1 && self.half_rate)
            || (self.half_rate && self.phi_late);
        let pixel = self.half_rate || mode_2;
        let load = s5 ^ s6;
        self.colour_keep = !pixel;
        self.ink_sel = pixel && dispen;
        self.border_sel = pixel && !dispen;
        self.shift = advance && !load;
        self.keep = !advance;
        self.half_rate = self.load || !self.half_rate;
        self.dispen_loaded = dispen;
        self.phi_late = !self.phi_n;
        self.load = load;

        // sheet 7
        self.video_cas = (!self.s(4) && s5) || (!s3 && s1) || (s1 && s7);

        // sheet 3
        let phi_n = (s1 ^ s3) || (s5 ^ s7);
        if phi_n && !self.phi_n {
            self.m1_seen = p.m1_n;
        }
        self.phi_n = phi_n;
        self.ras_n = (s6 || !self.s(2)) && self.s(0);

        // sheet 2
        self.period = (self.period + 1) & 15;

        // the fall of CCLK clocks the sync counters
        if cclk && !self.cclk() {
            self.vsync_seen = p.vsync;
            self.monitor_vsync_seen = self.monitor_vsync();
            self.hcount_over = p.hsync && self.hcount == 8;
            if p.hsync && self.hcount & 8 == 0 && toggle(&mut self.hcount, 0) {
                let rose = !toggle(&mut self.hcount, 1);
                if rose && toggle(&mut self.hcount, 2) {
                    toggle(&mut self.hcount, 3);
                }
            }
        }
        self.settle();

        // the falling edge
        self.casad_n = self.ras_n;
        self.ready = (!self.ras_n && self.ready) || (self.s(3) && !self.s(6));
        self.video_cas_late = self.video_cas;
        self.settle();
    }
}

/// Sheet 18: the three levels of each gun for a colour number.
fn rgb_of(colour: u8) -> [u8; 3] {
    let c = |bit: u8| colour & (1 << bit) != 0;
    let level = |undriven: bool, high: bool| if undriven { 1 } else if high { 2 } else { 0 };
    let none = !(c(1) || c(2) || c(3) || c(4));
    [
        level(none || (c(3) && c(4)), (c(0) && !c(4)) || c(3)),
        level((c(1) && c(2)) || none, (!c(2) && c(0)) || c(1)),
        level(!((c(1) || c(2)) && (c(3) || c(4))), c(0)),
    ]
}

/// One of the Gate Arrays, chosen when the board is built (TRANSITION: until the board holds
/// its video chips itself, the Gate Array of `ga.rs` keeps the chip and calls it through this).
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum AnyGa {
    Ga40010(Ga<Ga40010>),
    Ga40007_8(Ga<Ga40007_8>),
    CostDownAsic(Ga<CostDownAsicGa>),
    PlusAsic(Ga<PlusAsicGa>),
}

impl Default for AnyGa {
    fn default() -> Self {
        AnyGa::Ga40010(Ga::default())
    }
}

macro_rules! forward {
    ($(fn $name:ident(&self $(, $arg:ident: $ty:ty)*) -> $ret:ty;)* $(mut fn $mname:ident(&mut self $(, $marg:ident: $mty:ty)*);)*) => {
        impl AnyGa {
            $(
                pub fn $name(&self $(, $arg: $ty)*) -> $ret {
                    match self {
                        AnyGa::Ga40010(g) => g.$name($($arg),*),
                        AnyGa::Ga40007_8(g) => g.$name($($arg),*),
                        AnyGa::CostDownAsic(g) => g.$name($($arg),*),
                        AnyGa::PlusAsic(g) => g.$name($($arg),*),
                    }
                }
            )*
            $(
                pub fn $mname(&mut self $(, $marg: $mty)*) {
                    match self {
                        AnyGa::Ga40010(g) => g.$mname($($marg),*),
                        AnyGa::Ga40007_8(g) => g.$mname($($marg),*),
                        AnyGa::CostDownAsic(g) => g.$mname($($marg),*),
                        AnyGa::PlusAsic(g) => g.$mname($($marg),*),
                    }
                }
            )*
        }
    };
}

forward! {
    fn period(&self) -> u8;
    fn phi(&self) -> bool;
    fn cclk(&self) -> bool;
    fn cpu_n(&self) -> bool;
    fn ready(&self) -> bool;
    fn ras_n(&self) -> bool;
    fn cas_n(&self) -> bool;
    fn casad_n(&self) -> bool;
    fn mwe_n(&self) -> bool;
    fn e244_n(&self) -> bool;
    fn int_n(&self) -> bool;
    fn monitor_hsync(&self) -> bool;
    fn monitor_vsync(&self) -> bool;
    fn sync_n(&self) -> bool;
    fn rgb(&self) -> [u8; 3];
    fn roms_paged(&self) -> (bool, bool);
    fn romen_n(&self) -> bool;
    fn ramrd_n(&self) -> bool;
    fn shown_colour(&self) -> Option<u8>;
    fn loaded_colour(&self) -> u8;
    fn vertical_blanking(&self) -> bool;
    fn palette(&self) -> [u8; 17];
    fn shown_mode(&self) -> u8;
    mut fn load_roms_paged(&mut self, lower: Option<bool>, upper: Option<bool>);
    mut fn load_register(&mut self, d: u8);
    mut fn load_interrupt_count(&mut self, count: u8);
    mut fn pins(&mut self, pins: Pins);
    mut fn clock(&mut self);
}

impl AnyGa {
    /// The chip of a Gate Array of this kind, at power-on.
    pub fn of_kind(kind: crate::ga::GateArrayKind) -> Self {
        match kind {
            crate::ga::GateArrayKind::Discrete => AnyGa::Ga40010(Ga::default()),
            crate::ga::GateArrayKind::CostDownAsic => AnyGa::CostDownAsic(Ga::default()),
            crate::ga::GateArrayKind::PlusAsic => AnyGa::PlusAsic(Ga::default()),
        }
    }
}

#[cfg(test)]
#[path = "ga_conformance.rs"]
mod conformance;
