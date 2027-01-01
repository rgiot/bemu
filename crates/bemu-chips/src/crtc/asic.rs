//! CRTC 3 and 4: the CRTC emulated by Amstrad's ASICs - the 40489 of the
//! CPC+ (3) and the 40226 of the cost-reduced "pre-ASIC" machines (4). The
//! Compendium almost always writes "CRTC's 3 and 4": the two share this
//! implementation and it keeps the [`CrtcType`] only for the few places where it
//! names one and not the other.
//!
//! Their own: register writes landing 1 usec after the I/O (ACCC 13.5), ">=" comparisons where
//! the 6845s test equality (C0 against R0, C9 against R9), the interlace video counting of ACCC
//! 19.8.4, a VSYNC that only starts at a row's start and R6 only tested when a line starts.
//!
//! CRTC and Gate Array emulation based on the specifications of the Amstrad CPC CRTC Compendium,
//! by Longshot (CC BY-NC-ND 4.0).

use super::core::Core;
use super::model::{pointer_mask, CrtcChip, CrtcType, DisplaySkew, PreviousRegisters, ReadContext};
use super::type0::skew_from_r8;

/// ACCC §4.3: as CRTC 0 (R10/R11 are read-only status registers here but
/// their cursor bits are still stored).
const WRITE_MASK: [u8; 16] = [
    0xff, 0xff, 0xff, 0xff, 0x7f, 0x1f, 0x7f, 0x7f, 0xf3, 0x1f, 0x7f, 0x1f, 0x3f, 0xff, 0x3f, 0xff,
];

/// Ticks of a character (1 us).
const CHARACTER_TICKS: u8 = 16;

#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct Asic {
    crtc_type: CrtcType,
    /// Register writes waiting for the next character edge (ticks left, register, value).
    pending: Vec<(u8, u8, u8, bool)>,
    /// The CPC+'s screen split took VMA' on this line (see [`CrtcChip::reload_vma`]).
    split_taken: bool,
    /// The address of a split on a line that ended before C0=R1 (see [`CrtcChip::reload_vma`]),
    /// for the character that begins only.
    #[serde(skip)]
    split_at_line_end: Option<u16>,
}

/// The address the CPC+'s screen split gives after this line, when it is SPLT's: the line number
/// is 5 bits of C4 and 3 of C9 ("Extra CPC Plus Hardware Information").
fn split_address(core: &Core) -> Option<u16> {
    let line = ((core.vcc.value() & 0x1f) << 3) | (core.vlc.value() & 7);
    core.plus_split.filter(|(split, _)| *split == line).map(|(_, address)| address & 0x3fff)
}

impl Asic {
    pub fn new(crtc_type: CrtcType) -> Self {
        Asic {
            crtc_type,
            pending: Vec::new(),
            split_taken: false,
            split_at_line_end: None,
        }
    }
}

impl Asic {
    /// STATUS 1 (R10, ACCC §21.3.4.1): events of the line, each bit its event's value while it
    /// lasts and the other one otherwise.
    /// STATUS 1's bit 6: always 1 on CRTC 3 and 4 (ACCC §21.3.4.1; the real CRTC 3 passes Shaker
    /// DU's "always 1" check, page G8). Kevin Thacker's acid test "VBlank" (crtc3_4_status) expects
    /// it to follow the vertical border instead: it fails here.
    fn status_1_bit_6(&self, _context: &ReadContext) -> u8 {
        1 << 6
    }

    fn status_1(&self, context: &ReadContext) -> u8 {
        let register = |number| context.register(number);
        let (c0, r0, r1, r2) = (context.c0, register(0), register(1), register(2));
        let event = |bit: u8, happens: bool, value: bool| -> u8 {
            if happens == value {
                1 << bit
            } else {
                0
            }
        };
        let hsync_end = r2.wrapping_add(self.hsync_width(register(3)).unwrap_or(16));
        // bit 5: the VSYNC's last line (R3h > 0), else 15 lines from the VSYNC (OffseT's
        // TestCRTC finds the end of the VBL with it)
        let width = register(3) >> 4;
        let bit5 = match (width, context.vsync_line) {
            (0, Some(line)) => line < 15,
            (0, None) => false,
            (_, line) => line != Some(width - 1),
        };
        let low = if c0 == r0 {
            context.vma_prime & 0xff == 0
        } else {
            context.vma & 0xff == 0xff
        };
        event(0, c0 == r0, true)
            | event(1, c0 == r0 / 2, false)
            | event(2, r0 >= r1 && c0 == r1.wrapping_sub(1), false)
            | event(3, c0 == r2, false)
            | event(4, c0 == hsync_end, false)
            | (u8::from(bit5) << 5)
            | self.status_1_bit_6(context)
            | event(7, low, false)
    }
}

