//! The requests of the API that change the machine or the debugger, and what they answer.

use super::*;
use bemu_base::roms::cro::Cro;

impl DebugServer {
    // ------------------------------------------------------------- beam

    pub(super) fn beam_position(&self, request: &ApiRequest) -> ApiResult {
        let query: BeamQuery = query_as(request)?;
        let beam = self.beam.ok_or_else(|| {
            ApiError::new("no beam position: the emulation is not driving a monitor")
        })?;
        Ok(reply(&BeamPosition {
            beam: beam.state(flag(query.crop, false)),
            nops_per_line: NOPS_PER_LINE as u64,
            nops_per_frame: (NOPS_PER_LINE * LINES_PER_FRAME) as u64,
        }))
    }

    // --------------------------------------------------------- counters

    pub(super) fn list_counters(&self) -> Vec<Counter> {
        self.counters
            .iter()
            .map(|(name, counter)| Counter {
                name: name.clone(),
                nops: counter.t_states / T_STATES_PER_NOP as u64,
                running: counter.running,
            })
            .collect()
    }

    /// `POST /api/counters {"name", "action": create|reset|start|stop}`:
    /// a counter counts the NOPs the emulation runs while it is running
    /// (from its creation unless created with `"running": false`).
    pub(super) fn counter_command(&mut self, request: &ApiRequest, motherboard: &Motherboard) -> ApiResult {
        let command: CounterCommand = body_as(request)?;
        let name = command
            .name
            .filter(|name| !name.is_empty())
            .ok_or_else(|| ApiError::field("name", "missing field \"name\": the counter's name"))?;
        let running = command.running.unwrap_or(true);
        // Count from the instruction about to run.
        self.count_nops(motherboard);
        match command.action.unwrap_or(api::CounterAction::Create) {
            api::CounterAction::Create => {
                if self.counters.contains_key(&name) {
                    return Err(ApiError::field(
                        "name",
                        format!("counter \"{name}\" exists (reset or delete it)"),
                    ));
                }
                self.counters.insert(name, NopCounter::new(running));
            }
            action => {
                let counter = self
                    .counters
                    .get_mut(&name)
                    .ok_or_else(|| ApiError::field("name", format!("no counter \"{name}\"")))?;
                match action {
                    api::CounterAction::Reset => *counter = NopCounter::new(counter.running),
                    api::CounterAction::Start => counter.start(),
                    _ => counter.stop(),
                }
            }
        }
        Ok(reply(&CountersChanged {
            ok: true,
            counters: self.list_counters(),
        }))
    }

    pub(super) fn delete_counters(&mut self, request: &ApiRequest) -> ApiResult {
        refuse_empty(request, "name", "the counter to delete (none: all)")?;
        let query: RemoveCounter = query_as(request)?;
        match query.name {
            None => self.counters.clear(),
            Some(name) => {
                if self.counters.remove(&name).is_none() {
                    return Err(ApiError::field("name", format!("no counter \"{name}\"")));
                }
            }
        }
        Ok(reply(&CountersChanged {
            ok: true,
            counters: self.list_counters(),
        }))
    }

    // --------------------------------------------------------- commands

    /// `POST /api/z80`.
    pub(super) fn set_z80(&mut self, request: &ApiRequest, motherboard: &mut Motherboard) -> ApiResult {
        let set: SetZ80 = body_as(request)?;
        let ack = self.apply_z80(&set, motherboard)?;
        Ok(reply(&ack))
    }

    /// Set the registers `set` names; all are checked before any changes.
    pub(super) fn apply_z80(&mut self, set: &SetZ80, motherboard: &mut Motherboard) -> Result<CommandAck, ApiError> {
        let check = |name: &str, value: Option<Int>, max: i64| ranged(name, value, 0, max);
        let words = [
            ("PC", set.PC, Reg16::Pc),
            ("SP", set.SP, Reg16::Sp),
            ("IX", set.IX, Reg16::Ix),
            ("IY", set.IY, Reg16::Iy),
        ];
        // the pairs, set by their halves
        let pairs = [
            ("AF", set.AF, Reg8::A, Reg8::F),
            ("BC", set.BC, Reg8::B, Reg8::C),
            ("DE", set.DE, Reg8::D, Reg8::E),
            ("HL", set.HL, Reg8::H, Reg8::L),
            ("AF2", set.AF2, Reg8::A2, Reg8::F2),
            ("BC2", set.BC2, Reg8::B2, Reg8::C2),
            ("DE2", set.DE2, Reg8::D2, Reg8::E2),
            ("HL2", set.HL2, Reg8::H2, Reg8::L2),
        ];
        let bytes = [
            ("A", set.A, Reg8::A),
            ("F", set.F, Reg8::F),
            ("B", set.B, Reg8::B),
            ("C", set.C, Reg8::C),
            ("D", set.D, Reg8::D),
            ("E", set.E, Reg8::E),
            ("H", set.H, Reg8::H),
            ("L", set.L, Reg8::L),
            ("A2", set.A2, Reg8::A2),
            ("F2", set.F2, Reg8::F2),
            ("B2", set.B2, Reg8::B2),
            ("C2", set.C2, Reg8::C2),
            ("D2", set.D2, Reg8::D2),
            ("E2", set.E2, Reg8::E2),
            ("H2", set.H2, Reg8::H2),
            ("L2", set.L2, Reg8::L2),
            ("I", set.I, Reg8::I),
            ("R", set.R, Reg8::R),
        ];
        // Validate everything before changing anything.
        let mut word_values = Vec::new();
        for (name, value, reg) in words {
            if let Some(v) = check(name, value, 0xffff)? {
                word_values.push((reg, v as u16));
            }
        }
        let mut byte_values = Vec::new();
        for (name, value, high, low) in pairs {
            if let Some(v) = check(name, value, 0xffff)? {
                byte_values.push((high, (v >> 8) as u8));
                byte_values.push((low, v as u8));
            }
        }
        for (name, value, reg) in bytes {
            if let Some(v) = check(name, value, 0xff)? {
                byte_values.push((reg, v as u8));
            }
        }
        let iff1 = check("IFF1", set.IFF1, 1)?;
        let iff2 = check("IFF2", set.IFF2, 1)?;
        let im = check("IM", set.IM, 2)?;
        if word_values.is_empty()
            && byte_values.is_empty()
            && iff1.is_none()
            && iff2.is_none()
            && im.is_none()
        {
            return Err(ApiError::new(
                "no recognised field: expected Z80 register names (PC, A, IFF1, IM...)",
            ));
        }

        let cpu = motherboard.cpu_mut();
        for (reg, v) in word_values {
            cpu.reg16_mut(reg).set(v);
        }
        for (reg, v) in byte_values {
            cpu.reg8_mut(reg).set(v);
        }
        if iff1.is_some() || iff2.is_some() {
            let (current1, current2) = (cpu.iff1(), cpu.iff2());
            cpu.set_iffs(
                iff1.map_or(current1, |v| v == 1),
                iff2.map_or(current2, |v| v == 1),
            );
        }
        if let Some(im) = im {
            cpu.set_im(
                [
                    InterruptMode::Mode0,
                    InterruptMode::Mode1,
                    InterruptMode::Mode2,
                ][im as usize],
            );
        }
        Ok(CommandAck::new(self.command()))
    }

