//! The conditions of the breakpoints, on the machine.

use super::*;

/// The value of `expression` on `motherboard` now (the registers, `(address)`, the variables a
/// breakpoint condition names): what the watch window shows.
pub fn expression_value(motherboard: &Motherboard, expression: &Condition) -> i64 {
    expression.value(&MachineContext {
        motherboard,
        access: None,
        beam: None,
        counters: None,
    })
}

/// What a breakpoint condition reads: the machine, and the access that hit.
pub(super) struct MachineContext<'m> {
    pub(super) motherboard: &'m Motherboard,
    pub(super) access: Option<BusAccess>,
    /// For `LineCount`/`LineCycle`: the beam, when a monitor drives it.
    pub(super) beam: Option<Beam>,
    /// The debugger's own, when it is the debugger that asks.
    pub(super) counters: Option<&'m CounterBank>,
}

impl ConditionContext for MachineContext<'_> {
    fn constant(&self, constant: Constant) -> Option<i64> {
        let motherboard = self.motherboard;
        let cpu = motherboard.cpu();
        let r8 = |reg: Reg8| Some(cpu.reg8(reg).get() as i64);
        let r16 = |reg: Reg16| Some(cpu.reg16(reg).get() as i64);
        let flag =
            |bit: u8, set: bool| Some(((cpu.reg8(Reg8::F).get() >> bit & 1 == 1) == set) as i64);
        let c = || motherboard.crtc_counters();
        let mmr = || motherboard.mmr();
        let rmr2 = || motherboard.ga_plus().map(|plus| plus.rmr2());
        let asic_page = || rmr2().is_some_and(|rmr2| (rmr2 >> 3) & 3 == 3);
        match constant {
            Constant::A => r8(Reg8::A),
            Constant::F => r8(Reg8::F),
            Constant::B => r8(Reg8::B),
            Constant::C => r8(Reg8::C),
            Constant::D => r8(Reg8::D),
            Constant::E => r8(Reg8::E),
            Constant::H => r8(Reg8::H),
            Constant::L => r8(Reg8::L),
            Constant::I => r8(Reg8::I),
            Constant::R => r8(Reg8::R),
            Constant::Ixh => r8(Reg8::Ixh),
            Constant::Ixl => r8(Reg8::Ixl),
            Constant::Iyh => r8(Reg8::Iyh),
            Constant::Iyl => r8(Reg8::Iyl),
            Constant::Af => r16(Reg16::Af),
            Constant::Bc => r16(Reg16::Bc),
            Constant::De => r16(Reg16::De),
            Constant::Hl => r16(Reg16::Hl),
            Constant::Ix => r16(Reg16::Ix),
            Constant::Iy => r16(Reg16::Iy),
            Constant::Sp => r16(Reg16::Sp),
            Constant::Pc => r16(Reg16::Pc),
            Constant::A2 => r8(Reg8::A2),
            Constant::F2 => r8(Reg8::F2),
            Constant::B2 => r8(Reg8::B2),
            Constant::C2 => r8(Reg8::C2),
            Constant::D2 => r8(Reg8::D2),
            Constant::E2 => r8(Reg8::E2),
            Constant::H2 => r8(Reg8::H2),
            Constant::L2 => r8(Reg8::L2),
            Constant::Af2 => r16(Reg16::Af2),
            Constant::Bc2 => r16(Reg16::Bc2),
            Constant::De2 => r16(Reg16::De2),
            Constant::Hl2 => r16(Reg16::Hl2),
            Constant::Iff1 => Some(cpu.iff1() as i64),
            Constant::Iff2 => Some(cpu.iff2() as i64),
            Constant::Im => Some(match cpu.im() {
                InterruptMode::Mode0 => 0,
                InterruptMode::Mode1 => 1,
                InterruptMode::Mode2 => 2,
            }),
            Constant::Address => self.access.map(|a| a.address as i64),
            Constant::Value => self.access.map(|a| a.value as i64),
            Constant::OldValue => self.access.map(|a| a.previous as i64),
            Constant::FlagZ => flag(6, true),
            Constant::FlagNz => flag(6, false),
            Constant::FlagC => flag(0, true),
            Constant::FlagNc => flag(0, false),
            Constant::FlagM => flag(7, true),
            Constant::FlagP => flag(7, false),
            Constant::FlagPe => flag(2, true),
            Constant::FlagPo => flag(2, false),
            Constant::C0 => Some(c().hcc as i64),
            Constant::C3h => Some(c().hsc as i64),
            Constant::C3v => Some(c().vsc as i64),
            Constant::C4 => Some(c().vcc as i64),
            Constant::C5 => Some(c().vtac as i64),
            Constant::C9 => Some(c().vlc as i64),
            Constant::CrtcR(number) => Some(motherboard.crtc_register_value(number) as i64),
            Constant::CrtcSel => Some(motherboard.crtc_selected_register() as i64),
            Constant::LineCount => self.beam.map(|beam| beam.line as i64),
            Constant::LineCycle => self.beam.map(|beam| beam.nop() as i64),
            Constant::MemPage => Some((mmr() >> 3 & 7) as i64),
            Constant::MemBankMode => Some((mmr() & 7) as i64),
            Constant::LowerRomOn => Some(motherboard.ga_roms_paged().0 as i64),
            Constant::UpperRomOn => Some(motherboard.ga_roms_paged().1 as i64),
            Constant::UpperRomNum => Some(motherboard.upper_rom_number() as i64),
            // A Plus's RMR2 (on a CPC, none: the lower ROM is the firmware at 0):
            // the cartridge page the lower ROM is, where, or the ASIC's
            // registers at &4000 instead.
            Constant::LowerRomNum => Some(rmr2().map_or(0, |rmr2| rmr2 & 7) as i64),
            Constant::LowerRomAdr => Some(match rmr2().map_or(0, |rmr2| (rmr2 >> 3) & 3) {
                1 => 0x4000,
                2 => 0x8000,
                _ => 0,
            }),
            Constant::AsicPageOn => Some(asic_page() as i64),
            Constant::AsicPageOff => Some(!asic_page() as i64),
        }
    }

    #[inline]
    fn counter(&self, id: CounterId) -> Option<i64> {
        self.counters?.value(id).map(|value| value as i64)
    }

    #[inline]
    fn variable(&self, id: VariableId) -> Option<i64> {
        self.counters?.variable_value(id)
    }

    fn peek(&self, address: u16) -> u8 {
        self.motherboard.read_byte(address)
    }
}
