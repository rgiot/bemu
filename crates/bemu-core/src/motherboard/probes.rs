//! What a host watches on a board: the bus, the I/O writes, the syncs, the accesses, the PC.

use super::*;

/// A CRTC sync signal.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SyncKind {
    Vsync,
    Hsync,
}

/// A sync that did not start the standard time after the previous one ([`NOPS_PER_FRAME`] for a
/// VSYNC, [`NOPS_PER_LINE`] for an HSYNC), as [`Motherboard::take_irregular_syncs`] reports it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct IrregularSync {
    pub kind: SyncKind,
    /// NOPs since the previous one started.
    pub nops: usize,
}

/// When the CRTC's syncs last started, and the irregular ones not yet taken.
#[derive(Debug, Default, Clone)]
pub(super) struct SyncWatch {
    /// The VS and HS levels last seen.
    vsync: bool,
    hsync: bool,
    /// T-state counter when each last started.
    vsync_start: Option<usize>,
    hsync_start: Option<usize>,
    irregular: Vec<IrregularSync>,
}

impl SyncWatch {
    /// The CRTC's VS and HS pins now, at the T-state `now`.
    pub(super) fn update(&mut self, vsync: bool, hsync: bool, now: usize) {
        if vsync && !self.vsync {
            Self::started(&mut self.vsync_start, &mut self.irregular, SyncKind::Vsync, now);
        }
        if hsync && !self.hsync {
            Self::started(&mut self.hsync_start, &mut self.irregular, SyncKind::Hsync, now);
        }
        self.vsync = vsync;
        self.hsync = hsync;
    }

    fn started(
        start: &mut Option<usize>,
        irregular: &mut Vec<IrregularSync>,
        kind: SyncKind,
        now: usize,
    ) {
        let expected = match kind {
            SyncKind::Vsync => NOPS_PER_FRAME,
            SyncKind::Hsync => NOPS_PER_LINE,
        };
        // none before (or the counter restarted, at a reset): nothing to compare with
        if let Some(elapsed) = start.and_then(|start| now.checked_sub(start)) {
            let nops = (elapsed + 2) / 4;
            if nops != expected {
                irregular.push(IrregularSync { kind, nops });
            }
        }
        *start = Some(now);
    }
}

/// One access of the CPU to the memory or an IO port, as recorded by
/// [`Motherboard::watch_bus`]. Opcode fetches (M1 cycles) are not memory
/// reads here: a debugger watches data, and breaks on code with execution
/// breakpoints.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct BusAccess {
    pub kind: BusAccessKind,
    pub address: u16,
    pub value: u8,
    /// For a memory write: the byte of RAM it replaced (a ROM may be paged over it); for the
    /// other accesses, the value.
    pub previous: u8,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BusAccessKind {
    MemoryRead,
    MemoryWrite,
    IoRead,
    IoWrite,
}

impl<V: VideoChips> Board<V> {
    /// The trigger of [`Motherboard::on_pc`], when the instruction just executed ended on its
    /// address (the machine not replaying): taken, and counted as an edit of the host.
    pub(crate) fn due_pc_trigger(&mut self) -> Option<PcTrigger> {
        if self.replaying
            || !self.pc_trigger.as_ref().is_some_and(|(address, _)| *address == self.cpu.pc())
        {
            return None;
        }
        self.host_edits += 1;
        self.pc_trigger.take().map(|(_, action)| action)
    }

    /// Watch `address`: [`Self::pc_watch_hit`] tells whether an instruction there was reached since
    /// (`None`: no watch). One comparison per instruction while a watch is set: the typist waits so
    /// for the firmware to read the keyboard (see `Typist::when_waiting_for_a_key` in bemu-basic).
    pub fn watch_pc(&mut self, address: Option<u16>) {
        self.pc_watch = address.map(|address| (address, false));
    }

    /// Run `action` at the instruction boundary where the PC reaches `address`, once: the code
    /// of the firmware that waits for a key is in the mainline there, not in an interrupt, so
    /// a program can be started or a program put in memory. Replaces the previous trigger.
    pub fn on_pc(&mut self, address: u16, action: PcTrigger) {
        self.pc_trigger = Some((address, action));
    }

    /// The host changed what the machine is (a model, a ROM, a disc, a card, a reset).
    pub fn host_changed(&mut self) {
        self.host_changes += 1;
    }

    /// Which machine this is, and how many times the host changed it: a past kept of another
    /// identity is of another machine (see `bemu-rewind`).
    pub fn host_identity(&self) -> (u64, u64) {
        (self.host_id, self.host_changes + self.fdc.config_changes())
    }

    /// The host changed the machine's memory while it ran (a BASIC program put in): a
    /// checkpoint follows (see `bemu-rewind`).
    pub fn host_edited(&mut self) {
        self.host_edits += 1;
    }

    /// How many times the host changed the machine while it ran (a trigger on the PC).
    pub fn host_edits(&self) -> u64 {
        self.host_edits
    }

    /// Whether a trigger waits for the PC (see [`Self::on_pc`]).
    pub fn has_pc_trigger(&self) -> bool {
        self.pc_trigger.is_some()
    }

