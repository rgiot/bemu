//! The CPC's 50-pin expansion port, where the cards plug, and its printer port.
//!
//! A card sees the port's pins as a real one does: the CPU's buses and control lines, the gate
//! array's ROM/RAM selects, the CRTC's CURSOR, the 4 MHz clock. It drives the lines a card can
//! drive: /INT and /NMI (open collector), the data bus (when it answers a read or an interrupt
//! acknowledge), ROMDIS and RAMDIS (to take the place of the CPC's ROM or RAM), /EXP, /BUSRQ,
//! /RESET, READY, LPEN. The motherboard mirrors the CPC's side of the pins into the port every
//! tick (16 MHz), lets the cards drive theirs, and wires the result back (/INT is wired-or with
//! the gate array's, a falling /NMI is latched by the CPU, a driven data bus is what an IN or an
//! IM 2 acknowledge reads).
//!
//! The pins, as numbered on the connector:
//!
//! | pin | signal | pin | signal | pin | signal |
//! |---|---|---|---|---|---|
//! | 1 | SOUND | 28 | /MREQ | 40 | /BRST |
//! | 2 | GND | 29 | /M1 | 41 | /RESET |
//! | 3-18 | A15-A0 | 30 | /RFSH | 42 | /ROMEN |
//! | 19-26 | D7-D0 | 31 | /IORQ | 43 | ROMDIS |
//! | 27 | +5V | 32 | /RD | 44 | /RAMRD |
//! | | | 33 | /WR | 45 | RAMDIS |
//! | | | 34 | /HALT | 46 | CURSOR |
//! | | | 35 | /INT | 47 | LPEN |
//! | | | 36 | /NMI | 48 | /EXP |
//! | | | 37 | /BUSRQ | 49 | GND |
//! | | | 38 | /BUSAK | 50 | CLK4 |
//! | | | 39 | READY | | |
//!
//! SOUND (an input of the CPC's amplifier) is the cards' [`ExpansionDevice::sound`]: stereo
//! here, as the PlayCity has its own stereo output.

use std::any::Any;

use bemu_base::chip::{Chip, PinsBuffer};
use bemu_base::shortcut::Shortcuts;
use crate::psg::Psg;

#[allow(non_camel_case_types)]
#[derive(Copy, Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[repr(u64)]
pub enum ExpansionPin {
    A0 = 1 << 0,
    A1 = 1 << 1,
    A2 = 1 << 2,
    A3 = 1 << 3,
    A4 = 1 << 4,
    A5 = 1 << 5,
    A6 = 1 << 6,
    A7 = 1 << 7,
    A8 = 1 << 8,
    A9 = 1 << 9,
    A10 = 1 << 10,
    A11 = 1 << 11,
    A12 = 1 << 12,
    A13 = 1 << 13,
    A14 = 1 << 14,
    A15 = 1 << 15,
    D0 = 1 << 16,
    D1 = 1 << 17,
    D2 = 1 << 18,
    D3 = 1 << 19,
    D4 = 1 << 20,
    D5 = 1 << 21,
    D6 = 1 << 22,
    D7 = 1 << 23,
    Neg_MREQ = 1 << 24,
    Neg_M1 = 1 << 25,
    Neg_RFSH = 1 << 26,
    Neg_IORQ = 1 << 27,
    Neg_RD = 1 << 28,
    Neg_WR = 1 << 29,
    Neg_HALT = 1 << 30,
    Neg_INT = 1 << 31,
    Neg_NMI = 1 << 32,
    Neg_BUSRQ = 1 << 33,
    Neg_BUSAK = 1 << 34,
    READY = 1 << 35,
    Neg_BRST = 1 << 36,
    Neg_RESET = 1 << 37,
    Neg_ROMEN = 1 << 38,
    ROMDIS = 1 << 39,
    Neg_RAMRD = 1 << 40,
    RAMDIS = 1 << 41,
    CURSOR = 1 << 42,
    LPEN = 1 << 43,
    Neg_EXP = 1 << 44,
    CLK4 = 1 << 45,
}

impl From<ExpansionPin> for u64 {
    fn from(pin: ExpansionPin) -> u64 {
        pin as u64
    }
}

const ADDRESS_MASK: u64 = 0xffff;
const DATA_SHIFT: u32 = 16;
const DATA_MASK: u64 = 0xff << DATA_SHIFT;

/// The lines the Z80 drives, but its clock.
const Z80_LINES: u64 = ADDRESS_MASK
    | DATA_MASK
    | ExpansionPin::Neg_MREQ as u64
    | ExpansionPin::Neg_M1 as u64
    | ExpansionPin::Neg_RFSH as u64
    | ExpansionPin::Neg_IORQ as u64
    | ExpansionPin::Neg_RD as u64
    | ExpansionPin::Neg_WR as u64
    | ExpansionPin::Neg_HALT as u64
    | ExpansionPin::Neg_BUSAK as u64;

/// The lines the CPC drives: the Z80's, the Gate Array's /ROMEN and /RAMRD, the CRTC's CURSOR.
const CPC_LINES: u64 = Z80_LINES
    | ExpansionPin::Neg_ROMEN as u64
    | ExpansionPin::Neg_RAMRD as u64
    | ExpansionPin::CURSOR as u64
    | ExpansionPin::CLK4 as u64;

