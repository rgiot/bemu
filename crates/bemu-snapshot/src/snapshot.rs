//! Loads and saves `.SNA` snapshots (the CPCEMU/WinAPE format `cpclib-sna` reads)
//! into a running [`Motherboard`]: CPU registers, the base 64K of RAM, the
//! CRTC's registers, the gate array's ink/mode/ROM-paging state and the
//! PSG's registers - replayed through each chip's own real register-write
//! path (the Gate Array's: a write on its port) rather than by
//! reconstructing the resulting state by hand, wherever that path exists.
//!
//! The CRTC takes its registers as stored (not written: a write has side
//! effects in the middle of a frame), its selected register and, from version
//! 3, its counters.
//!
//! The PPI gets its control word, port A's output latch and port C.
//!
//! From version 3, the disc drive's motor is on or off as it was and the head of drive A over its
//! track: a program that reads on without a seek finds its sectors. (The disc is not in the file.)
//! The extra 64K pages of a 128K+ snapshot go to the extra RAM (a RAM
//! expansion on a 464/664), banked as the MMR says. From version 2, the
//! header's CPC type picks the model (ROMs, RAM banking).

use bemu_base::source_lines::{self, SourceLines};
use cpclib::sna::{Snapshot, SnapshotFlag, SnapshotVersion};

use bemu_debug::breakpoints::AdvancedBreakpoint;
use bemu_debug::counters::CounterBank;
use bemu_chips::crtc::CrtcCounters;
use bemu_core::motherboard::{CpcModel, Motherboard};

/// Load `path` into `motherboard`. Registers, RAM and the CRTC/GA/PSG are
/// all overwritten; anything not covered by the snapshot format is left as
/// the caller set it up (so loading a snapshot after choosing `--crtc` and
/// inserting a disc still leaves those in place).
pub fn load_sna(motherboard: &mut Motherboard, path: &str) -> Result<(), String> {
    let snapshot = Snapshot::load(path).map_err(|e| format!("{path}: {e}"))?;
    load_snapshot(motherboard, &snapshot)
}

/// [`load_sna`] from the bytes of a `.SNA` file; also returns the
/// breakpoints it carries (see [`load_breakpoints`]).
pub fn load_sna_bytes(
    motherboard: &mut Motherboard,
    bytes: &[u8],
) -> Result<SnapshotBreakpoints, String> {
    let snapshot = Snapshot::from_buffer(bytes.to_vec())?;
    load_snapshot(motherboard, &snapshot)?;
    Ok(breakpoints_of_snapshot(&snapshot))
}

/// The state of `motherboard` as a version 3 `.SNA` file (memory in compressed MEM chunks), the
/// inverse of [`load_sna_bytes`]: CPU, RAM (the main 64K and the machine's extra pages, not a
/// large expansion card's), CRTC registers and counters, Gate Array, PSG, PPI, upper ROM, MMR,
/// the model and the CRTC type, the disc motor and drive A's track.
pub fn save_sna_bytes(motherboard: &Motherboard) -> Result<Vec<u8>, String> {
    save_sna_bytes_version(motherboard, 3)
}

/// [`save_sna_bytes`] as a snapshot of `version` 1, 2 or 3 (the older ones keep less: no CRTC
/// counters, no CPC+ chunk...).
pub fn save_sna_bytes_version(motherboard: &Motherboard, version: u8) -> Result<Vec<u8>, String> {
    save_sna_bytes_of(motherboard, version, None)
}

/// [`save_sna_bytes_version`], with the source lines of its program (a version 3 has them).
pub fn save_sna_bytes_of(
    motherboard: &Motherboard,
    version: u8,
    lines: Option<&SourceLines>,
) -> Result<Vec<u8>, String> {
    let version = match version {
        1 => SnapshotVersion::V1,
        2 => SnapshotVersion::V2,
        3 => SnapshotVersion::V3,
        other => return Err(format!("snapshot version {other}: 1, 2 or 3")),
    };
    let mut bytes = Vec::new();
    let mut snapshot = snapshot_of(motherboard, true)?;
    if let Some(chunk) = lines.and_then(SourceLines::to_chunk) {
        snapshot.add_chunk(cpclib::sna::UnknownChunk::new(source_lines::CHUNK, chunk));
    }
    snapshot
        .write_all(&mut bytes, version)
        .map_err(|e| format!("cannot write the snapshot: {e}"))?;
    Ok(bytes)
}

/// [`save_sna_bytes`] into the file `path`.
pub fn save_sna(motherboard: &Motherboard, path: &str) -> Result<(), String> {
    bemu_base::file::write_whole(path, save_sna_bytes(motherboard)?).map_err(|e| format!("{path}: {e}"))
}

/// bemu's chunk: what the standard chunks leave out, for the machine to go on from the very cycle
/// it was saved on. Records `code[4] length:u32 (little endian) data`, a reader skipping those it
/// does not know:
/// - `MOBO`: the chips and the board ([`Motherboard::save_state`], private to bemu: refused by
///   another version);
/// - `XRAM`: a large RAM expansion card's banks, 16K each;
/// - a record for each device that keeps its state, by its own code
///   ([`DeviceState`](bemu_chips::expansion_port::DeviceState)).
pub const BEMU_CHUNK: &str = "BEMU";

/// The 16K banks on the board, reached or not: those of a large expansion card come after them.
fn on_board_banks(motherboard: &Motherboard) -> usize {
    motherboard.ram_banks().len() - 4 * motherboard.large_ram_expansion_bank_count().unwrap_or(0)
}

fn bemu_chunk(motherboard: &Motherboard) -> Vec<u8> {
    let mut chunk = Vec::new();
    let mut record = |code: &[u8; 4], data: &[u8]| {
        chunk.extend_from_slice(code);
        chunk.extend_from_slice(&(data.len() as u32).to_le_bytes());
        chunk.extend_from_slice(data);
    };
    record(b"MOBO", &motherboard.save_state());
    let card: Vec<u8> = motherboard.ram_banks()[on_board_banks(motherboard)..]
        .iter()
        .flat_map(|bank| bank.iter().copied())
        .collect();
    if !card.is_empty() {
        record(b"XRAM", &card);
    }
    let (states, missing) = motherboard.device_states();
    for (code, state) in states {
        record(&code, &state);
    }
    for device in missing {
        eprintln!("the snapshot does not keep the state of {device}");
    }
    chunk
}

/// The records of a `BEMU` chunk.
fn bemu_records(chunk: &[u8]) -> Result<Vec<([u8; 4], &[u8])>, String> {
    let mut records = Vec::new();
    let mut rest = chunk;
    while !rest.is_empty() {
        if rest.len() < 8 {
            return Err("a cut record".to_owned());
        }
        let code: [u8; 4] = rest[..4].try_into().unwrap();
        let len = u32::from_le_bytes(rest[4..8].try_into().unwrap()) as usize;
        let data = rest.get(8..8 + len).ok_or("a cut record")?;
        records.push((code, data));
        rest = &rest[8 + len..];
    }
    Ok(records)
}