    /// The machine runs again what it ran (`true`): its writes to the host are left out.
    pub fn set_replaying(&mut self, replaying: bool) {
        self.replaying = replaying;
        if let Some(port) = &mut self.expansion_port {
            for device in port.devices_mut() {
                device.set_replaying(replaying);
            }
        }
        if let Some(device) = self.printer_port.as_mut().and_then(|port| port.device_mut()) {
            device.set_replaying(replaying);
        }
    }

    /// Run the trigger of [`Self::on_pc`] now (it did not fire: its address was never reached).
    pub(crate) fn take_pc_trigger(&mut self) -> Option<PcTrigger> {
        let (_, action) = self.pc_trigger.take()?;
        self.host_edits += 1;
        Some(action)
    }

    /// Whether the watched address was reached (see [`Self::watch_pc`]).
    pub fn pc_watch_hit(&self) -> bool {
        self.pc_watch.is_some_and(|(_, hit)| hit)
    }

    /// Record (`true`) or not (`false`, the default) the CPU's bus accesses
    /// for [`Self::take_bus_accesses`]. Watching does not change timing.
    pub fn watch_bus(&mut self, watch: bool) {
        self.bus_log = watch.then(Vec::new);
    }

    /// Record (`true`) or not (the default) the I/O writes alone, for [`Self::take_io_writes`]
    /// (a timing overlay): cheaper than [`Self::watch_bus`].
    pub fn watch_io_writes(&mut self, watch: bool) {
        self.io_writes = watch.then(Vec::new);
    }

    /// The I/O writes `(port, value)` since the last call (none when not watching).
    pub fn take_io_writes(&mut self) -> std::vec::IntoIter<(u16, u8)> {
        self.io_writes
            .as_mut()
            .map(std::mem::take)
            .unwrap_or_default()
            .into_iter()
    }

    /// Follow (`true`) or not (`false`, the default) when the CRTC's VSYNC and HSYNC start, for
    /// [`Self::take_irregular_syncs`]. Watching does not change timing; starting again forgets
    /// the syncs seen before.
    pub fn watch_syncs(&mut self, watch: bool) {
        self.sync_watch = watch.then(|| SyncWatch {
            vsync: self.video.crtc().get_pin(CrtcPin::VS),
            hsync: self.video.crtc().hsync(),
            ..SyncWatch::default()
        });
    }

    /// Whether the syncs are followed ([`Self::watch_syncs`]).
    pub fn watches_syncs(&self) -> bool {
        self.sync_watch.is_some()
    }

    /// The syncs that started an unusual time after the previous one of their kind, since the
    /// last call: a VSYNC not 312 lines (19968 NOPs) after the previous VSYNC, an HSYNC not 64
    /// NOPs after the previous HSYNC. Empty when not watching.
    pub fn take_irregular_syncs(&mut self) -> Vec<IrregularSync> {
        self.sync_watch
            .as_mut()
            .map(|watch| std::mem::take(&mut watch.irregular))
            .unwrap_or_default()
    }

    /// The accesses recorded since the last call (empty when not watching).
    pub fn take_bus_accesses(&mut self) -> Vec<BusAccess> {
        self.bus_log
            .as_mut()
            .map(std::mem::take)
            .unwrap_or_default()
    }

    /// Keep (`true`) or not (the default) the maps of the addresses the CPU uses, for
    /// [`Self::take_access_maps`]; they start empty, from now. Keeping them does not change timing.
    pub fn keep_access_maps(&mut self, keep: bool) {
        if keep != self.access_maps.is_some() {
            let now = self.t_state_counter().value();
            self.access_maps = keep.then(|| (now, AccessMaps::default()));
        }
    }

    pub fn keeps_access_maps(&self) -> bool {
        self.access_maps.is_some()
    }

    /// The maps of the addresses used since the T-state returned with them (none when not
    /// kept): they start again empty, from now.
    pub fn take_access_maps(&mut self) -> Option<(usize, AccessMaps)> {
        let now = self.t_state_counter().value();
        let (since, maps) = self.access_maps.as_mut()?;
        let taken = (*since, maps.clone());
        maps.clear();
        *since = now;
        Some(taken)
    }

    /// The maps start again empty, from now (the machine was put elsewhere in time).
    pub fn restart_access_maps(&mut self) {
        let now = self.t_state_counter().value();
        if let Some((since, maps)) = &mut self.access_maps {
            maps.clear();
            *since = now;
        }
    }

    #[inline]
    pub(super) fn log_bus(&mut self, kind: BusAccessKind, address: u16, value: u8) {
        if let Some((_, maps)) = &mut self.access_maps {
            maps.access(kind, address);
        }
        if let Some(log) = &mut self.bus_log {
            log.push(BusAccess {
                kind,
                address,
                value,
                previous: value,
            });
        }
    }

    /// A memory write, with the byte it replaced.
    pub(super) fn log_bus_write(&mut self, address: u16, value: u8, previous: u8) {
        if let Some((_, maps)) = &mut self.access_maps {
            maps.written.set(address);
        }
        if let Some(log) = &mut self.bus_log {
            log.push(BusAccess {
                kind: BusAccessKind::MemoryWrite,
                address,
                value,
                previous,
            });
        }
    }
}
