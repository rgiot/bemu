//! The emulation's loops, on the board: an instruction with its picture, the instructions to the
//! next frame, frames nobody sees. The host (the window, the web page, libretro, the tests) asks
//! for them through the [`Motherboard`], which picks the board once per call and steps in only
//! where the whole machine is taken: a trigger on the PC (its action may replace the board, so
//! the board's loop stops when one is due and the `Motherboard` fires it). A debugger that
//! follows each instruction steps the machine an instruction at a time instead (see
//! `bemu_commands::frame::run_frame`).
//!
//! The loops are compiled for each board and each monitor (its model, the frames it keeps): a
//! host that holds its monitor as a `dyn AnyMonitor` reaches them through that trait, one
//! dynamic call per instruction or per frame, none per pixel.

use super::facade::on_board;
use super::*;
use crate::monitor::{FullFrame, MonitorModel, MonitorOf};
use image::RgbImage;

/// Where the host notes each instruction's I/O writes (the overlay of the window, which draws
/// them on the picture): the beam is at `beam` then (the monitor's coordinates), the picture
/// starts at `origin` in them.
pub trait IoWriteNotes {
    fn note_io_write(&mut self, port: u16, value: u8, beam: (usize, usize), origin: (isize, usize));

    /// The interrupts, after each instruction.
    fn note_interrupts(&mut self, _now: InterruptsNow, _beam: (usize, usize), _origin: (isize, usize)) {}
}

/// Who asks for an interrupt.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum InterruptSource {
    /// The Gate Array's count of 52 HSYNCs.
    GateArray,
    /// The CPC+'s programmable raster interrupt.
    Raster,
    /// A sound channel of the CPC+.
    Dma,
}

/// The interrupts between two instructions: from one to the next, who sees them tells when one was
/// asked for and when it was taken (its response is run with the instruction it follows).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct InterruptsNow {
    /// /INT is low, and who pulls it.
    pub asked: Option<InterruptSource>,
    /// The Z80 takes them (IFF1).
    pub enabled: bool,
    /// The instruction to come is a DI, after which they are disabled with none taken.
    pub di_next: bool,
    /// Whose the last one taken was.
    pub taken: InterruptSource,
}

/// How [`Board::run_to_frame`] or [`Board::run_to`] ended.
#[derive(Debug)]
pub enum RunEnd {
    /// A frame completed: its picture.
    Frame(RgbImage),
    /// A trigger on the PC is due: the [`Motherboard`] fires it.
    Trigger,
    /// The program raised an SSM code (`Z80::take_ssm_codes`): a script may wait for it.
    Ssm,
    /// The T-state counter passed the end given (a CRTC that makes no frame).
    OutOfTime,
}

impl<V: VideoChips> Board<V> {
    /// The next instruction with its picture on `monitor`: the frame it completed, if any (the
    /// first one: an instruction of several ticks never completes two).
    pub fn step_video<M: MonitorModel, F: FullFrame>(
        &mut self,
        monitor: &mut MonitorOf<M, F>,
    ) -> Option<RgbImage> {
        self.execute_next_opcode_into(monitor);
        // (taken once the instruction is over, not looked for at each tick)
        monitor.take_frame()
    }

    /// The next instruction as a frame runs it: its picture on `monitor`, which a light sensor
    /// on the joystick port then sees (the frame it completed, if any). A replay (a step back)
    /// runs the same.
    pub fn step_instruction<M: MonitorModel, F: FullFrame>(
        &mut self,
        monitor: &mut MonitorOf<M, F>,
    ) -> Option<RgbImage> {
        let frame = self.step_video(monitor);
        if let Some(device) = self.joystick_port_mut() {
            device.beam(&*monitor);
        }
        frame
    }