/// The state of a `BEMU` chunk over what the standard chunks loaded; the RAM put again bank by
/// bank (the standard load writes it as the CPU would, through a CPC+'s register page when open).
/// All or nothing: on an error the machine is left as the standard chunks made it.
fn load_bemu_chunk(motherboard: &mut Motherboard, chunk: &[u8], memory: &[u8]) -> Result<(), String> {
    let records = bemu_records(chunk)?;
    let state = records
        .iter()
        .find(|(code, _)| code == b"MOBO")
        .ok_or("no MOBO record")?
        .1;
    let card = records
        .iter()
        .find(|(code, _)| code == b"XRAM")
        .map_or(&[][..], |(_, data)| data);
    let machine_banks = motherboard.ram_dump().len() / 0x4000;
    let card_banks = 4 * motherboard.large_ram_expansion_bank_count().unwrap_or(0);
    // (an older snapshot has there the RAM that a machine of 64K does not reach)
    let unreached = card_banks == 0 && !motherboard.has_ram_banking();
    if (card.len() != card_banks * 0x4000 && !unreached) || memory.len() > machine_banks * 0x4000 {
        return Err(format!(
            "its RAM ({}K, and {}K on a card) is not the machine's ({}K, and {}K)",
            memory.len() / 1024,
            card.len() / 1024,
            machine_banks * 16,
            card_banks * 16
        ));
    }
    // what is put back if a part is refused
    let kept_state = motherboard.save_state();
    let kept_devices = motherboard.device_states().0;
    let applied = motherboard
        .restore_state(state)
        .and_then(|()| motherboard.restore_device_states(&records));
    if let Err(e) = applied {
        let kept: Vec<([u8; 4], &[u8])> =
            kept_devices.iter().map(|(code, data)| (*code, &data[..])).collect();
        motherboard
            .restore_state(&kept_state)
            .and_then(|()| motherboard.restore_device_states(&kept))
            .expect("the machine takes back its own state");
        return Err(e);
    }
    let on_board = on_board_banks(motherboard);
    let mut banks = motherboard.ram_banks_mut();
    let (board, on_card) = banks.split_at_mut(on_board);
    let taken = board.iter_mut().zip(memory.chunks(0x4000)).chain(on_card.iter_mut().zip(card.chunks(0x4000)));
    for (bank, data) in taken {
        bank[..data.len()].copy_from_slice(data);
    }
    Ok(())
}

/// The snapshot of `motherboard`, with bemu's own chunk or with the standard ones only.
fn snapshot_of(motherboard: &Motherboard, with_bemu: bool) -> Result<Snapshot, String> {
    use bemu_chips::z80::{HasValue, InterruptMode, Reg16, Reg8};
    use SnapshotFlag::*;

    let mut snapshot = Snapshot::default();
    let mut values: Vec<(SnapshotFlag, u16)> = Vec::new();
    let mut set = |flag: SnapshotFlag, value: u16| values.push((flag, value));

    let cpu = motherboard.cpu();
    for (flag, register) in [
        (Z80_AF, Reg16::Af),
        (Z80_BC, Reg16::Bc),
        (Z80_DE, Reg16::De),
        (Z80_HL, Reg16::Hl),
        (Z80_AFX, Reg16::Af2),
        (Z80_BCX, Reg16::Bc2),
        (Z80_DEX, Reg16::De2),
        (Z80_HLX, Reg16::Hl2),
        (Z80_IX, Reg16::Ix),
        (Z80_IY, Reg16::Iy),
        (Z80_SP, Reg16::Sp),
        (Z80_PC, Reg16::Pc),
    ] {
        set(flag, cpu.reg16(register).value());
    }
    set(Z80_I, cpu.reg8(Reg8::I).value().into());
    set(Z80_R, cpu.reg8(Reg8::R).value().into());
    set(Z80_IFF0, cpu.iff1().into());
    set(Z80_IFF1, cpu.iff2().into());
    set(
        Z80_IM,
        match cpu.im() {
            InterruptMode::Mode0 => 0,
            InterruptMode::Mode1 => 1,
            InterruptMode::Mode2 => 2,
        },
    );

    for (pen, colour) in motherboard.ga_palette().into_iter().enumerate() {
        set(GA_PAL(Some(pen)), colour.into());
    }
    set(GA_PEN, motherboard.ga_selected_pen().into());
    set(GA_ROMCFG, motherboard.ga_rmr().into());
    set(GA_RAMCFG, motherboard.mmr().into());
    set(ROM_UP, motherboard.upper_rom_number().into());
    set(GA_ISC, motherboard.ga_r52().into());

    let ppi = motherboard.ppi();
    set(PPI_A, ppi.port_a_latch().into());
    set(PPI_B, ppi.get_data_b_from_pins().into());
    set(PPI_C, ppi.get_data_c_from_pins().into());
    set(PPI_CTL, ppi.control_word().into());

    let psg = motherboard.psg();
    set(PSG_SEL, psg.selected_register().unwrap_or(0).into());
    for register in 0..=15u8 {
        set(
            PSG_REG(Some(register as usize)),
            psg.register(register).into(),
        );
    }

    set(
        CPC_TYPE,
        match motherboard.model() {
            CpcModel::Cpc464 => 0,
            CpcModel::Cpc664 => 1,
            CpcModel::Cpc6128 => 2,
            CpcModel::Cpc6128Plus => 4,
            CpcModel::Cpc464Plus => 5,
            CpcModel::Gx4000 => 6,
        },
    );

    // the CRTC as `load_crtc` reads it back
    for (register, value) in motherboard.crtc_registers().iter().enumerate() {
        set(CRTC_REG(Some(register)), (*value).into());
    }
    set(CRTC_SEL, motherboard.crtc_selected_register().into());
    set(CRTC_TYPE, motherboard.crtc_type().number().into());
    let c = motherboard.crtc_counters();
    set(CRTC_HCC, c.hcc.into());
    set(CRTC_CLC, c.vcc.into());
    set(CRTC_RLC, c.vlc.into());
    set(CRTC_VAC, c.vtac.into());
    set(CRTC_VSWC, c.hsc.into());
    set(CRTC_HSWC, c.vsc.into());
    set(
        CRTC_STATE,
        u16::from(c.vsync) | u16::from(c.hsync) << 1 | u16::from(c.in_vertical_adjust) << 7,
    );

    set(FDD_MOTOR, motherboard.fdc().motor().into());
    set(FDD_TRACK, motherboard.fdc().track(0).into());

    for (flag, value) in values {
        snapshot
            .set_value(flag, value)
            .map_err(|e| format!("{flag:?}: {e:?}"))?;
    }

    if let Some(chunk) = motherboard.asic_snapshot_chunk() {
        snapshot.add_chunk(cpclib::sna::UnknownChunk::new("CPC+", chunk));
    }
    if with_bemu {
        snapshot.add_chunk(cpclib::sna::UnknownChunk::new(BEMU_CHUNK, bemu_chunk(motherboard)));
    }

    let ram = motherboard.ram_dump();
    snapshot.resize(ram.len() / 0x10000);
    for (address, &value) in ram.iter().enumerate() {
        snapshot.set_byte(address as u32, value);
    }
    Ok(snapshot)
}

