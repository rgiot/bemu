//! The breakpoints: on an address, on the beam, on an access; and the symbols.

use super::*;

impl DebugServer {
    pub(super) fn list_raster_breakpoints(&self) -> Vec<api::RasterBreakpoint> {
        self.raster_breakpoints
            .iter()
            .enumerate()
            .map(|(i, b)| b.typed(i))
            .collect()
    }

    /// `POST /api/raster_bp`: AMSpiriT's `x`/`y` (beam ticks and lines,
    /// `crop=1` for picture coordinates), or the position in NOPs: `nop`
    /// (0-63) in `line` (0-311), `frame_nop` (0-19967); `nop` alone stops
    /// in every line, `line` alone at its start.
    pub(super) fn set_raster_breakpoint(&mut self, request: &ApiRequest) -> ApiResult {
        self.forget_beam();
        let set: SetRasterBreakpoint = query_as(request)?;
        let param = |name: &str, value: Option<Int>, max: usize| -> Result<Option<usize>, ApiError> {
            Ok(ranged(name, value, 0, max as i64)?.map(|v| v as usize))
        };
        let enable = flag(set.enable, true);
        let add = flag(set.add, false);
        let crop = flag(set.crop, false);
        let x = param("x", set.x, 0xffff)?;
        let y = param("y", set.y, 0xffff)?;
        let nop = param("nop", set.nop, NOPS_PER_LINE - 1)?;
        let line = param("line", set.line, 0xffff)?;
        let frame_nop = param("frame_nop", set.frame_nop, NOPS_PER_LINE * LINES_PER_FRAME - 1)?;
        let name = set.name.filter(|n| !n.is_empty());

        let breakpoint = if let Some(frame_nop) = frame_nop {
            Some(RasterBreakpoint {
                line: Some(frame_nop / NOPS_PER_LINE),
                x: frame_nop % NOPS_PER_LINE * BEAM_TICKS_PER_NOP,
                name,
            })
        } else if nop.is_some() || line.is_some() {
            Some(RasterBreakpoint {
                line,
                x: nop.unwrap_or(0) * BEAM_TICKS_PER_NOP,
                name,
            })
        } else if x.is_some() || y.is_some() {
            let (dx, dy) = match (crop, self.beam) {
                (true, Some(beam)) => (beam.crop_x, beam.crop_y as isize),
                (true, None) => {
                    return Err(ApiError::field(
                        "crop",
                        "no beam position to crop against yet",
                    ))
                }
                (false, _) => (0, 0),
            };
            let x = (x.unwrap_or(0) as isize + dx).max(0) as usize;
            Some(RasterBreakpoint {
                line: y.map(|y| (y as isize + dy).max(0) as usize),
                x,
                name,
            })
        } else {
            None
        };
        if !add || !enable {
            self.raster_breakpoints.clear();
        }
        match (enable, breakpoint) {
            (true, Some(breakpoint)) => self.raster_breakpoints.push(breakpoint),
            (true, None) if !add => {}
            (true, None) => {
                return Err(ApiError::new(
                    "add=1 needs a position: x/y, line/nop or frame_nop",
                ))
            }
            (false, _) => {}
        }
        Ok(reply(&RasterBreakpointsSet {
            ok: true,
            cmd_seq: self.command(),
            breakpoints: self.list_raster_breakpoints(),
        }))
    }

    /// `POST /api/z80_bp`: CPU addresses are resolved against the live
    /// mapping, `Bnn:hhhh` (hex 16K bank, hex offset carrying into the next
    /// banks) and the deprecated `Cnn:hhhh` (decimal bank) name a RAM byte, `LOWER:hhhh` and
    /// `UPPERnn:hhhh` a ROM's.
    pub(super) fn set_breakpoints(&mut self, request: &ApiRequest, motherboard: &Motherboard) -> ApiResult {
        let query: ExecBreakpointsQuery = query_as(request)?;
        let (breakpoints, resolved, warnings) = self.parse_exec_breakpoints(request, motherboard)?;
        if flag(query.add, false) {
            self.exec_breakpoints.extend(breakpoints);
        } else {
            self.exec_breakpoints = breakpoints;
        }
        Ok(reply(&ExecBreakpointsSet {
            ok: true,
            cmd_seq: self.command(),
            resolved,
            warnings: (!warnings.is_empty()).then_some(warnings),
        }))
    }

