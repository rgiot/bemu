//! The Play2CPC's sound chip, a Yamaha OPN3 (a YMF288), as Aaron Giles' ymfm emulates it: six FM channels
//! of four operators, six drums, two timers. Its AY part is the card's (see `play2cpc.rs`).
//!
//! The drums are in a ROM of the chip, which bemu does not have: they are silent.

use std::cell::RefCell;
use std::rc::Rc;

use ymfm_sys::ffi::{self, ChipType, Fidelity};
use ymfm_sys::{ChipPtr, InterfaceCallbacks, InterfaceHandler};

/// The chip's clock, in MHz: the one at which a recording of the card is in tune (`validation/play2cpc`).
const CLOCK_MHZ: u32 = 8;
/// The clocks of a sample.
const CLOCKS_PER_SAMPLE: u32 = 144;
/// The ticks (16 MHz) of a sample.
const TICKS_PER_SAMPLE: u32 = CLOCKS_PER_SAMPLE * 16 / CLOCK_MHZ;

/// The clocks left to its two timers; `None`: stopped.
type Timers = [Option<i64>; 2];

/// `clocks` pass: the timers that end (a bit each; the chip sets them again itself).
fn advance(timers: &mut Timers, clocks: i64) -> u8 {
    let mut ended = 0;
    for (bit, timer) in timers.iter_mut().enumerate() {
        if let Some(left) = timer {
            *left -= clocks;
            if *left <= 0 {
                *timer = None;
                ended |= 1 << bit;
            }
        }
    }
    ended
}

pub(crate) struct Opn3 {
    /// (its state is read as it is written: through a reference that changes it)
    chip: RefCell<ChipPtr>,
    timers: Rc<RefCell<Timers>>,
    ticks: u32,
    sample: [f32; 2],
}

#[derive(serde::Serialize, serde::Deserialize)]
pub(crate) struct Opn3State {
    chip: Vec<u8>,
    timers: Timers,
    ticks: u32,
    sample: [f32; 2],
}

impl Default for Opn3 {
    fn default() -> Self {
        let timers = Rc::new(RefCell::new(Timers::default()));
        let (set, passing) = (timers.clone(), timers.clone());
        let callbacks = InterfaceCallbacks::new(InterfaceHandler {
            advance_clock: Some(Box::new(move |clocks| advance(&mut passing.borrow_mut(), clocks))),
            ymfm_set_timer: Some(Box::new(move |timer, clocks| {
                if let Some(timer) = set.borrow_mut().get_mut(timer as usize) {
                    *timer = (clocks >= 0).then_some(i64::from(clocks));
                }
            })),
            ..InterfaceHandler::default()
        });
        let mut chip = ffi::create_chip_with_callbacks(ChipType::Ymf288, CLOCK_MHZ * 1_000_000, Box::new(callbacks));
        // a sample of the FM a sample: the finer ones are for the AY part
        chip.pin_mut().set_fidelity(Fidelity::Med);
        let mut opn3 = Self { chip: RefCell::new(chip), timers, ticks: 0, sample: [0.0; 2] };
        opn3.six_channels();
        opn3
    }
}

impl Opn3 {
    /// Its six FM channels from the start, not three until a program asks for six (&29). Inferred from the
    /// recording of a program that never asks, and is heard with six (`validation/play2cpc`).
    fn six_channels(&mut self) {
        self.write(0, 0x29);
        self.write(1, 0x83);
        self.write(0, 0);
    }

    /// A write to one of its 4 addresses: a register's number, its value; the same of the second page.
    pub(crate) fn write(&mut self, address: u32, value: u8) {
        self.chip.get_mut().pin_mut().write(address, value);
    }

    pub(crate) fn read(&self, address: u32) -> u8 {
        self.chip.borrow_mut().pin_mut().read(address)
    }

    /// `ticks` more (16 MHz): the samples it makes in them, the last one kept.
    pub(crate) fn pass(&mut self, ticks: u32) {
        self.ticks += ticks;
        while self.ticks >= TICKS_PER_SAMPLE {
            self.ticks -= TICKS_PER_SAMPLE;
            // (the left, the right, the AY part)
            let mut frame = [0; 3];
            self.chip.get_mut().pin_mut().generate(&mut frame);
            self.sample = [frame[0], frame[1]].map(|level| level as f32 / 32768.0);
        }
    }

    /// Its FM channels and its drums, left then right.
    pub(crate) fn sample(&self) -> [f32; 2] {
        self.sample
    }

    pub(crate) fn reset(&mut self) {
        self.chip.get_mut().pin_mut().reset();
        *self.timers.borrow_mut() = Timers::default();
        (self.ticks, self.sample) = (0, [0.0; 2]);
        self.six_channels();
    }

    fn saved_chip(&self) -> Vec<u8> {
        self.chip.borrow_mut().pin_mut().save_state()
    }

    pub(crate) fn state(&self) -> Opn3State {
        Opn3State { chip: self.saved_chip(), timers: *self.timers.borrow(), ticks: self.ticks, sample: self.sample }
    }

    pub(crate) fn restore(&mut self, state: &Opn3State) -> Result<(), String> {
        if state.chip.len() != self.saved_chip().len() {
            return Err("not a state of the Play2CPC's sound chip".to_owned());
        }
        self.chip.get_mut().pin_mut().restore_state(&state.chip);
        *self.timers.borrow_mut() = state.timers;
        (self.ticks, self.sample) = (state.ticks, state.sample);
        Ok(())
    }
}