/// The lines a card drives that idle high (the open-collector ones, READY); ROMDIS, RAMDIS and
/// LPEN idle low.
const CARD_LINES_IDLE: u64 = ExpansionPin::Neg_INT as u64
    | ExpansionPin::Neg_NMI as u64
    | ExpansionPin::Neg_BUSRQ as u64
    | ExpansionPin::Neg_EXP as u64
    | ExpansionPin::Neg_RESET as u64
    | ExpansionPin::READY as u64;

/// Ticks (16 MHz) a card drawing too much current adds to the INT wire, between the Gate Array's
/// pin and the Z80's (see [`ExpansionPort::interrupt_wire`]).
///
/// What is measured is one T-state: CLAUDESTRAD's LISEZMOI, "carte M4 branchee : elle retarde
/// l'interruption d'un top". The Z80 looks at INT once per T-state (every 4 ticks), so a wire
/// only one tick slower is enough to make it miss a T-state, when the Gate Array pulls INT just
/// before the Z80 looks. That is the case on a CRTC 0. On a CRTC 2 the HSYNC pin falls a tick
/// sooner (see `CrtcChip::hs_output_delay_ticks`), the Gate Array pulls INT a tick sooner, and
/// the Z80 still sees it in time with the card, as on the real machine (INTPOS on a CRTC 2 with
/// an M4 gives the results of a CRTC 0 without one). A wire 2 ticks slower would make it late
/// there too. On a CRTC 1 the Z80 already waits for the next T-state without a card, and a tick
/// more on the wire changes nothing (no measure of a CRTC 1 with an M4 says otherwise).
///
/// It is a property of the wire, not of a chip: the Gate Array pulls its pin at the same instant
/// with or without the card.
pub const LOADED_INTERRUPT_DELAY_TICKS: u8 = 1;

pub use bemu_base::device::DeviceState;

/// The state of a device with a [`DeviceState::memory`]: its registers (serde, the memory
/// skipped), then the memory.
pub fn encode_with_memory<T: serde::Serialize>(registers: &T, memory: &[u8]) -> Vec<u8> {
    let mut bytes = encode_state(registers);
    bytes.extend_from_slice(memory);
    bytes
}

/// The registers of [`encode_with_memory`], and its memory when it is of `size` bytes.
pub fn decode_with_memory<T: serde::de::DeserializeOwned>(
    state: &[u8],
    size: usize,
) -> Result<(T, &[u8]), String> {
    let (registers, memory) = postcard::take_from_bytes(state)
        .map_err(|e| format!("a damaged device state: {e}"))?;
    if memory.len() != size {
        return Err(format!(
            "a device state with {} bytes of memory, the device has {size}",
            memory.len()
        ));
    }
    Ok((registers, memory))
}

/// [`DeviceState`] for a device whose whole struct is its state (serde), and the hooks of its
/// device trait: `device_state!(Type, b"CODE")` in that crate, then
/// `device_state_hooks!()` in its `impl ExpansionDevice` (or `PrinterDevice`, `JoystickPortDevice`).
/// `keeping field`: this field stays the device's (its ROM, serde leaves it out).
#[macro_export]
macro_rules! device_state {
    ($ty:ty, $code:expr $(, keeping $kept:ident)*) => {
        impl $crate::expansion_port::DeviceState for $ty {
            fn state_code(&self) -> [u8; 4] {
                *$code
            }

            fn save_state(&self) -> Vec<u8> {
                $crate::expansion_port::encode_state(self)
            }

            fn restore_state(&mut self, state: &[u8]) -> Result<(), String> {
                #[allow(unused_mut)]
                let mut saved: Self = $crate::expansion_port::decode_state(state)?;
                $(std::mem::swap(&mut saved.$kept, &mut self.$kept);)*
                *self = saved;
                Ok(())
            }
        }
    };
}

/// The device trait's hooks to a [`DeviceState`] the device implements.
#[macro_export]
macro_rules! device_state_hooks {
    () => {
        fn device_state(&self) -> Option<&dyn $crate::expansion_port::DeviceState> {
            Some(self)
        }

        fn device_state_mut(&mut self) -> Option<&mut dyn $crate::expansion_port::DeviceState> {
            Some(self)
        }
    };
}

/// A device's state as bytes, for [`DeviceState::save_state`] (postcard, bemu's own).
pub fn encode_state<T: serde::Serialize>(state: &T) -> Vec<u8> {
    postcard::to_allocvec(state).expect("a device's state encodes")
}

/// The state of [`encode_state`] back.
pub fn decode_state<T: serde::de::DeserializeOwned>(state: &[u8]) -> Result<T, String> {
    postcard::from_bytes(state).map_err(|e| format!("a damaged device state: {e}"))
}

