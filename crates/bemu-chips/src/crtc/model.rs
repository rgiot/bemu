//! What the five CRTC chips found in CPCs share, and the [`CrtcChip`] trait each of them
//! implements in its own file (`type0.rs`, `type1.rs`, `type2.rs`, `asic.rs`).
//!
//! The "CRTC types" (numbering from Longshot's *Amstrad CPC CRTC Compendium*, ACCC) share the
//! 6845 counter chain kept in [`super::core::Core`], but each runs its own vertical logic (last
//! line states, adjustment, interlace counting), its own BORDER and VSYNC rules and its own
//! register side effects, with its own extra state. [`super::Crtc`] drives the character clock
//! and calls the chip at each of those points.
//!
//! CRTC and Gate Array emulation based on the specifications of the Amstrad CPC CRTC Compendium,
//! by Longshot (CC BY-NC-ND 4.0).

use std::fmt::Debug;

use super::core::Core;

/// Number of registers a CRTC exposes (R0-R17).
pub const NB_REGISTERS: usize = 18;

/// The register file: R0-R17, already masked to what the chip stores.
pub type Registers = [u8; NB_REGISTERS];

/// The CRTCs found in CPCs (ACCC numbering; 4 is the "pre-ASIC" cost-reduced CPC's chip,
/// numbered after 3 because it was discovered after it). Type 1 comes in two variants, 1A and
/// 1B, with the same markings (ACCC 11.6.2).
#[derive(PartialEq, Eq, Debug, Clone, Copy, Hash, Default, serde::Serialize, serde::Deserialize)]
pub enum CrtcType {
    /// Hitachi HD6845S / UMC UM6845
    #[default]
    Crtc0,
    /// UMC UM6845R
    Crtc1A,
    /// UMC UM6845R that takes an R5 of #10 in a rupture for dummies as "no parity in the C9=R9
    /// test" (ACCC 11.6.2): 3 of the 7 machines tested had one
    Crtc1B,
    /// Motorola MC6845
    Crtc2,
    /// Amstrad ASIC 40489 (CPC+)
    Crtc3,
    /// Amstrad ASIC 40226 ("pre-ASIC" cost-reduced CPC)
    Crtc4,
}

impl CrtcType {
    pub const ALL: [CrtcType; 6] = [
        CrtcType::Crtc0,
        CrtcType::Crtc1A,
        CrtcType::Crtc1B,
        CrtcType::Crtc2,
        CrtcType::Crtc3,
        CrtcType::Crtc4,
    ];

    /// The ACCC type number, 0-4: 1A and 1B are both type 1.
    pub fn number(self) -> u8 {
        match self {
            CrtcType::Crtc0 => 0,
            CrtcType::Crtc1A | CrtcType::Crtc1B => 1,
            CrtcType::Crtc2 => 2,
            CrtcType::Crtc3 => 3,
            CrtcType::Crtc4 => 4,
        }
    }

    /// Its name: the type number, with the variant of type 1 (`0`, `1A`, `1B`, `2`, `3`, `4`).
    pub fn label(self) -> &'static str {
        match self {
            CrtcType::Crtc0 => "0",
            CrtcType::Crtc1A => "1A",
            CrtcType::Crtc1B => "1B",
            CrtcType::Crtc2 => "2",
            CrtcType::Crtc3 => "3",
            CrtcType::Crtc4 => "4",
        }
    }
}

impl std::fmt::Display for CrtcType {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.label())
    }
}

/// A type number, 0-4: 1 is a 1A.
impl TryFrom<u8> for CrtcType {
    type Error = String;

    fn try_from(number: u8) -> Result<Self, String> {
        match number {
            0 => Ok(CrtcType::Crtc0),
            1 => Ok(CrtcType::Crtc1A),
            2 => Ok(CrtcType::Crtc2),
            3 => Ok(CrtcType::Crtc3),
            4 => Ok(CrtcType::Crtc4),
            _ => Err(format!("{number} is not a CRTC type (0-4)")),
        }
    }
}

/// A label, case ignored (`1b`), or a type number (`1` is a 1A).
impl std::str::FromStr for CrtcType {
    type Err = String;

    fn from_str(name: &str) -> Result<Self, String> {
        CrtcType::ALL
            .into_iter()
            .find(|kind| kind.label().eq_ignore_ascii_case(name))
            .or_else(|| {
                name.parse::<u8>()
                    .ok()
                    .and_then(|n| CrtcType::try_from(n).ok())
            })
            .ok_or_else(|| format!("{name} is not a CRTC (0, 1, 1A, 1B, 2, 3 or 4)"))
    }
}

