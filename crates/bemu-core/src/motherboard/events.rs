//! What a debugger waits for on a board: each tick is looked at for the edges it asked for, and
//! those met are kept with their time, for it to take ([`Motherboard::watch_events`]).

use super::*;
use crate::video_out::BeamStarts;

/// Something the board sees happen, on one of its ticks.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(u8)]
pub enum BoardEvent {
    /// The monitor's beam starts a line (its x goes back to 0).
    Line,
    /// The monitor's beam starts a frame (its y goes back to 0).
    Frame,
    /// The CRTC starts a VSYNC.
    Vsync,
    /// The CRTC starts an HSYNC.
    Hsync,
    /// The Gate Array starts a pulse of the composite sync it sends to the monitor.
    Sync,
    /// An interrupt is asked for: /INT falls.
    Interrupt,
}

impl BoardEvent {
    pub const ALL: [BoardEvent; 6] = [
        BoardEvent::Line,
        BoardEvent::Frame,
        BoardEvent::Vsync,
        BoardEvent::Hsync,
        BoardEvent::Sync,
        BoardEvent::Interrupt,
    ];

    pub fn name(self) -> &'static str {
        match self {
            BoardEvent::Line => "line",
            BoardEvent::Frame => "frame",
            BoardEvent::Vsync => "vsync",
            BoardEvent::Hsync => "hsync",
            BoardEvent::Sync => "sync",
            BoardEvent::Interrupt => "interrupt",
        }
    }

    pub fn named(name: &str) -> Option<Self> {
        Self::ALL
            .into_iter()
            .find(|event| event.name().eq_ignore_ascii_case(name))
    }
}

/// A set of [`BoardEvent`]s.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct BoardEvents(u8);

impl BoardEvents {
    #[inline(always)]
    pub fn add(&mut self, event: BoardEvent) {
        self.0 |= 1 << event as u8;
    }

    #[inline(always)]
    pub fn has(self, event: BoardEvent) -> bool {
        self.0 & 1 << event as u8 != 0
    }

    #[inline(always)]
    pub fn is_empty(self) -> bool {
        self.0 == 0
    }
}

/// The levels the events are the edges of.
#[derive(Debug, Clone, Copy, Default)]
struct Levels {
    vsync: bool,
    hsync: bool,
    sync: bool,
    interrupt: bool,
}

/// The events asked for, and those met.
#[derive(Debug, Clone, Default)]
pub(super) struct EventWatch {
    wanted: BoardEvents,
    levels: Levels,
    /// With the T-state of each, in their order.
    met: Vec<(BoardEvent, usize)>,
}

impl EventWatch {
    #[inline(always)]
    pub(super) fn is_on(&self) -> bool {
        !self.wanted.is_empty()
    }

    #[inline]
    fn note(&mut self, event: BoardEvent, now: usize) {
        if self.wanted.has(event) {
            self.met.push((event, now));
        }
    }
}

impl<V: VideoChips> Board<V> {
    /// Look for `events` on each tick, for [`Self::take_events`]; for none, look for nothing. It
    /// does not change the timing, but the board is stepped on its ticks meanwhile.
    pub fn watch_events(&mut self, events: BoardEvents) {
        if self.probes.events.wanted != events {
            // (no edge is seen from the levels of long ago)
            self.probes.events = EventWatch {
                wanted: events,
                levels: self.levels(),
                met: Vec::new(),
            };
        }
    }

    /// The events looked for.
    pub fn watched_events(&self) -> BoardEvents {
        self.probes.events.wanted
    }

    /// Those met since the last call, in their order, each with the T-state it came at.
    pub fn take_events(&mut self) -> Vec<(BoardEvent, usize)> {
        std::mem::take(&mut self.probes.events.met)
    }

    fn levels(&self) -> Levels {
        let crtc = self.video.crtc();
        let Sync { hsync, vsync } = self.video.sync();
        Levels {
            vsync: crtc.get_pin(CrtcPin::VS),
            hsync: crtc.get_pin(CrtcPin::HS),
            // (one composite signal, active when exactly one of them is: ACCC 16.2.2)
            sync: hsync != vsync,
            interrupt: !self.cpu.get_pin(Z80Pin::Neg_INT),
        }
    }

    /// What the chips did on the tick just run.
    #[inline(never)]
    pub(super) fn note_events(&mut self) {
        let levels = self.levels();
        let now = self.t_state_counter.value();
        let watch = &mut self.probes.events;
        let before = std::mem::replace(&mut watch.levels, levels);
        // (the past run again is not the present: nothing happens)
        if self.probes.replaying {
            return;
        }
        for (event, before, after) in [
            (BoardEvent::Interrupt, before.interrupt, levels.interrupt),
            (BoardEvent::Hsync, before.hsync, levels.hsync),
            (BoardEvent::Vsync, before.vsync, levels.vsync),
            (BoardEvent::Sync, before.sync, levels.sync),
        ] {
            if after && !before {
                watch.note(event, now);
            }
        }
    }

    /// What the monitor's beam did with the tick just given to it.
    #[inline]
    pub(super) fn note_beam(&mut self, started: BeamStarts) {
        if self.probes.replaying {
            return;
        }
        let now = self.t_state_counter.value();
        if started.line {
            self.probes.events.note(BoardEvent::Line, now);
        }
        if started.frame {
            self.probes.events.note(BoardEvent::Frame, now);
        }
    }
}
