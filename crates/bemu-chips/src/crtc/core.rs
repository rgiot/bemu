//! The state every CRTC has: the 6845 counter chain, the registers, the pins, the video
//! pointers and the BORDER/sync bookkeeping that the chips share. What a chip does with it
//! (and its own extra state) lives in `type0.rs`, `type1.rs`, `type2.rs` and `asic.rs`.
//!
//! CRTC and Gate Array emulation based on the specifications of the Amstrad CPC CRTC Compendium,
//! by Longshot (CC BY-NC-ND 4.0).

use super::model::{DisplaySkew, Registers};
use super::CrtcPin;
use bemu_base::bits::*;
use bemu_base::chip::PinsBuffer;
use bemu_base::shortcut::Shortcuts;

/// A register write in the CRTC's log: (C0, C4, C9, register, value).
pub(crate) type RegisterWrite = (u8, u8, u8, u8, u8);

#[derive(Debug, serde::Serialize, serde::Deserialize)]
pub struct Core {
    pub(super) pins: PinsBuffer,

    /// Address Register / Selection of the working register
    pub(super) ar: u8,
    /// R0-R17, masked to the bits the chip stores (see [`super::CrtcChip::write_mask`]):
    /// R0 horizontal total, R1 horizontal displayed, R2 HSYNC position,
    /// R3 sync widths, R4 vertical total, R5 vertical total adjust,
    /// R6 vertical displayed, R7 VSYNC position, R8 interlace and skew,
    /// R9 maximum scan line, R10/R11 cursor, R12/R13 display start,
    /// R14/R15 cursor address, R16/R17 light pen.
    pub(super) regs: Registers,

    /// C0, the horizontal character counter: compared with R1 (end of the displayed characters),
    /// R2 (HSYNC) and R0 (end of the line).
    pub hcc: u8,
    /// C4, the vertical character counter (rows): compared with R6 (BORDER), R7 (VSYNC) and R4.
    pub vcc: Bit8Max7,
    /// C9, the scan line in the row, compared with R9.
    pub vlc: Bit8Max5,
    /// C3h, the VSYNC line counter.
    pub vsc: u8,
    /// Characters since the HSYNC started (tools).
    pub hdc: u8,
    /// The adjustment line counter (C5 on the chips that have it), up to R5.
    pub vtac: u8,
    /// C3l, the HSYNC character counter.
    pub hsc: u8,
    /// The HSYNC runs (see [`Core::hsync`]).
    pub(super) hsync_on: bool,
    /// The level sent to the HS pin is low for this tick, while the HSYNC runs inside the chip
    /// (see [`Core::drive_hs`]): the HSYNC ended and started again on this character (ACCC
    /// §15.3.4, CRTC 1).
    pub(super) hs_glitch: bool,
    /// The last levels sent to the HS pin, the newest in bit 0, one bit per tick.
    pub(super) hs_line: u8,
    /// The level the chip gives its VS pin (not the VSYNC itself: a ghost VSYNC of the CRTC 2
    /// runs with the pin low).
    #[serde(default)]
    pub(super) vs_on: bool,
    /// The last levels sent to the VS pin, as `hs_line`.
    #[serde(default)]
    pub(super) vs_line: u8,
    /// The current character is displayed, before what the chip does to DE within it (see
    /// [`Core::set_display`]).
    pub(super) display: bool,
    /// The frame is in its vertical adjustment (R5 lines and/or the interlace line).
    pub(super) in_vertical_adjust: bool,
    /// An extra interlace line follows the R5 lines of this frame.
    pub(super) interlace_extra_line: bool,