/// A CRTC in settings (JSON...), for `#[serde(with = "bemu_chips::crtc::setting")]` on an
/// `Option<CrtcType>`: a type number, `1` being a 1A, or a label (`"1A"`, `"1b"`, `"2"`).
/// Written back as its number, so that a 1A stays `1`, except a 1B: `"1B"`. (The derived
/// serde of [`CrtcType`] is the machine state's, in snapshots and rewind checkpoints.)
pub mod setting {
    use super::CrtcType;

    pub fn serialize<S: serde::Serializer>(
        crtc: &Option<CrtcType>,
        serializer: S,
    ) -> Result<S::Ok, S::Error> {
        match crtc {
            None => serializer.serialize_none(),
            Some(CrtcType::Crtc1B) => serializer.serialize_str(CrtcType::Crtc1B.label()),
            Some(crtc) => serializer.serialize_u8(crtc.number()),
        }
    }

    pub fn deserialize<'de, D: serde::Deserializer<'de>>(
        deserializer: D,
    ) -> Result<Option<CrtcType>, D::Error> {
        struct Visitor;
        impl<'de> serde::de::Visitor<'de> for Visitor {
            type Value = Option<CrtcType>;

            fn expecting(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
                f.write_str("a CRTC: 0-4, \"1A\" or \"1B\"")
            }

            fn visit_none<E: serde::de::Error>(self) -> Result<Self::Value, E> {
                Ok(None)
            }

            fn visit_unit<E: serde::de::Error>(self) -> Result<Self::Value, E> {
                Ok(None)
            }

            fn visit_some<D: serde::Deserializer<'de>>(
                self,
                deserializer: D,
            ) -> Result<Self::Value, D::Error> {
                deserializer.deserialize_any(self)
            }

            fn visit_u64<E: serde::de::Error>(self, number: u64) -> Result<Self::Value, E> {
                u8::try_from(number)
                    .map_err(|_| format!("{number} is not a CRTC type (0-4)"))
                    .and_then(CrtcType::try_from)
                    .map(Some)
                    .map_err(E::custom)
            }

            fn visit_i64<E: serde::de::Error>(self, number: i64) -> Result<Self::Value, E> {
                u64::try_from(number)
                    .map_err(|_| E::custom(format!("{number} is not a CRTC type (0-4)")))
                    .and_then(|number| self.visit_u64(number))
            }

            fn visit_str<E: serde::de::Error>(self, name: &str) -> Result<Self::Value, E> {
                name.parse().map(Some).map_err(E::custom)
            }
        }
        deserializer.deserialize_option(Visitor)
    }
}

/// What a register read may depend on, gathered by the core.
pub struct ReadContext<'a> {
    pub registers: &'a Registers,
    /// The register number written to `&BC00`, its 5 significant bits.
    pub selected: u8,
    /// Whether the last completed line was in the vertical border by R6
    /// (the "V" bit of the UM6845R status register).
    pub vertical_border: bool,
    /// CRTC 1's V bit as ACCC 21.3.3 latches it (see `Core::status_border_r6`).
    pub status_border_r6: bool,
    /// A random bit, for the floating values some chips return.
    pub noise: bool,
    /// The counters, for the status registers of the CRTCs 3 and 4 (ACCC §21.3.4): C0, C4, C9,
    /// C3h (the VSYNC's line, while it runs), VMA and VMA', and the VSYNCs begun.
    pub c0: u8,
    pub c4: u8,
    pub c9: u8,
    /// In the vertical adjustment (where C9 counts its lines on CRTC 3 and 4).
    pub in_vertical_adjust: bool,
    /// The adjustment lines already counted (C5 on CRTCs 1-4).
    pub adjust_lines: u8,
    pub vsync_line: Option<u8>,
    pub vma: u16,
    pub vma_prime: u16,
    pub fields: u8,
    /// CRTC frames begun.
    pub frames: u8,
    /// The light pen registers hold a strobe not read yet (the UM6845R's L status bit).
    pub light_pen_full: bool,
}

/// Bits of a pointer register (R12-R17) that read back: the high registers
/// are 6 bits wide (ACCC §21.2), the low ones 8.
pub(crate) const fn pointer_mask(register: u8) -> u8 {
    match register {
        12 | 14 | 16 => 0x3f,
        _ => 0xff,
    }
}

impl ReadContext<'_> {
    pub fn register(&self, number: u8) -> u8 {
        self.registers
            .get(usize::from(number))
            .copied()
            .unwrap_or(0)
    }
}

/// How the display skew field of R8 shifts DISPTMG.
#[derive(PartialEq, Eq, Debug, Clone, Copy, serde::Serialize, serde::Deserialize)]
pub enum DisplaySkew {
    /// DISPTMG delayed by that many characters (0-2).
    Delayed(u8),
    /// Skew of 3: the display is never enabled ("non-display").
    Blanked,
}

