//! What the API says of the machine: the chips, the memory, the BASIC program, the screen.

use super::*;

impl DebugServer {
    // ------------------------------------------------------------ state

    pub(super) fn emu(&self, motherboard: &Motherboard) -> EmuState {
        EmuState {
            fps: self.fps,
            frames: self.frames,
            ticks: (motherboard.t_state_counter().value() / T_STATES_PER_NOP) as u64,
            paused: self.paused,
            cpc_model: motherboard.model().name().to_string(),
            crtc_type: motherboard.crtc_type().number(),
            autotyping: !self.typing.is_empty() || self.typed_pressed.is_some(),
            autotype_remaining: self.typing.len() as u64,
            ram_apply_seq: self.ram_seq,
            applied_cmd_seq: self.applied_cmd_seq,
        }
    }

    pub(super) fn state(&self, motherboard: &Motherboard) -> Value {
        to_json(&self.state_typed(motherboard))
    }

    pub(super) fn state_typed(&self, motherboard: &Motherboard) -> State {
        State {
            z80: z80_registers(motherboard),
            ga: ga_state(motherboard),
            crtc: self.crtc_state(motherboard),
            psg: psg_state(motherboard),
            fdc: fdc_state(motherboard),
            beam: self.beam.map(|beam| beam.state(false)),
            emu: self.emu(motherboard),
        }
    }

    pub(super) fn crtc(&self, motherboard: &Motherboard) -> Value {
        to_json(&self.crtc_state(motherboard))
    }

    pub(super) fn crtc_state(&self, motherboard: &Motherboard) -> Crtc {
        let c = motherboard.crtc_counters();
        Crtc {
            crtc_type: motherboard.crtc_type().number(),
            regs: (0..14).map(|r| motherboard.crtc_do_read_register(r)).collect(),
            selected_reg: motherboard.crtc_selected_register(),
            // Extension: the counters (C0, C4, C9, VSYNC, R5 adjust) and
            // the address the CRTC outputs.
            hcc: c.hcc,
            vcc: c.vcc,
            vlc: c.vlc,
            vsc: c.vsc,
            vtac: c.vtac,
            ma: motherboard.crtc_vma(),
            rasterline: self.beam.map(|beam| beam.line as u64),
        }
    }
}

/// AMSpiriT's `beam` object: the beam in the video buffer (1024 ticks by
/// 350 lines) and the visible area, plus the position in NOPs.
pub(super) fn beam_json(beam: Beam) -> Value {
    to_json(&beam.state(false))
}

/// The visible picture (what `GET /api/screenshot` returns).
pub(super) const SCREENSHOT_SIZE: (usize, usize) = (768, 272);

/// The frame being drawn over the previous one: `drawing` where the beam
/// has been (the rows before `row`, and `row` up to `column`), `previous`
/// elsewhere.
pub(super) fn composite(
    drawing: &image::RgbImage,
    previous: &image::RgbImage,
    row: isize,
    column: isize,
) -> image::RgbImage {
    let mut out = previous.clone();
    if out.dimensions() != drawing.dimensions() {
        return drawing.clone();
    }
    for (x, y, pixel) in drawing.enumerate_pixels() {
        let (x, y) = (x as isize, y as isize);
        if y < row || (y == row && x < column) {
            out.put_pixel(x as u32, y as u32, *pixel);
        }
    }
    out
}

/// `0xRRGGBB` of a GA colour.
pub(super) fn rgb(levels: bemu_chips::ga::RgbLevels) -> u32 {
    let to_u8 = |v: f32| (v * 255.0 / 100.0).round().clamp(0.0, 255.0) as u32;
    to_u8(levels.r()) << 16 | to_u8(levels.g()) << 8 | to_u8(levels.b())
}

pub(super) fn ga(motherboard: &Motherboard) -> Value {
    to_json(&ga_state(motherboard))
}

pub(super) fn ga_state(motherboard: &Motherboard) -> GateArray {
    let palette = motherboard.ga_inks();
    let mmr = motherboard.mmr();
    let (lower_rom, upper_rom) = motherboard.ga_roms_paged();
    GateArray {
        mode: motherboard.ga_mode(),
        pen: motherboard.ga_selected_pen(),
        // The hardware colour numbers (0x40 | n is the INKR write).
        border_idx: palette[16].hardware_number(),
        border_rgb: rgb(palette[16].into()),
        ink_idx: palette[..16].iter().map(|ink| ink.hardware_number()).collect(),
        ink_rgb: palette[..16].iter().map(|&ink| rgb(ink.into())).collect(),
        rmr: motherboard.ga_rmr(),
        ram_mode: mmr & 7,
        ram_page: (mmr >> 3) & 7,
        // Extension: firmware ink numbers, ROM enables, interrupt counter.
        ink_firmware: palette.iter().map(|ink| ink.number()).collect(),
        lower_rom,
        upper_rom,
        r52: motherboard.ga_r52(),
    }
}

