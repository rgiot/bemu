// license: BSD-3-Clause, copyright Joseph Zbiciak and Tim Lindner
//! General Instrument's SP0256-AL2: 59 English allophones and 5 pauses in its ROM, that a program puts
//! one after the other.
//!
//! A sequencer reads the ROM bit by bit: its instructions load the registers of a filter of 12 poles
//! (six stages), fed with pulses (a voiced sound) or noise. A sample is out every 312 clocks.
//!
//! Derived from MAME's `sp0256.cpp`, by Joseph Zbiciak and Tim Lindner (the SPB640 buffer is left out).

use crate::sp0256_tables::{Kind, COEFFICIENTS, FIELDS, RANGES};

/// The clocks of a sample.
pub const CLOCKS_PER_SAMPLE: u32 = 6 * 4 * 13;
/// Where the internal ROM starts, in bytes.
const ROM_BASE: usize = 0x1000;
/// The samples between two instructions' ends for a noise or a pause.
const PERIOD: u8 = 64;
/// More instructions than this without data to play: not a program (an address that is no allophone's).
const MOST_INSTRUCTIONS: usize = 256;

const LAST_B: usize = 12;
const LAST_F: usize = 13;
const ADD_AMPLITUDE: usize = 14;
const ADD_PERIOD: usize = 15;

#[derive(Clone, Debug, serde::Serialize, serde::Deserialize)]
struct Filter {
    registers: [u8; 16],
    /// The periods left to play; none: the sequencer goes on.
    repeat: u8,
    /// The samples left of a period.
    count: i32,
    /// 0: noise.
    period: u8,
    noise: u16,
    amplitude: u16,
    b: [i16; 6],
    f: [i16; 6],
    delay: [[i16; 2]; 6],
    interpolates: bool,
}

impl Default for Filter {
    fn default() -> Self {
        Self {
            registers: [0; 16],
            repeat: 0,
            count: 0,
            period: 0,
            noise: 1,
            amplitude: 0,
            b: [0; 6],
            f: [0; 6],
            delay: [[0; 2]; 6],
            interpolates: false,
        }
    }
}

impl Filter {
    fn amplitude_of(register: u8) -> u16 {
        u16::from(register & 0x1f) << (register >> 5)
    }

    fn coefficient(register: u8) -> i16 {
        if register & 0x80 != 0 {
            COEFFICIENTS[usize::from(register.wrapping_neg() & 0x7f)]
        } else {
            -COEFFICIENTS[usize::from(register)]
        }
    }

    /// The registers were loaded.
    fn decode(&mut self) {
        self.amplitude = Self::amplitude_of(self.registers[0]);
        self.period = self.registers[1];
        self.count = 0;
        for stage in 0..6 {
            self.b[stage] = Self::coefficient(self.registers[2 + 2 * stage]);
            self.f[stage] = Self::coefficient(self.registers[3 + 2 * stage]);
        }
        self.interpolates = self.registers[ADD_AMPLITUDE] != 0 || self.registers[ADD_PERIOD] != 0;
    }

    /// A sample; none when the last period is over.
    fn sample(&mut self) -> Option<i16> {
        let mut period_ends = false;
        let mut sample = 0u16;
        if self.period != 0 {
            if self.count <= 0 {
                self.count += i32::from(self.period);
                sample = self.amplitude;
                period_ends = true;
            } else {
                self.count -= 1;
            }
        } else {
            self.count -= 1;
            if self.count <= 0 {
                self.count = i32::from(PERIOD);
                period_ends = true;
            }
            let bit = self.noise & 1 != 0;
            self.noise = (self.noise >> 1) ^ if bit { 0x4001 } else { 0 };
            sample = if bit { self.amplitude } else { self.amplitude.wrapping_neg() };
        }
        if period_ends {
            self.repeat = self.repeat.saturating_sub(1);
            self.delay = [[0; 2]; 6];
            if self.interpolates {
                self.registers[0] = self.registers[0].wrapping_add(self.registers[ADD_AMPLITUDE]);
                self.registers[1] = self.registers[1].wrapping_add(self.registers[ADD_PERIOD]);
                self.amplitude = Self::amplitude_of(self.registers[0]);
                self.period = self.registers[1];
            }
        }
        if self.repeat == 0 {
            return None;
        }
        for (stage, delay) in self.delay.iter_mut().enumerate() {
            let b = (i32::from(self.b[stage]) * i32::from(delay[1])) >> 9;
            let f = (i32::from(self.f[stage]) * i32::from(delay[0])) >> 8;
            sample = sample.wrapping_add(b as u16).wrapping_add(f as u16);
            *delay = [sample as i16, delay[0]];
        }
        Some((sample as i16).clamp(-8192, 8191) << 2)
    }
}