/// The registers as they were before a write, for the side effects that depend on the change.
#[derive(Clone, Copy, Debug, serde::Serialize, serde::Deserialize)]
pub struct PreviousRegisters {
    pub r0: u8,
    pub(crate) r3l: u8,
    pub r4: u8,
    pub r5: u8,
    pub r8: u8,
    pub r9: u8,
}

/// One CRTC chip: what it is (register bits, read-back, sync widths, skew) and how it runs the
/// counters of [`Core`] at each point of the character clock where the chips differ. The
/// default methods are the plain 6845 behaviour; each chip overrides what it does its own way.
/// The state of whichever chip a [`crate::crtc::Crtc`] has, saved by its type.
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub enum ChipState {
    Crtc0(super::type0::Crtc0),
    Crtc1(super::type1::Crtc1),
    Crtc2(super::type2::Crtc2),
    Asic(super::asic::Asic),
}

impl ChipState {
    pub fn into_chip(self) -> Box<dyn CrtcChip> {
        match self {
            ChipState::Crtc0(chip) => Box::new(chip),
            ChipState::Crtc1(chip) => Box::new(chip),
            ChipState::Crtc2(chip) => Box::new(chip),
            ChipState::Asic(chip) => Box::new(chip),
        }
    }
}

pub trait CrtcChip: Debug + Send {
    fn crtc_type(&self) -> CrtcType;

    /// A copy of the chip's own state, for a snapshot or a rewind checkpoint.
    fn state(&self) -> ChipState;

    /// Become `variant`, another variant of the same chip, keeping its state (CRTC 1A and 1B);
    /// false when `variant` is another chip.
    fn become_variant(&mut self, _variant: CrtcType) -> bool {
        false
    }

    fn name(&self) -> &'static str;

    /// Bits of register `reg` (0-15) the chip stores; 0 for anything else (ACCC §4.3).
    fn write_mask(&self, reg: u8) -> u8;

    /// The value on the data bus when reading the register port (&BF00).
    /// Registers the chip can't return read as 0 (ACCC §21.2, §28.1.9).
    fn read_register(&self, context: &ReadContext) -> u8;

    /// The value on the data bus when reading the status port (&BE00) (ACCC §21.3).
    fn read_status(&self, context: &ReadContext) -> u8;

    /// HSYNC width, in characters, from R3. `None`: no HSYNC is generated
    /// (a zero width on CRTC 0 and 1, ACCC §14.6).
    fn hsync_width(&self, r3: u8) -> Option<u8>;

    /// VSYNC width, in scan lines, from R3 (ACCC §14.1: only CRTC 0, 3 and 4
    /// program it; 1 and 2 have a fixed 16).
    fn vsync_width(&self, r3: u8) -> u8;

    /// What the skew field of R8 does; none on CRTC 1 and 2 (ACCC §19.2).
    fn display_skew(&self, r8: u8) -> DisplaySkew;

    /// Back to the power-on state (the core is reset first).
    fn reset(&mut self, _core: &mut Core) {}

    // ---- register writes ----

    /// Whether the chip takes a write (a register select or a data write) on this tick, `phase`
    /// ticks into the character. A 6845 takes it as soon as its enable is active; a write outside
    /// the chip's window waits for the next one while the CPU still holds it.
    fn samples_write_at(&self, _phase: u8) -> bool {
        true
    }

    /// The ticks a register write is held before the chip has it, inside a character. FITTED: an R2
    /// or an R3 written by an `OUT (C),r` starts or ends the HSYNC 4 pixels of mode 2 after the
    /// place it has without it on a CRTC 0 and 2, and 3 on a CRTC 1, whose pin is a tick later
    /// (ACCC 14.7.1, 14.5.4; Shaker BI on AMSpiriT).
    fn write_setup_ticks(&self) -> u8 {
        2
    }

    /// Whether a register access present on the character clock edge (an OUTI's I/O, from the
    /// start of its microsecond) is taken before the character is counted: the write then still
    /// counts for the line the edge ends (an R0 written on the edge takes C0's wrap back, CRTC 1:
    /// ACCC 13.3 note 3), or after it, so that it belongs to the character that begins (CRTC 0,
    /// 2: Shaker B6 A, "OUTI ON R0.JIT 5TH uSec ON C0=0" on AMSpiriT Lite, CPCSyntaxError and a real
    /// CPC).
    fn takes_edge_write_before_character(&self) -> bool {
        true
    }

    /// R2 written with the running C0 raises the HSYNC at once, part-way through the character
    /// (ACCC 14.7.1).
    fn supports_r2_jit(&self) -> bool {
        true
    }