/// What a card that rests ([`ExpansionDevice::shortcut_rests`]) is told, in one go, of the ticks
/// it was not clocked on.
#[derive(Clone, Copy, Debug)]
pub struct Rested {
    /// Ticks (16 MHz).
    pub ticks: u32,
    /// The rises of CLK4 in them (and as many falls: it is low on the last of them).
    pub clocks: u32,
    /// The CRTC's CURSOR on the last of them.
    pub cursor: bool,
}

/// A card plugged on the expansion port.
pub trait ExpansionDevice: Any {
    /// The machine runs again what it ran (`true`, see bemu-rewind): what the device does to
    /// the host (files written, bytes sent) is left out meanwhile.
    fn set_replaying(&mut self, _replaying: bool) {}

    /// Something for the user to know (what could not be written), said once.
    fn take_notice(&mut self) -> Option<String> {
        None
    }

    /// One tick (16 MHz): the card sees the port's pins (their levels of the previous tick too,
    /// for the edges) and pulls or drives the lines it drives.
    fn tick(&mut self, port: &mut ExpansionPort);

    /// Whether the card has nothing to do until the Z80's next I/O cycle or interrupt
    /// acknowledge but let the time go: whatever memory cycles the Z80 does till then
    /// (`upper_rom`: with the upper ROM paged in), it pulls no line, drives no data and looks at
    /// nothing. The board then does not clock it, and tells it of the time that went
    /// ([`Self::shortcut_rested`]). A card that never says so is clocked on every tick.
    ///
    /// SHORTCUT: only at the precision of a NOP, never on the ticks.
    fn shortcut_rests(&self, _permit: Shortcuts, _upper_rom: bool) -> bool {
        false
    }

    /// The time a card that rests was not clocked: it is then as [`Self::tick`] on each of
    /// these ticks would have left it. (At least once a microsecond, before its
    /// [`Self::sound`] is read.)
    ///
    /// SHORTCUT: only at the precision of a NOP, never on the ticks.
    fn shortcut_rested(&mut self, _permit: Shortcuts, _time: Rested) {}

    /// Whether the card has no other part in an I/O cycle than to take the byte of an output, and
    /// always rests ([`Self::shortcut_rests`]) with no use for the time that goes. The board then
    /// gives it the byte ([`Self::shortcut_output`]) and needs no whole tick for the cycle.
    ///
    /// SHORTCUT: only at the precision of a NOP, never on the ticks.
    fn shortcut_only_takes_outputs(&self, _permit: Shortcuts) -> bool {
        false
    }

    /// An output of the Z80 begins: what [`Self::tick`] does on the tick of
    /// [`ExpansionPort::io_write_started`], for a card that [`Self::shortcut_only_takes_outputs`].
    ///
    /// SHORTCUT: only at the precision of a NOP, never on the ticks.
    fn shortcut_output(&mut self, _permit: Shortcuts, _address: u16, _byte: u8) {}

    /// The CPC's /RESET.
    fn reset(&mut self) {}

    /// Whether the card can be fitted in a `model` with a CRTC of `crtc`, and why not. A card of
    /// the expansion port goes on any machine; one that is fitted inside the computer only goes in
    /// those it was made for. The board keeps out a card that does not fit, and takes it out when
    /// the machine becomes one it does not fit (`Board::try_plug_expansion` in `bemu_core`).
    fn fits(&self, _model: bemu_base::model::CpcModel, _crtc: crate::crtc::CrtcType) -> Result<(), String> {
        Ok(())
    }

    /// The card draws so much current that the Z80 sees the Gate Array's INT later (by
    /// [`LOADED_INTERRUPT_DELAY_TICKS`]): an M4 board does (CLAUDESTRAD's measures, with and
    /// without one). Not a delay per card: a bus loaded once or twice is late the same way.
    ///
    /// This is the card's electrical load, fixed when it is plugged: not a state it shares.
    fn delays_interrupt(&self) -> bool {
        false
    }

    /// The card's name, as the interface shows it (none: a card that is not shown).
    fn name(&self) -> &'static str {
        ""
    }

    /// Whether the card makes sound (the AY then gives it half of the mix).
    fn has_sound(&self) -> bool {
        false
    }

    /// The card's sound, left and right, 0 when silent; read once a microsecond.
    fn sound(&self) -> [f32; 2] {
        [0.0; 2]
    }

    /// The sound chips of the card, named, for the sound export.
    fn sound_chips(&mut self) -> Vec<(&'static str, &mut Psg)> {
        Vec::new()
    }

    /// The host's mouse moved, once a poll (a mouse card follows it).
    fn pointer(&mut self, _pointer: &bemu_input::joystick_port::Pointer) {}

    /// It follows the mouse's moves (a mouse card): the host can capture its pointer for it.
    fn relative_pointer(&self) -> bool {
        false
    }

    /// Its state for the snapshots and the rewind (see [`DeviceState`]); `None`: it has none
    /// saved yet, so a snapshot leaves it as it is and the rewind is off.
    fn device_state(&self) -> Option<&dyn DeviceState> {
        None
    }

    /// The same, to restore it.
    fn device_state_mut(&mut self) -> Option<&mut dyn DeviceState> {
        None
    }

    /// Its name, to say which device keeps no state.
    fn device_name(&self) -> &'static str {
        std::any::type_name::<Self>()
    }

    fn as_any(&self) -> &dyn Any;
    fn as_any_mut(&mut self) -> &mut dyn Any;
}

