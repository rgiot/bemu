//! CRTC 0: Hitachi HD6845S, and the UMC UM6845 (which behaves exactly like
//! it, ACCC §4.2 note 3).
//!
//! Its vertical logic works on precise positions of C0 (ACCC §13.2.1): on C0=0 and 1 it decides
//! whether the line is the frame's last one (a latched state), on C0=2 whether the additional
//! management (R5 lines, interlace line) goes on; with R0<2 those positions are never reached and
//! the counters freeze (R0=0) or overflow (R0=1). It also has the BLOCKED VSYNC of ACCC 16.4.1.

use super::core::Core;
use super::model::{pointer_mask, CrtcChip, CrtcType, DisplaySkew, PreviousRegisters, ReadContext};

/// ACCC §4.3: which bits each register stores. R3 holds both the VSYNC and
/// the HSYNC width, R8 the two skew fields and the interlace mode.
const WRITE_MASK: [u8; 16] = [
    0xff, 0xff, 0xff, 0xff, 0x7f, 0x1f, 0x7f, 0x7f, 0xf3, 0x1f, 0x7f, 0x1f, 0x3f, 0xff, 0x3f, 0xff,
];

/// C0 below which an R7 written with the value of C4 does not start a VSYNC
const BLOCKED_R7_C0: u8 = 2;

/// The tick of the character before a prepared HSYNC of two characters on which the HS pin is
/// high for one tick (see `Crtc0::hsync_starting`): the last one, so that the pin is low for a
/// single tick before the HSYNC itself reaches it.
const PREPARED_HIGH_TICK: u8 = 15;

/// The tick of its first character on which an HSYNC of two characters that was not prepared
/// pulls the HS pin low (see `Crtc0::mark_unprepared`): the pin, a tick behind the chip, has
/// then been high for one tick. It is the tick on which the Gate Array would have taken the
/// HSYNC in (its `HSYNC_SAMPLE_CLOCK`): it reads the low there.
const UNPREPARED_START_LOW_TICK: u8 = 2;

/// The earliest tick of the first character for the low of an HSYNC that becomes one of two
/// characters by a write of R3 (see `Crtc0::mark_unprepared`): a tick after
/// [`UNPREPARED_START_LOW_TICK`], the two are not the same to the Gate Array. On a CPC a write
/// reaches the chip on tick 0 (`OUTI`) or 4 (`OUT (C),r`) of a character, so the low is on tick
/// 3 or 4: between two of the ticks on which the Gate Array takes the HSYNC in (2 and 6), which
/// does not see an end of HSYNC.
const UNPREPARED_WRITE_LOW_TICK: u8 = 3;

