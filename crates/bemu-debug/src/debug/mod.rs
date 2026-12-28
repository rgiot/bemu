
use bemu_base::chip::{Chip, ReadAddressChip, ReadDataChip};
use bemu_chips::crtc::CrtcPin;
use bemu_core::motherboard::Motherboard;
use bemu_chips::z80::Z80Flags;
use bemu_chips::z80::Z80Pin;
use bemu_chips::z80::{HasValue, Reg16, Z80};

mod stepable;

use stepable::StepInto;

#[cfg(not(target_arch = "wasm32"))]
use rustyline::error::ReadlineError;
#[cfg(not(target_arch = "wasm32"))]
use rustyline::Editor;

pub struct Monitor {}

impl Monitor {
    pub fn monitor(motherboard: &Motherboard) {
        print!("z80: ");
        Monitor::monitor_z80(motherboard.cpu());
        print!("\t");
        Monitor::monitor_z80_flags(motherboard.cpu());
        print!("\t");
        Monitor::monitor_z80_pins(motherboard.cpu());

        print!("stack:\t");
        Monitor::monitor_stack(motherboard, 2, 8);

        print!("ga:\t");
        Monitor::monitor_ga(motherboard);
        print!("\t");
        Monitor::monitor_ga_pins(motherboard);

        print!("crtc:\t");
        Monitor::monitor_crtc_registers(motherboard);
        print!("\t");
        Monitor::monitor_crtc_counters(motherboard);
        print!("\t");
        Monitor::monitor_crtc_pins(motherboard);

        print!("next:\t");
        Monitor::monitor_next_instruction(motherboard)
    }

    pub(crate) fn monitor_crtc_registers(mb: &Motherboard) {
        let r = mb.crtc_registers();
        print!("AR:{}", mb.crtc_selected_register());
        for (n, value) in r.iter().take(14).enumerate() {
            print!(" R{n}:{value}");
        }
        println!();
    }

    pub fn monitor_crtc_counters(mb: &Motherboard) {
        let c = mb.crtc_counters();
        println!(
            "VSC:{}{} VCC:{} VLC:{} VTAC:{} | HSC:{}{} HCC:{} | VMA:0x{:x}",
            if c.vsync { "*" } else { "" },
            c.vsc,
            c.vcc,
            c.vlc,
            c.vtac,
            if c.hsync { "*" } else { "" },
            c.hsc,
            c.hcc,
            mb.crtc_vma()
        );
    }

    pub(crate) fn monitor_crtc_pins(mb: &Motherboard) {
        println!(
            "CCLK:{} EN:{} A8/RS:{} A9/RW:{} A14/CS:{}",
            mb.crtc_pin(CrtcPin::CCLK),
            mb.crtc_pin(CrtcPin::EN),
            mb.crtc_pin(CrtcPin::RS),
            mb.crtc_pin(CrtcPin::RW),
            mb.crtc_pin(CrtcPin::CS),
        );
    }

    pub(crate) fn monitor_stack(motherboard: &Motherboard, before: u16, after: u16) {
        let sp_orig = motherboard.cpu().reg16(Reg16::Sp).value();
        let sp = sp_orig.wrapping_sub(after * 2);
        let size = after + before;

        (0..size).rev().for_each(|i| {
            let addr = sp.wrapping_add(2 * i);
            let is_top = addr == sp_orig;
            if is_top {
                print!("<<");
            }
            print!("0x{:04X}=0x{:04X}", addr, motherboard.read_word(addr));
            if is_top {
                print!(">> ");
            } else {
                print!(" ");
            }
        });
        println!();
    }

    pub(crate) fn monitor_z80(cpu: &Z80) {
        use Reg16::*;
        for reg in [Af, Hl, De, Bc, Ix, Iy, Af2, Hl2, De2, Bc2, Pc, Sp, Wz].into_iter() {
            print!("{:#?}=0x{:04X} ", reg, cpu.reg16(reg).value())
        }
        println!();
    }