/// The expansion port's pins, and the cards plugged on it (daisy-chained: each sees the same
/// pins).
#[derive(serde::Serialize, serde::Deserialize)]
pub struct ExpansionPort {
    pins: PinsBuffer,
    /// A card drives the data bus this tick.
    data_driven: bool,
    /// Ticks the Gate Array has pulled INT for, counted up to the wire's delay (see
    /// [`ExpansionPort::interrupt_wire`]).
    #[serde(default)]
    int_pulled_ticks: u8,
    /// See [`ExpansionPort::interrupt_is_late`].
    #[serde(default)]
    int_late: bool,
    /// See [`ExpansionPort::interrupt_delay_ticks`]: the cards plugged say it, not a state.
    #[serde(skip)]
    int_delay: u8,
    /// See [`ExpansionPort::has_sound`]: the cards plugged say it, not a state.
    #[serde(skip)]
    sounds: bool,
    /// The cards keep their own state ([`DeviceState`]), not the port.
    #[serde(skip)]
    devices: Vec<Box<dyn ExpansionDevice>>,
}

impl Default for ExpansionPort {
    /// No card pulls a line yet.
    fn default() -> Self {
        Self {
            pins: PinsBuffer(CARD_LINES_IDLE, CARD_LINES_IDLE),
            data_driven: false,
            int_pulled_ticks: 0,
            int_late: false,
            int_delay: 0,
            sounds: false,
            devices: Vec::new(),
        }
    }
}

impl Chip for ExpansionPort {
    type PinType = ExpansionPin;

    fn must_execute_tick(&self) -> bool {
        true
    }

    /// The CPC's side of the pins is set: the cards' lines are released, then the cards run
    /// and pull theirs. (The board keeps the pins of the tick before with `save_pins_state`
    /// before it sets its side, as for the Z80 and the CRTC: the edges of a tick stay seen
    /// after it.)
    fn execute_tick(&mut self) {
        self.pins.1 = (self.pins.1 & CPC_LINES) | CARD_LINES_IDLE;
        self.data_driven = false;
        let mut devices = std::mem::take(&mut self.devices);
        for device in &mut devices {
            device.tick(self);
        }
        self.devices = devices;
    }

    #[inline(always)]
    fn pins_buffer_mut(&mut self) -> &mut PinsBuffer {
        &mut self.pins
    }

    #[inline(always)]
    fn pins_buffer(&self) -> &PinsBuffer {
        &self.pins
    }

    /// The cards' side: their lines (released, they idle on their pull-ups), and D0-D7 while a
    /// card drives them (see [`Self::drive_data`]). The CPC's lines are the board's.
    #[inline(always)]
    fn driven_pins(&self) -> u64 {
        !CPC_LINES | if self.data_driven { DATA_MASK } else { 0 }
    }

    fn reset(&mut self) {
        for device in &mut self.devices {
            device.reset();
        }
    }
}

/// What the CPC puts on the port for one tick, for the cards' tests (the board sets the pins
/// itself): see [`ExpansionPort::tick_with`].
#[derive(Clone, Copy, Debug, Default, serde::Serialize, serde::Deserialize)]
pub struct CpcSide {
    pub address: u16,
    pub data: u8,
    pub mreq: bool,
    pub m1: bool,
    pub rfsh: bool,
    pub iorq: bool,
    pub rd: bool,
    pub wr: bool,
    pub halt: bool,
    pub busak: bool,
    pub romen: bool,
    pub ramrd: bool,
    pub cursor: bool,
    pub clk4: bool,
}

impl ExpansionPort {
    /// Takes the state of `saved`, keeping the cards (they restore their own state).
    pub fn restore(&mut self, mut saved: ExpansionPort) {
        saved.devices = std::mem::take(&mut self.devices);
        saved.int_delay = self.int_delay;
        saved.sounds = self.sounds;
        *self = saved;
    }

    pub fn plug(&mut self, device: Box<dyn ExpansionDevice>) {
        self.devices.push(device);
        self.load_interrupt_wire();
    }

    pub fn is_empty(&self) -> bool {
        self.devices.is_empty()
    }

    /// How much later the cards plugged make the Z80 see INT (see
    /// [`ExpansionDevice::delays_interrupt`]).
    #[inline]
    pub fn interrupt_delay_ticks(&self) -> u8 {
        self.int_delay
    }

    /// The cards plugged changed: their load on the INT wire, whether one makes sound.
    fn load_interrupt_wire(&mut self) {
        let loaded = self.devices.iter().any(|d| d.delays_interrupt());
        self.int_delay = if loaded { LOADED_INTERRUPT_DELAY_TICKS } else { 0 };
        self.sounds = self.devices.iter().any(|d| d.has_sound());
    }

    /// Whether every card rests ([`ExpansionDevice::shortcut_rests`]), with every line a card
    /// drives let go.
    ///
    /// SHORTCUT: only at the precision of a NOP, never on the ticks.
    pub fn shortcut_rests(&self, permit: Shortcuts, upper_rom: bool) -> bool {
        self.pins.1 & !CPC_LINES == CARD_LINES_IDLE
            && !self.data_driven
            && self.devices.iter().all(|device| device.shortcut_rests(permit, upper_rom))
    }