pub(super) fn psg(motherboard: &Motherboard) -> Value {
    to_json(&psg_state(motherboard))
}

pub(super) fn psg_state(motherboard: &Motherboard) -> Psg {
    bemu_core::state::psg(motherboard)
}

pub(super) fn fdc(motherboard: &Motherboard) -> Value {
    to_json(&fdc_state(motherboard))
}

pub(super) fn fdc_state(motherboard: &Motherboard) -> Fdc {
    bemu_core::state::fdc(motherboard)
}

/// `GET /api/asic`: a CPC+'s ASIC (`null` on a CPC).
pub(super) fn asic(motherboard: &Motherboard) -> Value {
    to_json(&bemu_core::state::asic(motherboard))
}

/// `GET /api/memmap`: each 16K region of the CPU's view, with the ROM
/// read there if any and the absolute RAM bank (written there in any case).
pub(super) fn memmap(motherboard: &Motherboard) -> Value {
    let paging = bemu_debug::paging::Paging::from_api(&bemu_api::Paging::default(), motherboard);
    to_json(&memmap_state(motherboard, &paging))
}

/// `GET /api/memmap[?paging=]`.
pub(super) fn memmap_request(request: &ApiRequest, motherboard: &Motherboard) -> ApiResult {
    let query: MemMapQuery = query_as(request)?;
    let paging = bemu_debug::paging::Paging::from_api(&query.paging.unwrap_or_default(), motherboard);
    Ok(reply(&memmap_state(motherboard, &paging)))
}

/// The map of `paging`: what each region reads (the ROM, or which RAM bank), the bank written,
/// and the registers' values that make it.
pub(super) fn memmap_state(motherboard: &Motherboard, paging: &bemu_debug::paging::Paging) -> MemMap {
    use bemu_debug::paging::Source;
    let regions = (0..4u16)
        .map(|region| {
            let base = region * 0x4000;
            let source = paging.source(motherboard, region);
            let mut value = MemRegion {
                base,
                name: format!("{base:04X}"),
                rom: true,
                rom_bank: None,
                ram_bank: None,
                ext: None,
                write_bank: paging.write_location(motherboard, base).0,
                source: Some(paging.space(motherboard, region).name()),
            };
            match source {
                // AMSpiriT's numbers: 255 the lower ROM, else the upper ROM's
                Source::LowerRom => value.rom_bank = Some(255),
                Source::UpperRom(slot) => value.rom_bank = Some(u16::from(slot)),
                Source::Cartridge(_) if region == 3 => value.rom_bank = Some(u16::from(paging.upper_number)),
                Source::Cartridge(_) => value.rom_bank = Some(255),
                Source::Registers => value.rom = false,
                Source::Ram(bank) => {
                    value.rom = false;
                    value.ram_bank = Some(bank);
                    value.ext = Some(bank >= 4);
                }
            }
            value
        })
        .collect();
    let (mmr, rmr) = if paging.follow {
        (motherboard.mmr(), motherboard.ga_rmr())
    } else {
        // the values that would page it: the RAM's, and RMR's ROM bits (set: disabled)
        let mmr = 0xc0 | ((paging.page & 7) << 3) | paging.ram_config;
        let rmr = (motherboard.ga_rmr() & !0x0c)
            | if paging.lower_rom { 0 } else { 0x04 }
            | if paging.upper_rom { 0 } else { 0x08 };
        (mmr, rmr)
    };
    MemMap {
        regions,
        rmr,
        ram_mode: mmr & 7,
        ram_page: (mmr >> 3) & 7,
        mmr,
        ram_banks: motherboard.physical_bank_count() as u32,
    }
}

pub(super) fn z80(motherboard: &Motherboard) -> Value {
    to_json(&z80_registers(motherboard))
}

pub(super) fn z80_registers(motherboard: &Motherboard) -> Z80Registers {
    bemu_core::state::z80(motherboard)
}