    /// `POST /api/step`.
    pub(super) fn step_request(&mut self, request: &ApiRequest, motherboard: &mut Motherboard) -> ApiResult {
        let query: StepQuery = query_as(request)?;
        let ack = self.step_by(query.mode.unwrap_or_default(), motherboard)?;
        Ok(reply(&ack))
    }

    /// `POST /api/step_back`.
    pub(super) fn step_back_request(&mut self, request: &ApiRequest, motherboard: &mut Motherboard) -> ApiResult {
        let query: StepBackQuery = query_as(request)?;
        if query.grain.as_deref() == Some("write") {
            let at = query.at.ok_or_else(|| ApiError::field("at", "the RAM byte: Bnn:hhhh, or an address"))?;
            self.run_command("history-who-wrote", Some(CommandArg::Text(at)), motherboard)?;
            return Ok(reply(&CommandAck::new(self.cmd_seq)));
        }
        let command = match query.grain.as_deref().unwrap_or("instruction") {
            "instruction" => "debug-back-instruction",
            "line" => "debug-back-line",
            "frame" => "debug-back-frame",
            "breakpoint" => "debug-back-breakpoint",
            other => {
                return Err(ApiError::field("grain", format!(
                    "grain {other}: instruction, line, frame, breakpoint or write"
                )))
            }
        };
        self.run_command(command, None, motherboard)?;
        Ok(reply(&CommandAck::new(self.cmd_seq)))
    }

    /// `POST /api/bookmark`: pin where the machine is, or go to a bookmark.
    pub(super) fn bookmark_request(&mut self, request: &ApiRequest, motherboard: &mut Motherboard) -> ApiResult {
        let query: BookmarkQuery = query_as(request)?;
        match ranged("go", query.go, 0, i64::MAX)? {
            Some(index) => self.run_command("history-bookmark-go", Some(CommandArg::Number(index)), motherboard)?,
            None => self.run_command("history-bookmark-add", query.name.map(CommandArg::Text), motherboard)?,
        }
        Ok(reply(&CommandAck::new(self.cmd_seq)))
    }

    /// `DELETE /api/bookmark`: forget a bookmark.
    pub(super) fn forget_bookmark_request(&mut self, request: &ApiRequest, motherboard: &mut Motherboard) -> ApiResult {
        let query: ForgetBookmark = query_as(request)?;
        let index = ranged("index", Some(query.index), 0, i64::MAX)?.unwrap_or_default();
        self.run_command("history-bookmark-forget", Some(CommandArg::Number(index)), motherboard)?;
        Ok(reply(&CommandAck::new(self.cmd_seq)))
    }

    /// `POST`/`DELETE /api/branch`: go to a branch of the past, or forget it.
    pub(super) fn branch_request(&mut self, command: &str, request: &ApiRequest, motherboard: &mut Motherboard) -> ApiResult {
        let query: BranchQuery = query_as(request)?;
        let id = ranged("id", Some(query.id), 0, u32::MAX as i64)?.unwrap_or_default();
        // (the command does nothing with a branch that is not: the API tells it)
        if self.rewind().is_some_and(|timeline| !timeline.branches().iter().any(|branch| i64::from(branch.id) == id)) {
            return Err(ApiError::field("id", format!("no branch {id} of the past (GET /api/rewind lists them)")));
        }
        let arg = match ranged("at", query.at, 0, i64::MAX)? {
            Some(at) => format!("{id}@{at}"),
            None => id.to_string(),
        };
        self.run_command(command, Some(CommandArg::Text(arg)), motherboard)?;
        Ok(reply(&CommandAck::new(self.cmd_seq)))
    }

    /// `GET /api/keys`: the keys held at the API's word, and the keyboard as the machine has it.
    pub(super) fn keys_state(&self, motherboard: &Motherboard, with_names: bool) -> KeysState {
        let matrix = motherboard.keyboard();
        let lines = matrix.lines();
        let now = motherboard.t_state_counter().value();
        KeysState {
            held: self
                .held_keys
                .iter()
                .map(|(key, until)| HeldKey {
                    key: key.name(),
                    frames: until.map(|until| until.saturating_sub(now).div_ceil(FRAME_T_STATES) as u64),
                })
                .collect(),
            down: bemu_input::keyboard::all_keys()
                .iter()
                .filter(|key| {
                    let (line, bit) = key.matrix_position();
                    lines[usize::from(line)] & (1 << bit) == 0
                })
                .map(|key| key.name())
                .collect(),
            matrix: lines.iter().map(|line| format!("{line:02x}")).collect(),
            keys: with_names.then(|| bemu_input::keyboard::all_keys().iter().map(|key| key.name()).collect()),
        }
    }

