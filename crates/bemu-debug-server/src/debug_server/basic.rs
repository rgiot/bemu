//! The requests about the BASIC program: its listing, its variables, its breakpoints, its steps.

use super::*;

impl DebugServer {
    // ------------------------------------------------------------ BASIC

    pub(super) fn run_basic_to(&mut self, target: BasicTarget) -> ApiResponse {
        self.basic_target = Some(target);
        self.paused = false;
        reply(&CommandAck::new(self.command()))
    }

    pub(super) fn set_basic_breakpoints(&mut self, request: &ApiRequest) -> ApiResult {
        let mut lines = std::collections::BTreeSet::new();
        let mut statements = std::collections::BTreeSet::new();
        for entry in request
            .text()
            .split(',')
            .map(str::trim)
            .filter(|e| !e.is_empty())
        {
            // a statement: its address, &HHHH, 0xHHHH or @decimal
            let number = |text: &str, what: &str| {
                bemu_base::numbers::parse(text)
                    .and_then(|number| u16::try_from(number).ok())
                    .ok_or_else(|| ApiError::new(format!("{entry}: expected {what}")))
            };
            if let Some(decimal) = entry.strip_prefix('@') {
                statements.insert(number(decimal, "a statement's address (@n)")?);
            } else if entry.bytes().all(|c| c.is_ascii_digit()) {
                lines.insert(number(entry, "a BASIC line number (0-65535)")?);
            } else {
                statements.insert(number(entry, "a BASIC line number, or a statement's address (0xHHHH)")?);
            }
        }
        Ok(reply(&self.set_basic_breakpoints_to(lines, statements)))
    }

    /// Stop at the BASIC `lines` and at the `statements` (their addresses), in place of the
    /// BASIC breakpoints set so far (`POST /api/basic_bp`).
    pub fn set_basic_breakpoints_to(
        &mut self,
        lines: std::collections::BTreeSet<u16>,
        statements: std::collections::BTreeSet<u16>,
    ) -> BasicBreakpointsSet {
        self.basic_breakpoints = lines;
        self.basic_statement_breakpoints = statements;
        BasicBreakpointsSet {
            ok: true,
            lines: self.basic_breakpoints.iter().copied().collect(),
            statements: self.basic_statement_breakpoints.iter().copied().collect(),
            cmd_seq: self.command(),
        }
    }

    /// `GET /api/basic_bp`'s body.
    pub(super) fn basic_breakpoints_reply(&self) -> BasicBreakpoints {
        BasicBreakpoints {
            lines: self.basic_breakpoints.iter().copied().collect(),
            statements: self.basic_statement_breakpoints.iter().copied().collect(),
        }
    }

    /// `POST /api/basic_step`.
    pub(super) fn basic_step(&mut self, request: &ApiRequest, motherboard: &Motherboard) -> ApiResult {
        let query: BasicStep = query_as(request)?;
        let target = match query.mode.unwrap_or(BasicStepMode::Statement) {
            BasicStepMode::Line => BasicTarget::LineAfter(basic_program::state(motherboard).line),
            BasicStepMode::Statement => BasicTarget::Statement,
            BasicStepMode::Over => {
                BasicTarget::Over(bemu_basic::basic_info::gosub_depth(motherboard))
            }
            BasicStepMode::Out => {
                BasicTarget::Out(bemu_basic::basic_info::gosub_depth(motherboard))
            }
        };
        Ok(self.run_basic_to(target))
    }

    /// `POST /api/basic_runto`.
    pub(super) fn basic_run_to(&mut self, request: &ApiRequest) -> ApiResult {
        let query: BasicRunTo = query_as(request)?;
        match (
            ranged("line", query.line, 0, 0xffff)?,
            ranged("addr", query.addr, 0, 0xffff)?,
        ) {
            (Some(line), _) => Ok(self.run_basic_to(BasicTarget::Line(line as u16))),
            (None, Some(addr)) => Ok(self.run_basic_to(BasicTarget::Address(addr as u16))),
            (None, None) => Err(ApiError::new("missing ?line= or ?addr=")),
        }
    }