    pub(crate) fn monitor_z80_pins(cpu: &Z80) {
        println!(
            "MREQ:{} IOREQ:{} WR:{} RD:{} M1:{} RFSH:{} ADR:0x{:x} DATA:{}",
            cpu.get_pin(Z80Pin::Neg_MREQ),
            cpu.get_pin(Z80Pin::Neg_IORQ),
            cpu.get_pin(Z80Pin::Neg_WR),
            cpu.get_pin(Z80Pin::Neg_RD),
            cpu.get_pin(Z80Pin::Neg_M1),
            cpu.get_pin(Z80Pin::Neg_RFSH),
            cpu.get_address_from_pins(),
            cpu.get_data_from_pins()
        );
    }

    pub(crate) fn monitor_z80_flags(cpu: &Z80) {
        if cpu.flag(Z80Flags::S) {
            print!("S");
        } else {
            print!("-");
        }

        if cpu.flag(Z80Flags::Z) {
            print!("Z");
        } else {
            print!("-");
        }

        if cpu.flag(Z80Flags::Y) {
            print!("Y");
        } else {
            print!("-");
        }

        if cpu.flag(Z80Flags::H) {
            print!("H");
        } else {
            print!("-");
        }

        if cpu.flag(Z80Flags::X) {
            print!("X");
        } else {
            print!("-");
        }

        if cpu.flag(Z80Flags::P) {
            print!("P");
        } else {
            print!("-");
        }

        if cpu.flag(Z80Flags::N) {
            print!("N");
        } else {
            print!("-");
        }

        if cpu.flag(Z80Flags::C) {
            print!("C");
        } else {
            print!("-");
        }
        println!();
    }

    pub(crate) fn monitor_ga(mb: &Motherboard) {
        let (lower, upper) = mb.ga_roms_paged();
        println!(
            "Pen: {} Mode:{} R52: {} UR: {}  LR: {} Palette {:?}",
            mb.ga_selected_pen(),
            mb.ga_mode(),
            mb.ga_r52(),
            upper,
            lower,
            mb.ga_palette()
        );
    }
    /// The Gate Array's address decoding inputs (the Z80's pins it is wired to).
    pub(crate) fn monitor_ga_pins(mb: &Motherboard) {
        let cpu = mb.cpu();
        println!(
            "A15:{} A14:{} IORQ:{}",
            cpu.get_pin(Z80Pin::A15),
            cpu.get_pin(Z80Pin::A14),
            cpu.get_pin(Z80Pin::Neg_IORQ),
        );
    }

    pub(crate) fn monitor_next_instruction(motherboard: &Motherboard) {
        println!("{}", motherboard.disassemble_next_instruction());
    }
}

/// The lines typed at a prompt of the terminal, with the history the arrows go through, kept
/// from a run to the next in `history.txt`.
#[cfg(not(target_arch = "wasm32"))]
pub struct Prompt {
    editor: Editor<Completed>,
    last: Option<String>,
}

/// What completes a line when Tab is pressed: given the text before the cursor, where the word
/// being typed starts and what it may be.
#[cfg(not(target_arch = "wasm32"))]
pub type Completions = Box<dyn Fn(&str) -> (usize, Vec<String>)>;

/// The editor's helper: the completions of the line being typed.
#[cfg(not(target_arch = "wasm32"))]
struct Completed(Completions);

#[cfg(not(target_arch = "wasm32"))]
impl rustyline::completion::Completer for Completed {
    type Candidate = String;

    fn complete(&self, line: &str, pos: usize, _: &rustyline::Context<'_>) -> rustyline::Result<(usize, Vec<String>)> {
        Ok((self.0)(&line[..pos]))
    }
}

#[cfg(not(target_arch = "wasm32"))]
impl rustyline::hint::Hinter for Completed {
    type Hint = String;
}

