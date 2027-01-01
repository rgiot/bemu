//! CRTC 1: UMC UM6845R, in its two variants 1A and 1B (ACCC 11.6.2), which differ only in what
//! an R5 of #10 does in a rupture for dummies.
//!
//! No last line state: C4 is compared with R4 whenever C9 reaches R9. Its own: R12/R13 reloaded
//! on every line of the first row, VMA' taken at the end of the C0=R1 character (cancelled by an
//! R1.JIT), the "rupture for dummies" of R5, R6=0 as a live BORDER, the interlace video counting
//! of ACCC 19.8.2 and a frame parity that simply toggles.
//!
//! CRTC and Gate Array emulation based on the specifications of the Amstrad CPC CRTC Compendium,
//! by Longshot (CC BY-NC-ND 4.0).

use super::core::Core;
use super::model::{pointer_mask, CrtcChip, CrtcType, DisplaySkew, PreviousRegisters, ReadContext};

/// ACCC §4.3: like CRTC 2, only R3l (HSYNC width) and R8's interlace bits
/// exist.
pub(super) const WRITE_MASK: [u8; 16] = [
    0xff, 0xff, 0xff, 0x0f, 0x7f, 0x1f, 0x7f, 0x7f, 0x03, 0x1f, 0x7f, 0x1f, 0x3f, 0xff, 0x3f, 0xff,
];

#[derive(Debug, Default, Clone, serde::Serialize, serde::Deserialize)]
pub struct Crtc1 {
    /// A CRTC 1B: a rupture for dummies with R5=#10 takes the parity out of the C9=R9 test
    b: bool,
    /// ACCC 11.6: a rupture for dummies is running: VMA is reloaded from R12/R13 at the start of
    /// every line until the C9=R9 test at C0=R1 passes (it depends on the frame parity)
    rfd_active: bool,
    /// ACCC 17.4.2: the address VMA' will take at the end of this character if C0=R1 still holds
    vma_latch_pending: Option<u16>,
    /// ACCC 11.6.2: a rupture for dummies with R5=#10 on a CRTC 1B took the frame parity out of
    /// the C9=R9 test at C0=R1, until a rupture with another R5
    parity_test_off: bool,
    /// A rupture with an R5 other than #10 put the parity in that test in this frame: an R5=#10
    /// can no longer take it out before the next frame
    parity_test_locked: bool,
    /// ACCC 13.7.1.2: an `OUT (C),r8` lengthened the frame's last line on its very end (C0=R0).
    /// The chip has begun to end the frame: if R9 or R4 makes the line no longer the last one
    /// before it ends, a rupture for dummies starts there (see `lengthened_last_line_ended`)
    last_line_lengthened: bool,
    /// ACCC 11.2.4: R4 or R9 written on C0=R0 of the frame's last line, with R5 lines to come: the
    /// adjustment starts all the same, and counts with the new values
    adjustment_settled: bool,
    /// ... and with an R4 above 0, its C4=1 shows VMA', not R12/R13
    adjustment_follows_vma: bool,
}

impl Crtc1 {
    /// A CRTC 1B when `b`, else a 1A.
    pub fn new(b: bool) -> Self {
        Crtc1 {
            b,
            ..Crtc1::default()
        }
    }

    /// VMA' takes the address of the next row. During an RFD (ACCC 11.6.1) the test is made with
    /// the frame parity: on an even frame it fails and the row repeats, on an odd one it passes,
    /// VMA' is updated and the RFD is over.
    fn commit_next_row_address(&mut self, core: &mut Core, vma: u16) {
        if self.rfd_active {
            if !core.parity_frame && !self.parity_test_off {
                return;
            }
            self.rfd_active = false;
        }
        core.crtc_vma_prime = vma;
    }