#[derive(Debug, Default, Clone, serde::Serialize, serde::Deserialize)]
pub struct Crtc0 {
    /// ACCC 12.2, 10.3.1: the frame's last line, evaluated (C4==R4 && C9==R9) only while C0<2.
    /// Once set it resets C4 and C9 on the next line whatever R4/R9 become; when not set, C4
    /// counts on (up to 127) each time C9==R9, R4 or no R4.
    last_line: bool,
    /// The additional line management armed by default on a last line found at C0<2, disarmed
    /// when C0 reaches 2 (so never on a 2 character line), and the R5 > 0 request seen before
    /// C0=3 (ACCC 13.2.1).
    additional_armed: bool,
    additional_r5: bool,
    /// The running adjustment was asked for by R5>0 (it ends when the count equals R5, read
    /// live) and not by the additional management alone.
    adjust_counts_to_r5: bool,
    /// ACCC §13.7.2: C4 steps at C0=2 after an R0 enlargement out of 1.
    r0_enlarge_steps_c4: bool,
    /// ACCC §13.7.2.2: C9 counts on from the last line up to R5.
    r0_enlarge_c9_to_r5: bool,
    /// With R0=0 (ACCC §13.2.4): how many times C0 has wrapped to 0 since R0 became 0 (0, 1, 2
    /// and more); C9 is frozen from the second one on.
    r0_zero_wraps: u8,
    /// C9 had reached R9 on the first of them: C4 moves on the second.
    r0_zero_c4_pending: bool,
    /// R0=0 at this line end: C9 and C4 are not counted.
    counters_frozen: bool,
    /// ACCC 16.4.1.1: an R7 written with C4's value on C0<2 is a BLOCKED VSYNC: no VSYNC until C4
    /// or R7 changes. (ACCC 16.3's wider "no second VSYNC while the equality is unchanged" made
    /// Shaker CT worse against AMSpiriT, so it is not applied.)
    r7_match: bool,
    /// ACCC §13.2.2: the line reached C0=2, which validates the VSYNC test of the next C0=0
    /// (cancelled there): with R0<2 no VSYNC starts.
    vsync_authorized: bool,
    /// An HSYNC of two characters (R3l=2) has been prepared, a character ahead: the characters
    /// left of that preparation, 2 on the character before C0=R2, 1 on the HSYNC's first
    /// character (see `hsync_starting` for what it changes on the HS pin).
    prepared_chars: u8,
    /// The running HSYNC is one of two characters (R3l=2), prepared or not.
    two_wide_pulse: bool,
    /// Characters during which an R3l=2 just written is "just before the pulse" (see
    /// `hsync_starting`).
    r3_just_two: u8,
    /// The HSYNC was started by an R2.JIT: an ordinary HSYNC on the pin, as on the other CRTCs
    /// (Shaker AR A: an R3l=2 one stayed black for one of its two characters only).
    late_pulse: bool,
    /// The tick of the character on which the HS pin is to be pulled low for a tick (see
    /// `mark_unprepared`).
    hs_low_at: Option<u8>,
    /// The HSYNC ended as C0 reached its current value: C0=R2 is not looked at on that character
    /// (Shaker AT E: R2 moved during the pulse to where it ends does not start another one; CRTCs
    /// 1-4 start it, AT E and BCOPY A there).
    hsync_ended_on_char: bool,
    /// C0 is at 0 or 1 after a 255 -> 0 wrap (R0 below C0): no line started, so the last-line
    /// state is not assessed again (Overflow's previews write R0 = 15 at C0 = 183 on the frame's
    /// last line, and AMSpiriT, like the real CPC, keeps that line's state through the wrap)
    c0_wrapped: bool,
    /// A line ended on this character (what tells C0 reaching 0 by a line end from a wrap)
    line_just_ended: bool,
    /// ACCC 10.3.1.2 / 11.2.2: R9 written on C0==R0 while C9 equalled its old value: the line end
    /// compares C9 with the old R9 first (C4 steps), then counts C9 on (both move).
    r9_written_on_r0_match: bool,
}

impl Crtc0 {
    pub fn new() -> Self {
        Crtc0 {
            vsync_authorized: true,
            ..Default::default()
        }
    }

    /// An HSYNC of two characters that the chip had not prepared (R3l=2 written on the
    /// character before it, or during its first character) pulls the HS pin low for one tick,
    /// on the tick `earliest` of the HSYNC's first character or when R3 is written if that is
    /// later, and the HSYNC goes on.
    ///
    /// The Gate Array does not show such an HSYNC as black from there on (see
    /// `GateArray::hs_shown_until`): HBL needs these pulses unblanked, the first kind wholly,
    /// the second from its second character. As for the rest of this chip's R3l=2 HSYNCs (see
    /// `hsync_starting`), no measurement is behind the low: it is what the pin has to carry for
    /// the Gate Array to know.
    fn mark_unprepared(&mut self, core: &mut Core, earliest: u8) {
        if core.phase_ticks >= earliest {
            core.hs_glitch = true;
        } else {
            self.hs_low_at = Some(earliest);
        }
    }

    /// R8=3: interlace sync and video mode.
    fn ivm(core: &Core) -> bool {
        core.regs[8] & 3 == 3
    }

    /// ACCC 12.2: while C0<2, CRTC 0 decides whether this is the frame's last line; it no
    /// longer looks at R4/R9 afterwards.
    fn assess_last_line(&mut self, core: &Core) {
        if !core.in_vertical_adjust {
            self.last_line = core.vcc == core.regs[4] && self.c9_is_last(core);
            self.additional_armed = self.last_line;
            self.additional_r5 = self.last_line && core.regs[5] > 0;
        }
    }

    /// The last two characters of a row's last line (the OUTI's 4th and 5th microseconds of
    /// Shaker B6 A reach C0=R0-1 and R0 here): they compare R7 with the next row's C4.
    fn ends_row_for_r7(&self, core: &Core) -> bool {
        core.hcc.wrapping_add(1) >= core.regs[0]
            && core.hcc <= core.regs[0]
            && self.c9_is_last(core)
    }