#[cfg(not(target_arch = "wasm32"))]
impl rustyline::highlight::Highlighter for Completed {}

#[cfg(not(target_arch = "wasm32"))]
impl rustyline::validate::Validator for Completed {}

#[cfg(not(target_arch = "wasm32"))]
impl rustyline::Helper for Completed {}

#[cfg(not(target_arch = "wasm32"))]
impl Default for Prompt {
    fn default() -> Self {
        // Tab completes as far as the candidates agree, then lists them, as a shell does
        let config = rustyline::Config::builder()
            .completion_type(rustyline::CompletionType::List)
            .build();
        let mut editor = Editor::<Completed>::with_config(config);
        let _ = editor.load_history("history.txt");
        Self { editor, last: None }
    }
}

#[cfg(not(target_arch = "wasm32"))]
impl Prompt {
    /// The line typed after `prompt`, Tab completing it with `completions`: an empty one is the
    /// line before again (`help` at first), unless the lines are wanted `as_typed` (the empty one
    /// says something then, and the line before is not for it to repeat). `None`: no more lines
    /// (Ctrl+C, Ctrl+D, the end of what is piped in).
    pub fn line(&mut self, prompt: &str, completions: Completions, as_typed: bool) -> Option<String> {
        self.editor.set_helper(Some(Completed(completions)));
        match self.editor.readline(prompt) {
            Ok(line) => {
                // (a line piped in may keep the end of line a terminal does not give)
                let line = line.trim().to_owned();
                if line.is_empty() && !as_typed {
                    return Some(self.last.clone().unwrap_or_else(|| "help".to_owned()));
                }
                if !line.is_empty() {
                    self.editor.add_history_entry(line.as_str());
                }
                if !as_typed {
                    self.last = Some(line.clone());
                }
                Some(line)
            }
            Err(ReadlineError::Interrupted | ReadlineError::Eof) => None,
            Err(error) => {
                eprintln!("{error}");
                None
            }
        }
    }
}

#[cfg(not(target_arch = "wasm32"))]
impl Drop for Prompt {
    fn drop(&mut self) {
        if let Err(error) = self.editor.save_history("history.txt") {
            eprintln!("history.txt: {error}");
        }
    }
}

/// A handler run before each instruction: true stops the emulation.
type PreExec<'f> = Box<&'f mut dyn Fn(&mut Motherboard) -> bool>;

/// A machine run an instruction at a time, a handler called before each.
#[derive(Default)]
pub struct MonitorContext<'f> {
    /// A dedicated code to handle BEFORE the execution of an instruction.
    /// The handler takes as input the motherboard and returns true if emulation need to be stopped
    pre_exec: Option<PreExec<'f>>,
}

impl<'f> MonitorContext<'f> {
    pub fn new(handle: Box<&'f mut dyn Fn(&mut Motherboard) -> bool>) -> Self {
        Self {
            pre_exec: Some(handle),
        }
    }

    /// Make run the emulator for a single instruction.
    /// Return true if emulation has to be stopped
    #[inline]
    pub fn execute_next(&mut self, motherboard: &mut Motherboard) -> bool {
        if let Some(handle) = self.pre_exec.as_mut() {
            let res = handle(motherboard);
            if res {
                return true;
            }
        }
        motherboard.execute_next_opcode_no_video();
        false
    }

    /// Make run the emulator for an instruction plus all its dependencies (complete LDIR, call until its ret, ...)
    pub fn execute_step(&mut self, motherboard: &mut Motherboard) -> bool {
        let next_instruction = motherboard.disassemble_next_instruction();
        if next_instruction.can_use_step_into() {
            let next_pc = motherboard.pc() + next_instruction.len() as u16;
            while motherboard.pc() != next_pc {
                let quit = self.execute_next(motherboard);
                if quit {
                    return true;
                }
            }
            false
        } else {
            self.execute_next(motherboard)
        }
    }
}

pub use bemu_chips::z80::DisassembledInstruction;