    /// ACCC 13.7.1.2: the end of a last line lengthened by R0 on C0=R0, before C9 and C4 are
    /// counted. Still the last line, the frame ends as usual. Otherwise a rupture for dummies
    /// starts, as by R5. With C9 on R9 (only R4 was moved), the C9=R9 test, made with the frame
    /// parity, ends it at once on an odd frame: nothing is seen there (Shaker D9 C: one frame of two is
    /// split; I: none with an IVM ON/OFF after the R0). With R9 moved every frame is split.
    fn lengthened_last_line_ended(&mut self, core: &Core) {
        if !std::mem::take(&mut self.last_line_lengthened) {
            return;
        }
        let c9_is_last = self.c9_is_last(core);
        if c9_is_last && (core.vcc == core.regs[4] || core.parity_frame) {
            return;
        }
        self.start_rfd(false);
    }

    /// A rupture for dummies starts. ACCC 11.6.2: on a 1B an R5 of #10 takes the parity out of
    /// the C9=R9 test (unless another R5 put it in during this frame); any other value puts it in
    /// for the frame.
    fn start_rfd(&mut self, r5_is_10: bool) {
        self.rfd_active = true;
        if self.b && r5_is_10 {
            self.parity_test_off |= !self.parity_test_locked;
        } else {
            self.parity_test_off = false;
            self.parity_test_locked = true;
        }
    }
}

impl CrtcChip for Crtc1 {
    fn state(&self) -> super::model::ChipState {
        super::model::ChipState::Crtc1(self.clone())
    }

    fn crtc_type(&self) -> CrtcType {
        if self.b {
            CrtcType::Crtc1B
        } else {
            CrtcType::Crtc1A
        }
    }

    fn become_variant(&mut self, variant: CrtcType) -> bool {
        match variant {
            CrtcType::Crtc1A | CrtcType::Crtc1B => {
                self.b = variant == CrtcType::Crtc1B;
                true
            }
            _ => false,
        }
    }