    /// A write the chip applies later (the ASICs): true when it is queued. `fresh`: the CPU began
    /// the write on the very tick the chip takes it (an `OUTI`'s, on the edge).
    fn queue_write(&mut self, _r: u8, _v: u8, _fresh: bool) -> bool {
        false
    }

    /// The queued writes that apply on this tick, if any (called every tick), with their `fresh`.
    fn due_writes(&mut self) -> Option<Vec<(u8, u8, bool)>> {
        None
    }

    /// Whether a write to register `r` is taken at all now.
    fn accepts_write(&self, _core: &Core, _r: u8) -> bool {
        true
    }

    /// Just before register `r` takes `value` (already masked).
    fn before_write(&mut self, _core: &mut Core, _r: u8, _value: u8) {}

    /// Register `r` has just been written: the chip's own side effects.
    fn register_written(&mut self, _core: &mut Core, _r: u8, _previous: PreviousRegisters) {}

    /// R3.JIT (ACCC 14.5.4): an R3l write equal to the running C3l stops the HSYNC at once.
    fn supports_r3_jit(&self) -> bool {
        true
    }

    /// ACCC 17.5: an R1=0 written while C0=0 is still in time to raise the BORDER on CRTC 0, 1
    /// and 2 ("too late" on CRTC 3 and 4).
    fn acknowledges_r1_zero_on_c0_zero(&self) -> bool {
        true
    }

    /// ACCC 17.3: an R1 written equal to C0 is acted on at once. Not on the ASICs, where a value
    /// reaches the comparators with the next character (Shaker AO H and I).
    fn compares_r1_at_write(&self) -> bool {
        true
    }

    /// ACCC 19.7.2: the VSYNC of this C4 is a MID-VSYNC (begins at C0=R0/2): on even frames of
    /// the interlace modes.
    fn mid_vsync(&self, core: &Core) -> bool {
        core.interlaced() && !core.parity_frame
    }

    /// ACCC 18.2.3: an R6 write changes the BORDER at once.
    fn shows_r6_at_once(&self) -> bool {
        false
    }

    // ---- HSYNC ----

    /// First thing on each character, before the HSYNC is counted.
    fn new_character(&mut self, _core: &mut Core) {}

    /// ACCC §14.5.2: writing R3l=0 while an HSYNC is running cancels it on CRTC 1; the others
    /// treat 0 as a count to reach (after overflowing).
    fn zero_r3_cancels_running_hsync(&self) -> bool {
        false
    }

    /// ACCC §15.3.4/5: when C0=R2 falls on the character an HSYNC ends, C3l is not zeroed: the
    /// HSYNC goes on until the counter comes round to R3l (or R3l is rewritten). CRTC 1 to 4.
    fn keeps_c3_when_hsync_chains(&self) -> bool {
        true
    }

    /// ACCC §15.3.4: and CRTC 1 drops the HS pin and raises it again too fast to be seen on the
    /// screen (one tick here), which is enough for the Gate Array to count a second HSYNC from
    /// there. The others hold the pin up, in one piece.
    fn drops_hs_between_chained_hsyncs(&self) -> bool {
        false
    }

    /// Ticks between the chip deciding its HSYNC, on its character clock or on a register
    /// write, and the HS pin showing it (see `Core::drive_hs`). The chips are not equally fast:
    /// the CRTC 2 is the fastest (0), then the CRTC 0 (1), then the CRTC 1 (2).
    ///
    /// The order and the step of one tick are ACCC 14.7.1's: the black of the HSYNC starts on
    /// the 4th mode-2 pixel of the character with a CRTC 2, the 5th with a CRTC 0, the 6th
    /// with a CRTC 1. And ACCC 27.7.2: the HSYNC ends "more or less late on a 1/16th MHz
    /// scale", which is what makes the Gate Array's interrupt come on another T-state of the
    /// Z80 from a chip to another. The Gate Array times its interrupt from the pin's fall and
    /// the Z80 looks at it every 4 ticks: with a CRTC 2 or a CRTC 0 it is in time for the same
    /// T-state, with a CRTC 1 it waits for the next one. Seen on real machines: Shaker DI A's
    /// "HSYNC OFF on 0/16 MHz" column for the CRTC 0 (SET n,(IX+n'): #40, CP (IX+n): C2/C2),
    /// the user's photos of INTPOS2 and INTREP for the CRTC 1 and 2 (the CRTC 2's interrupt
    /// lands a microsecond earlier in some alignments than the CRTC 1's, the same program and
    /// the same R3). And with a card that slows the INT wire by a tick (an M4), the CRTC 0's
    /// interrupt misses its T-state and the CRTC 2's does not (INTPOS, see
    /// `LOADED_INTERRUPT_DELAY_TICKS`).
    ///
    /// (The black of the HSYNC shows them; the mode does not, which the Gate Array takes on a
    /// count of its own character clock, see `GaKind::MODE_TICKS`.)
    ///
    /// 1 is the CRTC 0's, and the ASICs' (ACCC 27.7.2: the CRTCs 2, 3 and 4 generally give the
    /// CRTC 0's results).
    fn hs_output_delay_ticks(&self) -> u8 {
        1
    }