    /// `POST /api/keys`: keys held down, let go, or held for some frames.
    pub(super) fn keys_request(&mut self, request: &ApiRequest, motherboard: &mut Motherboard) -> ApiResult {
        // (not `body_as`: the lists are the fields' own)
        let set: SetKeys = serde_path_to_error::deserialize(parse_body(&request.text())?).map_err(typed_error)?;
        if set.down.is_none() && set.up.is_none() && set.held.is_none() {
            return Err(ApiError::new("one of down (keys to hold), up (keys to let go) or held (the keys held, all of them)"));
        }
        // every name first: nothing is pressed when one is wrong
        let keys = |field: &str, names: &Option<Vec<String>>| -> Result<Vec<CpcKey>, ApiError> {
            names.iter().flatten().map(|name| CpcKey::named(name).ok_or_else(|| ApiError::field(field, format!("{name}: no such key (GET /api/keys names them)")))).collect()
        };
        let (down, up, held) = (keys("down", &set.down)?, keys("up", &set.up)?, keys("held", &set.held)?);
        let frames = ranged("frames", set.frames, 1, 50 * 60 * 60)?;
        if frames.is_some() && down.is_empty() && held.is_empty() {
            return Err(ApiError::field("frames", "for the keys of down or held"));
        }
        let until = frames.map(|frames| motherboard.t_state_counter().value() + frames as usize * FRAME_T_STATES);
        let mut now = match set.held {
            Some(_) => held.iter().map(|key| (*key, until)).collect(),
            None => self.held_keys.clone(),
        };
        for key in down {
            now.retain(|(held, _)| *held != key);
            now.push((key, until));
        }
        now.retain(|(key, _)| !up.contains(key));
        // the ones let go are up now; the ones held go down, and again at every turn
        for (key, _) in &self.held_keys {
            if !now.iter().any(|(held, _)| held == key) {
                motherboard.keyboard_mut().set_pressed(*key, false);
            }
        }
        // (a key let go that the API did not hold: typed, or the host's until its next frame)
        for key in up {
            motherboard.keyboard_mut().set_pressed(key, false);
        }
        self.held_keys = now;
        self.hold_keys(motherboard);
        Ok(reply(&self.keys_state(motherboard, false)))
    }

    /// The keys held at the API's word are down, the ones whose time is over are let go: at each
    /// turn, after the host's keyboard and what is typed, which let them go.
    pub(super) fn hold_keys(&mut self, motherboard: &mut Motherboard) {
        if self.held_keys.is_empty() {
            return;
        }
        let now = motherboard.t_state_counter().value();
        let lines = motherboard.keyboard().lines();
        let is_down = |key: CpcKey| {
            let (line, bit) = key.matrix_position();
            lines[usize::from(line)] & (1 << bit) == 0
        };
        let matrix = motherboard.keyboard_mut();
        self.held_keys.retain(|(key, until)| {
            let over = until.is_some_and(|until| now >= until);
            if over {
                matrix.set_pressed(*key, false);
            } else if !is_down(*key) {
                matrix.set_pressed(*key, true);
            }
            !over
        });
    }

    /// `POST`/`DELETE /api/disc`: a blank disc put in a drive, the discs of the two drives
    /// exchanged, the disc of a drive taken out.
    pub(super) fn disc_request(&mut self, request: &ApiRequest, motherboard: &mut Motherboard) -> ApiResult {
        let query: DiscQuery = query_as(request)?;
        let drive = disc_drive(&query)?;
        let letter = if drive == bemu_chips::fdc::FdcDrive::A { 'a' } else { 'b' };
        if request.method == "DELETE" {
            if query.new.is_some() || query.swap.is_some() {
                return Err(ApiError::new("DELETE takes the disc out: no new, no swap"));
            }
            if !motherboard.fdc().has_disk(drive) {
                return Err(ApiError::field("drive", format!("drive {}: no disc", letter.to_ascii_uppercase())));
            }
            self.run_command(&format!("drive-{letter}-remove-disc"), None, motherboard)?;
            return Ok(reply(&fdc_state(motherboard)));
        }
        match (query.new.as_deref(), flag(query.swap, false)) {
            (Some(_), true) => return Err(ApiError::new("either new or swap")),
            (Some("data"), false) => {
                // (a disc with no file: GET /api/disc reads it back)
                motherboard.insert_disc(drive, Some(bemu_media::disc_image::DiscImage::blank_data()));
                self.command();
            }
            (Some(other), false) => return Err(ApiError::field("new", format!("{other}: data (a blank disc in the data format, 178K)"))),
            (None, true) => {
                self.run_command("drives-swap", None, motherboard)?;
            }
            (None, false) => return Err(ApiError::new("new=data (a blank disc in the drive) or swap=1 (the discs of the two drives exchanged)")),
        }
        Ok(reply(&fdc_state(motherboard)))
    }

    /// The host records these at the API's word (`/api/record`): it takes the commands asked
    /// of it ([`Self::take_host_commands`]) at each of its turns, and tells what runs
    /// ([`Self::set_recording`]).
    pub fn host_records(&mut self, kinds: &[RecordKind]) {
        self.recordable = kinds.to_vec();
    }

    /// The commands of the menus the API asked of the host since the last call (`wav-start`
    /// with its file, `video-stop`...): the debugger has no window and no recorder of its own.
    pub fn take_host_commands(&mut self) -> Vec<(String, Option<CommandArg>)> {
        std::mem::take(&mut self.host_commands)
    }

    /// The host tells what it records now, once it has run the commands taken: what was asked
    /// and does not run has failed (see [`Self::record_note`]).
    pub fn set_recording(&mut self, running: &[RecordKind]) {
        if self.recording.len() == running.len() && self.recording.iter().zip(running).all(|(now, kind)| now.kind == *kind && !now.pending) {
            return;
        }
        // (the file is known for the ones the API started)
        let asked = std::mem::take(&mut self.recording);
        self.recording = running
            .iter()
            .map(|kind| RecordingNow {
                kind: *kind,
                path: asked.iter().find(|now| now.kind == *kind).and_then(|now| now.path.clone()),
                pending: false,
            })
            .collect();
    }

    /// What the host has to say of a recording: its file written, why it stopped.
    pub fn record_note(&mut self, note: String) {
        if self.record_notes.len() == RECORD_NOTES {
            self.record_notes.pop_front();
        }
        self.record_notes.push_back(note);
    }

    /// `GET /api/record`.
    pub(super) fn record_state(&self) -> RecordState {
        RecordState {
            can: self.recordable.clone(),
            recording: self.recording.clone(),
            notes: self.record_notes.iter().cloned().collect(),
        }
    }