    /// `DELETE /api/z80_bp`: the breakpoints listed in the body (as `POST` takes them) removed,
    /// the others kept; an empty body removes them all.
    pub(super) fn remove_exec_breakpoints(&mut self, request: &ApiRequest, motherboard: &Motherboard) -> ApiResult {
        let (breakpoints, resolved, warnings) = self.parse_exec_breakpoints(request, motherboard)?;
        if request.text().trim().is_empty() {
            self.exec_breakpoints.clear();
        } else {
            self.exec_breakpoints.retain(|location| !breakpoints.contains(location));
        }
        Ok(reply(&ExecBreakpointsRemoved {
            ok: true,
            cmd_seq: self.command(),
            removed: resolved,
            warnings: (!warnings.is_empty()).then_some(warnings),
        }))
    }

    /// `POST /api/run_to`: run to `addr` (a CPU address or a symbol), or to the beam at `line`
    /// and `nop`, once, then pause (a z80_bp event, reason run_to or run_to_beam).
    pub(super) fn run_to_request(&mut self, request: &ApiRequest, motherboard: &mut Motherboard) -> ApiResult {
        let run_to: RunTo = body_as(request)?;
        if let Some(AddressOrSymbol(text)) = run_to.addr {
            self.run_command("debug-run-to-address", Some(CommandArg::Text(text)), motherboard)?;
            return Ok(reply(&CommandAck::new(self.cmd_seq)));
        }
        let line = ranged("line", run_to.line, 0, 0xffff)?;
        let nop = ranged("nop", run_to.nop, 0, NOPS_PER_LINE as i64 - 1)?;
        match line {
            Some(line) => {
                self.run_to_beam(line as usize, nop.unwrap_or(0) as usize);
                Ok(reply(&CommandAck::new(self.cmd_seq)))
            }
            None => Err(ApiError::new("expected addr, or line (and nop)")),
        }
    }

    /// The breakpoint list of `/api/z80_bp`'s body, resolved.
    #[allow(clippy::type_complexity)]
    fn parse_exec_breakpoints(
        &self,
        request: &ApiRequest,
        motherboard: &Motherboard,
    ) -> Result<(HashSet<PhysicalAddress>, Vec<ResolvedBreakpoint>, Vec<String>), ApiError> {
        let mut breakpoints = HashSet::new();
        let mut resolved = Vec::new();
        let mut warnings = Vec::new();
        let text = request.text();
        for entry in text.split(',').map(str::trim).filter(|e| !e.is_empty()) {
            let rom = entry
                .split_once(':')
                .and_then(|(rom, offset)| rom_location(rom, offset));
            let location = match entry.split_once(':') {
                _ if rom.is_some() => rom.expect("a ROM"),
                Some((bank, offset)) if bank.starts_with(['B', 'b', 'C', 'c']) => {
                    let decimal = bank.starts_with(['C', 'c']);
                    if decimal {
                        warnings.push(format!(
                            "{entry}: the Cnn: form is deprecated, use Bnn: (hex bank)"
                        ));
                    }
                    let bank = bemu_base::numbers::parse_in(&bank[1..], if decimal { 10 } else { 16 });
                    let offset = bemu_base::numbers::parse_in(offset, 16);
                    let (Some(bank), Some(offset)) = (bank, offset) else {
                        return Err(ApiError::new(format!(
                            "{entry}: expected Bnn:hhhh (hex bank, hex offset)"
                        )));
                    };
                    let linear = bank as u64 * 0x4000 + offset as u64;
                    let bank = linear / 0x4000;
                    if bank >= motherboard.physical_bank_count() as u64 {
                        return Err(ApiError::new(format!(
                            "{entry}: no such RAM bank (B00-B{:02X} exist)",
                            motherboard.physical_bank_count() - 1
                        )));
                    }
                    PhysicalAddress::Ram {
                        bank: bank as u16,
                        offset: (linear % 0x4000) as u16,
                    }
                }
                _ => {
                    let address = parse_int(entry)
                        .filter(|v| (0..=0xffff).contains(v))
                        .map(|v| v as u16)
                        .or_else(|| self.symbols.resolve(entry))
                        .ok_or_else(|| {
                            ApiError::new(format!(
                                "{entry}: expected a CPU address (decimal or 0x hex, 0-65535), a symbol (label, label+n) or Bnn:hhhh"
                            ))
                        })?;
                    motherboard.physical_address(address)
                }
            };
            resolved.push(ResolvedBreakpoint {
                entry: entry.to_owned(),
                location: location_name(location),
            });
            breakpoints.insert(location);
        }
        Ok((breakpoints, resolved, warnings))
    }