    /// Whether the HS pin falls in the middle of a tick, half a tick after the place
    /// [`Self::hs_output_delay_ticks`] gives: the CRTC 2's. FITTED: with it the black of the HSYNC
    /// ends on the same pixel as with a CRTC 0, though it starts one sooner (ACCC 9.3.4.2 and
    /// 14.5.4, their drawings; Shaker BI on AMSpiriT).
    ///
    /// The chip's pins have one level a tick here, so half a tick is seen as one of the two around
    /// it, by what reads the pin: the Gate Array's interrupt counter is clocked by the pin itself,
    /// no clock between, and still finds it before the CRTC 0's (`CrtcPin::HS`, see
    /// [`Self::hs_output_delay_ticks`]); the black is clocked, and finds both on the same edge
    /// (`CrtcPin::HS_AT_CLOCK`).
    fn hs_falls_in_mid_tick(&self) -> bool {
        false
    }

    /// The ticks (16 MHz) between the chip's VSYNC and its VS pin. One on the three chips of the
    /// CPC: with it a CRTC 0, 1 and 2 under the 40010 of the schematic give the DT pictures of
    /// Shaker as the older Gate Array did (with none, or the HS pin's delay, 16 of them were two
    /// pixels off on the CRTC 1 and 2: the pixel the vertical blanking starts on, see
    /// `Core::drive_vs`). FITTED: not measured on a real chip.
    ///
    /// The CRTC 1's VSYNC is then on the Gate Array's pin a tick before its HSYNC falls, when
    /// both come with the same character: see `GaKind::VSYNC_COUNT_SETTLES`.
    ///
    /// The ASICs (CRTC 3 and 4) have none: their CRTC and Gate Array are one chip.
    fn vs_output_delay_ticks(&self) -> u8 {
        1
    }

    /// The HSYNC has just ended (its last character).
    fn hsync_ended(&mut self, _core: &mut Core) {}

    /// C0=R2 does not start an HSYNC on this character.
    fn hsync_start_blocked(&self) -> bool {
        false
    }

    /// R3l rewritten now starts a new HSYNC that goes on counting C3l: the HSYNC ended on this
    /// character, where C0=R2 again (ACCC §15.3.3, CRTC 0).
    fn r3_write_restarts_hsync(&self, _core: &Core) -> bool {
        false
    }

    /// The ASICs only (CRTC 3 and 4), which are the CRTC and the Gate Array in one chip: an
    /// HSYNC that ends now ends, for the interrupt, with the line (see the ASIC's). The others
    /// have no wire to say such a thing.
    fn hsync_ends_with_line(&self, _core: &Core) -> bool {
        false
    }

    /// An OUT to a port that also selects this chip for a read (A14=0, A9=A8=1) makes it drive the
    /// data bus against the Z80: the lines are ANDed (PALA14B: only the real 6128's CRTC 1 does it;
    /// the photos of a CRTC 0 and a CRTC 2 show the Z80's byte intact).
    fn drives_bus_in_a_write(&self) -> bool {
        false
    }

    /// The byte read on the data bus while the chip's register file is *written* (RS high, R/W
    /// low) and nothing drives the bus (an IN from the write port), if it is not the board's
    /// floating one. `None` but for the CRTC 1. The chip's data pins stay inputs: see
    /// `Crtc::bus_when_written`.
    fn left_on_the_bus_when_written(&self) -> Option<u8> {
        None
    }

    // ---- lines and frames ----

    /// An R0 lowered, written during the character C0=R0 itself, still ends the line there
    /// (CRTC 0: Overflow, Logon System; lowered below C0 later, C0 counts on to 255).
    fn r0_lowered_on_c0_ends_line(&self) -> bool {
        false
    }

    /// CRTC 3/4: an R0 taken on the very edge the CPU began writing it (an `OUTI`), that reaches
    /// the comparators on the edge ending the line (C0=R0), does not stop that end.
    fn r0_on_its_end_edge_ends_line(&self) -> bool {
        false
    }

    /// CRTC 3/4: an R0 lowered below C0 ends the line at once (C0 >= R0); the other chips
    /// let C0 count on to 255 and wrap (AMSpiriT Lite and CPCSE, Shaker A3/A5-A7 R0 ruptures).
    fn line_ends_past_r0(&self) -> bool {
        false
    }