    /// `POST /api/record`: the command of the menus, handed to the host.
    pub(super) fn record_request(&mut self, request: &ApiRequest) -> ApiResult {
        let set: SetRecord = body_as(request)?;
        let name = set.kind.name();
        if !self.recordable.contains(&set.kind) {
            return Err(ApiError::field("kind", match self.recordable.is_empty() {
                true => "this bemu records nothing at the API's word".to_owned(),
                false => format!("this bemu records no {name}"),
            }));
        }
        let now = self.recording.iter().position(|now| now.kind == set.kind);
        let command = match (set.on, now) {
            (true, Some(_)) => return Err(ApiError::field("on", format!("{name}: already recorded (stop it first)"))),
            (false, None) => return Err(ApiError::field("on", format!("{name}: not recorded"))),
            (false, Some(now)) => {
                self.recording[now].pending = true;
                (set.kind.command(false), None)
            }
            (true, None) => {
                let path = set.path.filter(|path| !path.trim().is_empty()).ok_or_else(|| {
                    ApiError::field("path", "the file to write (a folder for the screenshots), on the computer bemu runs on")
                })?;
                let mut text = path.clone();
                if set.kind == RecordKind::Screenshots {
                    // (the command's text is "FOLDER every N": words)
                    if path.contains(char::is_whitespace) {
                        return Err(ApiError::field("path", "a folder for the screenshots with no space in its name"));
                    }
                    if let Some(every) = set.every.as_deref().map(str::trim) {
                        let number = every.strip_suffix('f').unwrap_or(every);
                        if !number.parse::<f64>().is_ok_and(|every| every > 0.0) {
                            return Err(ApiError::field("every", "seconds between two screenshots (2, 0.5), or frames (50f)"));
                        }
                        text = format!("{path} every {every}");
                    }
                } else if set.every.is_some() {
                    return Err(ApiError::field("every", "for the screenshots only"));
                }
                self.recording.push(RecordingNow { kind: set.kind, path: Some(path), pending: true });
                (set.kind.command(true), Some(CommandArg::Text(text)))
            }
        };
        self.host_commands.push(command);
        Ok(reply(&self.record_state()))
    }

    /// `GET /api/rewind`.
    pub(super) fn rewind_state(&self, motherboard: &Motherboard) -> RewindState {
        let timeline = self.rewind.as_ref();
        let now = motherboard.t_state_counter().value();
        RewindState {
            on: timeline.is_some(),
            checkpoints: timeline.map_or(0, |t| t.len()),
            bytes: timeline.map_or(0, |t| t.bytes()),
            budget: timeline.map_or(0, |t| t.budget()),
            nops_back: timeline
                .and_then(|t| t.oldest_t_state())
                .map_or(0, |oldest| (now.saturating_sub(oldest) / T_STATES_PER_NOP) as u64),
            replayable: motherboard.replayable().err(),
            replaying: timeline.is_some_and(|t| t.is_replaying()),
            branches: timeline.map_or_else(Vec::new, |t| {
                t.branches()
                    .into_iter()
                    .map(|branch| BranchState {
                        id: branch.id,
                        parent: branch.parent,
                        start_nop: (branch.start / T_STATES_PER_NOP) as u64,
                        end_nop: (branch.end / T_STATES_PER_NOP) as u64,
                        start: branch.start as u64,
                        end: branch.end as u64,
                        on_path: branch.on_path,
                        bytes: branch.bytes,
                    })
                    .collect()
            }),
            marks: timeline.map_or_else(Vec::new, |t| {
                use crate::rewind::marks::{DISC, EDIT, STOP};
                t.marks()
                    .into_iter()
                    .map(|mark| MarkState {
                        t_state: mark.t_state as u64,
                        nop: (mark.t_state / T_STATES_PER_NOP) as u64,
                        kinds: [(STOP, "stop"), (EDIT, "edit"), (DISC, "disc")]
                            .into_iter()
                            .filter(|(bit, _)| mark.kinds & bit != 0)
                            .map(|(_, name)| name)
                            .collect(),
                    })
                    .collect()
            }),
            bookmarks: timeline.map_or_else(Vec::new, |t| {
                t.bookmarks()
                    .into_iter()
                    .map(|bookmark| BookmarkState {
                        index: bookmark.index,
                        name: bookmark.name,
                        t_state: bookmark.t_state as u64,
                        nop: (bookmark.t_state / T_STATES_PER_NOP) as u64,
                        branch: bookmark.branch,
                    })
                    .collect()
            }),
        }
    }

    /// Run as far as `mode` says, then pause.
    fn step_by(&mut self, mode: StepMode, motherboard: &mut Motherboard) -> Result<CommandAck, ApiError> {
        let command = match mode {
            StepMode::In => "debug-step-in",
            StepMode::Over => "debug-step-over",
            StepMode::Out => "debug-step-out",
            StepMode::Frame => "debug-step-frame",
        };
        self.run_command(command, None, motherboard)?;
        Ok(CommandAck::new(self.cmd_seq))
    }

    /// `GET /api/ping`.
    pub(super) fn ping(&self, motherboard: &Motherboard) -> Ping {
        Ping {
            ok: true,
            emu: self.emu(motherboard),
            frontend: "bemu".to_owned(),
            version: env!("CARGO_PKG_VERSION").to_owned(),
            features: FEATURES.iter().map(|f| (*f).to_owned()).collect(),
        }
    }

    pub(super) fn write_ram(&mut self, request: &ApiRequest, motherboard: &mut Motherboard) -> ApiResult {
        let write: WriteRam = body_as(request)?;
        if write.at.is_some() {
            return self.write_at(&write, motherboard);
        }
        if write.paging.is_some() {
            return Err(ApiError::field("paging", "a paging is for a CPU address: give it in \"at\""));
        }
        let addr = ranged("addr", write.addr, 0, 0xffff)?;
        let bank_count = motherboard.physical_bank_count() as i64;
        let bank = ranged("bank", write.bank, 0, bank_count - 1)?.unwrap_or(0) as usize;
        let data = match &write.data {
            None => Vec::new(),
            Some(text) => parse_hex(text)
                .ok_or_else(|| ApiError::field("data", "field \"data\" must be a hex string"))?,
        };
        let exec = write.exec.unwrap_or(false);
        let entry = ranged("entry", write.entry, 0, 0xffff)?;
        if data.is_empty() && !exec {
            return Err(ApiError::new(
                "nothing to do: no \"data\" to write and no \"exec\"",
            ));
        }
        let addr = match (addr, data.is_empty()) {
            (Some(addr), _) => addr as usize,
            (None, true) => 0,
            (None, false) => {
                return Err(ApiError::field(
                    "addr",
                    "missing field \"addr\": where to write \"data\"",
                ))
            }
        };
        for (i, &byte) in data.iter().enumerate() {
            // An offset past 0x3FFF carries into the next banks.
            let linear = bank * 0x4000 + addr + i;
            if !motherboard.write_bank_byte(
                (linear / 0x4000) as u16,
                (linear % 0x4000) as u16,
                byte,
            ) {
                return Err(ApiError::field(
                    "data",
                    format!(
                        "the write runs past the last RAM bank (B{:02X})",
                        bank_count - 1
                    ),
                ));
            }
        }
        if exec {
            let target = entry.unwrap_or(addr as i64) as u16;
            motherboard.cpu_mut().reg16_mut(Reg16::Pc).set(target);
        }
        self.ram_seq += 1;
        Ok(reply(&MemoryAck {
            ok: true,
            seq: self.ram_seq,
            cmd_seq: self.command(),
        }))
    }

