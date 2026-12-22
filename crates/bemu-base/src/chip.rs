use std::fmt;

/// Previous and current state to be able to compute the front and decrease

#[derive(Default, Copy, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct PinsBuffer(pub u64, pub u64);

impl PinsBuffer {
    /// The current state of the pins, one bit per pin.
    #[inline(always)]
    pub fn current(&self) -> u64 {
        self.1
    }

    #[inline(always)]
    pub fn current_mut(&mut self) -> &mut u64 {
        &mut self.1
    }

    /// Set the current level of `pin` (one bit), the others kept: what [`Chip::set_pin`] does,
    /// for a part of a chip that keeps its pins (the CRTC's core).
    #[inline(always)]
    pub fn set(&mut self, pin: u64, value: bool) {
        // Every `PinType` enum variant is defined as a single-bit value by
        // construction (`1 << n`) - this is a guard against a future enum
        // gaining a non-single-bit variant by mistake, not something that
        // needs re-checking on every one of the millions of pin accesses a
        // single Z80 instruction makes. `debug_assert` keeps the check for
        // tests/debug builds while not paying for it in `--release`, where
        // this was a real (non-debug) `assert!` - see the architecture/perf
        // review in [[project_cpu_tick_performance]].
        debug_assert_eq!(pin.count_ones(), 1);
        // all the other bits kept, this one set to `value`, without a branch
        self.1 = (self.1 & !pin) | (pin & u64::from(value).wrapping_neg());
    }

    /// The current level of `pin` (one bit): what [`Chip::get_pin`] reads.
    #[inline(always)]
    pub fn get(&self, pin: u64) -> bool {
        // See `set`'s comment just above - same reasoning.
        debug_assert_eq!(pin.count_ones(), 1);
        self.1 & pin != 0
    }
}

impl fmt::Debug for PinsBuffer {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("PinsBuffer")
            .field("prev.", &format!("{:b}", &self.0))
            .field("curr.", &format!("{:b}", &self.1))
            .finish()
    }
}

impl From<(u64, u64)> for PinsBuffer {
    fn from(from: (u64, u64)) -> Self {
        Self(from.0, from.1)
    }
}

/// Set several pins of a chip at once, in one write of its pin word:
/// `set_pins!(chip, GaPin; CCLK => level, PHI => level, ...)`. The pins' mask and each pin's
/// shift are constants, so each level costs a shift and an OR (the levels are `bool`s).
#[macro_export]
macro_rules! set_pins {
    ($chip:expr, $pin_type:ident; $($pin:ident => $level:expr),+ $(,)?) => {{
        const MASK: u64 = 0 $(| $pin_type::$pin as u64)+;
        let bits: u64 = 0 $(| (u64::from($level) << ($pin_type::$pin as u64).trailing_zeros()))+;
        let word = &mut $crate::chip::Chip::pins_buffer_mut($chip).1;
        *word = (*word & !MASK) | bits;
    }};
}

/// Named readers of some pins on a one-word view of a chip's pins (`struct View(u64)`):
/// `pin_view!(View, GaPin; m1_n: Neg_M1, hsync: HSYNC)` gives `view.m1_n()`, `view.hsync()`.
#[macro_export]
macro_rules! pin_view {
    ($view:ident, $pin_type:ident; $($name:ident: $pin:ident),+ $(,)?) => {
        impl $view {
            $(
                #[inline(always)]
                #[allow(dead_code)]
                fn $name(self) -> bool {
                    self.0 & $pin_type::$pin as u64 != 0
                }
            )+
        }
    };
}

/// Each chip of the machine must implement this trait
pub trait Chip {
    type PinType: Into<u64> + Clone + Copy + 'static;

    /// One clock tick appens; the chip has to make its stuff
    /// One tick correspond to activation/deactivation of the pin
    fn tick(&mut self) {
        self.pre_tick();
        if self.must_execute_tick() {
            self.execute_tick();
        }
    }

    /// Is executed at each clock tick even if must_execute_tick returns false.
    /// Mainly added for the Gate Array to make all its stuff not releated to PENR/INKR/MMR
    fn pre_tick(&mut self) {}

    /// Check of the chip must execute its processing cycle
    fn must_execute_tick(&self) -> bool;

    /// Handle the appropriate treatment for the given tick
    fn execute_tick(&mut self);

    /// The buffer that encodes the current state of the pin (previous, current) (writeable)
    fn pins_buffer_mut(&mut self) -> &mut PinsBuffer;
    /// The buffer that encodes the current state of the pin (previous, current) (readable)
    fn pins_buffer(&self) -> &PinsBuffer;