fn load_snapshot(motherboard: &mut Motherboard, snapshot: &Snapshot) -> Result<(), String> {
    // What can be refused is, before anything of the machine changes: a snapshot loads whole or not
    // at all.
    snapshot.memory_dump()?;
    if let Some(chunk) = snapshot.chunks().iter().find(|chunk| chunk.code().as_str() == "CPC+") {
        if !model_of_snapshot(snapshot).unwrap_or(motherboard.model()).is_plus() {
            return Err("a CPC+ chunk in the snapshot of a CPC".to_owned());
        }
        bemu_chips::asic::check_snapshot_chunk(chunk.data())?;
    }
    // Another machine now: a past kept is of the one before.
    motherboard.host_changed();
    let word = |flag: SnapshotFlag| -> u16 {
        snapshot
            .get_value(&flag)
            .as_u16()
            .unwrap_or_else(|| panic!("{flag:?} is not a plain value"))
    };
    let byte = |flag: SnapshotFlag| -> u8 { word(flag) as u8 };

    load_model(motherboard, snapshot);
    load_registers(motherboard, &word, &byte);
    load_memory(motherboard, snapshot)?;
    load_crtc(motherboard, snapshot, &byte);
    load_gate_array(motherboard, &byte);
    load_psg(motherboard, &byte);
    motherboard.ppi_mut().restore(
        byte(SnapshotFlag::PPI_CTL),
        byte(SnapshotFlag::PPI_A),
        byte(SnapshotFlag::PPI_C),
    );
    // the CPC+'s ASIC, after the Gate Array whose inks also reach its palette
    if let Some(chunk) = snapshot
        .chunks()
        .iter()
        .find(|chunk| chunk.code().as_str() == "CPC+")
    {
        motherboard.restore_asic_snapshot_chunk(chunk.data())?;
    }
    if snapshot.version_header() >= 3 {
        motherboard.fdc_mut().resume(byte(SnapshotFlag::FDD_MOTOR) != 0, byte(SnapshotFlag::FDD_TRACK));
    }
    // bemu's own chunk, last: the whole state, over what the chunks above approached
    if let Some(chunk) = snapshot
        .chunks()
        .iter()
        .find(|chunk| chunk.code().as_str() == BEMU_CHUNK)
    {
        if let Err(e) = load_bemu_chunk(motherboard, chunk.data(), &snapshot.memory_dump()?) {
            // the standard chunks are loaded: the machine runs, if not on the very same cycle
            eprintln!("the snapshot's BEMU chunk is not used: {e}");
        }
    }

    Ok(())
}

fn load_registers(
    motherboard: &mut Motherboard,
    word: &impl Fn(SnapshotFlag) -> u16,
    byte: &impl Fn(SnapshotFlag) -> u8,
) {
    use bemu_chips::z80::{HasValue, InterruptMode, Reg16};
    use SnapshotFlag::*;

    let cpu = motherboard.cpu_mut();
    cpu.reg16_mut(Reg16::Af).set(word(Z80_AF));
    cpu.reg16_mut(Reg16::Bc).set(word(Z80_BC));
    cpu.reg16_mut(Reg16::De).set(word(Z80_DE));
    cpu.reg16_mut(Reg16::Hl).set(word(Z80_HL));
    cpu.reg16_mut(Reg16::Af2).set(word(Z80_AFX));
    cpu.reg16_mut(Reg16::Bc2).set(word(Z80_BCX));
    cpu.reg16_mut(Reg16::De2).set(word(Z80_DEX));
    cpu.reg16_mut(Reg16::Hl2).set(word(Z80_HLX));
    cpu.reg16_mut(Reg16::Ix).set(word(Z80_IX));
    cpu.reg16_mut(Reg16::Iy).set(word(Z80_IY));
    cpu.reg16_mut(Reg16::Sp).set(word(Z80_SP));
    cpu.reg16_mut(Reg16::Pc).set(word(Z80_PC));
    cpu.set_i_and_r(byte(Z80_I), byte(Z80_R));
    cpu.set_iffs(byte(Z80_IFF0) != 0, byte(Z80_IFF1) != 0);
    cpu.set_im(match byte(Z80_IM) {
        0 => InterruptMode::Mode0,
        2 => InterruptMode::Mode2,
        _ => InterruptMode::Mode1,
    });
}

/// The machine the snapshot was taken on (version 2 and later): a 464,
/// 664 or 6128 gets its ROMs and RAM banking (see
/// [`Motherboard::set_model`]); the disc interface, an add-on on a 464, is
/// kept as it was; a CPC+ type gives that CPC+ (its ASIC's state is the snapshot's "CPC+" chunk).
/// The unknown type leaves the machine as it is.
pub(crate) fn model_of_snapshot(snapshot: &Snapshot) -> Option<CpcModel> {
    if snapshot.version_header() < 2 {
        return None;
    }
    match snapshot.get_value(&SnapshotFlag::CPC_TYPE).as_u16()? {
        0 => Some(CpcModel::Cpc464),
        1 => Some(CpcModel::Cpc664),
        2 => Some(CpcModel::Cpc6128),
        4 => Some(CpcModel::Cpc6128Plus),
        5 => Some(CpcModel::Cpc464Plus),
        6 => Some(CpcModel::Gx4000),
        _ => None,
    }
}

fn load_model(motherboard: &mut Motherboard, snapshot: &Snapshot) {
    if let Some(model) = model_of_snapshot(snapshot) {
        if model != motherboard.model() {
            let disc_interface = motherboard.has_disc_interface();
            motherboard.set_model(model);
            motherboard.set_disc_interface(disc_interface);
        }
    }
}

fn load_memory(motherboard: &mut Motherboard, snapshot: &Snapshot) -> Result<(), String> {
    let memory = snapshot.memory_dump()?;
    for (address, &value) in memory.iter().take(0x10000).enumerate() {
        // (whatever banks the machine has in the CPU's space now)
        motherboard.write_base_ram(address as u16, value);
    }
    // the 128K (and more) snapshots: the following 64K pages go to the
    // extra RAM - an expansion on a 464/664, banked through the MMR.
    let extra_pages = memory.len().saturating_sub(0x10000).div_ceil(0x10000);
    if extra_pages > 0
        && (!motherboard.has_ram_banking() || motherboard.extra_ram_pages() < extra_pages)
    {
        motherboard.set_extra_ram_pages(extra_pages.max(motherboard.extra_ram_pages()));
    }
    for (page, data) in memory
        .get(0x10000..)
        .unwrap_or(&[])
        .chunks(0x10000)
        .enumerate()
    {
        motherboard.load_extra_ram_page(page, data);
    }
    motherboard.force_mmr(
        snapshot
            .get_value(&SnapshotFlag::GA_RAMCFG)
            .as_u16()
            .unwrap_or(0) as u8,
    );
    Ok(())
}

/// The registers as stored, the selected one, and from version 3 the counters
/// (&A9 C0, &AB C4, &AC C9, &AD adjust, &AE HSYNC width counter, &AF VSYNC width
/// counter, &B0 flags: bit 0 VSYNC, bit 1 HSYNC, bit 7 vertical adjust). cpclib
/// names &AE VSWC and &AF HSWC: the format has them the other way round.
fn load_crtc(
    motherboard: &mut Motherboard,
    snapshot: &Snapshot,
    byte: &impl Fn(SnapshotFlag) -> u8,
) {
    use SnapshotFlag::*;

    let mut regs = [0u8; 18];
    for (register, value) in regs.iter_mut().enumerate() {
        *value = byte(CRTC_REG(Some(register)));
    }
    let counters = (snapshot.version_header() >= 3).then(|| {
        let flags = byte(CRTC_STATE);
        CrtcCounters {
            hcc: byte(CRTC_HCC),
            vcc: byte(CRTC_CLC),
            vlc: byte(CRTC_RLC),
            vtac: byte(CRTC_VAC),
            hsc: byte(CRTC_VSWC),
            vsc: byte(CRTC_HSWC),
            vsync: flags & 1 != 0,
            hsync: flags & 2 != 0,
            in_vertical_adjust: flags & 0x80 != 0,
        }
    });
    motherboard.crtc_restore(&regs, byte(CRTC_SEL), counters);
}