    /// `POST /api/ram` with `at`: a CPU address (the RAM a write there reaches, through
    /// `paging`) or an offset in a RAM bank; a ROM, a cartridge page, the registers refused.
    fn write_at(&mut self, write: &WriteRam, motherboard: &mut Motherboard) -> ApiResult {
        if write.addr.is_some() || write.bank.is_some() {
            return Err(ApiError::field("at", "\"at\" replaces addr and bank: give one or the other"));
        }
        let at = write.at.expect("write_at is for an \"at\"");
        let data = match &write.data {
            None => Vec::new(),
            Some(text) => parse_hex(text)
                .ok_or_else(|| ApiError::field("data", "field \"data\" must be a hex string"))?,
        };
        let exec = write.exec.unwrap_or(false);
        let entry = ranged("entry", write.entry, 0, 0xffff)?;
        if data.is_empty() && !exec {
            return Err(ApiError::new("nothing to do: no \"data\" to write and no \"exec\""));
        }
        // where each byte goes: a RAM bank and an offset in it
        let places: Vec<(u16, u16)> = match at {
            Location::Cpu(address) => {
                let through = bemu_debug::paging::Paging::from_api(&write.paging.unwrap_or_default(), motherboard);
                (0..data.len())
                    .map(|i| through.write_location(motherboard, address.wrapping_add(i as u16)))
                    .collect()
            }
            Location::In { space: Space::Ram(bank), offset } => {
                if write.paging.is_some() {
                    return Err(ApiError::field("paging", "a paging is for a CPU address, not a RAM bank"));
                }
                let start = u32::from(bank) * 0x4000 + offset;
                (0..data.len() as u32)
                    .map(|i| (((start + i) / 0x4000) as u16, ((start + i) % 0x4000) as u16))
                    .collect()
            }
            Location::In { space, .. } => {
                return Err(ApiError::field(
                    "at",
                    format!("{} is not written: a ROM, a cartridge page or the ASIC's registers", space.name()),
                ))
            }
        };
        for (&(bank, offset), &byte) in places.iter().zip(&data) {
            if !motherboard.write_bank_byte(bank, offset, byte) {
                return Err(ApiError::field(
                    "data",
                    format!(
                        "the write runs past the last RAM bank (B{:02X})",
                        motherboard.physical_bank_count() - 1
                    ),
                ));
            }
        }
        if exec {
            let target = match (entry, at) {
                (Some(entry), _) => entry as u16,
                (None, Location::Cpu(address)) => address,
                (None, _) => {
                    return Err(ApiError::field("entry", "exec at a RAM bank's offset needs the \"entry\" PC"))
                }
            };
            motherboard.cpu_mut().reg16_mut(Reg16::Pc).set(target);
        }
        self.ram_seq += 1;
        Ok(reply(&MemoryAck {
            ok: true,
            seq: self.ram_seq,
            cmd_seq: self.command(),
        }))
    }

    pub(super) fn exec(&mut self, request: &ApiRequest, motherboard: &mut Motherboard) -> ApiResult {
        let set: SetPc = body_as(request)?;
        let addr = ranged("addr", set.addr, 0, 0xffff)?
            .ok_or_else(|| ApiError::field("addr", "missing field \"addr\": the new PC"))?;
        self.run_command("debug-set-pc", Some(CommandArg::Number(addr)), motherboard)?;
        self.ram_seq += 1;
        Ok(reply(&MemoryAck {
            ok: true,
            seq: self.ram_seq,
            cmd_seq: self.command(),
        }))
    }

    pub(super) fn config(&mut self, request: &ApiRequest, motherboard: &mut Motherboard) -> ApiResult {
        let set: SetConfig = body_as(request)?;
        let soft = set.do_soft_reset.unwrap_or(false);
        let hard = set.do_hard_reset.unwrap_or(false);
        let history_size = ranged("history_size", set.history_size, 1, 100_000)?;
        if set.paused.is_none() && !soft && !hard && history_size.is_none() {
            return Err(ApiError::new(
                "no recognised field: supported are paused, do_soft_reset, do_hard_reset, history_size"
            ));
        }
        // The same commands as the menus.
        if let Some(size) = history_size {
            // Resizing empties the history, as in AMSpiriT.
            self.run_command("history-set-size", Some(CommandArg::Number(size)), motherboard)?;
        }
        if soft || hard {
            // Soft: the reset button (RAM kept). Hard: power off and on.
            let reset = if hard {
                "machine-reset-hard"
            } else {
                "machine-reset-soft"
            };
            self.run_command(reset, None, motherboard)?;
        }
        if let Some(paused) = set.paused {
            let id = if paused { "debug-pause" } else { "debug-run" };
            self.run_command(id, None, motherboard)?;
        }
        Ok(reply(&CommandAck::new(self.command())))
    }

    /// `GET /api/config`.
    pub(super) fn get_config(&self, motherboard: &Motherboard) -> Config {
        Config {
            crtc_type: motherboard.crtc_type().number(),
            paused: self.paused,
            history_size: self.history_size as u64,
        }
    }

