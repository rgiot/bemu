//! What is played on the keyboard and the joysticks, recorded and played again: the machine as it
//! was at the start (a snapshot), then the lines of the keyboard's matrix each time they change.
//! The mice, the light guns and the joysticks of a MultiPlay are not in it, nor the discs.

use bemu_core::motherboard::Motherboard;
use bemu_input::keyboard::NB_LINES;

const MAGIC: &[u8] = b"bemu input 1\n";

type Lines = [u8; NB_LINES];

/// The T-states since the start, and the lines from then on.
type Change = (u64, Lines);

#[derive(Clone, Debug, Default)]
pub enum InputLog {
    #[default]
    Idle,
    Recording {
        /// Where it goes once stopped.
        to: crate::commands::Arg,
        sna: Vec<u8>,
        start: usize,
        changes: Vec<Change>,
    },
    Replaying { start: usize, changes: Vec<Change>, next: usize },
}

/// The machine as `sna` has it: a recording and its replay both start from that.
fn put(mb: &mut Motherboard, sna: &[u8]) -> Result<usize, String> {
    bemu_snapshot::snapshot::load_sna_bytes(mb, sna).map_err(|e| e.to_string())?;
    Ok(mb.t_state_counter().value())
}

fn since(mb: &Motherboard, start: usize) -> u64 {
    mb.t_state_counter().value().saturating_sub(start) as u64
}

impl InputLog {
    pub fn record(mb: &mut Motherboard, to: crate::commands::Arg) -> Result<Self, String> {
        let sna = bemu_snapshot::snapshot::save_sna_bytes_version(mb, 3).map_err(|e| e.to_string())?;
        let start = put(mb, &sna)?;
        Ok(Self::Recording { to, sna, start, changes: Vec::new() })
    }

    pub fn replay(mb: &mut Motherboard, file: &[u8]) -> Result<Self, String> {
        let (sna, changes) = parse(file).ok_or("not a recording of bemu's inputs")?;
        let start = put(mb, sna)?;
        Ok(Self::Replaying { start, changes, next: 0 })
    }

    pub fn is_recording(&self) -> bool {
        matches!(self, Self::Recording { .. })
    }

    pub fn is_replaying(&self) -> bool {
        matches!(self, Self::Replaying { .. })
    }

    /// Before each frame, the host's keys being down: they are noted, or the recording's take
    /// their place.
    pub fn frame(&mut self, mb: &mut Motherboard) {
        match self {
            Self::Idle => {}
            Self::Recording { start, changes, .. } => {
                let lines = mb.keyboard().lines();
                if changes.last().is_none_or(|(_, last)| *last != lines) {
                    changes.push((since(mb, *start), lines));
                }
            }
            Self::Replaying { start, changes, next } => {
                let now = since(mb, *start);
                while changes.get(*next).is_some_and(|(at, _)| *at <= now) {
                    *next += 1;
                }
                if let Some((_, lines)) = next.checked_sub(1).and_then(|last| changes.get(last)) {
                    mb.keyboard_mut().set_lines(*lines);
                }
                // the last change is the end
                if *next == changes.len() {
                    *self = Self::Idle;
                }
            }
        }
    }

    /// The recording, over: its file.
    pub fn stop(&mut self, mb: &Motherboard) -> Option<(crate::commands::Arg, Vec<u8>)> {
        let Self::Recording { to, sna, start, mut changes } = std::mem::take(self) else {
            return None;
        };
        changes.push((since(mb, start), mb.keyboard().lines()));
        let mut file = MAGIC.to_vec();
        file.extend((sna.len() as u32).to_le_bytes());
        file.extend(sna);
        for (at, lines) in changes {
            file.extend(at.to_le_bytes());
            file.extend(lines);
        }
        Some((to, file))
    }
}

fn parse(file: &[u8]) -> Option<(&[u8], Vec<Change>)> {
    let rest = file.strip_prefix(MAGIC)?;
    let (length, rest) = rest.split_first_chunk::<4>()?;
    let (sna, rest) = rest.split_at_checked(u32::from_le_bytes(*length) as usize)?;
    let changes = rest.chunks(8 + NB_LINES);
    let changes: Option<Vec<Change>> = changes
        .map(|change| {
            let (at, lines) = change.split_first_chunk::<8>()?;
            Some((u64::from_le_bytes(*at), lines.try_into().ok()?))
        })
        .collect();
    Some((sna, changes.filter(|changes| !changes.is_empty())?))
}

#[cfg(test)]
mod test {
    use super::*;
    use bemu_input::keyboard::CpcKey;

    /// A key held some frames, played again on another machine: the same RAM.
    #[test]
    fn a_recording_plays_the_same() {
        let mut mb = Motherboard::default();
        crate::frame::run_unseen(&mut mb, 4_000_000);
        let mut log = InputLog::record(&mut mb, crate::commands::Arg::Text(String::new())).unwrap();
        let play = |mb: &mut Motherboard, log: &mut InputLog, held: bool| {
            for frame in 0..60 {
                if held {
                    mb.keyboard_mut().set_pressed(CpcKey::A, (20..26).contains(&frame));
                }
                log.frame(mb);
                crate::frame::run_unseen(mb, 80_000);
            }
        };
        play(&mut mb, &mut log, true);
        let (_, file) = log.stop(&mb).unwrap();
        let mut again = Motherboard::default();
        let mut replay = InputLog::replay(&mut again, &file).unwrap();
        play(&mut again, &mut replay, false);
        assert!(mb.ram_banks() == again.ram_banks());
        // no key: another RAM
        let mut idle = Motherboard::default();
        put(&mut idle, parse(&file).unwrap().0).unwrap();
        play(&mut idle, &mut InputLog::Idle, false);
        assert!(mb.ram_banks() != idle.ram_banks(), "the key was seen");
        assert!(InputLog::replay(&mut idle, b"no").is_err());
    }
}