    /// ACCC 13.2.1: C0=2 on the last line decides the additional lines; an R5 programmed before
    /// C0=3 asks for them.
    fn assess_additional_line(&mut self, core: &Core) {
        if self.last_line && !core.in_vertical_adjust {
            if core.hcc == 2 {
                self.additional_armed = false;
            }
            if core.hcc <= 2 {
                self.additional_r5 = core.regs[5] > 0;
            }
        }
    }

    /// ACCC 11.2.2: the adjustment that R5 asked for (or a C0=1 write, see `register_written`)
    /// is counted on C9 itself, against R9 while C4==R4 and against R5 once C4<>R4.
    fn counts_c9_against_r9_and_r5(&self, core: &Core) -> bool {
        self.adjust_counts_to_r5 && !core.interlace_extra_line && !core.ivm_lines
    }

    /// One line end of that adjustment (C9 is `vtac`): true when it ends (the C9 of the new line
    /// equals R5, which sets the last line state again: C4 and C9 go to 0).
    fn adjust_step(&mut self, core: &mut Core, r9_on_r0: bool) -> bool {
        if core.vcc == core.regs[4] {
            if r9_on_r0 {
                // compared with the old R9 first: C4 steps, then C9 against R5 (ACCC 11.2.2)
                core.vcc += 1;
                core.vtac = (core.vtac + 1) & 0x1f;
                return core.vtac == core.regs[5] & 0x1f;
            }
            if core.vtac == core.regs[9] & 0x1f {
                core.vtac = 0;
                core.vcc += 1;
            } else {
                core.vtac = (core.vtac + 1) & 0x1f;
            }
            false
        } else {
            core.vtac = (core.vtac + 1) & 0x1f;
            core.vtac == core.regs[5] & 0x1f
        }
    }

    /// The vertical counting of a line whose counters are managed (C0 reached 1 or more).
    fn count_managed_line(&mut self, core: &mut Core) -> bool {
        let mut new_frame = false;
        let r9_on_r0 = std::mem::take(&mut self.r9_written_on_r0_match);
        if self.r0_enlarge_c9_to_r5 {
            self.last_line = false;
            core.vlc += 1;
            if core.vlc.value() == core.regs[5] & 0x1f {
                self.r0_enlarge_c9_to_r5 = false;
                core.vcc.reset();
                core.vlc.reset();
                new_frame = true;
            }
        } else if core.in_vertical_adjust {
            // VCC/VLC are held here; only the adjust counter advances, one raster line at a time,
            // until it has topped up the frame by R5 extra lines.
            let extra = u8::from(core.interlace_extra_line);
            let ended = if self.counts_c9_against_r9_and_r5(core) {
                self.adjust_step(core, r9_on_r0)
            } else if self.adjust_counts_to_r5 {
                // ACCC 11.3: there is no C5, C9 counts on to R5, read live: an R5 lowered below
                // the count makes the 5 bit counter overflow and go round up to the new value
                core.vtac = (core.vtac + 1) & 0x1f;
                core.vtac == (core.regs[5].wrapping_add(extra)) & 0x1f
            } else {
                core.vtac += 1;
                core.vtac >= core.regs[5].saturating_add(extra)
            };
            if ended {
                self.last_line = false;
                core.end_adjustment();
                new_frame = true;
            }
        } else {
            // ACCC 12.2 / 10.3.1: the latched last-line state, or else C9==R9 at this very
            // moment decides everything
            let ivm_now = Self::ivm(core);
            let end_of_row = if self.last_line {
                true
            } else {
                let r9 = core.regs[9];
                let pf = u8::from(core.parity_frame);
                match (core.ivm_lines, ivm_now) {
                    (false, false) => core.vlc == r9,
                    // the line where R8 goes to 3: C9 against R9 with the parity
                    (false, true) => core.vlc.value() == (r9 | pf),
                    (true, true) => self.c9_is_last(core),
                    // back to normal: C9.VMA against R9
                    (true, false) => self.c9_vma(core) == r9,
                }
            };
            if self.last_line {
                self.last_line = false;
                let extra = core.interlaced() && core.parity_r6;
                if self.additional_r5 && !extra && !core.ivm_lines && !ivm_now {
                    // ACCC 11.2.2: the last line's own end is already counted as in the
                    // adjustment, with the R4/R9 values of this moment (a write after C0=1
                    // changes it: C9 counts on instead of going back to 0)
                    core.in_vertical_adjust = true;
                    self.adjust_counts_to_r5 = true;
                    core.interlace_extra_line = false;
                    core.vtac = core.vlc.value();
                    core.vlc.reset();
                    if self.adjust_step(core, r9_on_r0) {
                        self.last_line = false;
                        core.end_adjustment();
                        new_frame = true;
                    }
                    core.ivm_lines = ivm_now;
                    core.parity_c9 = core.parity_frame;
                    return new_frame;
                }
                core.vlc.reset();
                core.vcc += 1;
                if !(self.additional_armed || self.additional_r5 || extra) {
                    core.vcc.reset();
                    new_frame = true;
                } else {
                    core.in_vertical_adjust = true;
                    self.adjust_counts_to_r5 = self.additional_r5;
                    core.interlace_extra_line = extra;
                    core.vtac = 0;
                }
            } else if end_of_row {
                core.vlc.reset();
                core.vcc += 1;
            } else if r9_on_r0 && !core.ivm_lines && !ivm_now {
                // ACCC 10.3.1.2: C9 matched the old R9: C4 steps, and C9 counts on as well
                core.vlc += 1;
                core.vcc += 1;
            } else {
                core.vlc += 1;
            }
            core.ivm_lines = ivm_now;
            // parity of the C9 lines of the next row
            core.parity_c9 = if ivm_now && core.regs[9] & 1 != 0 {
                (core.vcc.value() & 1 != 0) ^ core.parity_frame
            } else {
                core.parity_frame
            };
        }
        new_frame
    }
}