#[derive(Clone, Debug, serde::Serialize, serde::Deserialize)]
pub struct Sp0256 {
    filter: Filter,
    /// The allophone given and not begun yet.
    next: Option<u8>,
    /// It has nothing to say.
    halted: bool,
    /// The SBY pin.
    standby: bool,
    /// In bits, as the addresses below.
    program_counter: u32,
    /// Where a subroutine returns; 0: nowhere, the allophone ends.
    stack: u32,
    page: u32,
    /// 0 to 3.
    mode: u8,
    /// The high bits of the next instruction's repeat count.
    repeat_high: u8,
}

impl Default for Sp0256 {
    fn default() -> Self {
        Self {
            filter: Filter::default(),
            next: None,
            halted: true,
            standby: true,
            program_counter: 0,
            stack: 0,
            page: (ROM_BASE as u32) << 3,
            mode: 0,
            repeat_high: 0,
        }
    }
}

impl Sp0256 {
    /// The address loaded (the /ALD pin): the allophone to say next. Lost when one waits already.
    pub fn load(&mut self, allophone: u8) {
        if self.next.is_none() {
            self.next = Some(allophone);
            self.standby = false;
        }
    }

    /// It takes another allophone (the /LRQ pin is low).
    pub fn requests(&self) -> bool {
        self.next.is_none()
    }

    /// It has said everything (the SBY pin).
    pub fn standby(&self) -> bool {
        self.standby
    }

    /// The next sample ([`CLOCKS_PER_SAMPLE`]).
    pub fn sample(&mut self) -> i16 {
        // (an instruction's data is a sample at least: a second turn is enough, but for a period of 0)
        for _ in 0..4 {
            if self.filter.repeat == 0 {
                self.run();
            }
            if let Some(sample) = self.filter.sample() {
                return sample;
            }
        }
        0
    }

    /// `bits` (8 at most) at the program counter.
    fn fetch(&mut self, bits: u8) -> u8 {
        let rom = bemu_base::roms::SP0256_AL2.get();
        let byte = |at: u32| {
            let at = (at >> 3) as usize;
            u16::from(at.checked_sub(ROM_BASE).and_then(|at| rom.get(at)).copied().unwrap_or(0))
        };
        let data = (byte(self.program_counter + 8) << 8 | byte(self.program_counter)) >> (self.program_counter & 7);
        self.program_counter += u32::from(bits);
        (data & ((1 << bits) - 1)) as u8
    }

    /// The sequencer, until the filter has something to play.
    fn run(&mut self) {
        for _ in 0..MOST_INSTRUCTIONS {
            if self.halted {
                self.filter.registers = [0; 16];
                let Some(allophone) = self.next.take() else {
                    self.filter.repeat = 1;
                    self.standby = true;
                    return;
                };
                self.program_counter = u32::from(allophone) << 4 | (ROM_BASE as u32) << 3;
                self.halted = false;
            }
            if self.instruction() {
                return;
            }
        }
        self.halted = true;
        self.filter.repeat = 1;
    }