/// STATUS 2 (R11, ACCC §21.3.4.2): events of the frame.
fn status_2(context: &ReadContext) -> u8 {
    let register = |number| context.register(number);
    let (c0, c4, r0, r9) = (context.c0, context.c4, register(0), register(9));
    // the adjustment's lines (counted by C9, see `count_line`) are not rows: no row end there
    // (Shaker DU D on the real 6128+ and cost-down 6128: STATUS 2 bit 0 OK)
    let c9 = if context.in_vertical_adjust { 0 } else { context.c9 };
    let event = |bit: u8, happens: bool, value: bool| -> u8 {
        if happens == value {
            1 << bit
        } else {
            0
        }
    };
    let row_end = c9 == r9 && c0 == r0;
    let c9 = context.c9;
    event(0, row_end && c4 == register(4), false)
        | event(1, row_end && c4 == register(6).wrapping_sub(1), false)
        | event(2, row_end && c4 == register(7).wrapping_sub(1), false)
        // toggles every 16 CRTC frames, so every 16 lines when each line is a frame (Shaker DU F)
        | (u8::from(context.frames & 16 != 0) << 3)
        // Shaker DU on the real CRTC 3: always 1 with R5=0 (G22), 0 over the whole frame with
        // R4=37/R5=8 (G27), and the R5 search of B2 counts the lines from the frame's last
        // character to a 1: C5 reaching R5, on the last character of the adjustment
        | u8::from(if context.in_vertical_adjust {
            context.adjust_lines.wrapping_add(1) == register(5) && c0 == r0
        } else {
            register(5) == 0
        }) << 4
        | event(5, c9 == r9, false)
        | event(7, (c9 == r9 && c0 == r0) || (c9 == 0 && c0 < r0), true)
}

impl CrtcChip for Asic {
    fn state(&self) -> super::model::ChipState {
        super::model::ChipState::Asic(self.clone())
    }

    fn crtc_type(&self) -> CrtcType {
        self.crtc_type
    }

    /// An HSYNC that ends on the line's last character (C0=R0) ends for the interrupt with the
    /// line, a microsecond later, as it meets the next line for the raster interrupt (see
    /// `Asic::microsecond`). I-Loop (CPC+, R2=50 and a width of 13) times its colour changes
    /// along the line from the interrupt: a microsecond earlier, every split raster of its play
    /// area was 16 pixels left of ACE-DL's.
    ///
    /// (Otherwise the ASIC's interrupt has the CRTC 0's timing, ACCC 27.7.2: the CRTCs 2, 3 and
    /// 4 generally give the CRTC 0's results. AMSpiriT's 6128+ gives the CRTC 0's INTINST table
    /// but for DEC DE, one column earlier whatever the interrupt's tick: that one is the Z80's
    /// timing on the Plus, not the interrupt's.)
    /// No pin between the CRTC and the Gate Array of an ASIC.
    fn vs_output_delay_ticks(&self) -> u8 {
        0
    }

    fn hsync_ends_with_line(&self, core: &Core) -> bool {
        core.hcc == core.regs[0]
    }