    /// C0 wrapping from 255 to 0 (an R0 lowered under C0) starts the display again like a line
    /// start. ACCC 17.1: not on CRTC 0, "yet to be verified on the other CRTC's"; only the
    /// C0=R0 comparison enables it (Longshot, CPCWiki, 11.12.2026, likely on CRTC 2 too).
    fn c0_wrap_enables_display(&self) -> bool {
        true
    }

    /// C0 has just gone back to 0 through R0, before anything is counted (CRTC 0's R0=0 freeze).
    fn line_wraps(&mut self, _core: &mut Core) {}

    /// C0 has gone back to 0 through R0: move C9/C4 (and the adjustment); true when a new frame
    /// starts.
    fn count_line(&mut self, core: &mut Core) -> bool;

    /// After `count_line`: the states a chip evaluates at the start of a line (parities, CRTC 2's
    /// Last Line).
    fn line_started(&mut self, _core: &mut Core, _new_frame: bool, _c4_before: u8) {}

    /// Each character, after the line end (if any) has been counted.
    fn character_counted(&mut self, _core: &mut Core) {}

    /// Whether C9 is on the last line of the character row.
    fn c9_is_last(&self, core: &Core) -> bool {
        core.vlc == core.regs[9]
    }

    /// C9 as it goes out on RA0-RA4 to build the video address.
    fn c9_vma(&self, core: &Core) -> u8 {
        core.vlc.value()
    }

    // ---- BORDER ----

    /// The BORDER by R6, evaluated each character.
    fn border_r6(&mut self, core: &mut Core) -> bool {
        core.vcc >= core.regs[6]
    }

    /// CRTC 0 and 2 (ACCC 17.6.2): when C0 reaches R0 with the display still on (R1 not
    /// reached), they send BORDER ON to the Gate Array 0.5 usec too early: one byte of border
    /// before C0 returns to 0.
    fn anticipates_border_byte(&self) -> bool {
        false
    }

    /// ACCC 18.3.2: on the first line of a frame with R6=0, CRTC 0 and 2 alternate a byte of BORDER
    /// and a byte of video (Shaker B7 I and AP on a real CPC). The KUKU photo of one CRTC 0 shows a
    /// solid line instead; what makes that machine differ is not known.
    fn has_r6_zero_conflict(&self) -> bool {
        false
    }

    // ---- VSYNC ----

    /// Each character, before a VSYNC start is looked at.
    fn before_vsync_check(&mut self, _core: &mut Core) {}

    /// The VSYNC may start on this character (C4=R7 holds).
    fn vsync_may_start_here(&self, _core: &Core) -> bool {
        true
    }

    /// The C4=R7 condition is blocked (CRTC 0's BLOCKED VSYNC).
    fn vsync_blocked(&self) -> bool {
        false
    }

    /// The VSYNC is refused this time and the C4=R7 occurrence is spent (CRTC 0, R0<2).
    fn vsync_refused(&self) -> bool {
        false
    }

    /// A VSYNC begun in the middle of a line does not count that line (CRTC 0, ACCC 16.4.1).
    fn vsync_counts_from_next_line(&self) -> bool {
        false
    }

    /// CRTC 0 (ACCC 16.4.1.2): with R0=0, C0 staying at 0, the VSYNC line counter C3h is frozen
    /// like all the other counters, and a VSYNC does not end.
    fn vsync_counter_frozen_on_r0_zero(&self, _core: &Core) -> bool {
        false
    }

    /// CRTC 2 (ACCC §16.4.3): a VSYNC condition met while an HSYNC runs makes a GHOST VSYNC.
    fn ghost_vsync_during_hsync(&self) -> bool {
        false
    }

    /// Each character, after the VSYNC start has been looked at.
    fn after_vsync_check(&mut self, _core: &mut Core) {}

    // ---- video pointer ----

    /// C0=R1 (a row's last line: VMA' takes the next row's address).
    fn r1_reached(&mut self, core: &mut Core) {
        if self.c9_is_last(core) {
            core.crtc_vma_prime = core.crtc_vma;
        }
    }

    /// At C0=0: VMA takes VMA' (the frame's first line takes R12/R13 first).
    fn reload_vma(&mut self, core: &mut Core) {
        if core.vcc == 0 && core.vlc == 0 {
            core.crtc_vma_prime = core.base_address();
        }
        core.crtc_vma = core.crtc_vma_prime;
    }

    /// Each character, once VMA has been reloaded (CRTC 1's R1=0 latch).
    fn after_vma_reload(&mut self, _core: &mut Core) {}

    /// Nothing the chip keeps of the character it stands on is for the next one to act on or to
    /// forget: past C0=2 and between the events of a line (C0 on R0, R1 or R2), its character
    /// then only counts. (What [`Crtc::shortcut_plain_characters`](super::Crtc) asks.)
    fn waits_for_no_character(&self) -> bool {
        true
    }