    /// ACCC 16.4.1: a VSYNC begun in the middle of a line does not count that line (CRTC 0)
    pub(super) vsync_skips_first_line_end: bool,
    /// The VSYNC ended while C4 still equals R7: it does not start again
    /// before C4 moves (next row or frame) or R7 changes (AMSpiriT, CPCSE)
    pub(super) vsync_ended_on_r7: bool,
    /// The VSYNC runs (counted by C3h). The VS pin follows it, except for a ghost VSYNC (CRTC 2).
    pub(super) vsync_running: bool,
    /// The write of the current bus cycle was latched (see `Crtc::execute_tick`)
    pub(super) write_taken: bool,
    /// Ticks the CPU has held a write to the CRTC so far (0 when it holds none).
    pub(super) write_held_ticks: u8,
    /// The queued write being applied was taken on the tick the CPU began it (see `queue_write`).
    pub(super) due_write_fresh: bool,
    /// The VSYNCs begun, for the cursor's blinking.
    pub(super) fields: u8,
    /// CRTC frames begun (C4 back to 0), whatever the VSYNC: the ASIC's status 2 bit 3.
    pub(super) frames: u8,
    /// R16 or R17 read since the last light pen strobe (none is emulated): what clears the
    /// UM6845R's L status bit.
    pub(super) light_pen_read: bool,

    /// Number of line ends (C0 back to 0 through R0) since reset; for tests and tools
    pub line_ends: u64,
    pub(crate) r0_ends_line: bool,
    pub(crate) r0_ends_at: u8,
    /// Motherboard ticks since the last character clock edge (0..15).
    pub(super) phase_ticks: u8,

    /// BORDER R1 latched on this line (CRTC 0 and 1).
    pub(super) r1_latch: bool,
    /// R1=0 came after C0=0: not considered until the next line.
    pub(super) r1_zero_late: bool,
    /// The horizontal BORDER condition of the last characters, newest first:
    /// the R8 display skew delays it by 1 or 2 characters (ACCC §19.2.3). It
    /// holds C0=R0 on the chips that replace a missed C0=R1 with it, which
    /// only shows once delayed (see [`Core::horizontal_border`]).
    pub(super) border_history: [bool; 3],
    /// Whether the last completed line was in the vertical border by R6
    /// (the UM6845R status register's V bit).
    pub(super) vertical_border: bool,
    /// CRTC 1's status bit V (ACCC 21.3.3): set when the row C4=R6 starts, cleared when a frame
    /// starts, held otherwise.
    pub(super) status_border_r6: bool,
    /// The BORDER by R6, latched until the next frame on the chips that latch it.
    pub(super) r6_border: bool,
    /// R6 was 0 during this frame's first line: the C4=R6 conflict of ACCC §18.3.2 (CRTC 0, 2).
    pub(super) r6_zero_seen: bool,
    /// CRTC 0: R6 written with the value of C4 while R0=0 froze the counters: the BORDER lasts until the
    /// next frame, whatever R6 is written next (Shaker BU/E, real CPC)
    pub(super) r6_frozen_latch: bool,

    /// Interlace (ACCC §19): the parity of the frame (true = odd), ParityR6 that anticipates the
    /// next frame's (CRTC 0, 2), the parity of the C9 lines in interlace video mode, and whether
    /// the lines currently counted are counted in that mode.
    pub(super) parity_frame: bool,
    pub(super) parity_r6: bool,
    pub(super) parity_c9: bool,
    pub(super) ivm_lines: bool,
    /// The CPC+'s vertical soft scroll (the ASIC's SSCR bits 6-4): lines added to C9 on the
    /// address bus, the row ending on the scrolled line.
    pub(super) plus_vscroll: u8,
    /// The CPC+'s screen split (the ASIC's SPLT and SSA): VMA' takes the address at C0=R1 on
    /// that line.
    pub(super) plus_split: Option<(u8, u16)>,

    /// CRTC-VMA (ACCC §17.1/§20.2): the live 14-bit video memory address
    /// counter. Genuinely incremented once per character, whatever the
    /// display state - a real 6845 has no idea it's drawing a border, it
    /// just keeps counting (ACCC §17.3: "the VMA pointer continues to
    /// count", even throughout the BORDER). This is what actually goes out
    /// on the MA/RA pins, not a formula recomputed from `vcc`/`hcc` - which
    /// matters the moment a program changes R1 or R12/R13 mid-frame
    /// (split-screen/dynamic-R1 techniques, ACCC §17.3, §20.3).
    pub(super) crtc_vma: u16,
    /// CRTC-VMA' (ACCC §17.1): where the *next* row starts. Latched from
    /// `crtc_vma` when C0 reaches R1 on that row's last scan line (C9=R9) -
    /// so a row whose R1 was never reached that line (R1>R0) never gets its
    /// next-row address updated, and repeats verbatim (ACCC §17.2.2/§17.4).
    /// Transferred into `crtc_vma` at the start of every following line
    /// (C0=0); the very first line of a frame is special-cased per chip.
    pub(super) crtc_vma_prime: u16,