fn load_gate_array(motherboard: &mut Motherboard, byte: &impl Fn(SnapshotFlag) -> u8) {
    use bemu_chips::memory::RomConfig;
    use SnapshotFlag::*;

    let ga = &mut *motherboard;
    // Replay the exact bytes through the gate array's own PENR/INKR
    // dispatch (see write_register's doc), rather than computing the
    // resulting Ink/VideoMode by hand: select pen i (0x00-0x0F) or the
    // border (0x10), then its ink (INKR: 0x40 | hardware colour 0-31).
    for pen in 0..=16u8 {
        let select = if pen == 16 { 0x10 } else { pen };
        let hardware_ink = byte(GA_PAL(Some(pen as usize))) & 0x1f;
        ga.ga_load_register(select);
        ga.ga_load_register(0x40 | hardware_ink);
    }
    // RMR: mode and ROM paging bits, forced into its address range (bit7
    // set, bit6 clear) the way real firmware always leaves it, per the
    // format's own documented convention.
    ga.ga_load_register(0x80 | (byte(GA_ROMCFG) & 0x1f));
    // the pen selected, as it was (the palette's writes above changed it)
    ga.ga_load_register(byte(GA_PEN) & 0x1f);
    ga.ga_load_r52(byte(GA_ISC));

    // The upper ROM page number is a separate latch (the ROM select port),
    // not one of the GA's own registers - keep whatever enable/disable the
    // RMR replay above just set, only change which ROM image is selected.
    let mut config = motherboard.memory_config().0;
    config.rom_number = byte(ROM_UP);
    motherboard.force_rom_config(RomConfig { ..config });
}

fn load_psg(motherboard: &mut Motherboard, byte: &impl Fn(SnapshotFlag) -> u8) {
    let psg = motherboard.psg_mut();
    for register in 0..=15u8 {
        psg.set_register(
            register,
            byte(SnapshotFlag::PSG_REG(Some(register as usize))),
        );
    }
    psg.select_register(byte(SnapshotFlag::PSG_SEL));
}

/// A code breakpoint stored in a snapshot chunk by an assembler (rasm,
/// basm...) or an emulator, for the debugger to stop at.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SnapshotBreakpoint {
    pub address: u16,
    /// The chunk it comes from: "REMU", "BRKC" (ACE), "BRKS" (rasm/basm for
    /// WinAPE) or "WABP" (WinAPE).
    pub chunk: &'static str,
}

/// The breakpoints a snapshot carries, and its symbols.
#[derive(Debug, Default)]
pub struct SnapshotBreakpoints {
    /// Execution breakpoints on an address (banks and ROM numbers ignored).
    pub exec: Vec<SnapshotBreakpoint>,
    /// REMU `acebreak` entries: memory/IO/execution breakpoints with
    /// masks, sizes, values, stop or watch (see [`bemu_debug::breakpoints`]).
    pub advanced: Vec<AdvancedBreakpoint>,
    /// What was found but is not supported, described.
    pub ignored: Vec<String>,
    /// The labels of the `SYMB` chunk and of the REMU chunk's `label`/`alias` entries.
    pub symbols: bemu_base::symbols::SymbolTable,
    /// The source lines of its program (the `SRCL` chunk).
    pub lines: SourceLines,
}

impl SnapshotBreakpoints {
    pub fn is_empty(&self) -> bool {
        self.exec.is_empty() && self.advanced.is_empty()
    }

    pub fn len(&self) -> usize {
        self.exec.len() + self.advanced.len()
    }

    /// Add `other`'s (a cartridge's and a snapshot's, both given).
    pub fn extend(&mut self, other: SnapshotBreakpoints) {
        for breakpoint in other.exec {
            if !self.exec.iter().any(|b| b.address == breakpoint.address) {
                self.exec.push(breakpoint);
            }
        }
        self.advanced.extend(other.advanced);
        self.ignored.extend(other.ignored);
        self.symbols.extend(&other.symbols);
        if !other.lines.is_empty() {
            self.lines = other.lines;
        }
    }
}

/// The breakpoints of the snapshot at `path`.
pub fn load_breakpoints(path: &str) -> Result<SnapshotBreakpoints, String> {
    let snapshot = Snapshot::load(path).map_err(|e| format!("{path}: {e}"))?;
    Ok(breakpoints_of_snapshot(&snapshot))
}

fn breakpoints_of_snapshot(snapshot: &Snapshot) -> SnapshotBreakpoints {
    breakpoints_of_chunks(
        snapshot
            .chunks()
            .iter()
            .map(|chunk| (chunk.code().as_str(), chunk.data())),
    )
}

/// The breakpoints and symbols of a cartridge: its file's chunks other than its pages (REMU,
/// BRKC...), as a snapshot's.
pub fn breakpoints_of_cartridge(cartridge: &bemu_chips::asic::Cartridge) -> SnapshotBreakpoints {
    breakpoints_of_chunks(
        cartridge
            .chunks()
            .iter()
            .map(|(code, data)| (code.as_str(), data.as_slice())),
    )
}

/// The breakpoints and symbols of chunks `(code, data)`.
fn breakpoints_of_chunks<'a>(chunks: impl IntoIterator<Item = (&'a str, &'a [u8])>) -> SnapshotBreakpoints {
    let mut breakpoints = SnapshotBreakpoints::default();
    let chunks: Vec<_> = chunks.into_iter().collect();
    // the labels first: the conditions may name them
    for (code, data) in &chunks {
        breakpoints.symbols.add_snapshot_chunk(code, data);
    }
    let mut names = CounterBank::default();
    names.set_labels(std::sync::Arc::new(breakpoints.symbols.clone()));
    for (code, data) in chunks {
        breakpoints_of_chunk(code, data, &names, &mut breakpoints);
    }
    // Assemblers write the same breakpoint to several chunks (REMU, BRKS
    // and BRKC for basm and rasm): one each.
    let mut seen = std::collections::HashSet::new();
    breakpoints.exec.retain(|b| seen.insert(b.address));
    breakpoints
}

fn breakpoints_of_chunk(
    code: &str,
    data: &[u8],
    names: &CounterBank,
    breakpoints: &mut SnapshotBreakpoints,
) {
    let SnapshotBreakpoints {
        exec,
        advanced,
        ignored,
        lines,
        ..
    } = breakpoints;
    match code {
        "REMU" => remu_breakpoints(data, names, exec, advanced, ignored),
        "BRKC" => ace_breakpoints(data, exec, ignored),
        "BRKS" => brks_breakpoints(data, exec),
        "WABP" => winape_breakpoints(data, exec, ignored),
        source_lines::CHUNK => match SourceLines::from_chunk(data) {
            Some(read) => *lines = read,
            None => ignored.push("the source lines: not understood".into()),
        },
        _ => {}
    }
}

/// An address written by an assembler (see [`bemu_base::numbers`]).
fn parse_number(text: &str) -> Option<u16> {
    bemu_base::numbers::parse(text).and_then(|value| u16::try_from(value).ok())
}

/// REMU: text entries separated by ';' - "brk <address> <bank>",
/// "rombrk <address> <rom>", "acebreak <description>", "label ...", "romlabel ...",
/// "comz ...", "romcomz ...", "alias ...", and tags to come, skipped.
fn remu_breakpoints(
    data: &[u8],
    names: &CounterBank,
    breakpoints: &mut Vec<SnapshotBreakpoint>,
    advanced: &mut Vec<AdvancedBreakpoint>,
    ignored: &mut Vec<String>,
) {
    for entry in String::from_utf8_lossy(data).split(';') {
        let entry = entry.trim();
        if let Some(description) = entry.strip_prefix("acebreak ") {
            match AdvancedBreakpoint::parse_remu_with(description, names) {
                Ok(brk) => advanced.push(brk),
                Err(e) => ignored.push(format!("REMU: {entry}: {e}")),
            }
            continue;
        }
        let mut words = entry.split_whitespace();
        match (words.next(), words.next().and_then(parse_number)) {
            // `brk ADDRESS BANK`, `rombrk ADDRESS ROM` (0-255 an upper ROM, 256 the lower one): the
            // bank or ROM is not checked, the address stops whatever is mapped there
            (Some("brk" | "rombrk"), Some(address)) => breakpoints.push(SnapshotBreakpoint {
                address,
                chunk: "REMU",
            }),
            (Some("brk" | "rombrk"), None) => ignored.push(format!("REMU: {entry}: no address")),
            // the labels and aliases are the symbols' (bemu_base::symbols), the comments
            // (`comz`, `romcomz`) are not shown; any other tag is skipped, as the format asks
            // ("si un tag n'est pas reconnu, on passe au suivant")
            _ => {}
        }
    }
}