pub(super) fn read_ram(request: &ApiRequest, motherboard: &Motherboard) -> ApiResult {
    let query: ReadRam = query_as(request)?;
    let len = ranged("len", query.len, 1, 0x10000)?.unwrap_or(256);
    if let Some(at) = query.at {
        if query.addr.is_some() || query.bank.is_some() || query.view.is_some() {
            return Err(ApiError::field("at", "\"at\" replaces addr, bank and view: give one or the other"));
        }
        let (addr, hex, paging) = match at {
            Location::Cpu(address) => {
                let paging = query.paging.unwrap_or_default();
                let through = bemu_debug::paging::Paging::from_api(&paging, motherboard);
                let hex = (0..len)
                    .map(|i| format!("{:02x}", through.read(motherboard, address.wrapping_add(i as u16))))
                    .collect();
                (u32::from(address), hex, (!paging.is_cpu()).then_some(paging))
            }
            Location::In { space, offset } => {
                if query.paging.is_some() {
                    return Err(ApiError::field("paging", "a paging is for a CPU address, not a space"));
                }
                let mut hex = String::with_capacity(2 * len as usize);
                for i in 0..len as u32 {
                    let byte = bemu_debug::paging::read_space(motherboard, space, offset + i).ok_or_else(|| {
                        ApiError::field("at", format!("no {} here (or it ends before {} bytes)", space.name(), len))
                    })?;
                    hex.push_str(&format!("{byte:02x}"));
                }
                (offset, hex, None)
            }
        };
        return Ok(reply(&Ram {
            addr,
            len: len as u32,
            hex,
            view: None,
            at: Some(at),
            paging,
        }));
    }
    let addr = ranged("addr", query.addr, 0, 0xffff)?.unwrap_or(0);
    let bank = ranged("bank", query.bank, 0, motherboard.physical_bank_count() as i64 - 1)?.unwrap_or(0);
    let view = query.view.unwrap_or(RamView::Raw);
    let paging = query.paging.filter(|paging| !paging.is_cpu());
    if paging.is_some() && view == RamView::Raw {
        return Err(ApiError::field("paging", "a paging is for the CPU's addresses: view=cpu, or at"));
    }
    let through = bemu_debug::paging::Paging::from_api(&paging.unwrap_or_default(), motherboard);
    // Past the last bank, the read wraps to the first one.
    let total = motherboard.physical_bank_count() as i64 * 0x4000;
    let byte_at = |i: i64| -> u8 {
        match view {
            RamView::Cpu => through.read(motherboard, (addr + i) as u16),
            RamView::Raw => {
                let linear = (bank * 0x4000 + addr + i) % total;
                motherboard
                    .read_bank_byte((linear / 0x4000) as u16, (linear % 0x4000) as u16)
                    .unwrap_or(0xff)
            }
        }
    };
    let hex: String = (0..len).map(|i| format!("{:02x}", byte_at(i))).collect();
    Ok(reply(&Ram {
        addr: addr as u32,
        len: len as u32,
        hex,
        view: (view == RamView::Cpu).then_some(RamView::Cpu),
        at: None,
        paging,
    }))
}

/// `GET /api/doc[?endpoint=][&format=json|openapi|html]`.
pub(super) fn doc(request: &ApiRequest) -> ApiResult {
    let query: api::DocQuery = query_as(request)?;
    match (query.format.unwrap_or(DocFormat::Json), query.endpoint) {
        (DocFormat::Json, None) => Ok(ApiResponse::ok(api_doc::index())),
        (DocFormat::Json, Some(name)) => match api_doc::endpoint(&name) {
            Some(value) => Ok(ApiResponse::ok(value)),
            None => Err(ApiError::field(
                "endpoint",
                format!("no endpoint \"{name}\" (GET /api/doc lists them)"),
            )),
        },
        (DocFormat::Openapi, _) => Ok(ApiResponse::ok(api_doc::openapi())),
        (DocFormat::Html, _) => Ok(ApiResponse {
            status: 200,
            content_type: "text/html; charset=utf-8",
            body: api_doc::html().into_bytes(),
            headers: Vec::new(),
        }),
    }
}

/// A frame of the raster with each of its lines twice: the shape of the picture on a monitor,
/// where a pixel of the raster (768 a line) is half as wide as a line is high.
pub(super) fn lines_twice(frame: &image::RgbImage) -> image::RgbImage {
    let row = frame.width() as usize * 3;
    let mut shaped = Vec::with_capacity(frame.as_raw().len() * 2);
    for line in frame.as_raw().chunks_exact(row.max(1)) {
        shaped.extend_from_slice(line);
        shaped.extend_from_slice(line);
    }
    image::RgbImage::from_raw(frame.width(), frame.height() * 2, shaped).unwrap_or_else(|| frame.clone())
}

/// `GET /api/disc`: the disc of a drive as the machine has it now, what the CPC wrote on it
/// included, as an extended DSK.
pub(super) fn disc_image(request: &ApiRequest, motherboard: &Motherboard) -> ApiResult {
    let query: DiscQuery = query_as(request)?;
    if query.new.is_some() || query.swap.is_some() {
        return Err(ApiError::new("GET reads the disc: new and swap are POST's"));
    }
    let drive = disc_drive(&query)?;
    let letter = if drive == bemu_chips::fdc::FdcDrive::A { 'a' } else { 'b' };
    let image = motherboard
        .fdc()
        .image(drive)
        .ok_or_else(|| ApiError::field("drive", format!("drive {}: no disc", letter.to_ascii_uppercase())))?;
    Ok(ApiResponse {
        status: 200,
        content_type: "application/octet-stream",
        body: image.to_bytes(),
        headers: vec![("Content-Disposition".into(), format!("attachment; filename=\"disc-{letter}.dsk\""))],
    })
}