    /// Diagnostics: every register write.
    pub(super) write_log: Option<Vec<RegisterWrite>>,
    /// State of the noise source behind the floating values some chips
    /// return (xorshift32: reproducible, unlike an OS random number).
    pub(super) noise: u32,
}

impl Default for Core {
    fn default() -> Self {
        Core {
            pins: Default::default(),
            ar: 0,
            regs: Default::default(),
            hcc: 0,
            vcc: Default::default(),
            vlc: Default::default(),
            vsc: 0,
            hdc: 0,
            vtac: 0,
            hsc: 0,
            hsync_on: false,
            hs_glitch: false,
            hs_line: 0,
            vs_on: false,
            vs_line: 0,
            display: false,
            in_vertical_adjust: false,
            interlace_extra_line: false,
            vsync_skips_first_line_end: false,
            vsync_ended_on_r7: false,
            vsync_running: false,
            write_taken: false,
            write_held_ticks: 0,
            due_write_fresh: false,
            fields: 0,
            frames: 0,
            light_pen_read: false,
            line_ends: 0,
            r0_ends_line: false,
            r0_ends_at: 0,
            phase_ticks: 0,
            r1_latch: false,
            r1_zero_late: false,
            border_history: [false; 3],
            vertical_border: false,
            status_border_r6: false,
            r6_border: false,
            r6_zero_seen: false,
            r6_frozen_latch: false,
            parity_frame: false,
            parity_r6: false,
            parity_c9: false,
            plus_vscroll: 0,
            plus_split: None,
            ivm_lines: false,
            crtc_vma: 0,
            crtc_vma_prime: 0,
            write_log: None,
            noise: 0x2545_f491,
        }
    }
}

impl Core {
    /// The horizontal BORDER on this character with the display `skew`: the
    /// condition of 0 to 2 characters ago, the R1 state alone when unskewed.
    pub(super) fn horizontal_border(&self, skew: DisplaySkew) -> bool {
        match skew {
            DisplaySkew::Delayed(0) => self.r1_latch,
            DisplaySkew::Delayed(chars) => self.border_history[usize::from(chars)],
            DisplaySkew::Blanked => true,
        }
    }

    #[inline(always)]
    pub(super) fn set_pin(&mut self, pin: CrtcPin, value: bool) {
        self.pins.set(pin.into(), value);
    }

    #[inline(always)]
    pub(super) fn get_pin(&self, pin: CrtcPin) -> bool {
        self.pins.get(pin.into())
    }

    /// The HSYNC runs, inside the chip. The HS pin shows it some ticks later (see
    /// [`Core::drive_hs`]).
    pub fn hsync(&self) -> bool {
        self.hsync_on
    }

    pub(super) fn start_hsync(&mut self) {
        self.hsync_on = true;
    }

    pub(super) fn stop_hsync(&mut self) {
        self.hsync_on = false;
    }

    /// A new tick (16 MHz) begins: the levels on their way to the HS and VS pins move one step.
    pub(super) fn next_tick(&mut self) {
        self.hs_line <<= 1;
        self.vs_line <<= 1;
        self.hs_glitch = false;
    }