    /// `GET /api/breakpoints` (extension).
    /// The index of the memory / I/O breakpoint named `name`, if there is one.
    pub fn advanced_named(&self, name: &str) -> Option<usize> {
        self.advanced
            .iter()
            .position(|b| b.name.as_deref() == Some(name))
    }

    pub(super) fn list_breakpoints(&self) -> Breakpoints {
        let mut exec: Vec<String> = self
            .exec_breakpoints
            .iter()
            .map(|l| location_name(*l))
            .collect();
        exec.sort();
        Breakpoints {
            z80_bp: exec,
            advanced: self
                .advanced
                .iter()
                .enumerate()
                .filter_map(|(index, b)| breakpoint_typed(index, b))
                .collect(),
        }
    }

    /// `POST /api/breakpoints` (extension): one advanced breakpoint, as a
    /// JSON object (`kind` exec|mem|io, `access` r|w|rw, `run` stop|watch,
    /// `addr`, `mask`, `size`, `value`, `valmask`, `name`) or as the text of
    /// a REMU `acebreak` entry in `remu`.
    pub(super) fn add_breakpoint(&mut self, request: &ApiRequest, motherboard: &mut Motherboard) -> ApiResult {
        let new: NewBreakpoint = body_as(request)?;
        let brk = match &new.remu {
            Some(text) => AdvancedBreakpoint::parse_remu_with(text, &self.counters)
                .map_err(|e| ApiError::field("remu", e))?,
            None => breakpoint_of(&new, &mut self.counters)?,
        };
        self.advanced.push(brk);
        self.watch_what_is_needed(motherboard);
        Ok(reply(&BreakpointAdded {
            ok: true,
            index: self.advanced.len() as u64 - 1,
            cmd_seq: self.command(),
        }))
    }

    /// `DELETE /api/breakpoints[?index=N]` (extension): one, or all.
    pub(super) fn remove_breakpoints(
        &mut self,
        request: &ApiRequest,
        motherboard: &mut Motherboard,
    ) -> ApiResult {
        refuse_empty(request, "index", "the breakpoint to remove (none: all)")?;
        let query: RemoveBreakpoint = query_as(request)?;
        match query.index {
            Some(index) => {
                let index = index
                    .within(0, self.advanced.len() as i64 - 1)
                    .ok_or_else(|| {
                        ApiError::field(
                            "index",
                            "parameter \"index\" must name an existing breakpoint",
                        )
                    })?;
                self.advanced.remove(index as usize);
            }
            None => self.advanced.clear(),
        }
        self.watch_what_is_needed(motherboard);
        Ok(reply(&CommandAck::new(self.command())))
    }

    /// Breakpoints read from elsewhere (e.g. a snapshot's chunks).
    pub fn add_advanced_breakpoint(
        &mut self,
        mut brk: AdvancedBreakpoint,
        motherboard: &mut Motherboard,
    ) {
        if let Some(condition) = &mut brk.condition {
            condition.relabel(&self.symbols);
        }
        self.advanced.push(brk);
        self.watch_what_is_needed(motherboard);
    }

    /// The source lines of the program in memory (none: it is not known); another `Arc`, another
    /// program.
    pub fn source_lines(&self) -> &std::sync::Arc<bemu_base::source_lines::SourceLines> {
        &self.source_lines
    }

    pub fn set_source_lines(&mut self, lines: bemu_base::source_lines::SourceLines) {
        self.source_lines = lines.into();
    }

    /// Names for addresses (a snapshot's labels, symbol files), added to those known.
    pub fn add_symbols(&mut self, symbols: &bemu_base::symbols::SymbolTable) {
        self.change_symbols(|known| known.extend(symbols));
    }

    /// `GET /api/symbols` (extension): `[{name, address}]`, by address.
    pub(super) fn list_symbols(&self) -> Vec<Symbol> {
        self.symbols
            .iter()
            .map(|(name, address)| Symbol {
                name: name.to_string(),
                address,
            })
            .collect()
    }