/// ACE (BRKC): 216-byte records, byte 0 the type (0 = execution), bytes
/// 4-5 the address, high byte first (cpcwiki "Snapshot#BRKC", as cpclib and
/// basm write it), the name at 144. rasm writes the address low byte first
/// and names its records "breakpoint<index>": read that way when so named.
fn ace_breakpoints(
    data: &[u8],
    breakpoints: &mut Vec<SnapshotBreakpoint>,
    ignored: &mut Vec<String>,
) {
    for (index, record) in data.chunks_exact(216).enumerate() {
        if record[0] == 0 {
            let name = &record[144..208];
            let name = &name[..name.iter().position(|&b| b == 0).unwrap_or(name.len())];
            let address = if name == format!("breakpoint{index}").as_bytes() {
                u16::from_le_bytes([record[4], record[5]])
            } else {
                u16::from_be_bytes([record[4], record[5]])
            };
            breakpoints.push(SnapshotBreakpoint {
                address,
                chunk: "BRKC",
            });
        } else {
            ignored.push(format!(
                "BRKC: breakpoint of type {} (memory/port)",
                record[0]
            ));
        }
    }
}

/// BRKS (written by rasm and basm for WinAPE, unofficial): 5-byte records,
/// the address low byte first, 0 for the base 64K or 1 for the extended
/// RAM (ignored), a zeroed condition.
fn brks_breakpoints(data: &[u8], breakpoints: &mut Vec<SnapshotBreakpoint>) {
    for record in data.chunks_exact(5) {
        breakpoints.push(SnapshotBreakpoint {
            address: u16::from_le_bytes([record[0], record[1]]),
            chunk: "BRKS",
        });
    }
}

/// WinAPE (WABP): a little-endian u32 count of code breakpoints, each an
/// origin byte and a u32 whose low 16 bits are the address, bits 31/30
/// announcing pass counts/a condition that follow (variable size: parsing
/// stops there). Memory and IO breakpoints come after and are not read.
fn winape_breakpoints(
    data: &[u8],
    breakpoints: &mut Vec<SnapshotBreakpoint>,
    ignored: &mut Vec<String>,
) {
    let u32_at = |at: usize| {
        data.get(at..at + 4)
            .map(|b| u32::from_le_bytes(b.try_into().unwrap()))
    };
    let Some(count) = u32_at(0) else {
        return;
    };
    for index in 0..count as usize {
        let Some(word) = u32_at(4 + index * 5 + 1) else {
            break;
        };
        if word & (3 << 30) != 0 {
            ignored.push(format!(
                "WABP: breakpoint {}/{count} and the following ones (pass count/condition)",
                index + 1
            ));
            return;
        }
        breakpoints.push(SnapshotBreakpoint {
            address: (word & 0xffff) as u16,
            chunk: "WABP",
        });
    }
}

#[cfg(test)]
mod breakpoint_test {
    use super::*;
    use cpclib::sna::*;

    fn parse(code: &str, data: &[u8]) -> (Vec<u16>, usize) {
        let breakpoints = breakpoints_of_chunks([(code, data)]);
        (
            breakpoints.exec.iter().map(|b| b.address).collect(),
            breakpoints.ignored.len(),
        )
    }

    #[test]
    fn a_snapshot_keeps_its_source_lines() {
        let row = source_lines::Row { file: 0, line: 7, address: 0x4000, len: 2, page: 0, first: 0x3E };
        let lines = SourceLines::new(vec!["main.asm".into()], vec![row]);
        let mut mb = Motherboard::default();
        let sna = save_sna_bytes_of(&mb, 3, Some(&lines)).unwrap();
        assert_eq!(load_sna_bytes(&mut mb, &sna).unwrap().lines, lines);
        let sna = save_sna_bytes(&mb).unwrap();
        assert!(load_sna_bytes(&mut mb, &sna).unwrap().lines.is_empty());
    }

    #[test]
    fn breakpoints_of_a_saved_v3_snapshot() {
        let mut snapshot = Snapshot::default();
        let mut remu = RemuChunk::empty();
        remu.add_entry(&RemuEntry::new_breakpoint(0x4000, 0));
        let io = AdvancedRemuBreakPoint {
            brk_type: RemuBreakPointType::IO,
            access_mode: RemuBreakPointAccessMode::Write,
            run_mode: RemuBreakPointRunMode::Watch,
            addr: 0x7f00,
            mask: 0xc000,
            ..Default::default()
        };
        remu.add_entry(&RemuEntry::new_remu_breakpoint(io));
        snapshot.add_chunk(remu);
        let mut ace = AceBreakPointChunk::empty();
        ace.add_breakpoint(AceBreakPoint::new_execution(
            0x8000,
            AceBrkRuntimeMode::Break,
            AceMemMapType::Undefined,
        ));
        snapshot.add_chunk(ace);

        let path =
            std::env::temp_dir().join(format!("bemu_breakpoints_{}.sna", std::process::id()));
        let path = path.to_str().unwrap().to_owned();
        snapshot.save(&path, SnapshotVersion::V3).unwrap();
        let breakpoints = load_breakpoints(&path).unwrap();
        let _ = std::fs::remove_file(&path);

        let exec: Vec<_> = breakpoints
            .exec
            .iter()
            .map(|b| (b.address, b.chunk))
            .collect();
        assert_eq!(exec, vec![(0x4000, "REMU"), (0x8000, "BRKC")]);
        assert_eq!(breakpoints.advanced.len(), 1);
        assert_eq!(
            breakpoints.advanced[0].run,
            bemu_debug::breakpoints::RunMode::Watch
        );
        assert!(breakpoints.ignored.is_empty(), "{:?}", breakpoints.ignored);
    }

    fn load_crtc_snapshot(version: SnapshotVersion, values: &[(SnapshotFlag, u16)]) -> Motherboard {
        let mut snapshot = Snapshot::default();
        for (flag, value) in values {
            snapshot.set_value(*flag, *value).unwrap();
        }
        let path = std::env::temp_dir().join(format!(
            "bemu_crtc_{}_{version:?}.sna",
            std::process::id()
        ));
        let path = path.to_str().unwrap().to_owned();
        snapshot.save(&path, version).unwrap();
        let bytes = std::fs::read(&path).unwrap();
        let _ = std::fs::remove_file(&path);
        let mut motherboard = bemu_core::motherboard::MotherboardBuilder::default().build();
        load_sna_bytes(&mut motherboard, &bytes).unwrap();
        motherboard
    }