    /// `ticks` ticks of [`Self::next_tick`] and of the two `drive_` below while the chip keeps
    /// the levels it decided: each line takes as many steps of its level. (No pin moves: the
    /// steps a pin reads had that level already, see `Crtc::shortcut_is_quiet`.)
    ///
    /// SHORTCUT: only at the precision of a NOP, never on the ticks.
    #[inline(always)]
    pub(super) fn shortcut_sync_lines_ticked(&mut self, _permit: Shortcuts, ticks: u8) {
        #[inline(always)]
        fn stepped(line: u8, level: bool, ticks: u8) -> u8 {
            let whole = if level { 0xff } else { 0 };
            if line == whole || ticks >= 8 {
                whole
            } else {
                line << ticks | (whole & ((1 << ticks) - 1))
            }
        }
        self.hs_line = stepped(self.hs_line, self.hsync_on, ticks);
        self.vs_line = stepped(self.vs_line, self.vs_on, ticks);
    }

    /// Puts the HSYNC on the HS pin, `delay` ticks after the chip decided it. It may be called
    /// several times in a tick (a register write after the character was counted): the last
    /// call counts.
    ///
    /// An HSYNC that chained (`hs_glitch`: ACCC 15.3.4, CRTC 1 "has time to generate an
    /// invisible end of HSYNC, then immediately reactivate the signal") pulls the pin low for
    /// one tick, and this low does not wait for the delay: it is on the pin on the tick the
    /// chip chains. FITTED: nothing measured says so. It is chosen because the Gate Array can only know
    /// that a low was this short one once the pin is high again, a tick later, and it cuts its
    /// monitor HSYNC then: with the low delayed like the level, the cut came a tick later and
    /// the lines of Shaker DH B (CRTC 1) moved by a pixel.
    ///
    /// Nothing else shapes the pin: an HSYNC of two characters (R3l=2) is a plain pulse on every
    /// chip (doc/R3-2-CRTC0.md).
    ///
    /// `falls_late`: see `CrtcChip::hs_falls_in_mid_tick`.
    pub(super) fn drive_hs(&mut self, delay: u8, falls_late: bool) {
        self.hs_line = (self.hs_line & !1) | u8::from(self.hsync_on);
        let pin = self.hs_line >> delay & 1 != 0 && !self.hs_glitch;
        let falls = falls_late && self.hs_line >> (delay + 1) & 1 != 0;
        self.set_pin(CrtcPin::HS, pin);
        self.set_pin(CrtcPin::HS_AT_CLOCK, pin || falls);
    }

    /// The level the chip decides for its VS pin: [`Core::drive_vs`] puts it there.
    pub(super) fn set_vs(&mut self, on: bool) {
        self.vs_on = on;
    }

    /// Puts the VSYNC on the VS pin, `delay` ticks after the chip decided it (see
    /// `CrtcChip::vs_output_delay_ticks`).
    ///
    /// It matters where an HSYNC ends on the character the VSYNC starts on (R2+R3l=64 with
    /// R0=63): the 40010 counts its lines after the VSYNC on the falls of HSYNC, and leaves that
    /// one out (AMSpiriT, see `tests/vsync.rs`), which it can only do if the VSYNC is not there
    /// before the fall.
    pub(super) fn drive_vs(&mut self, delay: u8) {
        self.vs_line = (self.vs_line & !1) | u8::from(self.vs_on);
        self.set_pin(CrtcPin::VS, self.vs_line >> delay & 1 != 0);
    }

    /// The VSYNC pin as a saved machine had it (no level on its way to the pin).
    pub(super) fn restore_vs(&mut self, on: bool) {
        self.vs_on = on;
        self.vs_line = if on { 0xff } else { 0 };
        self.set_pin(CrtcPin::VS, on);
    }

    /// The HSYNC as a saved machine had it (no level on its way to the pin).
    pub(super) fn restore_hsync(&mut self, on: bool) {
        self.hsync_on = on;
        self.hs_glitch = false;
        self.hs_line = if on { 0xff } else { 0 };
        self.set_pin(CrtcPin::HS, on);
        self.set_pin(CrtcPin::HS_AT_CLOCK, on);
    }

    /// The character is displayed (`true`) or BORDER, as a whole. The DE pin follows, and
    /// [`super::Crtc::drive_display`] then refines it for the characters of which only one of
    /// the two bytes is displayed.
    pub(super) fn set_display(&mut self, on: bool) {
        self.display = on;
        self.set_pin(CrtcPin::DE, on);
    }