    /// Instructions with their picture on `monitor` until a frame completes, the T-state counter
    /// passes `end`, the program raises an SSM code, or a trigger on the PC is due. Each instruction's I/O writes go to `notes`.
    pub fn run_to_frame<M: MonitorModel, F: FullFrame>(
        &mut self,
        monitor: &mut MonitorOf<M, F>,
        mut notes: Option<&mut dyn IoWriteNotes>,
        end: usize,
    ) -> RunEnd {
        // (a light sensor sees the beam after each instruction, the overlay notes where the beam
        // is at each write: the picture up to there, an instruction at a time)
        let followed = notes.is_some() || self.joystick_port.is_some();
        let codes = self.cpu.ssm_codes_waiting();
        loop {
            self.instructions_until(monitor, |board, monitor| {
                followed
                    || monitor.has_frame()
                    || board.pc_trigger_due()
                    || board.out_of_time(end)
                    || board.cpu.ssm_codes_waiting() != codes
            });
            if let Some(device) = self.joystick_port_mut() {
                device.beam(&*monitor);
            }
            if let Some(notes) = notes.as_deref_mut() {
                let (beam, origin) = (monitor.beam(), monitor.crop_origin());
                for (port, value) in self.take_io_writes() {
                    notes.note_io_write(port, value, beam, origin);
                }
                notes.note_interrupts(self.interrupts_now(), beam, origin);
            }
            if let Some(frame) = monitor.take_frame() {
                return RunEnd::Frame(frame);
            }
            if self.pc_trigger_due() {
                return RunEnd::Trigger;
            }
            if self.cpu.ssm_codes_waiting() != codes {
                return RunEnd::Ssm;
            }
            if self.out_of_time(end) {
                return RunEnd::OutOfTime;
            }
        }
    }

    /// See [`InterruptsNow`].
    pub fn interrupts_now(&self) -> InterruptsNow {
        const DI: u8 = 0xf3;
        let asic = self.video.plus_asic();
        let raster = if asic.is_some_and(|asic| asic.pri() != 0) {
            InterruptSource::Raster
        } else {
            InterruptSource::GateArray
        };
        let source = |dma: bool| if dma { InterruptSource::Dma } else { raster };
        InterruptsNow {
            // (the ASIC's own request is for its sound channels; the raster's goes by the Gate Array)
            asked: (!self.cpu.get_pin(Z80Pin::Neg_INT))
                .then(|| source(asic.is_some_and(|asic| asic.dma_interrupt()))),
            enabled: self.cpu.iff1(),
            di_next: self.read_byte(self.cpu.pc()) == DI,
            taken: source(asic.is_some_and(|asic| !asic.raster_acknowledged())),
        }
    }

    /// The T-state counter has passed `end`.
    #[inline(always)]
    fn out_of_time(&self, end: usize) -> bool {
        self.t_state_counter.value() > end
    }

    /// Instructions, their picture going to `out`, until the T-state counter reaches `end`, the
    /// program raises an SSM code, or a trigger on the PC is due.
    pub fn run_to<O: VideoOut>(&mut self, out: &mut O, end: usize) -> RunEnd {
        let codes = self.cpu.ssm_codes_waiting();
        let start = self.t_state_counter.value();
        if start < end {
            // (the time run, and not the counter: it may start again from 0)
            self.instructions_until(out, |board, _| {
                board.pc_trigger_due()
                    || board.t_state_counter.value().wrapping_sub(start) >= end - start
                    || board.cpu.ssm_codes_waiting() != codes
            });
        }
        if self.pc_trigger_due() {
            RunEnd::Trigger
        } else if self.cpu.ssm_codes_waiting() != codes {
            RunEnd::Ssm
        } else {
            RunEnd::OutOfTime
        }
    }

    /// Instructions, their picture going to `out`, until the next one reads the PPI's port B once
    /// the T-state counter passed `free` (`true`), or until that counter reaches `end` or a
    /// trigger on the PC is due (`false`). Machines wired to one another by their printer ports
    /// run so, each as far as it does not see what another may still do: the wire comes in by
    /// that port alone (BUSY, bit 6).
    pub fn run_to_input<O: VideoOut>(&mut self, out: &mut O, free: usize, end: usize) -> bool {
        let sees = |board: &Self| board.t_state_counter.value() > free && board.next_reads_port_b();
        let start = self.t_state_counter.value();
        if start < end && !sees(self) {
            self.instructions_until(out, |board, _| {
                board.pc_trigger_due()
                    || board.t_state_counter.value().wrapping_sub(start) >= end - start
                    || sees(board)
            });
        }
        sees(self)
    }