    /// The CRTC registers are restored as stored (R0=0 used to swallow the R4, R5
    /// and R9 replayed after it), with the selected register and, in version 3,
    /// the counters.
    #[test]
    fn the_crtc_is_restored_as_saved() {
        use SnapshotFlag::*;
        let regs = [
            (0, 0),
            (4, 20),
            (5, 3),
            (9, 5),
            (1, 32),
            (12, 0x10),
            (7, 12),
        ];
        let mut values: Vec<_> = regs.iter().map(|&(r, v)| (CRTC_REG(Some(r)), v)).collect();
        values.push((CRTC_SEL, 12));
        values.extend([
            (CRTC_HCC, 10),
            (CRTC_CLC, 7),
            (CRTC_RLC, 2),
            (CRTC_VAC, 0),
            (CRTC_VSWC, 0),
            (CRTC_HSWC, 3),
            (CRTC_STATE, 1),
        ]);
        let motherboard = load_crtc_snapshot(SnapshotVersion::V3, &values);
        for (r, v) in regs {
            assert_eq!(motherboard.crtc_regs_r(r), v as u8, "R{r}");
        }
        assert_eq!(motherboard.crtc_selected_register(), 12);
        let counters = motherboard.crtc_counters();
        assert_eq!(
            (counters.hcc, counters.vcc, counters.vlc, counters.vsc),
            (10, 7, 2, 3)
        );
        assert!(counters.vsync && !counters.hsync && !counters.in_vertical_adjust);

        // version 2 has no counters: the top of a frame
        let motherboard = load_crtc_snapshot(SnapshotVersion::V2, &values);
        let counters = motherboard.crtc_counters();
        assert_eq!((counters.hcc, counters.vcc, counters.vlc), (0, 0, 0));
        assert_eq!(motherboard.crtc_regs_r(4), 20);
    }

    /// A snapshot saved as `version`, its CPC type and MMR set, loaded
    /// into a 6128.
    fn load_typed(cpc_type: u16, mmr: u16, version: SnapshotVersion) -> (Motherboard, Snapshot) {
        let mut snapshot = Snapshot::default();
        snapshot
            .set_value(SnapshotFlag::CPC_TYPE, cpc_type)
            .unwrap();
        snapshot.set_value(SnapshotFlag::GA_RAMCFG, mmr).unwrap();
        let path = std::env::temp_dir().join(format!(
            "bemu_model_{}_{cpc_type}_{mmr}.sna",
            std::process::id()
        ));
        let path = path.to_str().unwrap().to_owned();
        snapshot.save(&path, version).unwrap();
        let bytes = std::fs::read(&path).unwrap();
        let _ = std::fs::remove_file(&path);
        let mut motherboard = bemu_core::motherboard::MotherboardBuilder::default().build();
        load_sna_bytes(&mut motherboard, &bytes).unwrap();
        (motherboard, Snapshot::from_buffer(bytes).unwrap())
    }

    #[test]
    fn the_snapshot_cpc_type_picks_the_model() {
        let (motherboard, snapshot) = load_typed(0, 0xc0, SnapshotVersion::V2);
        assert_eq!(model_of_snapshot(&snapshot), Some(CpcModel::Cpc464));
        assert_eq!(motherboard.model(), CpcModel::Cpc464);
        assert!(
            motherboard.has_disc_interface(),
            "the disc interface is kept, as a DDI-1"
        );
        let extra = snapshot.memory_size_header() > 64;
        assert_eq!(
            motherboard.has_ram_banking(),
            extra,
            "banked only with the snapshot's extra RAM"
        );

        let (motherboard, _) = load_typed(1, 0xc0, SnapshotVersion::V2);
        assert_eq!(motherboard.model(), CpcModel::Cpc664);
        // Version 1 has no CPC type, it leaves the model; the CPC+ types give a CPC+.
        assert_eq!(
            load_typed(0, 0xc0, SnapshotVersion::V1).0.model(),
            CpcModel::Cpc6128
        );
        assert_eq!(
            load_typed(4, 0xc0, SnapshotVersion::V2).0.model(),
            CpcModel::Cpc6128Plus
        );
    }

    #[test]
    fn the_snapshot_mmr_is_restored() {
        let (motherboard, _) = load_typed(2, 0xc4, SnapshotVersion::V2);
        assert_eq!(motherboard.model(), CpcModel::Cpc6128);
        assert_eq!(motherboard.mmr(), 0xc4);
        assert_eq!(
            motherboard.physical_address(0x4000),
            bemu_chips::memory::PhysicalAddress::Ram { bank: 4, offset: 0 }
        );
    }

    #[test]
    fn remu_advanced_entries_written_by_cpclib() {
        let mut chunk = RemuChunk::empty();
        let brk = AdvancedRemuBreakPoint {
            brk_type: RemuBreakPointType::Mem,
            access_mode: RemuBreakPointAccessMode::Write,
            addr: 0xc000,
            size: 0x4000,
            ..Default::default()
        };
        chunk.add_entry(&RemuEntry::new_remu_breakpoint(brk));
        let breakpoints = breakpoints_of_chunks([("REMU", chunk.data())]);
        assert_eq!(breakpoints.ignored, Vec::<String>::new());
        let advanced = &breakpoints.advanced[0];
        assert_eq!(advanced.kind, bemu_debug::breakpoints::BreakpointKind::Memory);
        assert_eq!((advanced.address, advanced.size), (0xc000, 0x4000));
    }

    /// A cartridge's REMU chunk gives its labels and breakpoints, as a snapshot's: here a CPR of
    /// one page and a REMU chunk with a breakpoint, an advanced one and rasm's `romlabel`.
    #[test]
    fn a_cartridge_has_its_labels_and_breakpoints() {
        fn chunk(code: &[u8], data: &[u8]) -> Vec<u8> {
            let mut bytes = code.to_vec();
            bytes.extend_from_slice(&(data.len() as u32).to_le_bytes());
            // unpadded, as rasm and cpclib write them
            bytes.extend_from_slice(data);
            bytes
        }
        let mut body = b"AMS!".to_vec();
        body.extend(chunk(b"cb00", &[0u8; 0x4000]));
        body.extend(chunk(
            b"REMU",
            b"romlabel MAINLOOP 87 0;brk 128 0;acebreak MEM,W,STOP,addr=49152,name=\"screen\";alias SCREEN 49152;",
        ));
        let mut bytes = b"RIFF".to_vec();
        bytes.extend_from_slice(&(body.len() as u32).to_le_bytes());
        bytes.extend(body);
        let cartridge = bemu_chips::asic::Cartridge::from_bytes(&bytes, "test.cpr", None).unwrap();
        let breakpoints = breakpoints_of_cartridge(&cartridge);
        assert!(breakpoints.ignored.is_empty(), "{:?}", breakpoints.ignored);
        assert_eq!(breakpoints.exec.iter().map(|b| b.address).collect::<Vec<_>>(), vec![128]);
        assert_eq!(breakpoints.advanced.len(), 1);
        assert_eq!(breakpoints.advanced[0].address, 0xc000);
        assert_eq!(breakpoints.symbols.address_of("MAINLOOP"), Some(87));
        assert_eq!(breakpoints.symbols.address_of("SCREEN"), Some(0xc000));
    }

    /// IK.cpr (cpclib's test cartridge, assembled by rasm): its 140 labels and 2 aliases. It is
    /// read in a checkout of cpclib next to bemu, which the build does not need: without one (the
    /// CI has one) nothing is tested.
    #[test]
    fn the_labels_of_ik_cpr() {
        let path = concat!(env!("CARGO_MANIFEST_DIR"), "/../../../rust.cpcdemotools/cpclib-cprcli/tests/IK.cpr");
        let Ok(bytes) = std::fs::read(path) else {
            return;
        };
        let cartridge = bemu_chips::asic::Cartridge::from_bytes(&bytes, "IK.cpr", None).unwrap();
        let breakpoints = breakpoints_of_cartridge(&cartridge);
        assert!(breakpoints.ignored.is_empty(), "{:?}", breakpoints.ignored);
        assert!(breakpoints.is_empty(), "no breakpoint in it");
        assert_eq!(breakpoints.symbols.address_of("CARTRIDGE_START"), Some(59));
        assert_eq!(breakpoints.symbols.address_of("MAINLOOP"), Some(87));
        assert_eq!(breakpoints.symbols.address_of("END"), Some(56742));
        assert_eq!(breakpoints.symbols.address_of("CONTACT_ADDR1"), Some(4924));
        assert!(breakpoints.symbols.len() >= 140, "{}", breakpoints.symbols.len());
    }