    /// Whether no card needs the ticks of an I/O cycle
    /// ([`ExpansionDevice::shortcut_only_takes_outputs`]).
    ///
    /// SHORTCUT: only at the precision of a NOP, never on the ticks.
    pub fn shortcut_only_takes_outputs(&self, permit: Shortcuts) -> bool {
        self.devices.iter().all(|device| device.shortcut_only_takes_outputs(permit))
    }

    /// An output of the Z80 begins, for each card ([`ExpansionDevice::shortcut_output`]).
    ///
    /// SHORTCUT: only at the precision of a NOP, never on the ticks.
    pub fn shortcut_output(&mut self, permit: Shortcuts, address: u16, byte: u8) {
        for device in &mut self.devices {
            device.shortcut_output(permit, address, byte);
        }
    }

    /// The time the cards rested, for each ([`ExpansionDevice::shortcut_rested`]).
    ///
    /// SHORTCUT: only at the precision of a NOP, never on the ticks.
    pub fn shortcut_rested(&mut self, permit: Shortcuts, time: Rested) {
        for device in &mut self.devices {
            device.shortcut_rested(permit, time);
        }
    }

    /// The pins on the last tick of a rest are set: those of the tick before it, which only had
    /// another CURSOR (`cursor_before`).
    ///
    /// SHORTCUT: only at the precision of a NOP, never on the ticks.
    pub fn shortcut_pins_rested(&mut self, _permit: Shortcuts, cursor_before: bool) {
        let cursor = ExpansionPin::CURSOR as u64;
        self.pins.0 = (self.pins.1 & !cursor) | if cursor_before { cursor } else { 0 };
    }

    /// As [`Self::shortcut_pins_rested`], where the Z80 moved its pins between these two ticks: `before`,
    /// what [`Self::shortcut_pins`] was then.
    ///
    /// SHORTCUT: only at the precision of a NOP, never on the ticks.
    pub fn shortcut_pins_moved(&mut self, permit: Shortcuts, cursor_before: bool, before: u64) {
        self.shortcut_pins_rested(permit, cursor_before);
        self.pins.0 = (self.pins.0 & !Z80_LINES) | (before & Z80_LINES);
    }

    /// The pins as they are.
    ///
    /// SHORTCUT: only at the precision of a NOP, never on the ticks.
    pub fn shortcut_pins(&self, _permit: Shortcuts) -> u64 {
        self.pins.1
    }

    /// The INT wire between the Gate Array and the Z80, once a tick: `pulled` is the Gate
    /// Array's pin (it asks for an interrupt). [`Self::interrupt_is_late`] then tells whether
    /// the Z80's pin does not see it yet.
    ///
    /// A loaded wire is slow to go down: the Z80 sees the request only once the Gate Array has
    /// pulled for [`LOADED_INTERRUPT_DELAY_TICKS`] ticks more than on a bare machine. When the
    /// Gate Array lets go (the Z80 acknowledged), the Z80 sees it at once, as on a bare
    /// machine: CLAUDESTRAD measures the start of the interrupt only.
    ///
    /// The Gate Array knows nothing of this: its pin moves at the same tick with or without a
    /// card, only the wire differs.
    pub fn interrupt_wire(&mut self, pulled: bool) {
        let delay = self.interrupt_delay_ticks();
        self.int_late = pulled && self.int_pulled_ticks < delay;
        self.int_pulled_ticks = if self.int_late {
            self.int_pulled_ticks + 1
        } else if pulled {
            delay
        } else {
            0
        };
    }