    /// Reset pins and counter
    fn reset(&mut self);

    /// Set the boolean value to the selected pin of the chip
    /// panic if the pin does not exists
    /// panic if the pin is read only
    #[inline(always)]
    fn set_pin(&mut self, pin: Self::PinType, value: bool) {
        self.pins_buffer_mut().set(pin.into(), value);
    }

    #[inline(always)]
    fn off(&mut self, pin: Self::PinType) {
        self.set_pin(pin, false);
    }
    #[inline(always)]
    fn on(&mut self, pin: Self::PinType) {
        self.set_pin(pin, true);
    }

    /// Get the boolean value of the selected pin of the chip
    /// panic if the pin does not exists
    #[inline(always)]
    fn get_pin(&self, pin: Self::PinType) -> bool {
        self.pins_buffer().get(pin.into())
    }

    /// Check if the pin is in a up front state
    #[inline(always)]
    fn is_upfront(&self, pin: Self::PinType) -> bool {
        let pin: u64 = pin.into();

        // See `PinsBuffer::set`'s comment - same reasoning: the chips' ticks call
        // this on every `Motherboard::tick()`, the hottest path.
        debug_assert_eq!(pin.count_ones(), 1);

        let PinsBuffer(previous, current) = self.pins_buffer();

        let current = 0 != (current & pin);
        let previous = 0 != (previous & pin);

        !previous && current
    }

    /// Check if the pin is in a down front state
    #[inline(always)]
    fn is_downfront(&self, pin: Self::PinType) -> bool {
        let pin: u64 = pin.into();

        debug_assert_eq!(pin.count_ones(), 1);

        let PinsBuffer(previous, current) = self.pins_buffer();

        let current = 0 != (current & pin);
        let previous = 0 != (previous & pin);

        previous && !current
    }

    /// Whether *any* pin changed since the last [`save_pins_state`](Self::save_pins_state)
    /// call - a cheap, whole-buffer dirty check (one `u64` compare) rather
    /// than asking about one specific pin. Used by `Motherboard::
    /// sync_chips_pins()` to skip its entire cross-chip sync sweep on ticks
    /// where none of its source chips changed at all, since every
    /// destination it writes is purely driven by those sources - see that
    /// function's own comment for the full reasoning.
    #[inline(always)]
    fn any_pin_changed(&self) -> bool {
        let &PinsBuffer(previous, current) = self.pins_buffer();
        previous != current
    }

    /// Force the pin to be in front_down state (workaround because of the difference of speec d between chips)
    #[inline(always)]
    fn force_front_down(&mut self, pin: Self::PinType) {
        let pin: u64 = pin.into();

        let &mut PinsBuffer(ref mut previous, ref mut current) = self.pins_buffer_mut();

        *previous |= pin;
        *current &= !pin;
    }

    /// Force to save all the bits of the current state to test is_front and so on
    /// (this is call at the syncing step in the motherboard code)
    #[inline(always)]
    fn save_pins_state(&mut self) {
        let buffer = self.pins_buffer_mut();
        buffer.0 = buffer.1;
    }

    /// Set the provided value in the provided list of pins. Pin index corresponds to the reversed number [bn, bn-1, ... b1, b0]
    /// panic if the number is larger
    #[inline]
    fn set_value_in_pins<V>(&mut self, mut value: V, pins: &[Self::PinType])
    where
        V: num::Integer + num::cast::ToPrimitive + num::cast::FromPrimitive,
    {
        // Hoisted out of the loop: same reasoning as `get_pin`/`set_pin`'s
        // `debug_assert` change just above - `.unwrap()` is a panic-capable
        // call (even though `from_u8(2)` can never actually fail for any
        // real integer type), and calling it fresh every one of up to 16
        // bits per byte/word moved across a simulated bus added it to the
        // same hot path for no behavioural benefit.
        let two = V::from_u8(2).unwrap();
        for pin in pins.iter().rev() {
            self.set_pin(*pin, value.is_odd());
            value = value.div_floor(&two);
        }
        //  assert!(value.to_usize().unwrap() == 0);
    }

    #[inline]
    fn get_value_from_pins(&self, pins: &[Self::PinType]) -> u16 {
        debug_assert!(pins.len() <= 16);

        let mut res = 0;
        for pin in pins.iter() {
            res <<= 1;
            if self.get_pin(*pin) {
                res += 1;
            }
        }

        res
    }

    /// Puts `byte` on eight pins in a row: bit 0 on `low`, bit 7 on the seventh pin above it
    /// (one mask, for a bus a chip takes in on every tick).
    #[inline(always)]
    fn set_byte_on_pins(&mut self, low: Self::PinType, byte: u8) {
        let shift = low.into().trailing_zeros();
        debug_assert!(shift <= 56);
        let buffer = &mut self.pins_buffer_mut().1;
        *buffer = (*buffer & !(0xff << shift)) | (u64::from(byte) << shift);
    }