    /// The VSYNC is running (a ghost VSYNC of CRTC 2 runs without the VS pin).
    pub fn vsync(&self) -> bool {
        self.vsync_running
    }

    /// R12/R13 as a 14-bit address (ACCC §20.1).
    pub(super) fn base_address(&self) -> u16 {
        (((self.regs[12] as u16) << 8).wrapping_add(self.regs[13] as u16)) & 0x3fff
    }

    /// R8 bit 0: one of the two interlace modes (ACCC §19.3).
    pub(super) fn interlaced(&self) -> bool {
        self.regs[8] & 1 != 0
    }

    /// An adjustment line has ended (C5 counts on to R5, plus the interlace line, CRTC 1-4):
    /// true when the adjustment is over and a new frame starts.
    pub(super) fn count_adjust_line(&mut self) -> bool {
        let extra = u8::from(self.interlace_extra_line);
        self.vtac += 1;
        if self.vtac >= self.regs[5].saturating_add(extra) {
            self.end_adjustment();
            true
        } else {
            false
        }
    }

    /// [`Self::count_adjust_line`] for CRTC 1 and 2 (ACCC 11.3.1, 11.3.2): C5 is a 5 bit counter
    /// compared for equality, so an R5 lowered under C5+1 makes it overflow and go round up to
    /// the new value. An R5 set to 0 ends the adjustment at once, as it did before: ACCC 11.3.2
    /// has CRTC 1's C5 loop then, but Shaker B1 R9E7 C-G (R5=0 written on C5=9) on the real CPC 1
    /// show the frame ending there.
    pub(super) fn count_adjust_line_wrapping(&mut self) -> bool {
        let extra = u8::from(self.interlace_extra_line);
        self.vtac = (self.vtac + 1) & 0x1f;
        let target = ((self.regs[5] & 0x1f) + extra) & 0x1f;
        if target == 0 || self.vtac == target {
            self.end_adjustment();
            true
        } else {
            false
        }
    }

    /// CRTC 1 and 2 count the adjustment with C5 (`vtac`) beside C9, which goes on counting rows:
    /// C9 back to 0 after R9, C4 and the video pointer move on (ACCC 11.2.3; Shaker AP J).
    pub(super) fn count_row_line_in_adjustment(&mut self) {
        let row_end = self.vlc == self.regs[9];
        self.vlc += 1;
        if row_end {
            self.vlc.reset();
            self.vcc += 1;
        }
    }

    /// A row has ended (CRTC 1-4): C4 moves on; on the frame's last row the frame ends, or the
    /// adjustment (R5 lines, then the interlace line when `extra`) starts. True on a new frame.
    pub(super) fn end_row(&mut self, last_row: bool, extra: bool, adjust_keeps_c4: bool) -> bool {
        // compared before the increment: C4 is a 7-bit counter, so with R4=127 the
        // incremented value (0) never equals R4+1 (128)
        self.vcc += 1;
        if last_row {
            if self.regs[5] == 0 && !extra {
                self.vcc.reset();
                return true;
            }
            if adjust_keeps_c4 {
                self.vcc = self.regs[4].into();
            }
            self.in_vertical_adjust = true;
            self.interlace_extra_line = extra;
            self.vtac = 0;
        }
        false
    }

    /// ACCC §18.2.2: R6 written with the value of C4 starts the BORDER at once (CRTC 0, 1, 2; not
    /// on the frame's first line, where R6 conflicts with C4=0, §18.3).
    pub(super) fn latch_r6_written_with_c4(&mut self) {
        if self.vcc == self.regs[6] && !(self.vcc == 0 && self.vlc == 0) {
            self.r6_border = true;
            self.set_display(false);
        }
    }

    /// CRTC 0 with R0=0 (C0 and the counters frozen): R6 written with the value of C4 starts the BORDER
    /// for good, even on the frame's first line, where R6=C4=0 otherwise only comes and goes (§18.3):
    /// the real CPC shows a border from there to the frame's end (Shaker BU/E photo).
    pub(super) fn latch_r6_in_frozen_line(&mut self) {
        if self.vcc == self.regs[6] {
            self.r6_border = true;
            self.r6_frozen_latch = true;
            self.set_display(false);
        }
    }