    /// The names of the cards plugged ([`ExpansionDevice::name`]), in the chain's order, each once.
    pub fn names(&self) -> Vec<&'static str> {
        let mut names: Vec<&str> = self.devices.iter().map(|device| device.name()).filter(|name| !name.is_empty()).collect();
        names.dedup();
        names
    }

    /// Whether a card makes sound ([`ExpansionDevice::has_sound`]).
    #[inline]
    pub fn has_sound(&self) -> bool {
        self.sounds
    }

    /// The Gate Array pulls INT and the loaded wire has not brought it to the Z80 yet.
    pub fn interrupt_is_late(&self) -> bool {
        self.int_late
    }

    /// Take every card off the port, in the chain's order.
    pub fn unplug_all(&mut self) -> Vec<Box<dyn ExpansionDevice>> {
        let devices = std::mem::take(&mut self.devices);
        self.load_interrupt_wire();
        devices
    }

    /// Take off the port the cards `misfit` tells of (the cards after them move up the chain).
    pub fn unplug_where(&mut self, misfit: impl Fn(&dyn ExpansionDevice) -> bool) -> Vec<Box<dyn ExpansionDevice>> {
        let (out, kept) = std::mem::take(&mut self.devices).into_iter().partition(|device| misfit(device.as_ref()));
        self.devices = kept;
        self.load_interrupt_wire();
        out
    }

    /// Whether a card of the kind of `card` is plugged.
    pub fn has_one_like(&self, card: &dyn ExpansionDevice) -> bool {
        self.devices.iter().any(|device| device.as_any().type_id() == card.as_any().type_id())
    }

    /// Take the first card of type `T` off the port (the cards after it move up the chain).
    pub fn unplug<T: ExpansionDevice>(&mut self) -> Option<Box<dyn ExpansionDevice>> {
        let index = self
            .devices
            .iter()
            .position(|device| device.as_any().is::<T>())?;
        let device = self.devices.remove(index);
        self.load_interrupt_wire();
        Some(device)
    }

    /// A card follows the mouse's moves.
    pub fn relative_pointer(&self) -> bool {
        self.devices.iter().any(|device| device.relative_pointer())
    }

    /// The host's mouse moved: every card sees it.
    pub fn pointer(&mut self, pointer: &bemu_input::joystick_port::Pointer) {
        for device in &mut self.devices {
            device.pointer(pointer);
        }
    }

    pub fn devices(&self) -> impl Iterator<Item = &dyn ExpansionDevice> {
        self.devices.iter().map(|device| device.as_ref())
    }

    pub fn devices_mut(&mut self) -> impl Iterator<Item = &mut Box<dyn ExpansionDevice>> {
        self.devices.iter_mut()
    }

    /// The first card of type `T`.
    pub fn device<T: ExpansionDevice>(&self) -> Option<&T> {
        self.devices
            .iter()
            .find_map(|device| device.as_any().downcast_ref::<T>())
    }

    pub fn device_mut<T: ExpansionDevice>(&mut self) -> Option<&mut T> {
        self.devices
            .iter_mut()
            .find_map(|device| device.as_any_mut().downcast_mut::<T>())
    }

    /// One tick with the CPC's side of the pins set from `cpc` (the `Neg_` ones are the
    /// electrical levels), for the cards' tests.
    pub fn tick_with(&mut self, cpc: CpcSide) {
        self.save_pins_state();
        bemu_base::set_pins!(self, ExpansionPin;
            Neg_MREQ => cpc.mreq,
            Neg_M1 => cpc.m1,
            Neg_RFSH => cpc.rfsh,
            Neg_IORQ => cpc.iorq,
            Neg_RD => cpc.rd,
            Neg_WR => cpc.wr,
            Neg_HALT => cpc.halt,
            Neg_BUSAK => cpc.busak,
            Neg_ROMEN => cpc.romen,
            Neg_RAMRD => cpc.ramrd,
            CURSOR => cpc.cursor,
            CLK4 => cpc.clk4,
        );
        self.set_byte_on_pins(ExpansionPin::A0, cpc.address as u8);
        self.set_byte_on_pins(ExpansionPin::A8, (cpc.address >> 8) as u8);
        self.set_byte_on_pins(ExpansionPin::D0, cpc.data);
        self.tick();
    }

    /// A15-A0.
    pub fn address(&self) -> u16 {
        (self.pins.1 & ADDRESS_MASK) as u16
    }

    /// D7-D0.
    pub fn data(&self) -> u8 {
        ((self.pins.1 & DATA_MASK) >> DATA_SHIFT) as u8
    }

    /// A card puts `value` on the data bus (several at once: the bus fights, the zeroes win).
    pub fn drive_data(&mut self, value: u8) {
        let value = if self.data_driven {
            self.data() & value
        } else {
            value
        };
        self.pins.1 = (self.pins.1 & !DATA_MASK) | u64::from(value) << DATA_SHIFT;
        self.data_driven = true;
    }

    /// A card pulls a line that idles high (/INT, /NMI, /EXP, READY for a wait, ...) or raises
    /// one that idles low (ROMDIS, RAMDIS, LPEN).
    pub fn assert(&mut self, pin: ExpansionPin) {
        let active_low = CARD_LINES_IDLE & pin as u64 != 0;
        self.set_pin(pin, !active_low);
    }

    fn was(&self, pin: ExpansionPin) -> bool {
        self.pins.0 & pin as u64 != 0
    }

    fn io_write_level(pins: u64) -> bool {
        let low = ExpansionPin::Neg_IORQ as u64 | ExpansionPin::Neg_WR as u64;
        pins & low == 0 && pins & ExpansionPin::Neg_M1 as u64 != 0
    }

    /// The CPU begins an OUT this tick: its port and byte.
    pub fn io_write_started(&self) -> Option<(u16, u8)> {
        (Self::io_write_level(self.pins.1) && !Self::io_write_level(self.pins.0))
            .then(|| (self.address(), self.data()))
    }

    /// The CPU reads a port (an IN): its address.
    pub fn io_read(&self) -> Option<u16> {
        let low = ExpansionPin::Neg_IORQ as u64 | ExpansionPin::Neg_RD as u64;
        (self.pins.1 & low == 0 && self.get_pin(ExpansionPin::Neg_M1)).then(|| self.address())
    }

    /// The CPU begins a memory write this tick: the address and the byte.
    pub fn memory_write_started(&self) -> Option<(u16, u8)> {
        let low = ExpansionPin::Neg_MREQ as u64 | ExpansionPin::Neg_WR as u64;
        let writing = |pins: u64| pins & low == 0;
        (writing(self.pins.1) && !writing(self.pins.0)).then(|| (self.address(), self.data()))
    }

    /// A memory read (an opcode fetch included): its address.
    pub fn memory_read(&self) -> Option<u16> {
        let low = ExpansionPin::Neg_MREQ as u64 | ExpansionPin::Neg_RD as u64;
        (self.pins.1 & low == 0).then(|| self.address())
    }

    /// A card answers the memory read under way with `value`, in place of the CPC's ROM, or of its RAM
    /// where no ROM is read.
    pub fn replace_memory(&mut self, value: u8) {
        let rom = !self.get_pin(ExpansionPin::Neg_ROMEN);
        self.assert(if rom { ExpansionPin::ROMDIS } else { ExpansionPin::RAMDIS });
        self.drive_data(value);
    }

    /// A memory write, for as long as it lasts: its address. (With RAMDIS then, the CPC's RAM keeps what it
    /// had.)
    pub fn memory_write(&self) -> Option<u16> {
        let low = ExpansionPin::Neg_MREQ as u64 | ExpansionPin::Neg_WR as u64;
        (self.pins.1 & low == 0).then(|| self.address())
    }

    /// An opcode fetch, once its read has begun: its address.
    pub fn opcode_fetch(&self) -> Option<u16> {
        self.memory_read().filter(|_| !self.get_pin(ExpansionPin::Neg_M1))
    }

    /// The CPU begins an IN this tick (a device answering it reads its register once).
    pub fn io_read_started(&self) -> bool {
        let low = ExpansionPin::Neg_IORQ as u64 | ExpansionPin::Neg_RD as u64;
        let reading = |pins: u64| pins & low == 0 && pins & ExpansionPin::Neg_M1 as u64 != 0;
        reading(self.pins.1) && !reading(self.pins.0)
    }

    /// An interrupt acknowledge (/M1 and /IORQ low).
    pub fn interrupt_acknowledge(&self) -> bool {
        !self.get_pin(ExpansionPin::Neg_M1) && !self.get_pin(ExpansionPin::Neg_IORQ)
    }

    /// /M1 rises this tick.
    pub fn m1_ends(&self) -> bool {
        self.get_pin(ExpansionPin::Neg_M1) && !self.was(ExpansionPin::Neg_M1)
    }
}