    /// Whether the instruction at the PC reads the PPI's port B (&F5xx: A11 low, A9 low, A8 high):
    /// `IN`, `INI`, `IND` and theirs that repeat.
    fn next_reads_port_b(&self) -> bool {
        let mut at = self.cpu.pc();
        let mut next = || {
            let byte = self.read_byte(at);
            at = at.wrapping_add(1);
            byte
        };
        let mut opcode = next();
        // (a prefix of IX or IY that such an instruction does not heed: a few of them at most)
        for _ in 0..4 {
            if !matches!(opcode, 0xdd | 0xfd) {
                break;
            }
            opcode = next();
        }
        use bemu_chips::z80::{HasValue, Reg8};
        // (what is on A15-A8 in the input: A, or B. One that repeats counts B down: any port)
        let high = match opcode {
            0xdb => self.cpu.reg8(Reg8::A).value(),
            // IN r,(C) every eighth from &40; INI, IND, INIR, INDR
            0xed => match next() {
                0xa2 | 0xaa => self.cpu.reg8(Reg8::B).value(),
                0xb2 | 0xba => return true,
                opcode if opcode & 0xc7 == 0x40 => self.cpu.reg8(Reg8::B).value(),
                _ => return false,
            },
            _ => return false,
        };
        high & 0b1011 == 0b0001
    }

    /// The trigger on the PC is due (see `Board::due_pc_trigger`, which takes it).
    #[inline]
    fn pc_trigger_due(&self) -> bool {
        !self.probes.replaying
            && self
                .probes.pc_trigger
                .as_ref()
                .is_some_and(|(address, _)| *address == self.cpu.pc())
    }
}

impl Motherboard {
    /// See [`Board::step_video`].
    pub fn step_video<M: MonitorModel, F: FullFrame>(
        &mut self,
        monitor: &mut MonitorOf<M, F>,
    ) -> Option<RgbImage> {
        let frame = on_board!(self, board => board.step_video(monitor));
        self.fire_due_pc_trigger();
        frame
    }

    /// See [`Board::step_instruction`].
    pub fn step_instruction<M: MonitorModel, F: FullFrame>(
        &mut self,
        monitor: &mut MonitorOf<M, F>,
    ) -> Option<RgbImage> {
        let frame = on_board!(self, board => board.step_instruction(monitor));
        self.fire_due_pc_trigger();
        frame
    }

    /// See [`Board::run_to_frame`]: a due trigger is fired before this returns.
    pub fn run_to_frame<M: MonitorModel, F: FullFrame>(
        &mut self,
        monitor: &mut MonitorOf<M, F>,
        notes: Option<&mut dyn IoWriteNotes>,
        end: usize,
    ) -> RunEnd {
        let ended = on_board!(self, board => board.run_to_frame(monitor, notes, end));
        self.fire_due_pc_trigger();
        ended
    }

    /// Run for `t_states` without any picture (the sync, the sound and the interrupts go on):
    /// frames nobody sees. Their I/O writes are dropped, as there is no beam to note them at.
    pub fn run_unseen(&mut self, t_states: usize) {
        self.set_video(false);
        let start = self.t_state_counter().value();
        loop {
            let now = self.t_state_counter().value();
            let run = now.wrapping_sub(start);
            if run >= t_states {
                break;
            }
            match now.saturating_add(t_states - run) {
                end if end > now => _ = self.run_unseen_to(end),
                // (the counter is at its last value)
                _ => self.execute_next_opcode_no_video(),
            }
        }
        self.take_io_writes().for_each(drop);
        self.set_video(true);
    }

    /// See [`Board::run_to`], without a picture.
    pub fn run_unseen_to(&mut self, end: usize) -> RunEnd {
        self.run_to(&mut |_: (RgbLevels, Sync)| {}, end)
    }

    /// See [`Board::run_to_input`]: a due trigger is fired before this returns.
    pub fn run_to_input<O: VideoOut>(&mut self, out: &mut O, free: usize, end: usize) -> bool {
        let reads = on_board!(self, board => board.run_to_input(out, free, end));
        self.fire_due_pc_trigger();
        reads
    }

    /// See [`Board::run_to`]: a due trigger is fired before this returns.
    pub fn run_to<O: VideoOut>(&mut self, out: &mut O, end: usize) -> RunEnd {
        let ended = on_board!(self, board => board.run_to(out, end));
        self.fire_due_pc_trigger();
        ended
    }
}