    /// The byte on eight pins in a row (see [`Self::set_byte_on_pins`]).
    #[inline(always)]
    fn byte_on_pins(&self, low: Self::PinType) -> u8 {
        (self.pins_buffer().1 >> low.into().trailing_zeros()) as u8
    }

    /// The pins the chip drives now. A three-state output it leaves off (high impedance) is
    /// not in it: the wire's level is then another chip's, a pull-up's, or none, which the
    /// board works out. Every pin by default: a chip without three-state outputs.
    ///
    /// The pin word keeps the level on the wire; a driven pin's level is the chip's own drive,
    /// unless the board put a bus fight's result there (see the chips that say so).
    #[inline(always)]
    fn driven_pins(&self) -> u64 {
        u64::MAX
    }

    /// Whether the chip drives `pin` now (see [`Self::driven_pins`]).
    #[inline(always)]
    fn drives(&self, pin: Self::PinType) -> bool {
        self.driven_pins() & pin.into() != 0
    }

    /// The byte on eight pins in a row, `low` the lowest, when the chip drives all eight.
    #[inline(always)]
    fn driven_byte(&self, low: Self::PinType) -> Option<u8> {
        let mask = 0xff_u64 << low.into().trailing_zeros();
        (self.driven_pins() & mask == mask).then(|| self.byte_on_pins(low))
    }

    #[inline]
    fn get_8bit_value_from_pins(&self, pins: &[Self::PinType]) -> u8 {
        (self.get_value_from_pins(pins) & 0xff) as u8
    }
}

pub trait DataChip: Chip {
    /// Returns the ordered list of pins that contains the data
    fn pins_data() -> &'static [Self::PinType; 8];
}

pub trait AddressChip: Chip {
    /// Returns the ordered list of pins that contains the address
    fn pins_address() -> &'static [Self::PinType; 16];
}

pub trait ReadDataChip: DataChip {
    /// Get the value from the appropriate pins
    #[inline]
    fn get_data_from_pins(&self) -> u8 {
        self.get_8bit_value_from_pins(Self::pins_data())
    }
}

pub trait ReadAddressChip: AddressChip {
    /// Get the provided address from the appropriate pins
    #[inline]
    fn get_address_from_pins(&self) -> u16 {
        self.get_value_from_pins(Self::pins_address())
    }
}

pub trait WriteDataChip: DataChip {
    /// Set the value on the appropriate pins
    #[inline]
    fn set_data_on_pins(&mut self, addr: u8) {
        self.set_value_in_pins(addr, Self::pins_data());
    }
}

pub trait WriteAddressChip: AddressChip {
    /// Set the provided address on the appropriate pins
    #[inline]
    fn set_address_on_pins(&mut self, addr: u16) {
        self.set_value_in_pins(addr, Self::pins_address());
    }
}

/// This trait needs to be activated for chips other than the GA that are activate in the front state of their clock
pub trait Activable: Chip {
    /// Get the id of the pin that contains the clock
    fn clock_pin() -> Self::PinType;

    fn activated_at_up_front() -> bool {
        true
    }

    /// Return true if the chip is activated (and thus its specific logic expect the wired pins one has to be executed)
    /// Currently activation is done with the font of the chip. it means that we executae the behavior of the chip in one row
    /// even if it takes several cycles of the Gate array chip that is emulated independnetly
    #[inline]
    fn is_activated(&self) -> bool {
        if Self::activated_at_up_front() {
            self.is_upfront(Self::clock_pin())
        } else {
            self.is_downfront(Self::clock_pin())
        }
        //self.get_pin(Self::clock_pin())
    }
}