    /// Whether an execution breakpoint is on the CPU address `address` (as mapped now).
    pub fn has_exec_breakpoint(&self, address: u16, motherboard: &Motherboard) -> bool {
        self.exec_breakpoints
            .contains(&motherboard.physical_address(address))
    }

    /// Remove the execution breakpoint on the CPU address `address` (as mapped now): whether
    /// there was one.
    pub fn remove_exec_breakpoint(&mut self, address: u16, motherboard: &Motherboard) -> bool {
        self.exec_breakpoints
            .remove(&motherboard.physical_address(address))
    }

    /// The execution breakpoints, as CPU addresses where they are mapped now (the others,
    /// in a bank or a ROM not paged in, are left out).
    pub fn exec_breakpoints_mapped(&self, motherboard: &Motherboard) -> Vec<u16> {
        let offset = |location: &PhysicalAddress| match *location {
            PhysicalAddress::Ram { offset, .. }
            | PhysicalAddress::LowerRom { offset }
            | PhysicalAddress::UpperRom { offset, .. } => offset,
        };
        let mut found: Vec<u16> = self
            .exec_breakpoints
            .iter()
            .flat_map(|location| {
                // where in the CPU's 64K the location is paged now: one of the 4 regions
                (0..4u16)
                    .map(move |region| region * 0x4000 + offset(location))
                    .filter(|&address| motherboard.physical_address(address) == *location)
            })
            .collect();
        found.sort_unstable();
        found.dedup();
        found
    }

    /// The execution breakpoints, mapped or not.
    pub fn exec_breakpoints(&self) -> impl Iterator<Item = PhysicalAddress> + '_ {
        self.exec_breakpoints.iter().copied()
    }

    /// How many execution breakpoints there are, mapped or not.
    pub fn exec_breakpoint_count(&self) -> usize {
        self.exec_breakpoints.len()
    }

    /// An execution breakpoint on a CPU address, resolved now.
    pub fn add_exec_breakpoint(&mut self, address: u16, motherboard: &Motherboard) {
        self.exec_breakpoints
            .insert(motherboard.physical_address(address));
    }
}

pub(super) fn kind_name(kind: BreakpointKind) -> &'static str {
    match kind {
        BreakpointKind::Exec => "exec",
        BreakpointKind::Memory => "mem",
        BreakpointKind::Io => "io",
        BreakpointKind::Event(event) => event.name(),
    }
}

/// `B04:0200`, `LOWER:0038`, `UPPER07:0006`.
pub fn location_name(location: PhysicalAddress) -> String {
    match location {
        PhysicalAddress::Ram { bank, offset } => format!("B{bank:02X}:{offset:04X}"),
        PhysicalAddress::LowerRom { offset } => format!("LOWER:{offset:04X}"),
        PhysicalAddress::UpperRom { rom, offset } => format!("UPPER{rom:02X}:{offset:04X}"),
    }
}

/// The byte of a ROM that [`location_name`] names `rom:offset`.
fn rom_location(rom: &str, offset: &str) -> Option<PhysicalAddress> {
    let hex =
        |text: &str| bemu_base::numbers::parse_in(text, 16).and_then(|n| u16::try_from(n).ok());
    let offset = hex(offset).filter(|offset| *offset < 0x4000)?;
    if rom == "LOWER" {
        return Some(PhysicalAddress::LowerRom { offset });
    }
    let rom = u8::try_from(hex(rom.strip_prefix("UPPER")?)?).ok()?;
    Some(PhysicalAddress::UpperRom { rom, offset })
}