    /// `POST /api/basic[?reset=1][&run=1]`: after a reset, the program is
    /// loaded once the firmware booted.
    pub(super) fn basic_load_request(
        &mut self,
        request: &ApiRequest,
        motherboard: &mut Motherboard,
    ) -> ApiResult {
        let query: BasicLoad = query_as(request)?;
        let (reset, run) = (flag(query.reset, false), flag(query.run, false));
        let source = request.text();
        // Checked now, to answer 400 rather than fail later.
        let there = if reset {
            String::new()
        } else {
            basic_program::listing_now(motherboard)
        };
        basic_program::typed_over(&source, &there)
            .map_err(|e| ApiError::new(format!("BASIC inject failed: {e:?}")))?;
        if reset {
            motherboard.restart();
            // what was being typed was for the machine before
            self.typing.clear();
            self.events.publish("reset", &ResetEvent { hard: true });
            self.pending_basic = Some(PendingBasic {
                source,
                run,
                at_t_states: motherboard.t_state_counter().value() + BASIC_BOOT_T_STATES,
            });
        } else if motherboard.t_state_counter().value() < BASIC_BOOT_T_STATES {
            // Just powered on, the firmware still booting: BASIC would clear
            // the program as it starts. Loaded once it is up, like after a
            // reset (a debugger that starts the emulator injects at once).
            self.pending_basic = Some(PendingBasic {
                source,
                run,
                at_t_states: BASIC_BOOT_T_STATES,
            });
        } else {
            self.load_basic(&source, run, motherboard)
                .map_err(|e| ApiError::new(format!("BASIC inject failed: {e}")))?;
        }
        Ok(reply(&CommandAck::new(self.command())))
    }

    pub(super) fn load_basic(
        &mut self,
        source: &str,
        run: bool,
        motherboard: &mut Motherboard,
    ) -> Result<usize, String> {
        let size = basic_program::load(motherboard, source)?;
        self.ram_seq += 1;
        if run {
            let layout = motherboard.keyboard_layout();
            self.typing
                .extend("RUN\n".chars().filter_map(|c| layout.keys_of_char(c)));
        }
        Ok(size)
    }
}

pub(super) fn basic_state(motherboard: &Motherboard) -> Value {
    to_json(&basic_state_typed(motherboard))
}

pub(super) fn basic_state_typed(motherboard: &Motherboard) -> api::BasicState {
    let state = basic_program::state(motherboard);
    let rom = basic_program::BasicRom::of(motherboard.model());
    api::BasicState {
        basic_ver: rom.version,
        prog_start: state.prog_start,
        txttop: state.txttop,
        vartop: state.vartop,
        arrend: state.arrend,
        prog_size: state.txttop.wrapping_sub(state.prog_start),
        var_size: state.vartop.wrapping_sub(state.txttop),
        chain_heads_addr: rom.variable_chain_heads,
        cur_linenum: state.line.unwrap_or(0xffff),
        stmt_addr: state.stmt_addr,
    }
}

/// `GET /api/basic_program`.
pub(super) fn basic_program_info(motherboard: &Motherboard) -> ApiResult {
    let lines = basic_program::listing(motherboard).unwrap_or_default();
    Ok(reply(&bemu_basic::basic_info::program_info(motherboard, &lines)))
}

/// `GET /api/basic_vars`.
pub(super) fn basic_vars(request: &ApiRequest, motherboard: &Motherboard) -> ApiResult {
    let query: BasicVarsQuery = query_as(request)?;
    let limit = ranged("limit", query.limit, 0, 1 << 16)?.unwrap_or(1000) as usize;
    Ok(reply(&bemu_basic::basic_vars::all(motherboard, limit)))
}

pub(super) fn basic_listing(motherboard: &Motherboard) -> ApiResult {
    let lines = basic_program::listing(motherboard)
        .map_err(|e| ApiError::new(format!("cannot decode the program: {e}")))?;
    Ok(reply(&BasicListing {
        lines: lines
            .iter()
            .map(|line| BasicLine {
                addr: line.addr,
                num: line.number,
                hidden: line.hidden.map(|h| match h {
                    basic_program::Hidden::Length => BasicHiddenBy::Length,
                    basic_program::Hidden::LineZero => BasicHiddenBy::LineZero,
                }),
                stmts: line
                    .statements
                    .iter()
                    .map(|s| BasicStatement {
                        addr: s.addr,
                        end: s.end,
                        colon: s.colon,
                        text: s.text.clone(),
                        vars: s.vars.clone(),
                    })
                    .collect(),
            })
            .collect(),
    }))
}