    /// `GET /api/history[?n=N]`: oldest first.
    pub(super) fn history_list(&self, request: &ApiRequest, motherboard: &Motherboard) -> ApiResult {
        let query: HistoryQuery = query_as(request)?;
        let n = ranged("n", query.n, 1, 100_000)?.map_or(self.history.len(), |n| n as usize);
        let hex = |bytes: [u8; 4]| bytes.iter().map(|b| format!("{b:02X}")).collect::<String>();
        let entries: Vec<HistoryEntry> = self
            .history
            .iter()
            .skip(self.history.len().saturating_sub(n))
            .map(|&(pc, bytes)| HistoryEntry {
                pc,
                hex: hex(bytes),
                current_hex: hex(instruction_bytes(motherboard, pc)),
                label: self.symbols.describe(pc),
            })
            .collect();
        Ok(reply(&entries))
    }

    /// `GET /api/screenshot[?crop=][&live=][&full=]`, as AMSpiriT:
    /// - `crop=1` (default) the visible area (768x272), `crop=0` the whole
    ///   frame (1024x350, sync and borders included, the beam's coordinates);
    /// - `live=1` (default while paused) the frame being drawn, `live=0` the
    ///   last complete one;
    /// - `full=1` (default) the frame alone (black where the beam has not
    ///   been), `full=0` the frame being drawn over the previous one.
    ///
    /// `crop=0` and `live=1` need the monitor (the emulator's loop, not a
    /// bare `handle`).
    pub(super) fn screenshot(&self, request: &ApiRequest, monitor: Option<&dyn AnyMonitor>) -> ApiResult {
        let query: ScreenshotQuery = query_as(request)?;
        // (the raster as it is, a row a line: AMSpiriT's picture, which its clients place the beam in)
        self.screenshot_of(flag(query.crop, true), flag(query.live, self.paused), flag(query.full, true), false, monitor)
    }

    /// The picture of `GET /api/screenshot`. `shaped`: each line of the raster twice, for the
    /// picture to have the shape a monitor gives it (a pixel of the raster is half as wide as a
    /// line is high); the headers still tell of the raster, its lines counted once.
    pub(super) fn screenshot_of(&self, crop: bool, live: bool, alone: bool, shaped: bool, monitor: Option<&dyn AnyMonitor>) -> ApiResult {
        let no_frame = || {
            Ok(ApiResponse::json(
                503,
                json!({ "error": "no frame available" }),
            ))
        };

        let settled = if crop {
            self.last_frame.as_ref()
        } else {
            monitor.and_then(|monitor| monitor.full_frame())
        };
        let drawing = match (live, monitor) {
            (true, Some(monitor)) if crop => Some(monitor.image_in_progress()),
            (true, Some(monitor)) => monitor.full_frame_in_progress(),
            _ => None,
        };
        if !crop && monitor.and_then(|monitor| monitor.full_frame_in_progress()).is_none() {
            return Ok(ApiResponse::json(
                503,
                json!({ "error": "whole frames are not kept here (crop=0 needs the emulator's monitor)" }),
            ));
        }
        // Where the beam is in the returned picture: what is drawn so far.
        let (origin_x, origin_y) = match (crop, self.beam) {
            (true, Some(beam)) => (beam.crop_x, beam.crop_y as isize),
            _ => (0, 0),
        };
        let image = match drawing {
            Some(drawing) if alone || settled.is_none() => drawing.clone(),
            Some(drawing) => {
                let beam = self.beam.unwrap_or_default();
                composite(
                    drawing,
                    settled.unwrap(),
                    beam.line as isize - origin_y,
                    beam.x as isize - origin_x,
                )
            }
            None => match settled {
                Some(settled) => settled.clone(),
                None => return no_frame(),
            },
        };

        let mut png = std::io::Cursor::new(Vec::new());
        let (width, height) = image.dimensions();
        let image = if shaped { lines_twice(&image) } else { image };
        image::DynamicImage::ImageRgb8(image)
            .write_to(&mut png, image::ImageOutputFormat::Png)
            .map_err(|e| ApiError::new(format!("PNG encoding failed: {e}")))?;
        let mut headers = vec![
            ("X-Crop-W", width.to_string()),
            ("X-Crop-H", height.to_string()),
            ("X-Crop-X", origin_x.to_string()),
            ("X-Crop-Y", origin_y.to_string()),
        ];
        if let Some(beam) = self.beam {
            headers.push(("X-Beam-X", beam.x.to_string()));
            headers.push(("X-Beam-Y", beam.line.to_string()));
        }
        Ok(ApiResponse {
            status: 200,
            content_type: "image/png",
            body: png.into_inner(),
            headers: headers
                .into_iter()
                .map(|(name, value)| (name.to_owned(), value))
                .collect(),
        })
    }

