//! The conditions of the breakpoints, on the machine.

use super::*;

/// The value of `expression` on `motherboard` now (the registers, `(address)`, the variables a
/// breakpoint condition names): what the watch window shows.
pub fn expression_value(motherboard: &Motherboard, expression: &Condition) -> i64 {
    expression.value(&MachineContext {
        motherboard,
        access: None,
        beam: None,
    })
}

/// What a breakpoint condition reads: the machine, and the access that hit.
pub(super) struct MachineContext<'m> {
    pub(super) motherboard: &'m Motherboard,
    pub(super) access: Option<BusAccess>,
    /// For `LineCount`/`LineCycle`: the beam, when a monitor drives it.
    pub(super) beam: Option<Beam>,
}

impl ConditionContext for MachineContext<'_> {
    fn variable(&self, name: &str) -> Option<i64> {
        let cpu = self.motherboard.cpu();
        let r8 = |reg: Reg8| Some(cpu.reg8(reg).get() as i64);
        let r16 = |reg: Reg16| Some(cpu.reg16(reg).get() as i64);
        match name {
            "A" => r8(Reg8::A),
            "F" => r8(Reg8::F),
            "B" => r8(Reg8::B),
            "C" => r8(Reg8::C),
            "D" => r8(Reg8::D),
            "E" => r8(Reg8::E),
            "H" => r8(Reg8::H),
            "L" => r8(Reg8::L),
            "I" => r8(Reg8::I),
            "R" => r8(Reg8::R),
            "IXH" => r8(Reg8::Ixh),
            "IXL" => r8(Reg8::Ixl),
            "IYH" => r8(Reg8::Iyh),
            "IYL" => r8(Reg8::Iyl),
            "AF" => r16(Reg16::Af),
            "BC" => r16(Reg16::Bc),
            "DE" => r16(Reg16::De),
            "HL" => r16(Reg16::Hl),
            "IX" => r16(Reg16::Ix),
            "IY" => r16(Reg16::Iy),
            "SP" => r16(Reg16::Sp),
            "PC" => r16(Reg16::Pc),
            "A'" => r8(Reg8::A2),
            "F'" => r8(Reg8::F2),
            "B'" => r8(Reg8::B2),
            "C'" => r8(Reg8::C2),
            "D'" => r8(Reg8::D2),
            "E'" => r8(Reg8::E2),
            "H'" => r8(Reg8::H2),
            "L'" => r8(Reg8::L2),
            "AF'" => r16(Reg16::Af2),
            "BC'" => r16(Reg16::Bc2),
            "DE'" => r16(Reg16::De2),
            "HL'" => r16(Reg16::Hl2),
            "IFF1" => Some(cpu.iff1() as i64),
            "IFF2" => Some(cpu.iff2() as i64),
            "IM" => Some(match cpu.im() {
                InterruptMode::Mode0 => 0,
                InterruptMode::Mode1 => 1,
                InterruptMode::Mode2 => 2,
            }),
            "ADDRESS" => self.access.map(|a| a.address as i64),
            "VALUE" => self.access.map(|a| a.value as i64),
            "OLDVALUE" => self.access.map(|a| a.previous as i64),
            _ => self.ace_variable(name),
        }
    }

    fn peek(&self, address: u16) -> u8 {
        self.motherboard.read_byte(address)
    }
}

impl MachineContext<'_> {
    /// ACE's variables beyond the registers: flags, CRTC, beam, memory.
    fn ace_variable(&self, name: &str) -> Option<i64> {
        let motherboard = self.motherboard;
        let flags = motherboard.cpu().reg8(Reg8::F).get();
        let flag = |bit: u8, set: bool| Some(((flags >> bit & 1 == 1) == set) as i64);
        let c = motherboard.crtc_counters();
        let mmr = motherboard.mmr();
        let (lower_rom, upper_rom) = motherboard.ga_roms_paged();
        let rmr2 = motherboard.ga_plus().map(|plus| plus.rmr2());
        if let Some(number) = name
            .strip_prefix("CRTCR")
            .and_then(|n| n.parse::<u8>().ok())
        {
            return Some(motherboard.crtc_register_value(number) as i64);
        }
        match name {
            "FLAGZ" => flag(6, true),
            "FLAGNZ" => flag(6, false),
            "FLAGC" => flag(0, true),
            "FLAGNC" => flag(0, false),
            "FLAGM" => flag(7, true),
            "FLAGP" => flag(7, false),
            "FLAGPE" => flag(2, true),
            "FLAGPO" => flag(2, false),
            "C0" => Some(c.hcc as i64),
            "C3H" => Some(c.hsc as i64),
            "C3V" => Some(c.vsc as i64),
            "C4" => Some(c.vcc as i64),
            "C5" => Some(c.vtac as i64),
            "C9" => Some(c.vlc as i64),
            "CRTCSEL" => Some(motherboard.crtc_selected_register() as i64),
            "LINECOUNT" => self.beam.map(|beam| beam.line as i64),
            "LINECYCLE" => self.beam.map(|beam| beam.nop() as i64),
            "MEMPAGE" => Some((mmr >> 3 & 7) as i64),
            "MEMBANKMODE" => Some((mmr & 7) as i64),
            "LOWERROMON" => Some(lower_rom as i64),
            "UPPERROMON" => Some(upper_rom as i64),
            "UPPERROMNUM" => Some(motherboard.upper_rom_number() as i64),
            // A Plus's RMR2 (on a CPC, none: the lower ROM is the firmware at 0):
            // the cartridge page the lower ROM is, where, or the ASIC's
            // registers at &4000 instead.
            "LOWERROMNUM" => Some(rmr2.map_or(0, |rmr2| rmr2 & 7) as i64),
            "LOWERROMADR" => Some(match rmr2.map_or(0, |rmr2| (rmr2 >> 3) & 3) {
                1 => 0x4000,
                2 => 0x8000,
                _ => 0,
            }),
            "ASICPAGEON" => Some(rmr2.is_some_and(|rmr2| (rmr2 >> 3) & 3 == 3) as i64),
            "ASICPAGEOFF" => Some(!rmr2.is_some_and(|rmr2| (rmr2 >> 3) & 3 == 3) as i64),
            _ => None,
        }
    }
}