    fn name(&self) -> &'static str {
        "UM6845R"
    }

    fn drives_bus_in_a_write(&self) -> bool {
        true
    }

    /// FITTED to one photograph: an IN from the *write* port reads &7F on a real 6128 with this
    /// chip (Shaker's "CRTC 1 - BE00 CHECK", BS_CRTC1_A: `IN A,(&BD1F)`, "READ VALUE=#7F").
    /// The Z80 does not drive the bus in an IN and no other chip is selected: the bus is read
    /// with D7 low while this chip is written. Why is not known; it is one of the two values
    /// (127, 255) the ACCC observed when its undefined register 31 is read (`read_register`),
    /// most likely the same undriven bus.
    ///
    /// The register selected is not taken to matter: Shaker had selected 31 (it calls the IN
    /// "R31 READ"), but that register does not exist on the UM6845R (ACCC §21.4), and a chip
    /// that is written has no register to put out. The select port (&BCxx) is left as on the
    /// other CRTCs (the board's floating bus): nothing was measured there.
    fn left_on_the_bus_when_written(&self) -> Option<u8> {
        Some(0x7f)
    }

    fn write_mask(&self, reg: u8) -> u8 {
        WRITE_MASK.get(usize::from(reg)).copied().unwrap_or(0)
    }

    /// ACCC §21.2.2: only R14-R17 can be read (5 significant bits of the
    /// register number); the others return 0 - except register 31 (all five
    /// bits set) which returns a non-zero value ("I got 127 or 255").
    fn read_register(&self, context: &ReadContext) -> u8 {
        match context.selected & 0x1f {
            number @ 14..=17 => context.register(number) & pointer_mask(number),
            0x1f => {
                if context.noise {
                    0xff
                } else {
                    0x7f
                }
            }
            _ => 0,
        }
    }

    /// ACCC §21.3.1/§21.3.3: the only chip with a status register:
    /// `x L V x x x x x`. L (bit 6) is 1 for a light pen reading and 0 when
    /// R16/R17 can be read; V (bit 5) is 1 while the BORDER by R6 holds (ACCC 21.3.3: set
    /// when the row C4=R6 starts, cleared when the frame starts, held in between).
    /// The other bits are unused and read 0. No light pen strobe is emulated (LPSTB, pin 47
    /// of the expansion port), so L is 1 from power on, which is what Madram's CRTC detection
    /// (Amstrad Live, 05/2000) expects of a CRTC 1 (`&40` once V is masked out), until R16 or
    /// R17 is read (Kevin Thacker's acid test "type 1 status (clear lpen)").
    ///
    /// Known difference, kept on purpose: the photograph of Shaker's "BE00 CHECK" on a real
    /// 6128 (BS_CRTC1_A) prints `#20` and `#00` where this model prints `#60` and `#40`, L
    /// being still 1 there. The same screen matches the photograph digit for digit once R17
    /// has been read (`OUT &BC00,16:PRINT INP(&BF00)` before the test). What cleared L on
    /// that machine before the photograph is not known; Madram's detection is the one trusted
    /// for the power on value.
    fn read_status(&self, context: &ReadContext) -> u8 {
        (if context.light_pen_full { 1 << 6 } else { 0 })
            | if context.status_border_r6 { 1 << 5 } else { 0 }
    }

    /// ACCC §14.6: with R3l = 0, CRTC 1 does not produce an HSYNC.
    fn hsync_width(&self, r3: u8) -> Option<u8> {
        Some(r3 & 0x0f).filter(|width| *width != 0)
    }

    /// ACCC §14.1: R3h does not exist here, VSYNC is 16 lines.
    fn vsync_width(&self, _r3: u8) -> u8 {
        16
    }

    fn display_skew(&self, _r8: u8) -> DisplaySkew {
        DisplaySkew::Delayed(0)
    }

    fn reset(&mut self, _core: &mut Core) {
        *self = Crtc1::new(self.b);
    }

    // ---- register writes ----

    fn register_written(&mut self, core: &mut Core, r: u8, previous: PreviousRegisters) {
        // ACCC §19.5.3: the parities follow R8 as soon as it is written
        if r == 8 {
            let was_ivm = previous.r8 & 3 == 3;
            let is_ivm = core.regs[8] & 3 == 3;
            if was_ivm != is_ivm {
                let c4_odd_r9_even = core.vcc.value() & 1 != 0 && core.regs[9] & 1 == 0;
                let c9 = self.c9_vma(core);
                // 3rd microsecond: ParityC9 = C9.0 xor (C4.0 and not R9.0)
                let mut parity_c9 = (c9 & 1 != 0) ^ c4_odd_r9_even;
                if is_ivm {
                    // 4th microsecond: IVM becomes active
                    if !core.parity_frame {
                        parity_c9 = c4_odd_r9_even;
                    }
                    core.parity_frame = core.parity_frame && (parity_c9 ^ c4_odd_r9_even);
                    core.vlc = ((c9 & !1) | u8::from(parity_c9)).into();
                    core.parity_c9 = parity_c9;
                } else {
                    // IVM goes idle: ParityFrame = ParityC9, C9 keeps its bit 0 as ParityC9
                    core.parity_frame = parity_c9;
                    core.vlc = ((c9 & !1) | u8::from(parity_c9)).into();
                }
                core.ivm_lines = is_ivm;
            }
        }
        // ACCC §11.6: R5 raised from 0 on C0=R0 starts a rupture for dummies
        if r == 5 && previous.r5 & 0x1f == 0 && core.regs[5] & 0x1f != 0 && core.hcc == core.regs[0]
        {
            self.start_rfd(core.regs[5] & 0x1f == 0x10);
        }
        // ACCC 13.7.1.2: R0 raised on C0=R0 of the frame's last line. Only by an `OUT (C),r8`,
        // which writes within the character: the R0 of an `OUTI`, on the character's edge, is
        // compared as if it had always been there (13.7.1.1)
        if r == 0
            && core.hcc == previous.r0
            && core.regs[0] > previous.r0
            && core.phase_ticks != 0
            && !core.in_vertical_adjust
            && core.regs[5] == 0
            && core.vcc == core.regs[4]
            && self.c9_is_last(core)
        {
            self.last_line_lengthened = true;
        }
        // ACCC 11.2.4: on C0=R0 it is too late for R4 or R9 to put off the R5 lines
        if (r == 4 || r == 9)
            && core.hcc == core.regs[0]
            && !core.in_vertical_adjust
            && !core.ivm_lines
            && core.regs[5] & 0x1f != 0
            && core.vcc == previous.r4
            && core.vlc == previous.r9
        {
            self.adjustment_settled = true;
            self.adjustment_follows_vma = r == 4 && core.regs[4] > 0;
        }
        if r == 6 {
            core.latch_r6_written_with_c4();
            // ACCC §18.3.3: R6=0 written on the first line of a frame (C4=R6=0) makes the BORDER
            // final for the rest of the frame
            if core.regs[6] == 0 && core.vcc == 0 && core.vlc == 0 {
                core.r6_border = true;
                core.set_display(false);
            }
        }
    }

    // ---- HSYNC ----

    fn shows_r6_at_once(&self) -> bool {
        true
    }

    fn drops_hs_between_chained_hsyncs(&self) -> bool {
        true
    }

    /// The slowest of the chips: half a tick later than the CRTC 0 (ACCC 14.7.1: the black starts
    /// 5 mode-2 pixels after the character, not 4.5), a whole one here, where the pin has a level
    /// a tick. The Gate Array's interrupt is then a tick later too, and the Z80 sees it a T-state after the
    /// CRTC 0's.
    fn hs_output_delay_ticks(&self) -> u8 {
        2
    }

    fn write_setup_ticks(&self) -> u8 {
        0
    }

    fn zero_r3_cancels_running_hsync(&self) -> bool {
        true
    }

    /// ACCC 17.4.2: the character where C0=R1 has run its course: VMA' is updated only if R1
    /// still names it (no R1.JIT during it).
    fn new_character(&mut self, core: &mut Core) {
        if let Some(vma) = self.vma_latch_pending.take() {
            if core.hcc == core.regs[1] {
                self.commit_next_row_address(core, vma);
            }
        }
    }

    // ---- lines and frames ----

    fn count_line(&mut self, core: &mut Core) -> bool {
        self.lengthened_last_line_ended(core);
        if std::mem::take(&mut self.adjustment_settled) {
            core.in_vertical_adjust = true;
            core.interlace_extra_line = core.interlaced() && !core.parity_frame;
            core.vtac = 0;
            core.count_row_line_in_adjustment();
            return false;
        }
        if core.in_vertical_adjust {
            core.count_row_line_in_adjustment();
            return core.count_adjust_line_wrapping();
        }
        // interlace video mode (ACCC 19.8.2): C9 is incremented by 1 more when R9 is even, the
        // row ends when C9 and R9 match without bit 0, and C9 then restarts from ParityC9
        let ivm_now = core.regs[8] & 3 == 3;
        core.ivm_lines = ivm_now;
        let row_end = if ivm_now {
            let r9 = core.regs[9];
            let mut c9 = core.vlc.value();
            if r9 & 1 == 0 {
                c9 = (c9 + 1) & 0x1f;
            }
            let end = c9 & 0x1e == r9 & 0x1e;
            if end {
                if r9 & 1 == 0 {
                    core.parity_c9 = !core.parity_c9;
                }
                c9 = u8::from(core.parity_c9);
            } else {
                c9 = (c9 + 1 + (r9 & 1)) & 0x1f;
            }
            core.vlc = c9.into();
            end
        } else {
            // compared before the increment: C9 is a 5-bit counter, so with R9=31 the
            // incremented value (0) never equals R9+1 (32)
            let end = core.vlc == core.regs[9];
            core.vlc += 1;
            end
        };
        if !row_end {
            return false;
        }
        if !ivm_now {
            core.vlc.reset();
        }
        // ACCC 19.6.2: an additional line follows the R5 lines on the even frames of the
        // interlace modes
        let last_row = core.vcc == core.regs[4];
        let extra = core.interlaced() && !core.parity_frame;
        core.end_row(last_row, extra, false)
    }

    /// ACCC 19.5.3: ParityFrame simply switches at each frame start, whatever R8.
    fn line_started(&mut self, core: &mut Core, new_frame: bool, _c4_before: u8) {
        if new_frame {
            core.parity_frame = !core.parity_frame;
            self.parity_test_locked = false;
            self.adjustment_follows_vma = false;
            // ACCC 11.6.2: the parity holds the C9=R9 test "until the frame is finished": the
            // next frame's first row is followed by the second (Shaker D9 D to F, where every
            // frame is even by the time that test is made: the title stands above the rupture)
            self.rfd_active = false;
            // ACCC 19.5.3: "At the beginning of the Frame, ParityC9=ParityFrame", whatever R9: a
            // frame's first row has the frame's parity however the last one ended (Shaker CO,
            // delayed VSYNC, R9 even), and with R9 odd the fields alternate frame by frame
            if core.ivm_lines {
                core.parity_c9 = core.parity_frame;
                core.vlc = u8::from(core.parity_c9).into();
            }
        }
    }

    /// ACCC 19.8.2: in IVM the test excludes bit 0, and is made on C9 after its first-stage
    /// increment (C9+1 when R9 is even), as the row end in `count_line`: with R9=6 a row counted
    /// 1, 3, 5 ends on C9=5. Comparing the bare C9 missed that row's last line, so VMA' was not
    /// taken and the next row repeated it (Shaker B1 R9E6 *2 screens: CPCSyntaxError and AMSpiriT
    /// advance the address by a row there).
    fn c9_is_last(&self, core: &Core) -> bool {
        if core.ivm_lines {
            let r9 = core.regs[9];
            let c9 = (core.vlc.value() + u8::from(r9 & 1 == 0)) & 0x1f;
            c9 & 0x1e == r9 & 0x1e
        } else {
            core.vlc == core.regs[9]
        }
    }

    // ---- BORDER ----

    /// ACCC 18.2.3: C4=R6 latches the BORDER until the next frame; R6=0 is a live BORDER, not a
    /// latched one: C4=R6=0 at the frame start does not latch it, so the display comes back as
    /// soon as R6 leaves 0 (Shaker A3, "border state not irreversible", AMSpiriT Lite and CPCSE).
    fn border_r6(&mut self, core: &mut Core) -> bool {
        if core.hcc == 0 && core.vcc == 0 && core.vlc == 0 {
            core.r6_border = false;
        }
        if core.vcc == core.regs[6] && core.regs[6] != 0 {
            core.r6_border = true;
        }
        core.r6_border || core.regs[6] == 0
    }

    // ---- video pointer ----

    /// ACCC 17.4.2: VMA' takes its value at the end of the character where C0=R1 held, an R1
    /// written during that character (R1.JIT) cancels it.
    fn r1_reached(&mut self, core: &mut Core) {
        if self.c9_is_last(core) {
            self.vma_latch_pending = Some(core.crtc_vma);
        }
    }

    /// ACCC §17.4.2: while C4=0, VMA *itself* (not VMA') is reloaded from R12/R13 directly, line
    /// by line - the offset can be changed on each of that row's scan lines, not just once (and
    /// during a rupture for dummies). So it is with C4=1 in an adjustment that follows C4=0 (ACCC
    /// 11.2.4; Shaker DE E: the first row is seen twice), unless R4 was raised on the last C0=R0.
    fn reload_vma(&mut self, core: &mut Core) {
        let still_first_row =
            core.in_vertical_adjust && core.vcc == 1 && !self.adjustment_follows_vma;
        if core.vcc == 0 || still_first_row || self.rfd_active {
            core.crtc_vma = core.base_address();
            return;
        }
        core.crtc_vma = core.crtc_vma_prime;
    }

    /// ACCC 17.5/20.3.2: with R1=0 the condition C0=R1 is met at the first character of the
    /// line: on its last scan line VMA' takes VMA as it is at the beginning of this line.
    fn after_vma_reload(&mut self, core: &mut Core) {
        if core.hcc == 0 && core.regs[1] == 0 && self.c9_is_last(core) {
            self.vma_latch_pending = Some(core.crtc_vma);
        }
    }

    fn waits_for_no_character(&self) -> bool {
        self.vma_latch_pending.is_none()
    }
}