    /// `POST /api/media?name=&drive=&crtc=`: the raw file as the body. A
    /// snapshot or a disc image is recognised by its content, a binary by
    /// its name (`.bin`/`.amsdos`): with an AMSDOS header it loads at the
    /// header's address, headerless it needs `name@LOAD[@ENTRY].bin` (hex).
    /// The CPU jumps only to an `@ENTRY` given in the name; the reply gives
    /// the header's entry otherwise. A snapshot's breakpoints and symbols are set.
    /// `crtc` is accepted for compatibility: the CRTC is always kept.
    pub(super) fn media(&mut self, request: &ApiRequest, motherboard: &mut Motherboard) -> ApiResult {
        let bytes = &request.body;
        if bytes.is_empty() {
            return Err(ApiError::new(
                "empty body: expected the raw media file bytes",
            ));
        }
        let query: MediaQuery = query_as(request)?;
        let name = query.name.as_deref().unwrap_or("");
        let drive = match ranged("drive", query.drive, 0, 1)? {
            None | Some(0) => bemu_chips::fdc::FdcDrive::A,
            _ => bemu_chips::fdc::FdcDrive::B,
        };
        let lower_name = name.to_ascii_lowercase();
        let mut loaded = MediaLoaded {
            ok: true,
            ..MediaLoaded::default()
        };
        if bytes.starts_with(b"MV - SNA") {
            let breakpoints =
                bemu_snapshot::snapshot::load_sna_bytes(motherboard, bytes).map_err(ApiError::new)?;
            for brk in &breakpoints.exec {
                self.add_exec_breakpoint(brk.address, motherboard);
            }
            for brk in &breakpoints.advanced {
                self.add_advanced_breakpoint(brk.clone(), motherboard);
            }
            self.add_symbols(&breakpoints.symbols);
            loaded.media = "sna".to_owned();
            loaded.breakpoints = Some(breakpoints.len() as u64);
            loaded.symbols = Some(breakpoints.symbols.len() as u64);
            if !breakpoints.ignored.is_empty() {
                loaded.warnings = Some(breakpoints.ignored.iter().map(ToString::to_string).collect());
            }
        } else if matches!(bytes.get(8..12), Some(b"AMS!" | b"CXME" | b"CRO "))
            || {
                // (its name, or its entry's in an archive)
                let (file, entry) = bemu_media::disc_image::split_disc_spec(bemu_base::roms::split_cro(name).0);
                [Some(file), entry]
                    .into_iter()
                    .flatten()
                    .any(|name| bemu_media::card_folder::has_extension(name, &["cpr", "xpr", "cro"]))
            }
        {
            // a CPC+ cartridge (a .cpr or an .xpr, recognised by its RIFF header, or named by ?name=; a zip
            // holding one by `games.zip#game.cpr`): the machine restarts to boot it
            // (the same rule as the `cartridge-insert` command of the menus)
            let (file, group) = bemu_base::roms::split_cro(name);
            let (path, entry) = bemu_media::disc_image::split_disc_spec(file);
            let (file, image) = bemu_chips::cartridge::unpacked(bytes, path, entry).map_err(ApiError::new)?;
            if Cro::is_cro(&image) {
                // the group `?name=games.cro#3` says: a cartridge or a set of ROMs, with its machine
                let groups = bemu_core::cro::to_choose(name, &image);
                if !groups.is_empty() {
                    let groups: String = groups.iter().map(|(number, what)| format!("\n#{number} {what}")).collect();
                    return Err(ApiError::new(format!("{file}: which of its groups (?name=set.cro#3)?{groups}")));
                }
                let cro = Cro::from_buffer(&image).map_err(ApiError::new)?;
                let put = bemu_core::cro::put(motherboard, &cro, group, bemu_core::cro::Machine::Best);
                put.map_err(ApiError::new)?;
                loaded.media = "cro".to_owned();
                return Ok(reply(&loaded));
            }
            if !motherboard.model().is_plus() {
                return Err(ApiError::new("a cartridge goes in a CPC+"));
            }
            let cartridge = bemu_chips::asic::Cartridge::from_bytes(&image, &file, None)
                .map_err(ApiError::new)?;
            // its labels and breakpoints (REMU, BRKC... chunks), as a snapshot's
            let breakpoints = bemu_snapshot::snapshot::breakpoints_of_cartridge(&cartridge);
            motherboard.insert_cartridge(Some(cartridge));
            motherboard.restart();
            for brk in &breakpoints.exec {
                self.add_exec_breakpoint(brk.address, motherboard);
            }
            for brk in &breakpoints.advanced {
                self.add_advanced_breakpoint(brk.clone(), motherboard);
            }
            self.add_symbols(&breakpoints.symbols);
            loaded.media = "cpr".to_owned();
            loaded.breakpoints = Some(breakpoints.len() as u64);
            loaded.symbols = Some(breakpoints.symbols.len() as u64);
            if !breakpoints.ignored.is_empty() {
                loaded.warnings = Some(breakpoints.ignored.iter().map(ToString::to_string).collect());
            }
        } else if bytes.starts_with(b"MV - CPC")
            || bytes.starts_with(b"EXTENDED CPC DSK")
            || bytes.starts_with(b"HXCPICFE")
            || bytes.starts_with(b"HXCHFEV3")
            || (bemu_media::disc_image::is_archive(bytes)
                && [".zip", ".7z", ".rar", ".gz", ".tgz"].iter().any(|ext| {
                    bemu_media::disc_image::split_disc_spec(name)
                        .0
                        .to_ascii_lowercase()
                        .ends_with(ext)
                }))
        {
            // a DSK, an HFE, or a zip archive holding one (`name` may be `games.zip#side b.dsk`)
            let (file, entry) = bemu_media::disc_image::split_disc_spec(name);
            let image =
                bemu_media::disc_image::load_disc_bytes(bytes, file, entry).map_err(ApiError::new)?;
            motherboard.insert_disc(drive, Some(image));
            loaded.media = "dsk".to_owned();
        } else if bemu_media::tape::Tape::is_tape(bytes) {
            let tape = bemu_media::tape::Tape::from_bytes(bytes).map_err(ApiError::new)?;
            if !tape.notes.is_empty() {
                loaded.warnings = Some(tape.notes.iter().map(ToString::to_string).collect());
            }
            motherboard.insert_tape(Some(tape));
            loaded.media = "cdt".to_owned();
        } else if lower_name.ends_with(".bin") || lower_name.ends_with(".amsdos") {
            let binary = parse_binary(name, bytes).map_err(|e| ApiError::field("name", e))?;
            motherboard.write_buffer(binary.load, binary.data);
            if let Some(entry) = binary.jump {
                motherboard.cpu_mut().reg16_mut(Reg16::Pc).set(entry);
            }
            loaded.media = "bin".to_owned();
            loaded.load = Some(binary.load);
            loaded.len = Some(binary.data.len() as u64);
            loaded.entry = binary.entry;
        } else {
            return Err(ApiError::new(
                "unsupported media: a .sna, .dsk, .cdt, .wav, .voc, .cpr, .xpr or .cro (recognised by its content), or a .bin/.amsdos named by ?name="
            ));
        }
        loaded.cmd_seq = self.command();
        Ok(reply(&loaded))
    }

    /// `POST /api/autorun`: what `--autorun` does, for a machine already up -
    /// the disc in drive A (its menu or loader, else its biggest file), else the
    /// tape, started as a user would once the machine is powered off and on.
    pub(super) fn autorun_request(&mut self, motherboard: &mut Motherboard) -> ApiResult {
        let text = match motherboard.fdc().image(bemu_chips::fdc::FdcDrive::A) {
            Some(disc) => bemu_basic::autorun::disc_command_on(disc, motherboard)
                .ok_or_else(|| ApiError::new("nothing to run on the disc in drive A"))?,
            None if motherboard.tape_deck().is_some() => {
                bemu_basic::autorun::tape_command(motherboard.has_disc_interface())
            }
            None => {
                return Err(ApiError::new(
                    "nothing to run: no disc in drive A, nor a tape in the deck",
                ))
            }
        };
        self.autorun(motherboard, &text);
        Ok(reply(&AutorunStarted {
            ok: true,
            cmd_seq: self.command(),
            typed: text,
        }))
    }