/// Synchronize the pins of the first chip to the pins of the second chip
#[inline(always)]
pub fn sync_pins<C1: Chip, C2: Chip, const COUNT: usize>(
    chip1: &C1,
    pins1: &[C1::PinType; COUNT],
    chip2: &mut C2,
    pins2: &[C2::PinType; COUNT],
) {
    // Read the source once. Pins moving by the same distance (e.g. A8/A9 -> RS/RW) form a run
    // moved by one mask and one shift; the destination is written once. With constant pin
    // arrays the grouping is resolved at compile time.
    #[inline(always)]
    fn shifted(bits: u64, delta: i32) -> u64 {
        if delta >= 0 {
            bits << delta
        } else {
            bits >> -delta
        }
    }

    let source = chip1.pins_buffer().1;
    let mut moved = 0_u64;
    let mut written = 0_u64;
    let mut run_mask = 0_u64;
    let mut run_delta = 0_i32;
    for (&pin1, &pin2) in pins1.iter().zip(pins2.iter()) {
        let (pin1, pin2): (u64, u64) = (pin1.into(), pin2.into());
        debug_assert!(pin1.count_ones() == 1 && pin2.count_ones() == 1);
        let delta = pin2.trailing_zeros() as i32 - pin1.trailing_zeros() as i32;
        if run_mask != 0 && delta != run_delta {
            moved |= shifted(source & run_mask, run_delta);
            run_mask = 0;
        }
        run_delta = delta;
        run_mask |= pin1;
        written |= pin2;
    }
    moved |= shifted(source & run_mask, run_delta);
    let destination = &mut chip2.pins_buffer_mut().1;
    *destination = (*destination & !written) | moved;
}

#[cfg(test)]
mod test {
    use super::*;

    #[derive(Copy, Clone, Debug, PartialEq, Default)]
    struct MyChip {
        pins: PinsBuffer,
    }

    #[allow(non_camel_case_types)]
    #[derive(Copy, Clone, Debug, PartialEq)]
    #[repr(u64)]
    enum MyChipPin {
        A = 1 << 0,
        B = 1 << 1,
        C = 1 << 2,
    }

    impl From<MyChipPin> for u64 {
        fn from(val: MyChipPin) -> Self {
            val as u64
        }
    }

    impl Chip for MyChip {
        type PinType = MyChipPin;

        fn pins_buffer_mut(&mut self) -> &mut PinsBuffer {
            &mut self.pins
        }
        fn pins_buffer(&self) -> &PinsBuffer {
            &self.pins
        }

        fn must_execute_tick(&self) -> bool {
            unimplemented!()
        }
        fn reset(&mut self) {
            unimplemented!()
        }
        fn execute_tick(&mut self) {
            unimplemented!()
        }
    }

    #[test]
    fn test_setters() {
        let mut chip = MyChip::default();

        chip.set_pin(MyChipPin::A, false);
        chip.set_pin(MyChipPin::B, true);
        chip.set_pin(MyChipPin::C, false);

        assert_eq!(chip.pins.1, 0b010);

        chip.set_pin(MyChipPin::A, true);
        chip.set_pin(MyChipPin::B, false);
        chip.set_pin(MyChipPin::C, false);

        assert_eq!(chip.pins.1, 0b001);

        assert_eq!(
            chip.get_value_from_pins(&[MyChipPin::A, MyChipPin::B, MyChipPin::C]),
            0b100
        );

        chip.set_value_in_pins(0b010, &[MyChipPin::A, MyChipPin::B, MyChipPin::C]);
        assert_eq!(
            chip.get_value_from_pins(&[MyChipPin::A, MyChipPin::B, MyChipPin::C]),
            0b010
        );
    }

    /// A chip drives every pin unless it says otherwise; `driven_byte` needs all eight.
    #[test]
    fn a_driven_byte_needs_its_eight_pins_driven() {
        let mut chip = MyChip::default();
        chip.set_byte_on_pins(MyChipPin::A, 0x5a);
        assert!(chip.drives(MyChipPin::B));
        assert_eq!(chip.driven_byte(MyChipPin::A), Some(0x5a));
    }

    /// `set_pins!` writes the pins listed, keeps the others; `pin_view!` reads them back.
    #[test]
    fn the_pin_macros_write_and_read_the_pins_listed() {
        #[derive(Clone, Copy)]
        struct View(u64);
        crate::pin_view!(View, MyChipPin; a: A, c: C);
        let mut chip = MyChip::default();
        chip.set_pin(MyChipPin::B, true);
        crate::set_pins!(&mut chip, MyChipPin; A => true, C => false);
        assert_eq!(chip.pins.1, 0b011);
        crate::set_pins!(&mut chip, MyChipPin; A => false, C => true);
        assert_eq!(chip.pins.1, 0b110);
        let view = View(chip.pins.1);
        assert!(!view.a() && view.c());
    }

    #[test]
    fn test_front() {
        let mut chip = MyChip::default();

        chip.set_pin(MyChipPin::A, false);
        chip.save_pins_state();
        chip.set_pin(MyChipPin::A, true);

        assert_ne!(chip.pins.0, chip.pins.1);

        dbg!(&chip);
        assert!(chip.is_upfront(MyChipPin::A));

        chip.save_pins_state();
        chip.set_pin(MyChipPin::A, false);
        assert!(chip.is_downfront(MyChipPin::A));
    }
}