    // ---- tools and snapshots ----

    /// The counters have been restored from a snapshot.
    fn restored(&mut self, _core: &mut Core) {}

    /// The CRTC 0 "last line of the frame" state (diagnostics).
    fn last_line(&self) -> bool {
        false
    }
}

/// A chip chosen at run time, for the tests and tools that go over the CRTC types (the boards
/// hold theirs by value, see `video.rs`): every call goes to the chip in the box.
impl CrtcChip for Box<dyn CrtcChip> {
    #[inline]
    fn crtc_type(&self) -> CrtcType {
        (**self).crtc_type()
    }

    #[inline]
    fn state(&self) -> ChipState {
        (**self).state()
    }

    #[inline]
    fn become_variant(&mut self, variant: CrtcType) -> bool {
        (**self).become_variant(variant)
    }

    #[inline]
    fn name(&self) -> &'static str {
        (**self).name()
    }

    #[inline]
    fn write_mask(&self, reg: u8) -> u8 {
        (**self).write_mask(reg)
    }

    #[inline]
    fn read_register(&self, context: &ReadContext) -> u8 {
        (**self).read_register(context)
    }

    #[inline]
    fn read_status(&self, context: &ReadContext) -> u8 {
        (**self).read_status(context)
    }

    #[inline]
    fn hsync_width(&self, r3: u8) -> Option<u8> {
        (**self).hsync_width(r3)
    }

    #[inline]
    fn vsync_width(&self, r3: u8) -> u8 {
        (**self).vsync_width(r3)
    }

    #[inline]
    fn display_skew(&self, r8: u8) -> DisplaySkew {
        (**self).display_skew(r8)
    }

    #[inline]
    fn reset(&mut self, core: &mut Core) {
        (**self).reset(core)
    }

    #[inline]
    fn samples_write_at(&self, phase: u8) -> bool {
        (**self).samples_write_at(phase)
    }

    #[inline]
    fn write_setup_ticks(&self) -> u8 {
        (**self).write_setup_ticks()
    }

    #[inline]
    fn hs_falls_in_mid_tick(&self) -> bool {
        (**self).hs_falls_in_mid_tick()
    }

    #[inline]
    fn takes_edge_write_before_character(&self) -> bool {
        (**self).takes_edge_write_before_character()
    }

    #[inline]
    fn supports_r2_jit(&self) -> bool {
        (**self).supports_r2_jit()
    }

    #[inline]
    fn queue_write(&mut self, r: u8, v: u8, fresh: bool) -> bool {
        (**self).queue_write(r, v, fresh)
    }

    #[inline]
    fn due_writes(&mut self) -> Option<Vec<(u8, u8, bool)>> {
        (**self).due_writes()
    }

    #[inline]
    fn accepts_write(&self, core: &Core, r: u8) -> bool {
        (**self).accepts_write(core, r)
    }

    #[inline]
    fn before_write(&mut self, core: &mut Core, r: u8, value: u8) {
        (**self).before_write(core, r, value)
    }

    #[inline]
    fn register_written(&mut self, core: &mut Core, r: u8, previous: PreviousRegisters) {
        (**self).register_written(core, r, previous)
    }

    #[inline]
    fn supports_r3_jit(&self) -> bool {
        (**self).supports_r3_jit()
    }

    #[inline]
    fn acknowledges_r1_zero_on_c0_zero(&self) -> bool {
        (**self).acknowledges_r1_zero_on_c0_zero()
    }

    #[inline]
    fn compares_r1_at_write(&self) -> bool {
        (**self).compares_r1_at_write()
    }

    #[inline]
    fn mid_vsync(&self, core: &Core) -> bool {
        (**self).mid_vsync(core)
    }

    #[inline]
    fn shows_r6_at_once(&self) -> bool {
        (**self).shows_r6_at_once()
    }

    #[inline]
    fn new_character(&mut self, core: &mut Core) {
        (**self).new_character(core)
    }

    #[inline]
    fn zero_r3_cancels_running_hsync(&self) -> bool {
        (**self).zero_r3_cancels_running_hsync()
    }

    #[inline]
    fn keeps_c3_when_hsync_chains(&self) -> bool {
        (**self).keeps_c3_when_hsync_chains()
    }

    #[inline]
    fn drops_hs_between_chained_hsyncs(&self) -> bool {
        (**self).drops_hs_between_chained_hsyncs()
    }

    #[inline]
    fn hs_output_delay_ticks(&self) -> u8 {
        (**self).hs_output_delay_ticks()
    }

    #[inline]
    fn vs_output_delay_ticks(&self) -> u8 {
        (**self).vs_output_delay_ticks()
    }

    #[inline]
    fn hsync_ended(&mut self, core: &mut Core) {
        (**self).hsync_ended(core)
    }

    #[inline]
    fn hsync_start_blocked(&self) -> bool {
        (**self).hsync_start_blocked()
    }

    #[inline]
    fn r3_write_restarts_hsync(&self, core: &Core) -> bool {
        (**self).r3_write_restarts_hsync(core)
    }

    #[inline]
    fn hsync_ends_with_line(&self, core: &Core) -> bool {
        (**self).hsync_ends_with_line(core)
    }

    #[inline]
    fn drives_bus_in_a_write(&self) -> bool {
        (**self).drives_bus_in_a_write()
    }

    #[inline]
    fn left_on_the_bus_when_written(&self) -> Option<u8> {
        (**self).left_on_the_bus_when_written()
    }

    #[inline]
    fn r0_lowered_on_c0_ends_line(&self) -> bool {
        (**self).r0_lowered_on_c0_ends_line()
    }

    #[inline]
    fn r0_on_its_end_edge_ends_line(&self) -> bool {
        (**self).r0_on_its_end_edge_ends_line()
    }

    #[inline]
    fn line_ends_past_r0(&self) -> bool {
        (**self).line_ends_past_r0()
    }

    #[inline]
    fn c0_wrap_enables_display(&self) -> bool {
        (**self).c0_wrap_enables_display()
    }

    #[inline]
    fn line_wraps(&mut self, core: &mut Core) {
        (**self).line_wraps(core)
    }

    #[inline]
    fn count_line(&mut self, core: &mut Core) -> bool {
        (**self).count_line(core)
    }

    #[inline]
    fn line_started(&mut self, core: &mut Core, new_frame: bool, c4_before: u8) {
        (**self).line_started(core, new_frame, c4_before)
    }

    #[inline]
    fn character_counted(&mut self, core: &mut Core) {
        (**self).character_counted(core)
    }

    #[inline]
    fn c9_is_last(&self, core: &Core) -> bool {
        (**self).c9_is_last(core)
    }

    #[inline]
    fn c9_vma(&self, core: &Core) -> u8 {
        (**self).c9_vma(core)
    }

    #[inline]
    fn border_r6(&mut self, core: &mut Core) -> bool {
        (**self).border_r6(core)
    }

    #[inline]
    fn anticipates_border_byte(&self) -> bool {
        (**self).anticipates_border_byte()
    }

    #[inline]
    fn has_r6_zero_conflict(&self) -> bool {
        (**self).has_r6_zero_conflict()
    }

    #[inline]
    fn before_vsync_check(&mut self, core: &mut Core) {
        (**self).before_vsync_check(core)
    }

    #[inline]
    fn vsync_may_start_here(&self, core: &Core) -> bool {
        (**self).vsync_may_start_here(core)
    }

    #[inline]
    fn vsync_blocked(&self) -> bool {
        (**self).vsync_blocked()
    }

    #[inline]
    fn vsync_refused(&self) -> bool {
        (**self).vsync_refused()
    }

    #[inline]
    fn vsync_counts_from_next_line(&self) -> bool {
        (**self).vsync_counts_from_next_line()
    }

    #[inline]
    fn vsync_counter_frozen_on_r0_zero(&self, core: &Core) -> bool {
        (**self).vsync_counter_frozen_on_r0_zero(core)
    }

    #[inline]
    fn ghost_vsync_during_hsync(&self) -> bool {
        (**self).ghost_vsync_during_hsync()
    }

    #[inline]
    fn after_vsync_check(&mut self, core: &mut Core) {
        (**self).after_vsync_check(core)
    }

    #[inline]
    fn r1_reached(&mut self, core: &mut Core) {
        (**self).r1_reached(core)
    }

    #[inline]
    fn reload_vma(&mut self, core: &mut Core) {
        (**self).reload_vma(core)
    }

    #[inline]
    fn after_vma_reload(&mut self, core: &mut Core) {
        (**self).after_vma_reload(core)
    }

    #[inline]
    fn waits_for_no_character(&self) -> bool {
        (**self).waits_for_no_character()
    }

    #[inline]
    fn restored(&mut self, core: &mut Core) {
        (**self).restored(core)
    }

    #[inline]
    fn last_line(&self) -> bool {
        (**self).last_line()
    }
}

/// The chip in a box is saved as its [`ChipState`].
impl serde::Serialize for Box<dyn CrtcChip> {
    fn serialize<S: serde::Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        serde::Serialize::serialize(&self.state(), s)
    }
}

impl<'de> serde::Deserialize<'de> for Box<dyn CrtcChip> {
    fn deserialize<D: serde::Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        <ChipState as serde::Deserialize>::deserialize(d).map(ChipState::into_chip)
    }
}