    /// `POST /api/drive`, through the commands of File > Drive A / B.
    pub(super) fn drive_command(
        &mut self,
        request: &ApiRequest,
        motherboard: &mut Motherboard,
    ) -> Result<ApiResponse, ApiError> {
        use bemu_chips::fdc::DriveKind;
        let command: DriveCommand = query_as(request)?;
        let drive = match ranged("drive", command.drive, 0, 1)? {
            None | Some(0) => "drive-a",
            _ => "drive-b",
        };
        if let Some(kind) = command.kind {
            let kind: DriveKind = kind
                .parse()
                .map_err(|e: String| ApiError::field("kind", e))?;
            let id = match kind {
                DriveKind::ThreeInch => format!("{drive}-original"),
                DriveKind::ThreeAndHalfInch => format!("{drive}-pc"),
                DriveKind::Gotek => format!("{drive}-gotek"),
            };
            self.run_command(&id, None, motherboard)?;
        }
        if flag(command.flip, false)
            && self
                .run_command(&format!("{drive}-flip-disc"), None, motherboard)
                .is_err()
        {
            return Err(ApiError::field(
                "flip",
                "only the disc of a 3\" drive with a disc in it can be turned over",
            ));
        }
        Ok(reply(&fdc_state(motherboard)))
    }

    /// Run the command `id` of the menus (see [`CommandRunner`]): the API and the menus do
    /// the same thing the same way.
    pub(super) fn run_command(
        &mut self,
        id: &str,
        arg: Option<CommandArg>,
        motherboard: &mut Motherboard,
    ) -> Result<(), ApiError> {
        self.run_command_told(id, arg, motherboard).map(|_| ())
    }

    /// The same, with what the command said. One the debugger cannot run (a host's: its speed,
    /// its sound, its recorders) is handed to the host when it takes it: run at its next turn.
    fn run_command_told(
        &mut self,
        id: &str,
        arg: Option<CommandArg>,
        motherboard: &mut Motherboard,
    ) -> Result<CommandRan, ApiError> {
        let Some(runner) = self.commands else {
            return Err(ApiError::new(format!("{id}: the commands of the menus are not available")));
        };
        if id == "exit" && self.in_tool_call() {
            return Err(ApiError::new("exit: not through this tool (the emulator is its user's to close)"));
        }
        match runner(self, motherboard, id, arg.clone()) {
            Ok(message) => Ok(CommandRan { id: id.to_owned(), message, handed: false }),
            Err(CommandFailure::Host) if self.hand_to_host(id, arg) => {
                Ok(CommandRan { id: id.to_owned(), message: None, handed: true })
            }
            Err(CommandFailure::Host) => Err(ApiError::new("not available here")),
            Err(CommandFailure::Failed(why)) => Err(ApiError::new(why)),
        }
    }

    /// `GET` (the form read) or `POST` (some of its fields set, together) `/api/machine` and
    /// `/api/expansions`.
    pub(super) fn form_request(&mut self, name: &str, request: &ApiRequest, motherboard: &mut Motherboard) -> ApiResult {
        let Some(forms) = self.forms else {
            return Err(ApiError::new("the commands of the menus are not available"));
        };
        // (not `body_as`: the fields are the form's, known where it is made)
        let set = if request.method == "POST" { Some(parse_body(&request.text())?) } else { None };
        match forms(self, motherboard, name, set.as_ref()) {
            Ok(form) => Ok(reply(&form)),
            Err(FormRefusal { field: Some(field), error }) => Err(ApiError::field(&field, error)),
            Err(FormRefusal { field: None, error }) => Err(ApiError::new(error)),
        }
    }

    /// `GET /api/command[?q=]`: the commands of the menus, the ones that hold `q`.
    pub(super) fn command_list(&self, request: &ApiRequest) -> ApiResult {
        let query: CommandQuery = query_as(request)?;
        let Some(lister) = self.command_list else {
            return Err(ApiError::new("the commands of the menus are not available"));
        };
        let words: Vec<String> = query.q.unwrap_or_default().split_whitespace().map(str::to_lowercase).collect();
        let commands = lister()
            .into_iter()
            .filter(|command| {
                let text = format!("{} {} {}", command.id, command.menu.join(" "), command.aim).to_lowercase();
                words.iter().all(|word| text.contains(word))
            })
            .collect();
        Ok(reply(&CommandList { commands, host: self.host_takes.is_some(), notes: self.record_notes.iter().cloned().collect() }))
    }

    /// `POST /api/command`: one command, or several in order; the first that fails ends them.
    pub(super) fn command_request(&mut self, request: &ApiRequest, motherboard: &mut Motherboard) -> Result<ApiResponse, ApiError> {
        // (not `body_as`: it looks for a field at any depth, and each command has an `id`)
        let set: RunCommands = serde_json::from_value(parse_body(&request.text())?).map_err(|e| ApiError::new(e.to_string()))?;
        let commands = match (set.id, set.commands) {
            (Some(id), None) => vec![OneCommand { id, arg: set.arg }],
            (None, Some(commands)) if set.arg.is_none() => commands,
            _ => return Err(ApiError::new("either id (with its arg), or commands: a list of {id, arg}")),
        };
        let mut results = Vec::new();
        for command in commands {
            let arg = match command.arg {
                None | Some(Value::Null) => Ok(None),
                Some(Value::String(text)) => Ok(Some(CommandArg::Text(text))),
                Some(Value::Number(number)) => match number.as_i64() {
                    Some(number) => Ok(Some(CommandArg::Number(number))),
                    None => Ok(Some(CommandArg::Text(number.to_string()))),
                },
                Some(_) => Err(ApiError::field("arg", "a text or a number")),
            };
            match arg.and_then(|arg| self.run_command_told(&command.id, arg, motherboard)) {
                Ok(ran) => results.push(ran),
                Err(refused) => {
                    // (what ran before it stays run: it is told)
                    let mut body = json!({ "error": format!("{}: {}", command.id, refused.error), "results": results });
                    if let Some(field) = refused.field {
                        body["field"] = json!(field);
                    }
                    return Ok(ApiResponse::json(400, body));
                }
            }
        }
        Ok(reply(&CommandResults { results }))
    }
}