/// What a printer-port device sees: the CPC's latch (&EFxx, A12 low) puts bits 0-6 on D0-D6 and
/// bit 7, inverted, on /STROBE.
#[allow(non_camel_case_types)]
#[derive(Copy, Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[repr(u64)]
pub enum PrinterPin {
    D0 = 1 << 0,
    D1 = 1 << 1,
    D2 = 1 << 2,
    D3 = 1 << 3,
    D4 = 1 << 4,
    D5 = 1 << 5,
    D6 = 1 << 6,
    Neg_STROBE = 1 << 7,
    /// To the PPI's port B bit 6: the device's, high (a pull-up) when it leaves it alone.
    BUSY = 1 << 8,
    /// The latch's inputs, on the Z80's data bus.
    BUS_D0 = 1 << 16,
    BUS_D1 = 1 << 17,
    BUS_D2 = 1 << 18,
    BUS_D3 = 1 << 19,
    BUS_D4 = 1 << 20,
    BUS_D5 = 1 << 21,
    BUS_D6 = 1 << 22,
    BUS_D7 = 1 << 23,
    /// The latch's clock: /IORQ, /WR and A12 ORed (low during an OUT with A12 low). The
    /// 74LS273 takes the bus on its rise, at the end of the write.
    CLK = 1 << 24,
}

impl From<PrinterPin> for u64 {
    fn from(pin: PrinterPin) -> u64 {
        pin as u64
    }
}

/// A device on the printer port.
pub trait PrinterDevice: Any {
    /// The machine runs again what it ran (`true`, see bemu-rewind): what the device does to
    /// the host (files written, bytes sent) is left out meanwhile.
    fn set_replaying(&mut self, _replaying: bool) {}

    /// The port's pins changed.
    fn update(&mut self, port: &PrinterPort);

    /// Its state, as [`ExpansionDevice::device_state`].
    fn device_state(&self) -> Option<&dyn DeviceState> {
        None
    }

    /// The same, to restore it.
    fn device_state_mut(&mut self) -> Option<&mut dyn DeviceState> {
        None
    }

    /// Its name, to say which device keeps no state.
    fn device_name(&self) -> &'static str {
        std::any::type_name::<Self>()
    }

    fn sound(&self) -> [f32; 2] {
        [0.0; 2]
    }

    /// The BUSY line, when the device drives it (a printer): the PPI's port B bit 6 follows.
    /// With `None` the line is left high, as with no printer.
    fn busy(&self) -> Option<bool> {
        None
    }

    /// A microsecond has passed.
    fn advance_us(&mut self) {}

    /// Whether the device makes sound (the AY then gives it half of the mix).
    fn has_sound(&self) -> bool {
        true
    }

    fn as_any(&self) -> &dyn Any;
    fn as_any_mut(&mut self) -> &mut dyn Any;
}