    fn name(&self) -> &'static str {
        match self.crtc_type {
            CrtcType::Crtc3 => "ASIC 40489",
            _ => "ASIC 40226",
        }
    }

    fn write_mask(&self, reg: u8) -> u8 {
        WRITE_MASK.get(usize::from(reg)).copied().unwrap_or(0)
    }

    /// ACCC §21.2.3: only the 3 low bits of the register number count, and
    /// they index a table of 8 registers: 0 R16, 1 R17, 2 R10 (status 1),
    /// 3 R11 (status 2), 4 R12, 5 R13, 6 R14, 7 R15. So register 4 also reads
    /// R12 (and 12, 20...).
    fn read_register(&self, context: &ReadContext) -> u8 {
        match context.selected & 7 {
            0 => context.register(16) & pointer_mask(16),
            1 => context.register(17) & pointer_mask(17),
            2 => self.status_1(context),
            3 => status_2(context),
            number => {
                let register = 8 + number;
                context.register(register) & pointer_mask(register)
            }
        }
    }

    /// ACCC §21.3.1: "a mirror of the read port".
    fn read_status(&self, context: &ReadContext) -> u8 {
        self.read_register(context)
    }

    /// ACCC §14.6: R3l = 0 gives an HSYNC of 16 characters.
    fn hsync_width(&self, r3: u8) -> Option<u8> {
        Some(match r3 & 0x0f {
            0 => 16,
            width => width,
        })
    }

    /// ACCC §14.1: R3h, 0 meaning 16.
    fn vsync_width(&self, r3: u8) -> u8 {
        match r3 >> 4 {
            0 => 16,
            width => width,
        }
    }

    fn display_skew(&self, r8: u8) -> DisplaySkew {
        skew_from_r8(r8)
    }

    // ---- register writes ----

    /// ACCC 4.4.4, 13.5: the ASIC samples the CPU bus once per microsecond, on the character clock
    /// edge, before it counts the character. An `OUTI`, whose IORQ is active from the start of its
    /// 5th microsecond, is taken on that edge as on the other CRTCs, while an `OUT (C),r`, active
    /// from the 2nd T-state of its 3rd microsecond, misses it and is taken on the next one: "1 us
    /// delay" (Shaker A4 on a real 6128+: "OUTI ON C0vs=#3b:00").
    fn samples_write_at(&self, phase: u8) -> bool {
        phase == 0
    }

    /// A register taken on the edge reaches the comparators on the next one, R2 and R3 excepted.
    /// R2 is compared with the character the edge begins: an R2 equal to it raises a whole HSYNC
    /// on time (ACCC 14.7.2; Shaker AR B, whose R3=2 pulse changes the mode). The HSYNC width is compared with it at once, so an R3 equal to the C3 the HSYNC is about to reach
    /// ends it on this edge (Shaker BI F-H on the real CPC+ and cost-down 6128: whether by
    /// `OUT (C),r` or `OUTI`), while an R3=0 taken on the HSYNC's first edge comes too late to stop
    /// it (BI A/E: 16 characters). Taken at once, R0, R1 and the others act a character early
    /// (Shaker A3, AO H and BP move away from the real CPC).
    fn queue_write(&mut self, r: u8, v: u8, fresh: bool) -> bool {
        if r == 2 || r == 3 {
            return false;
        }
        self.pending.push((CHARACTER_TICKS, r, v, fresh));
        true
    }

    /// An R0 taken on the edge its write began on (an `OUTI`, whose IORQ rises on that edge) and
    /// reaching the comparators on the edge that ends the line (C0=R0) comes too late for that end:
    /// the line ends with the old R0 (Shaker B6 A on a real 6128+: an `OUTI` writing R0=63 on that
    /// edge, the 20-character line ends; a microsecond earlier it makes it 64 long). An
    /// `OUT (C),r`, whose IORQ was up for most of the microsecond, is in time (Shaker A2, A7, BP,
    /// DT, AMSpiriT).
    fn r0_on_its_end_edge_ends_line(&self) -> bool {
        true
    }

    fn compares_r1_at_write(&self) -> bool {
        false
    }

    fn due_writes(&mut self) -> Option<Vec<(u8, u8, bool)>> {
        if self.pending.is_empty() {
            return None;
        }
        for w in self.pending.iter_mut() {
            w.0 -= 1;
        }
        let due = self
            .pending
            .iter()
            .filter(|w| w.0 == 0)
            .map(|w| (w.1, w.2, w.3))
            .collect();
        self.pending.retain(|w| w.0 != 0);
        Some(due)
    }

    /// ACCC §19.8.4: IVM switched on takes ParityC9 from the current C9.
    fn register_written(&mut self, core: &mut Core, r: u8, previous: PreviousRegisters) {
        if r == 8 && previous.r8 & 3 != 3 && core.regs[8] & 3 == 3 {
            core.parity_c9 = core.vlc.value() & 1 != 0;
        }
    }

    /// Not on the ASICs: R2 taken on an edge is for the character that begins there, and the one
    /// the edge ends has gone by (Shaker AR A: R2=9 written then raises no HSYNC).
    fn supports_r2_jit(&self) -> bool {
        false
    }

    /// ACCC 14.5.4: "this technique does not work on CRTC's 3 and 4".
    fn supports_r3_jit(&self) -> bool {
        false
    }

    /// ACCC 17.5: R1=0 on C0=0 is "too late".
    fn acknowledges_r1_zero_on_c0_zero(&self) -> bool {
        false
    }

    // ---- lines and frames ----

    fn line_ends_past_r0(&self) -> bool {
        true
    }

    /// ACCC 10.3.4, 19.8.4: an R9 lowered under C9 ends the row too; in IVM the next row starts
    /// on ParityC9, which follows ParityFrame at the frame start and swaps on each C4 when R9 is
    /// odd. ACCC 11.1: C4 stays on R4 through the adjustment.
    fn count_line(&mut self, core: &mut Core) -> bool {
        self.split_at_line_end = split_address(core).filter(|_| core.regs[1] > core.regs[0]);
        if core.in_vertical_adjust {
            // ACCC 11.2.6: the adjustment counts its lines with C9 itself (from 0, compared with R5),
            // so the last character goes on growing with them: C9 is on the address bus (Shaker
            // BRETURN A4-A10 on ACE, AMSpiriT and the real 6128+: the rows of the C9 colours go on
            // through the adjustment)
            let end = core.count_adjust_line();
            if !end {
                core.vlc = ((core.vlc.value() + 1) & 0x1f).into();
            }
            return end;
        }
        let ivm_now = core.regs[8] & 3 == 3;
        core.ivm_lines = ivm_now;
        let r9 = core.regs[9];
        let end = core.vlc.value() >= r9;
        if !end {
            if ivm_now {
                core.vlc = (((core.vlc.value() + 2) | u8::from(core.parity_c9)) & 0x1f).into();
            } else {
                core.vlc += 1;
            }
            return false;
        }
        if core.vcc == core.regs[4] {
            // the frame start (`line_started`, after any R5 or interlace line, whose C9 is 0)
            // sets ParityC9
            core.vlc.reset();
        } else {
            if r9 & 1 != 0 {
                core.parity_c9 = !core.parity_c9;
            }
            core.vlc = u8::from(ivm_now && core.parity_c9).into();
        }
        // ACCC 19.6.4: the additional line on the even frames of the interlace modes
        let last_row = core.vcc == core.regs[4];
        let extra = core.interlaced() && !core.parity_frame;
        core.end_row(last_row, extra, true)
    }

    /// ACCC §19.5.5: ParityFrame switches at each frame start, ParityC9 = ParityFrame then, and in
    /// IVM the frame's first line is C9 = ParityC9.
    fn line_started(&mut self, core: &mut Core, new_frame: bool, _c4_before: u8) {
        if new_frame {
            core.parity_frame = !core.parity_frame;
            core.parity_c9 = core.parity_frame;
            if core.regs[8] & 3 == 3 {
                core.vlc = u8::from(core.parity_c9).into();
            }
        }
    }

    /// ACCC 10.3.4, 19.8.4: the row ends on C9 >= R9, in IVM or not.
    fn c9_is_last(&self, core: &Core) -> bool {
        core.vlc.value() >= core.regs[9]
    }

    /// The CPC+'s vertical soft scroll: the line on the address bus is C9 plus the scroll,
    /// kept within the character (folded by R9+1, as CPCSE does).
    fn c9_vma(&self, core: &Core) -> u8 {
        let line = core.vlc.value() + core.plus_vscroll;
        if core.plus_vscroll != 0 && line > core.regs[9] {
            line - (core.regs[9] + 1)
        } else {
            line
        }
    }

    /// VMA' takes the next row's address on the row's last line, which the vertical soft scroll
    /// moves to the line whose scrolled C9 is R9: the picture moves up a line at a time, the
    /// next row's address coming that much earlier (CPCSE's reading of the ASIC).
    ///
    /// The screen split takes VMA' instead, at C0=R1 on the programmed line ([`split_address`]).
    fn r1_reached(&mut self, core: &mut Core) {
        if let Some(address) = split_address(core) {
            core.crtc_vma_prime = address;
            self.split_taken = true;
            return;
        }
        let last = if core.plus_vscroll == 0 {
            self.c9_is_last(core)
        } else {
            (core.vlc.value() + core.plus_vscroll) & 7 == core.regs[9] & 7
        };
        // (ACCC 11.2.6: the adjustment's lines all start from the same address, whatever C9 is)
        if last && !core.in_vertical_adjust {
            core.crtc_vma_prime = core.crtc_vma;
        }
    }

    /// A split on the frame's last line gives the next frame its address, not R12/R13. The line
    /// number has 8 bits: with the 312 lines of the firmware's screen, SPLT = 55 splits line 311
    /// too, and the next frame begins at SSA (a real GX4000, test HW-105 of asic79's Desert Dream;
    /// ACE-DL takes R12/R13).
    ///
    /// A line whose C0 never comes to R1 (R1 > R0) has its split all the same, as it ends; a frame
    /// that begins there still has its first line from R12/R13, and the others from SSA. Delirium
    /// Tremens (BDC Iron, 2001) has frames of 4 lines of 16 characters, one a line of the monitor,
    /// SPLT=3 on the last of them, R1=63, and an SSA a frame: on the captures of cpc-power.com
    /// its background waves but for a strip at the left, the end of the frame's first line, which
    /// is still and shows what is at R12/R13.
    fn reload_vma(&mut self, core: &mut Core) {
        let taken = std::mem::take(&mut self.split_taken);
        let at_line_end = self.split_at_line_end.take();
        if core.vcc == 0 && core.vlc == 0 && !taken {
            core.crtc_vma = core.base_address();
            core.crtc_vma_prime = at_line_end.unwrap_or(core.crtc_vma);
        } else {
            core.crtc_vma_prime = at_line_end.unwrap_or(core.crtc_vma_prime);
            core.crtc_vma = core.crtc_vma_prime;
        }
    }

    // ---- BORDER ----

    /// ACCC 18.2.4: C4=R6 is only tested when C0 goes to 0; it then sets the BORDER until the next
    /// frame, and an R6 written during the line waits for the next line.
    fn border_r6(&mut self, core: &mut Core) -> bool {
        if core.hcc == 0 {
            let first_line = core.vcc == 0
                && !core.in_vertical_adjust
                && core.vlc.value() == u8::from(core.ivm_lines && core.parity_c9);
            if first_line {
                core.r6_border = false;
            }
            if core.vcc == core.regs[6] {
                core.r6_border = true;
            }
        }
        core.r6_border
    }

    // ---- VSYNC ----

    /// ACCC 19.7.3: with R7=0 the VSYNC is decided before ParityFrame switches, so it goes by the
    /// parity of the frame that ended (Shaker CO).
    fn mid_vsync(&self, core: &Core) -> bool {
        core.interlaced() && (core.parity_frame == (core.vcc.value() == 0))
    }

    /// ACCC §16.4.4: only on a row's first line (C9=0, or ParityC9 in IVM) at C0=0 (C0=R0/2 for
    /// the MID-VSYNC): an R7 set to C4 later in the row does nothing. ACCC 19.7.1: in IVM with R9
    /// odd, on an odd frame, the VSYNC of an odd C4 waits for the row's second line.
    fn vsync_may_start_here(&self, core: &Core) -> bool {
        let late = core.ivm_lines
            && core.regs[9] & 1 != 0
            && core.parity_frame
            && core.vcc.value() & 1 != 0;
        let line = u8::from(core.ivm_lines && core.parity_c9) + if late { 2 } else { 0 };
        core.vlc.value() == line
            && core.hcc
                == if self.mid_vsync(core) {
                    core.regs[0] / 2
                } else {
                    0
                }
    }
}
