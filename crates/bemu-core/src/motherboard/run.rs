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
}

/// How [`Board::run_to_frame`] ended.
#[derive(Debug)]
pub enum RunEnd {
    /// A frame completed: its picture.
    Frame(RgbImage),
    /// A trigger on the PC is due: the [`Motherboard`] fires it.
    Trigger,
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
    /// passes `end`, or a trigger on the PC is due. Each instruction's I/O writes go to `notes`.
    pub fn run_to_frame<M: MonitorModel, F: FullFrame>(
        &mut self,
        monitor: &mut MonitorOf<M, F>,
        mut notes: Option<&mut dyn IoWriteNotes>,
        end: usize,
    ) -> RunEnd {
        loop {
            let frame = self.step_instruction(monitor);
            if let Some(notes) = notes.as_deref_mut() {
                let (beam, origin) = (monitor.beam(), monitor.crop_origin());
                for (port, value) in self.take_io_writes() {
                    notes.note_io_write(port, value, beam, origin);
                }
            }
            if let Some(frame) = frame {
                return RunEnd::Frame(frame);
            }
            if self.pc_trigger_due() {
                return RunEnd::Trigger;
            }
            if self.t_state_counter.value() > end {
                return RunEnd::OutOfTime;
            }
        }
    }

    /// Instructions without a picture until the T-state counter reaches `end` (`false`), or a
    /// trigger on the PC is due (`true`).
    pub fn run_unseen_to(&mut self, end: usize) -> bool {
        while self.t_state_counter.value() < end {
            self.execute_next_opcode_no_video();
            if self.pc_trigger_due() {
                return true;
            }
        }
        false
    }

    /// The trigger on the PC is due (see `Board::due_pc_trigger`, which takes it), or a cartridge's
    /// processor resets the machine.
    #[inline]
    fn pc_trigger_due(&self) -> bool {
        self.cartridge_load.is_some()
            || !self.replaying
                && self
                    .pc_trigger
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
        let end = self.t_state_counter().value() + t_states;
        while on_board!(self, board => board.run_unseen_to(end)) {
            self.fire_due_pc_trigger();
        }
        self.take_io_writes().for_each(drop);
        self.set_video(true);
    }
}