    #[test]
    fn remu_entries_written_by_cpclib() {
        let mut chunk = RemuChunk::empty();
        chunk.add_entry(&RemuEntry::new_breakpoint(0x4000, 0));
        chunk.add_entry(&RemuEntry::new_label("start".to_owned(), 0x4000, 0));
        chunk.add_entry(&RemuEntry::new_rom_breakpoint(0xc006, 7));
        assert_eq!(parse("REMU", chunk.data()), (vec![0x4000, 0xc006], 0));
        // rasm's tags (the format's), and a tag unknown: skipped, as the format asks; a known
        // tag without its address is reported
        assert_eq!(
            parse(
                "REMU",
                b"brk #8000 0;rombrk 0 256;comz 16384 0 a comment: here;romcomz 0 256 boot;\
                  alias LEN 12 idx;watch 1;brk;"
            ),
            (vec![0x8000, 0], 1)
        );
    }

    #[test]
    fn symbols_written_by_cpclib() {
        let mut remu = RemuChunk::empty();
        remu.add_entry(&RemuEntry::new_label("start".to_owned(), 0x4000, 0));
        remu.add_entry(&RemuEntry::new_alias("SCREEN".to_owned(), 0xc000));
        let mut symb = AceSymbolChunk::empty();
        symb.add_symbol(AceSymbol::new(
            "loop",
            0x4010,
            AceMemMapType::Undefined,
            AceSymbolType::Absolute,
        ));
        symb.add_symbol(AceSymbol::new(
            "data",
            0x8000,
            AceMemMapType::Undefined,
            AceSymbolType::Absolute,
        ));
        let breakpoints = breakpoints_of_chunks([("REMU", remu.data()), ("SYMB", symb.data())]);
        let symbols = &breakpoints.symbols;
        assert_eq!(symbols.address_of("start"), Some(0x4000));
        assert_eq!(symbols.address_of("SCREEN"), Some(0xc000));
        assert_eq!(symbols.address_of("loop"), Some(0x4010));
        assert_eq!(symbols.address_of("data"), Some(0x8000));
        assert!(
            breakpoints.ignored.is_empty() && breakpoints.is_empty(),
            "labels are not breakpoints"
        );
    }

    #[test]
    fn ace_execution_breakpoints_written_by_cpclib() {
        let mut chunk = AceBreakPointChunk::empty();
        chunk.add_breakpoint(AceBreakPoint::new_execution(
            0x1234,
            AceBrkRuntimeMode::Break,
            AceMemMapType::Undefined,
        ));
        chunk.add_breakpoint(AceBreakPoint::new_execution(
            0xbeef,
            AceBrkRuntimeMode::Break,
            AceMemMapType::Undefined,
        ));
        assert_eq!(parse("BRKC", chunk.data()), (vec![0x1234, 0xbeef], 0));
    }

    #[test]
    fn ace_execution_breakpoints_written_by_rasm() {
        // rasm -sb: the address low byte first, named "breakpoint<index>".
        let mut chunk = Vec::new();
        for (index, address) in [0x4000u16, 0x1234].into_iter().enumerate() {
            let mut record = [0u8; 216];
            record[4..6].copy_from_slice(&address.to_le_bytes());
            let name = format!("breakpoint{index}");
            record[144..144 + name.len()].copy_from_slice(name.as_bytes());
            chunk.extend_from_slice(&record);
        }
        assert_eq!(parse("BRKC", &chunk), (vec![0x4000, 0x1234], 0));
        // Another name: high byte first.
        chunk[144..155].copy_from_slice(b"breakpoint7");
        assert_eq!(parse("BRKC", &chunk), (vec![0x0040, 0x1234], 0));
    }

    /// Its labels are known by its conditions, wherever they are.
    #[test]
    fn a_condition_names_a_label_of_the_snapshot() {
        let remu: &[u8] =
            b"acebreak EXEC,RW,STOP,addr=1,condition=\"HL = table\";label table 0x4100 0;";
        let read = breakpoints_of_chunks([("REMU", remu)]);
        assert!(read.ignored.is_empty(), "{:?}", read.ignored);
        assert_eq!(read.advanced.len(), 1);
    }

    #[test]
    fn brks_breakpoints_written_by_rasm_and_basm() {
        assert_eq!(
            parse("BRKS", &[0x00, 0x40, 0, 0, 0, 0x38, 0x00, 1, 0, 0]),
            (vec![0x4000, 0x0038], 0)
        );
    }