impl CrtcChip for Crtc0 {
    fn state(&self) -> super::model::ChipState {
        super::model::ChipState::Crtc0(self.clone())
    }

    fn crtc_type(&self) -> CrtcType {
        CrtcType::Crtc0
    }

    fn name(&self) -> &'static str {
        "HD6845S"
    }

    fn keeps_c3_when_hsync_chains(&self) -> bool {
        false
    }

    fn write_mask(&self, reg: u8) -> u8 {
        WRITE_MASK.get(usize::from(reg)).copied().unwrap_or(0)
    }

    /// ACCC §21.2.1: only the 5 low bits of the register number count; R12
    /// to R17 can be read (R12, R14, R16 are 6 bits wide), anything else
    /// reads 0.
    fn read_register(&self, context: &ReadContext) -> u8 {
        match context.selected & 0x1f {
            number @ 12..=17 => context.register(number) & pointer_mask(number),
            _ => 0,
        }
    }

    /// ACCC §21.3.2: no status register; "my CPC CRTC 0 randomly returns 255
    /// or 127 on this port".
    fn read_status(&self, context: &ReadContext) -> u8 {
        if context.noise {
            0xff
        } else {
            0x7f
        }
    }

    /// ACCC §14.6: with R3l = 0, CRTC 0 does not produce an HSYNC.
    fn hsync_width(&self, r3: u8) -> Option<u8> {
        Some(r3 & 0x0f).filter(|width| *width != 0)
    }

    /// ACCC §14.1: R3h, 0 meaning 16.
    fn vsync_width(&self, r3: u8) -> u8 {
        match r3 >> 4 {
            0 => 16,
            width => width,
        }
    }

    /// ACCC §19.1: R8 bits 5-4.
    fn display_skew(&self, r8: u8) -> DisplaySkew {
        skew_from_r8(r8)
    }

    fn reset(&mut self, _core: &mut Core) {
        // the counters sit on the last line of the frame
        *self = Crtc0 {
            last_line: true,
            ..Crtc0::new()
        };
    }

    // ---- register writes ----

    /// ACCC §13.2.1: C9 is no longer managed while R0=0, and R4, R5 and R9 updates are ignored
    /// with it (R8 still is).
    fn accepts_write(&self, core: &Core, r: u8) -> bool {
        !(core.regs[0] == 0 && matches!(r, 4 | 5 | 9))
    }

    /// ACCC 16.4.1.1: R7 given the value of C4 on C0=0/1 is a BLOCKED VSYNC: it does not start,
    /// nor can it until C4 or R7 changes. On a row's last line, C0=R0 is already the next row's
    /// C0<2 (ACCC 16.4; Shaker B6 A, "R7 LAST CHANCE 4TH uSec ON C0=0": the real CRTC 0 prints #1E).
    fn before_write(&mut self, core: &mut Core, r: u8, value: u8) {
        if r == 7
            && !core.vsync()
            && core.vcc.value() == value
            && core.vcc.value() != core.regs[7]
            && (core.hcc < BLOCKED_R7_C0 || self.ends_row_for_r7(core))
        {
            self.r7_match = true;
        }
    }

    fn register_written(&mut self, core: &mut Core, r: u8, previous: PreviousRegisters) {
        // ACCC §13.2.4: R0=0 written on the C0=0 that has just updated the counters makes it the
        // first C0=0 with R0=0; the next wrap is the second (C4 moves once if C9 reached R9)
        if r == 0
            && core.regs[0] == 0
            && previous.r0 > 1
            && core.hcc == 0
            && self.r0_zero_wraps == 0
        {
            let hiccup = !core.in_vertical_adjust && self.c9_is_last(core);
            self.r0_zero_c4_pending = hiccup;
            if hiccup && core.vcc == core.regs[4] {
                self.r0_enlarge_c9_to_r5 = true;
            }
            self.r0_zero_wraps = 1;
        }
        // ACCC §13.7.2: R0 enlarged out of 1 when C0=1 and C9=R9 overflows C4
        // (even if C4<>R4); the step itself lands at C0=2.
        if r == 0
            && core.hcc == 1
            && previous.r0 == 1
            && core.regs[0] > 1
            && self.c9_is_last(core)
            && !core.in_vertical_adjust
        {
            self.r0_enlarge_steps_c4 = true;
        }
        if r == 3 && self.hsync_is_two_wide(core) && previous.r3l != 2 {
            self.r3_just_two = 2;
        }
        // R3l=2 written during the first character of an HSYNC that was not one of two
        // characters (HBL's panel: R3=7, then 2 once the HSYNC has begun): it becomes one,
        // unprepared. Written later, C3l is past 1 and the pulse ends or runs on as an ordinary
        // one (Shaker AY C keeps it black).
        if r == 3
            && core.hsync()
            && core.hsc == 0
            && self.hsync_is_two_wide(core)
            && !self.two_wide_pulse
            && !self.late_pulse
        {
            self.two_wide_pulse = true;
            self.mark_unprepared(core, UNPREPARED_WRITE_LOW_TICK);
        }
        // R2.JIT (see `Crtc::do_write_register`): the pulse starts now, unprepared
        if r == 2 && !core.hsync() && core.hcc == core.regs[2] {
            self.late_pulse = true;
        }
        // R2 moved to the next character with R3l already 2: its HSYNC is prepared from now
        // (Shaker AR B1, as on AMSpiriT and a real CPC), which is as good as from the start of
        // the character
        if r == 2
            && self.hsync_is_two_wide(core)
            && !core.hsync()
            && (if core.hcc == core.regs[0] { 0 } else { core.hcc.wrapping_add(1) }) == core.regs[2]
        {
            self.prepared_chars = 2;
            self.two_wide_pulse = true;
        }
        // a prepared R3l=2 HSYNC that turns out wide (R3 raised on the very character R2 names,
        // HBL's main sync) goes on as an ordinary one
        if r == 3
            && self.prepared_chars > 0
            && core.hcc == core.regs[2]
            && !self.hsync_is_two_wide(core)
        {
            self.prepared_chars = 0;
            self.two_wide_pulse = false;
        }
        if r == 6 {
            if self.counters_frozen {
                core.latch_r6_in_frozen_line();
            }
            core.latch_r6_written_with_c4();
            core.parity_from_r6_written();
        }
        // CRTC 0 keeps assessing the last line while C0<2 (ACCC 12.2)
        if (r == 4 || r == 9) && core.hcc < 2 {
            let was_last = self.last_line && !core.in_vertical_adjust;
            self.assess_last_line(core);
            // ACCC 10.3.1.2 / 12.2: a last line undone on C0==1 starts the vertical adjustment
            // (whatever R5), the current line being its first line
            if was_last && !self.last_line && core.hcc == 1 && !core.ivm_lines {
                core.in_vertical_adjust = true;
                self.adjust_counts_to_r5 = true;
                self.additional_armed = false;
                self.additional_r5 = false;
                core.interlace_extra_line = false;
                core.vtac = core.vlc.value();
                core.vlc.reset();
            }
        }
        if r == 9
            && core.hcc == core.regs[0]
            && core.regs[0] > 1
            && core.vlc.value() == previous.r9 & 0x1f
            && previous.r9 != core.regs[9]
        {
            self.r9_written_on_r0_match = true;
        }
        if r == 5 && core.hcc <= 2 {
            self.assess_additional_line(core);
        }
    }

    // ---- HSYNC ----

    fn new_character(&mut self, _core: &mut Core) {
        self.hsync_ended_on_char = false;
    }

    fn hsync_ended(&mut self, _core: &mut Core) {
        self.hsync_ended_on_char = true;
    }

    fn character_starts(&mut self, core: &mut Core) {
        // The second character of a prepared HSYNC of two characters begins: the HS pin goes
        // low for one tick, at once, and the HSYNC goes on. It is the same short low as the one
        // of a CRTC 1 that chains two HSYNCs (see `Core::drive_hs`), in an HSYNC that began
        // with a short low (see `hsync_starting`), and it is how the Gate Array knows this
        // HSYNC from an ordinary one, whose mode it takes later (see `GateArray::hs_two_wide`).
        //
        // Nothing measured says the HD6845S does this. What was fitted is on the screen: with
        // this chip the mode of an R3l=2 HSYNC is the one of a microsecond into it (HBL and
        // Scroll Factory against AMSpiriT, see `MODE_LATCH_TWO_WIDE_TICKS`), which the Gate
        // Array does with no other HSYNC. It has to learn it from the pin, and no later than
        // this tick: a low at the junction of the two characters is the least that tells it.
        if self.prepared_chars == 1 && self.two_wide_pulse && core.hsync() {
            core.hs_glitch = true;
        }
        self.prepared_chars = self.prepared_chars.saturating_sub(1);
        self.r3_just_two = self.r3_just_two.saturating_sub(1);
    }

    /// R3l=2 and C0=R2 on the next character: the HSYNC of two characters is prepared (see
    /// `hsync_starting`). The character before the pulse is the last of the line when R2=0
    /// (Overflow's "Hi-Tech" preview, R0=24 and R3=2 at R2=0).
    fn before_hsync_check(&mut self, core: &mut Core) {
        if self.hsync_is_two_wide(core)
            && (if core.hcc == core.regs[0] { 0 } else { core.hcc.wrapping_add(1) }) == core.regs[2]
            && !core.hsync()
        {
            self.prepared_chars = 2;
            self.two_wide_pulse = true;
        }
        if !core.hsync() {
            self.late_pulse = false;
            self.hs_low_at = None;
            if self.prepared_chars == 0 {
                self.two_wide_pulse = false;
            }
        }
    }

    fn tick_starts(&mut self, core: &mut Core) {
        // a prepared HSYNC of two characters comes on the next character (see `hsync_starting`)
        if core.phase_ticks == PREPARED_HIGH_TICK && self.prepared_chars == 2 {
            core.hs_spike = true;
        }
        if self.hs_low_at == Some(core.phase_ticks) {
            self.hs_low_at = None;
            core.hs_glitch = true;
        }
    }

    fn hsync_start_blocked(&self) -> bool {
        self.hsync_ended_on_char
    }

    fn r3_write_restarts_hsync(&self, core: &Core) -> bool {
        self.hsync_ended_on_char && core.hcc == core.regs[2]
    }

    /// The HS pin of an HSYNC of two characters (R3l=2).
    ///
    /// Prepared a character ahead (R3l was 2 when C0 reached R2-1, or R2 was moved to the next
    /// character): the pin is high for the last tick of the character before the HSYNC
    /// (`tick_starts`), low for the tick after, then the HSYNC reaches it like any other, after
    /// the output delay. The Gate Array, which takes its HSYNC pin in once every four ticks,
    /// reads this short low on the pin itself and has the HSYNC running from the tick the pin
    /// is high again, a tick sooner than it takes an ordinary one in: the black starts a pixel
    /// of mode 2 sooner than with an R3 of 3 or more, and ends where it would (Shaker AR, and
    /// HBL's black boxes against AMSpiriT Lite). The HSYNC ends on the pin when any other does:
    /// the Gate Array's interrupt, timed from that fall, is not moved.
    ///
    /// Not prepared (R3l=2 written on C0=R2-1, HBL's panel): the HSYNC rises like any other,
    /// then the pin goes low for a tick (see `mark_unprepared`).
    ///
    /// Why the chip would do either is not known, and nothing was measured on its pin: the
    /// pictures only show that these HSYNCs are not blanked like the others. These shapes are
    /// the simplest ones found that give the Gate Array, on its HSYNC pin alone, what it needs
    /// to draw them. What they do not carry: an R3l=2 HSYNC that starts where the chip did not
    /// expect it and without R3 being written (C0 reaching R2 by a line cut short) is an
    /// ordinary HSYNC, black for its two characters.
    fn hsync_starting(&mut self, core: &mut Core) {
        if self.prepared_chars == 0 && self.hsync_is_two_wide(core) && self.r3_just_two > 0 {
            self.two_wide_pulse = true;
            self.mark_unprepared(core, UNPREPARED_START_LOW_TICK);
        }
    }

    fn hsync_is_two_wide(&self, core: &Core) -> bool {
        self.hsync_width(core.regs[3]) == Some(2)
    }

    // ---- lines and frames ----

    fn line_wraps(&mut self, core: &mut Core) {
        self.line_just_ended = true;
        // ACCC §13.2.1/§13.2.4: with R0=0, C0 never reaches 1 and C9 stops being managed: the
        // first wrap to C0=0 updates the counters as usual (and arms C4 if C9 reached R9), the
        // second only moves C4 once, then everything is frozen.
        self.counters_frozen = core.regs[0] == 0;
        if self.counters_frozen {
            if self.r0_zero_wraps == 0 {
                // First C0=0 with R0=0: C9 is compared with R9 for the first time. Short of R9 C9 moves
                // on (nothing moves at all while an adjustment is running, ACCC 13.2.3); on R9 the row
                // ends as usual, C9 back to 0 and C4 on (or the frame's end on C4=R4): the user's real
                // CRTC 0 (R0ZTEST: C4=32 C9=7 then 1536, C4=38 C9=7 then 1280 loops) does not keep C9
                // on R9 to move C4 on the next wrap.
                let ends_row = !core.in_vertical_adjust && self.c9_is_last(core);
                if ends_row {
                    self.counters_frozen = false;
                } else if !core.in_vertical_adjust {
                    core.vlc += 1;
                }
            } else if self.r0_zero_wraps == 1 && self.r0_zero_c4_pending {
                // (R0=0 written on the C0=0 that had just counted: C4 moves once, see `register_written`)
                core.vcc += 1;
                self.r0_zero_c4_pending = false;
            }
            self.r0_zero_wraps = self.r0_zero_wraps.saturating_add(1);
        } else {
            self.r0_zero_wraps = 0;
            self.r0_zero_c4_pending = false;
        }
    }

    fn count_line(&mut self, core: &mut Core) -> bool {
        !self.counters_frozen && self.count_managed_line(core)
    }

    fn line_started(&mut self, core: &mut Core, new_frame: bool, c4_before: u8) {
        if new_frame {
            core.r6_frozen_latch = false;
        }
        core.parity_from_r6(new_frame, c4_before);
    }

    fn character_counted(&mut self, core: &mut Core) {
        if core.hcc == 2 && self.r0_enlarge_steps_c4 {
            self.r0_enlarge_steps_c4 = false;
            core.vcc += 1;
            if core.vcc == core.regs[6] && core.regs[6] != 0 {
                core.vertical_border = true;
            }
            // ACCC §13.7.2.2: on a last line the additional management stays
            // active whatever R5 is, and C9 goes on counting (no reset) up to R5
            if self.last_line {
                self.r0_enlarge_c9_to_r5 = true;
            }
        }
        if core.hcc == 0 {
            self.c0_wrapped = !self.line_just_ended;
            self.line_just_ended = false;
        }
        if core.hcc < 2 && !self.c0_wrapped {
            self.assess_last_line(core);
        }
        self.assess_additional_line(core);
    }

    fn takes_edge_write_before_character(&self) -> bool {
        false
    }

    fn r0_lowered_on_c0_ends_line(&self) -> bool {
        true
    }

    fn c0_wrap_enables_display(&self) -> bool {
        false
    }

    fn vsync_counter_frozen_on_r0_zero(&self, core: &Core) -> bool {
        core.regs[0] == 0
    }

    fn c9_is_last(&self, core: &Core) -> bool {
        if core.ivm_lines {
            let r9 = core.regs[9];
            self.c9_vma(core) == (r9 + ((r9 ^ u8::from(core.parity_c9)) & 1)) & 0x1f
        } else {
            core.vlc == core.regs[9]
        }
    }

    /// C0=R1: VMA' takes the next row's address when C9 equals R9. In an R5 adjustment counted
    /// on C9 itself (ACCC 11.2.2) that is the C9 of the adjustment, which runs on past R9: the
    /// address moves on a row there too (Shaker BRETURN B on the real CPC 0 and AMSpiriT: R9
    /// set to 3 on the adjustment's line 1, then to 10 on line 5, moves it after lines 3 and 10).
    fn r1_reached(&mut self, core: &mut Core) {
        let last = if core.in_vertical_adjust && self.adjust_counts_to_r5 && !core.ivm_lines {
            self.c9_vma(core) == core.regs[9] & 0x1f
        } else {
            self.c9_is_last(core)
        };
        if last {
            core.crtc_vma_prime = core.crtc_vma;
        }
    }

    /// ACCC §19.8.1: in IVM, C9 is shifted left with the parity in bit 0; ACCC 11.2.2: there is
    /// no C5, C9 itself counts the lines of an R5 adjustment (and so goes out on RA).
    fn c9_vma(&self, core: &Core) -> u8 {
        if core.in_vertical_adjust && self.adjust_counts_to_r5 && !core.ivm_lines {
            core.vtac & 0x1f
        } else if core.ivm_lines {
            (core.vlc.value() << 1 | u8::from(core.parity_c9)) & 0x1f
        } else {
            core.vlc.value()
        }
    }

    // ---- BORDER ----

    fn border_r6(&mut self, core: &mut Core) -> bool {
        core.latched_r6_border()
    }

    fn anticipates_border_byte(&self) -> bool {
        true
    }

    fn has_r6_zero_conflict(&self) -> bool {
        true
    }

    // ---- VSYNC ----

    /// A blocked VSYNC is released when C4 and R7 differ.
    fn before_vsync_check(&mut self, core: &mut Core) {
        if !core.vsync() && core.vcc != core.regs[7] {
            self.r7_match = false;
        }
    }

    /// ACCC 16.5.1 and 19.5.2: in IVM with R9 odd, on an odd frame, an odd C4 has one line more
    /// than the one before it, and its VSYNC waits a line (until C9.VMA=2).
    fn vsync_may_start_here(&self, core: &Core) -> bool {
        !(core.ivm_lines
            && core.regs[9] & 1 != 0
            && core.parity_frame
            && core.vcc.value() & 1 != 0
            && self.c9_vma(core) == 0)
    }

    fn vsync_blocked(&self) -> bool {
        self.r7_match
    }

    fn vsync_refused(&self) -> bool {
        !self.vsync_authorized
    }

    fn vsync_counts_from_next_line(&self) -> bool {
        true
    }

    fn after_vsync_check(&mut self, core: &mut Core) {
        if core.hcc == 2 {
            self.vsync_authorized = true;
        } else if core.hcc == 0 {
            self.vsync_authorized = false;
        }
    }

    // ---- tools and snapshots ----

    fn restored(&mut self, core: &mut Core) {
        self.adjust_counts_to_r5 = core.in_vertical_adjust;
        self.last_line = false;
    }

    fn last_line(&self) -> bool {
        self.last_line
    }
}

/// The skew field shared by the chips that have one (CRTC 0, 3, 4).
pub(super) fn skew_from_r8(r8: u8) -> DisplaySkew {
    match (r8 >> 4) & 3 {
        3 => DisplaySkew::Blanked,
        delay => DisplaySkew::Delayed(delay),
    }
}