/// The printer port: the CPC's 74LS273 latch, and the device plugged on its outputs.
#[derive(serde::Serialize, serde::Deserialize)]
pub struct PrinterPort {
    pins: PinsBuffer,
    /// The device keeps its own state (`ExpansionState`), not the port.
    #[serde(skip)]
    device: Option<Box<dyn PrinterDevice>>,
}

impl Default for PrinterPort {
    fn default() -> Self {
        let mut port = Self {
            pins: PinsBuffer::default(),
            device: None,
        };
        // no write in progress, BUSY pulled up
        port.set_pin(PrinterPin::CLK, true);
        port.set_pin(PrinterPin::BUSY, true);
        port.latch(0);
        port.save_pins_state();
        port
    }
}

impl PrinterPort {
    /// Takes the state of `saved`, keeping the device (it restores its own state).
    pub fn restore(&mut self, mut saved: PrinterPort) {
        saved.device = self.device.take();
        *self = saved;
    }

    /// The device sees at once what the latch holds.
    pub fn plug(&mut self, device: Box<dyn PrinterDevice>) {
        self.device = Some(device);
        self.latch(self.latched());
        self.drive_busy();
    }

    /// The latch holds `value`, written while the board had no port to tell (see `latched`).
    pub fn hold(&mut self, value: u8) {
        self.latch(value);
        self.drive_busy();
    }

    /// The byte the CPC last wrote (0 after a reset).
    pub fn latched(&self) -> u8 {
        self.data() | u8::from(!self.get_pin(PrinterPin::Neg_STROBE)) << 7
    }

    /// Take the device off the port.
    pub fn unplug(&mut self) -> Option<Box<dyn PrinterDevice>> {
        self.device.take()
    }

    pub fn device_mut(&mut self) -> Option<&mut dyn PrinterDevice> {
        self.device.as_deref_mut()
    }

    /// The device, if it is a `T`.
    pub fn device_as<T: PrinterDevice>(&self) -> Option<&T> {
        self.device.as_deref()?.as_any().downcast_ref()
    }

    pub fn device_as_mut<T: PrinterDevice>(&mut self) -> Option<&mut T> {
        self.device.as_deref_mut()?.as_any_mut().downcast_mut()
    }

    pub fn device(&self) -> Option<&dyn PrinterDevice> {
        self.device.as_deref()
    }

    /// The latch takes `value`: bits 0-6 on D0-D6, bit 7 inverted on /STROBE; the device sees
    /// its new pins.
    fn latch(&mut self, value: u8) {
        self.set_byte_on_pins(PrinterPin::D0, (value & 0x7f) | (!value & 0x80));
        if let Some(mut device) = self.device.take() {
            device.update(self);
            self.device = Some(device);
        }
    }

    /// An OUT of `value` with A12 low, as the Z80 makes it on the latch's pins: the byte on the
    /// bus, CLK low, then high (for the devices' tests).
    pub fn out(&mut self, value: u8) {
        self.set_byte_on_pins(PrinterPin::BUS_D0, value);
        for clk in [false, true] {
            self.set_pin(PrinterPin::CLK, clk);
            self.tick();
        }
    }

    /// D0-D6.
    pub fn data(&self) -> u8 {
        (self.pins.1 & 0x7f) as u8
    }

    /// The BUSY pin: the device's, or the pull-up's high level.
    fn drive_busy(&mut self) {
        let busy = self.device.as_ref().and_then(|device| device.busy()).unwrap_or(true);
        self.set_pin(PrinterPin::BUSY, busy);
    }

    pub fn sound(&self) -> [f32; 2] {
        self.device
            .as_ref()
            .map_or([0.0; 2], |device| device.sound())
    }

    /// Whether the device makes sound.
    pub fn has_sound(&self) -> bool {
        self.device
            .as_ref()
            .is_some_and(|device| device.has_sound())
    }

    /// A microsecond passes for the device; its BUSY pin follows.
    pub fn advance_us(&mut self) {
        if let Some(device) = &mut self.device {
            device.advance_us();
        }
        self.drive_busy();
    }
}

/// The latch on the board: it takes the bus when CLK rises.
impl Chip for PrinterPort {
    type PinType = PrinterPin;

    fn must_execute_tick(&self) -> bool {
        true
    }

    fn execute_tick(&mut self) {
        if self.is_upfront(PrinterPin::CLK) {
            let value = self.byte_on_pins(PrinterPin::BUS_D0);
            self.latch(value);
        }
        self.save_pins_state();
    }

    #[inline(always)]
    fn pins_buffer_mut(&mut self) -> &mut PinsBuffer {
        &mut self.pins
    }

    #[inline(always)]
    fn pins_buffer(&self) -> &PinsBuffer {
        &self.pins
    }

    /// The RESET line is on the latch's clear pin (IC106 of the 6128's diagram): it holds 0 again,
    /// whatever the program had left on the port, and the device sees it.
    fn reset(&mut self) {
        self.latch(0);
        self.drive_busy();
        self.save_pins_state();
    }
}