/// `None` for a breakpoint on an event: the API's types (cpclib's) have no such kind, the monitor
/// lists and removes it.
fn breakpoint_typed(index: usize, brk: &AdvancedBreakpoint) -> Option<api::AdvancedBreakpoint> {
    Some(api::AdvancedBreakpoint {
        index: index as u64,
        kind: match brk.kind {
            BreakpointKind::Exec => api::BreakpointKind::Exec,
            BreakpointKind::Memory => api::BreakpointKind::Mem,
            BreakpointKind::Io => api::BreakpointKind::Io,
            BreakpointKind::Event(_) => return None,
        },
        access: match brk.access {
            BreakpointAccess::Read => api::BreakpointAccess::Read,
            BreakpointAccess::Write => api::BreakpointAccess::Write,
            BreakpointAccess::ReadWrite => api::BreakpointAccess::ReadWrite,
        },
        run: match brk.run {
            RunMode::Stop => api::BreakpointRun::Stop,
            RunMode::Watch => api::BreakpointRun::Watch,
            RunMode::Count => api::BreakpointRun::Count,
        },
        addr: brk.address,
        mask: brk.mask,
        size: brk.size,
        value: brk.value,
        valmask: brk.value_mask,
        name: brk.name.clone(),
        condition: brk.condition.as_ref().map(|c| c.source().to_owned()),
        counters: brk
            .counters
            .iter()
            .map(|(action, name)| api::CounterLink {
                action: match action {
                    CounterAction::Reset => api::CounterAction::Reset,
                    CounterAction::Start => api::CounterAction::Start,
                    CounterAction::Stop => api::CounterAction::Stop,
                },
                name: name.clone(),
            })
            .collect(),
        after: brk.after,
        hits: brk.hits,
    })
}

/// The counters it acts on are made if there are none: its condition may read them.
fn breakpoint_of(
    new: &NewBreakpoint,
    bank: &mut CounterBank,
) -> Result<AdvancedBreakpoint, ApiError> {
    let mut brk = AdvancedBreakpoint::exec(0);
    brk.kind = match new.kind.unwrap_or(api::BreakpointKind::Exec) {
        api::BreakpointKind::Exec => BreakpointKind::Exec,
        api::BreakpointKind::Mem => BreakpointKind::Memory,
        api::BreakpointKind::Io => BreakpointKind::Io,
    };
    brk.access = match new.access.unwrap_or(api::BreakpointAccess::ReadWrite) {
        api::BreakpointAccess::Read => BreakpointAccess::Read,
        api::BreakpointAccess::Write => BreakpointAccess::Write,
        api::BreakpointAccess::ReadWrite => BreakpointAccess::ReadWrite,
    };
    brk.run = match new.run.unwrap_or(api::BreakpointRun::Stop) {
        api::BreakpointRun::Stop => RunMode::Stop,
        api::BreakpointRun::Watch => RunMode::Watch,
        api::BreakpointRun::Count => RunMode::Count,
    };
    brk.address = ranged("addr", new.addr, 0, 0xffff)?
        .ok_or_else(|| ApiError::field("addr", "missing field \"addr\""))? as u16;
    brk.mask = ranged("mask", new.mask, 0, 0xffff)?.unwrap_or(0xffff) as u16;
    brk.size = ranged("size", new.size, 1, 0xffff)?.unwrap_or(1) as u16;
    brk.value = ranged("value", new.value, 0, 0xff)?.unwrap_or(0) as u8;
    brk.value_mask = ranged("valmask", new.valmask, 0, 0xff)?.unwrap_or(0) as u8;
    brk.name = new.name.clone();
    // "start"/"stop"/"reset": a counter name or a list of them.
    for (action, names) in [
        (CounterAction::Reset, &new.reset),
        (CounterAction::Start, &new.start),
        (CounterAction::Stop, &new.stop),
    ] {
        let names = names.as_ref().map(|n| n.0.clone()).unwrap_or_default();
        if names.iter().any(String::is_empty) {
            return Err(ApiError::field(action.name(), "a counter name cannot be empty"));
        }
        brk.counters
            .extend(names.into_iter().map(|name| (action, name)));
    }
    brk.after = ranged("after", new.after, 0, u32::MAX as i64)?.unwrap_or(0) as u64;
    if brk.run == RunMode::Count && brk.counters.is_empty() {
        return Err(ApiError::field(
            "run",
            "run \"count\" needs counters to act on: start, stop or reset",
        ));
    }
    if let Some(text) = new
        .condition
        .as_deref()
        .map(str::trim)
        .filter(|text| !text.is_empty())
    {
        let mut with_its_own = bank.clone();
        for (_, name) in &brk.counters {
            if with_its_own.counter(name).is_none() {
                with_its_own
                    .define(name, Default::default(), false)
                    .map_err(ApiError::new)?;
            }
        }
        let condition = Condition::parse_with(text, &with_its_own);
        brk.condition = Some(condition.map_err(|e| ApiError::field("condition", e))?);
        *bank = with_its_own;
    }
    Ok(brk)
}