    /// An instruction; true: it gave the filter something to play.
    fn instruction(&mut self) -> bool {
        let number = self.fetch(4);
        let code = self.fetch(4);
        // (its address lines are the bits the other way round)
        let high = u32::from(number.reverse_bits() >> 4);
        let mut repeat = 0;
        match code {
            0x0 if number != 0 => self.page = high << 15,
            0x0 => {
                self.program_counter = std::mem::take(&mut self.stack);
                self.halted = self.program_counter == 0;
            }
            0xd | 0xe => {
                let low = u32::from(self.fetch(8).reverse_bits());
                if code == 0xd {
                    self.stack = (self.program_counter + 7) & !7;
                }
                self.program_counter = self.page | high << 11 | low << 3;
            }
            0x1 => {
                self.mode = (number & 8) >> 3 | (number & 4) >> 1;
                self.repeat_high = (number & 3) << 4;
                return false;
            }
            _ => repeat = number | self.repeat_high,
        }
        self.repeat_high = 0;
        if repeat == 0 {
            return false;
        }
        // (the first pulse counts one)
        self.filter.repeat = repeat + 1;
        let (first, last) = RANGES[usize::from(code)][usize::from(self.mode)];
        for field in &FIELDS[usize::from(first)..=usize::from(last)] {
            match field.kind {
                Kind::ClearLoad => self.filter.registers = [0; 16],
                Kind::ClearLast => {
                    self.filter.registers[LAST_B] = 0;
                    self.filter.registers[LAST_F] = 0;
                }
                _ => {}
            }
            if field.bits == 0 {
                continue;
            }
            let mut value = self.fetch(field.bits);
            if field.kind == Kind::Delta && value >> (field.bits - 1) != 0 {
                value |= 0xff << field.bits;
            }
            value <<= field.shift;
            let register = &mut self.filter.registers[usize::from(field.register)];
            *register = match field.kind {
                Kind::Delta => register.wrapping_add(value),
                Kind::High => *register & !(0xff << field.shift) | value,
                _ => value,
            };
        }
        if code == 0xf {
            self.filter.registers[1] = PERIOD;
        }
        self.filter.decode();
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The samples of an allophone, up to its end.
    fn say(allophone: u8) -> Vec<i16> {
        let mut chip = Sp0256::default();
        chip.load(allophone);
        assert!(!chip.requests() && !chip.standby());
        let mut said = Vec::new();
        while !chip.standby() {
            said.push(chip.sample());
            assert!(said.len() < 20_000, "allophone {allophone} does not end");
        }
        assert!(chip.requests());
        said
    }

    /// The data sheet's lengths (at 3.12 MHz, 10 samples a millisecond).
    #[test]
    fn the_allophones_have_their_lengths() {
        // PA1 to PA5, OY, AY, EH, KK3, PP
        for (allophone, ms) in
            [(0, 10), (1, 30), (2, 50), (3, 100), (4, 200), (5, 420), (6, 260), (7, 70), (8, 120), (9, 210)]
        {
            let measured = say(allophone).len() as f32 / 10.0;
            let near = (measured - ms as f32).abs() <= ms as f32 * 0.35 + 5.0;
            assert!(near, "allophone {allophone}: {measured} ms, not {ms}");
        }
    }

    #[test]
    fn the_pauses_are_silent_and_the_others_not() {
        for allophone in 0..64 {
            let said = say(allophone);
            assert_eq!(said.iter().any(|&sample| sample != 0), allophone > 4, "allophone {allophone}");
        }
    }

    /// One allophone waits while another is said; what comes on top is lost.
    #[test]
    fn it_keeps_one_allophone_waiting() {
        let mut chip = Sp0256::default();
        chip.load(4);
        chip.sample();
        assert!(chip.requests() && !chip.standby(), "it says the first");
        chip.load(3);
        assert!(!chip.requests());
        chip.load(4);
        let mut samples = 0;
        while !chip.standby() {
            chip.sample();
            samples += 1;
        }
        assert!((2500..3500).contains(&samples), "200 ms and 100: {samples}");
    }

    /// An address that is no allophone's (the SSA-1 gives the chip 8 bits) does not hang.
    #[test]
    fn any_address_goes_on() {
        for address in 64..=255 {
            let mut chip = Sp0256::default();
            chip.load(address);
            for _ in 0..5_000 {
                chip.sample();
            }
        }
    }
}