    /// `tests/fixtures/basm_breakpoints.asm` assembled by basm (cpclib):
    /// an execution breakpoint in REMU, BRKS and BRKC, a memory watch and
    /// an IO breakpoint with a condition as REMU `acebreak` entries.
    #[test]
    fn breakpoints_of_a_basm_snapshot() {
        let path = concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../tests/fixtures/basm_breakpoints.sna"
        );
        let breakpoints = load_breakpoints(path).unwrap();
        assert!(breakpoints.ignored.is_empty(), "{:?}", breakpoints.ignored);
        let exec: Vec<_> = breakpoints.exec.iter().map(|b| b.address).collect();
        assert_eq!(exec, vec![0x4000]);
        let advanced: Vec<_> = breakpoints
            .advanced
            .iter()
            .map(|b| {
                (
                    b.kind,
                    b.address,
                    b.size,
                    b.run,
                    b.name.as_deref(),
                    b.condition.is_some(),
                )
            })
            .collect();
        use bemu_debug::breakpoints::{BreakpointKind, RunMode};
        assert_eq!(
            advanced,
            vec![
                (
                    BreakpointKind::Memory,
                    0xc000,
                    16,
                    RunMode::Watch,
                    Some("screen"),
                    false
                ),
                (
                    BreakpointKind::Io,
                    0x7f00,
                    1,
                    RunMode::Stop,
                    Some("ink"),
                    true
                ),
            ]
        );
    }

    #[test]
    fn winape_code_breakpoints_written_by_cpclib() {
        // The payload as cpclib encodes it (`WabpChunk::add_breakpoint`
        // itself re-reads that payload as a whole RIFF chunk and panics).
        let mut wabp = Wabp::new();
        wabp.add_breakpoint(WabpAnyBreakpoint::new(0x9000));
        wabp.add_breakpoint(WabpAnyBreakpoint::new(0x0038));
        assert_eq!(parse("WABP", &wabp.to_bytes()), (vec![0x9000, 0x0038], 0));
    }

    /// Saved inside an instruction, a machine loads back from its snapshot in the very same state
    /// (the BEMU chunk), and both run on alike: on a CPC and on a CPC+.
    #[test]
    fn a_snapshot_resumes_on_the_very_cycle() {
        use bemu_base::model::CpcModel;
        for model in [CpcModel::Cpc6128, CpcModel::Cpc6128Plus] {
            let new = || {
                bemu_core::motherboard::MotherboardBuilder::default()
                    .set_model(model)
                    .build()
            };
            let mut machine = new();
            for _ in 0..3_000_001 {
                machine.tick();
            }
            let bytes = save_sna_bytes(&machine).unwrap();
            let mut copy = new();
            load_sna_bytes(&mut copy, &bytes).unwrap();
            assert_eq!(copy.state_hash(), machine.state_hash(), "{model:?}: loaded");
            for _ in 0..500_000 {
                machine.tick();
                copy.tick();
            }
            assert_eq!(copy.state_hash(), machine.state_hash(), "{model:?}: run on");
        }
    }

    /// A card that refuses the state 1, after taking it.
    struct Refusing(u8);

    impl bemu_chips::expansion_port::DeviceState for Refusing {
        fn state_code(&self) -> [u8; 4] {
            *b"REFU"
        }

        fn save_state(&self) -> Vec<u8> {
            vec![self.0]
        }

        fn restore_state(&mut self, state: &[u8]) -> Result<(), String> {
            self.0 = state[0];
            if self.0 == 1 {
                return Err("refused".to_owned());
            }
            Ok(())
        }
    }

    impl bemu_chips::expansion_port::ExpansionDevice for Refusing {
        fn tick(&mut self, _: &mut bemu_chips::expansion_port::ExpansionPort) {}

        fn device_state(&self) -> Option<&dyn bemu_chips::expansion_port::DeviceState> {
            Some(self)
        }

        fn device_state_mut(&mut self) -> Option<&mut dyn bemu_chips::expansion_port::DeviceState> {
            Some(self)
        }

        fn as_any(&self) -> &dyn std::any::Any {
            self
        }

        fn as_any_mut(&mut self) -> &mut dyn std::any::Any {
            self
        }
    }

    /// A BEMU chunk the machine cannot take whole (a card's state refused, a RAM card of another
    /// size) leaves the machine as it was.
    #[test]
    fn a_refused_bemu_chunk_changes_nothing() {
        let mut ran = Motherboard::default();
        ran.plug_expansion(Box::new(Refusing(1)));
        for _ in 0..2_000_000 {
            ran.tick();
        }
        let chunk = bemu_chunk(&ran);
        let memory = ran.ram_dump();

        let mut machine = Motherboard::default();
        machine.plug_expansion(Box::new(Refusing(2)));
        let before = machine.state_hash();
        assert!(load_bemu_chunk(&mut machine, &chunk, &memory).is_err());
        assert_eq!(machine.state_hash(), before, "a card refused");

        let mut machine = Motherboard::default();
        machine.plug_large_ram_expansion(32);
        let before = machine.state_hash();
        let mut plain = Motherboard::default();
        for _ in 0..2_000_000 {
            plain.tick();
        }
        assert!(load_bemu_chunk(&mut machine, &bemu_chunk(&plain), &plain.ram_dump()).is_err());
        assert_eq!(machine.state_hash(), before, "no RAM of the card");
    }

    /// The RAM of a snapshot goes where it was, whatever the machine has in the CPU's space, and
    /// on the card that answers for the second 64K; bemu's own chunk is taken whatever RAM the
    /// machine had.
    #[test]
    fn the_ram_of_a_snapshot_goes_where_it_was() {
        let mut saved = Motherboard::default();
        saved.write_base_ram(0x4000, 0x12);
        saved.load_extra_ram_page(0, &[0x34; 0x10000]);
        let sna = save_sna_bytes_version(&saved, 2).unwrap();
        let mut machine = Motherboard::default();
        machine.set_total_ram_kb(Some(4160)).unwrap();
        machine.force_mmr(0xc4);
        load_sna_bytes(&mut machine, &sna).unwrap();
        assert_eq!(machine.read_bank_byte(1, 0), Some(0x12));
        assert_eq!(machine.read_bank_byte(4, 0), Some(0x34));

        let mut small = Motherboard::default();
        small.set_model(CpcModel::Cpc464);
        for _ in 0..2_000_000 {
            small.tick();
        }
        let mut machine = Motherboard::default();
        machine.set_total_ram_kb(Some(576)).unwrap();
        machine.set_model(CpcModel::Cpc464);
        load_bemu_chunk(&mut machine, &bemu_chunk(&small), &small.ram_dump()).unwrap();
        assert_eq!(machine.ram_dump(), small.ram_dump());
    }

    /// A snapshot loaded is another machine for a past kept (see bemu-rewind).
    #[test]
    fn a_loaded_snapshot_is_another_machine() {
        let mut machine = Motherboard::default();
        let bytes = save_sna_bytes(&machine).unwrap();
        let before = machine.host_identity();
        load_sna_bytes(&mut machine, &bytes).unwrap();
        assert_ne!(machine.host_identity(), before);
    }

    /// Without its BEMU chunk (as another emulator would ignore it), a snapshot still loads.
    #[test]
    fn a_snapshot_loads_without_its_bemu_chunk() {
        let mut machine = Motherboard::default();
        for _ in 0..2_000_000 {
            machine.tick();
        }
        let snapshot = snapshot_of(&machine, false).unwrap();
        let mut bytes = Vec::new();
        snapshot.write_all(&mut bytes, SnapshotVersion::V3).unwrap();
        let mut copy = Motherboard::default();
        load_sna_bytes(&mut copy, &bytes).unwrap();
        assert_eq!(copy.ram_dump(), machine.ram_dump());
    }

    /// A booted machine saved and loaded into another has the same state, and both then run
    /// the same way.
    #[test]
    fn a_saved_snapshot_loads_back() {
        use bemu_chips::z80::{HasValue, Reg16};
        let booted = || {
            let mut builder = bemu_core::motherboard::MotherboardBuilder::default();
            builder.enable_interruptions();
            builder.build()
        };
        let mut machine = booted();
        let t_states = |mb: &Motherboard| mb.t_state_counter().value();
        while t_states(&machine) < 2_000_000 {
            machine.execute_next_opcode_no_video();
        }
        machine.psg_mut().set_register(8, 13);
        let bytes = save_sna_bytes(&machine).unwrap();
        assert_eq!(
            Snapshot::from_buffer(bytes.clone())
                .unwrap()
                .version_header(),
            3
        );

        let mut copy = booted();
        load_sna_bytes(&mut copy, &bytes).unwrap();
        for register in [
            Reg16::Af,
            Reg16::Bc,
            Reg16::De,
            Reg16::Hl,
            Reg16::Ix,
            Reg16::Iy,
            Reg16::Sp,
            Reg16::Pc,
            Reg16::Af2,
        ] {
            assert_eq!(
                copy.cpu().reg16(register).value(),
                machine.cpu().reg16(register).value(),
                "{register:?}"
            );
        }
        assert_eq!(copy.ram_dump(), machine.ram_dump());
        assert_eq!(copy.mmr(), machine.mmr());
        assert_eq!(copy.ga_palette(), machine.ga_palette());
        assert_eq!(copy.ga_rmr(), machine.ga_rmr());
        assert_eq!(copy.crtc_registers(), machine.crtc_registers());
        assert_eq!(copy.crtc_counters(), machine.crtc_counters());
        assert_eq!(copy.psg().register(8), 13);
        assert_eq!(copy.ppi().control_word(), machine.ppi().control_word());
        assert_eq!(
            copy.ppi().get_data_c_from_pins(),
            machine.ppi().get_data_c_from_pins()
        );
        // and a saved copy saves the same
        let again = save_sna_bytes(&copy).unwrap();
        let differ: Vec<_> = again
            .iter()
            .zip(&bytes)
            .enumerate()
            .filter(|(_, (a, b))| a != b)
            .map(|(i, (a, b))| (i, *a, *b))
            .take(10)
            .collect();
        assert!(
            differ.is_empty() && again.len() == bytes.len(),
            "{differ:x?}"
        );

        // the firmware goes on the same way on both
        let start = t_states(&copy);
        while t_states(&copy) < start + 1_000_000 {
            copy.execute_next_opcode_no_video();
        }
        let start = t_states(&machine);
        while t_states(&machine) < start + 1_000_000 {
            machine.execute_next_opcode_no_video();
        }
        assert_eq!(copy.ram_dump(), machine.ram_dump());
    }
}