    /// ACCC §18.2.2/§18.3.2 (CRTC 0 and 2): C4=R6 latches the BORDER until the next frame; with
    /// C4=R6=C9=0 it comes and goes at each character and only becomes final once C0=R1.
    pub(super) fn latched_r6_border(&mut self) -> bool {
        if self.r6_frozen_latch {
            return true;
        }
        let first_line = self.vcc == 0 && self.vlc == 0;
        if self.hcc == 0 && first_line {
            self.r6_border = false;
            self.r6_zero_seen = false;
        }
        if self.vcc == self.regs[6] {
            if first_line {
                self.r6_zero_seen = true;
            } else {
                self.r6_border = true;
            }
        }
        // (not when C0=R1 is the line's very last character: Shaker B5, R1=R0=63, R6 put back
        // to 6 on the same line, the real CRTC 2 goes on displaying)
        let r1_ends_display = self.hcc >= self.regs[1] && self.regs[1] < self.regs[0];
        if self.r6_zero_seen && first_line && r1_ends_display {
            self.r6_border = true;
        }
        self.r6_border
    }

    /// ACCC §19.5.2/§19.5.4 (CRTC 0 and 2): ParityFrame takes ParityR6 when a frame starts;
    /// ParityR6 anticipates the next frame's parity each time C4 reaches R6.
    pub(super) fn parity_from_r6(&mut self, new_frame: bool, c4_before: u8) {
        if new_frame {
            self.parity_frame = self.parity_r6;
            self.parity_c9 = self.parity_frame;
        }
        if self.vcc == self.regs[6] && (new_frame || self.vcc.value() != c4_before) {
            self.parity_r6 = !self.parity_frame;
        }
    }

    /// CRTC 0 and 2: R6 written with the value of C4 anywhere in the line sets ParityR6 too: the
    /// C4==R6 equality toggles it, not C0=0 (Longshot, CPCWiki, 12.12.2026: his Shaker test and a
    /// frame-length one of kenshin_imura, for ACCC 1.12 §19.5.4).
    pub(super) fn parity_from_r6_written(&mut self) {
        if self.vcc == self.regs[6] {
            self.parity_r6 = !self.parity_frame;
        }
    }

    /// The adjustment is over: the next line is the first one of a new frame.
    pub(super) fn end_adjustment(&mut self) {
        self.in_vertical_adjust = false;
        self.interlace_extra_line = false;
        self.vtac = 0;
        self.vcc.reset();
        self.vlc.reset();
    }

    /// The registers' power-on values, the counters on the last line of a frame.
    pub(super) fn reset(&mut self) {
        self.crtc_vma = 0;
        self.crtc_vma_prime = 0;
        self.regs[..18].copy_from_slice(&[
            63,
            40,
            46,
            128 + 14,
            38,
            0,
            25,
            30,
            0,
            7,
            0,
            0,
            48,
            0,
            0,
            0,
            0,
            0,
        ]);
        self.vcc = self.regs[4].into();
        self.vlc = self.regs[9].into();
        self.hcc = self.regs[0];
        self.vtac = 0;
        self.in_vertical_adjust = false;
        self.vsc = 0;
        self.hsc = 0;
        self.hdc = 0;
        self.vsync_skips_first_line_end = false;
        self.vsync_ended_on_r7 = false;
        self.vsync_running = false;
        self.r1_latch = false;
        self.r1_zero_late = false;
        self.vertical_border = false;
        self.status_border_r6 = false;
        self.border_history = [false; 3];
        self.r6_border = false;
        self.r6_zero_seen = false;
        self.r6_frozen_latch = false;
        self.parity_frame = false;
        self.parity_r6 = false;
        self.parity_c9 = false;
        self.ivm_lines = false;
        self.interlace_extra_line = false;
        self.set_display(true);
        self.restore_hsync(false);
        self.restore_vs(false);
    }
}
