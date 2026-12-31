//! Cassette tapes: CDT files (the TZX format, used for the CPC under that name), recordings of
//! their sound (WAV, VOC: see [`sound`]) and the deck that plays them.
//!
//! A [`Tape`] is the signal of the file: the levels the deck's head reads and how long each
//! lasts, built once when the file is loaded. The [`TapeDeck`] plays it while its PLAY key is
//! down and the CPC's cassette motor (PPI port C, bit 4) runs; the level goes to PPI port B,
//! bit 7.
//!
//! Durations are kept in the file's own unit, the T-states of a 3.5 MHz ZX Spectrum, doubled so
//! that one CPC microsecond (3.5 of them) is a whole number: 7.

#[path = "tape_sound.rs"]
mod sound;

/// The extensions of the files [`Tape::from_bytes`] reads.
pub const EXTENSIONS: &[&str] = &["cdt", "tzx", "wav", "voc"];

/// One microsecond of the CPC, in [`Segment`] units (half T-states at 3.5 MHz).
const UNITS_PER_US: i64 = 7;
/// One millisecond, in [`Segment`] units.
const UNITS_PER_MS: u32 = 7000;

/// A stretch of the signal: a level held for a while, or where the tape stops by itself (a
/// "stop the tape" pause, the PLAY key pops up).
#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
enum Segment {
    Level { high: bool, units: u32 },
    Stop,
}

/// The signal of a tape, ready to be played.
#[derive(Clone, Debug, Default, serde::Serialize, serde::Deserialize)]
pub struct Tape {
    segments: Vec<Segment>,
    /// What was skipped (blocks this player does not know, ...).
    pub notes: Vec<String>,
    /// The blocks of data, in the order they are played.
    blocks: Vec<TapeBlock>,
    /// Where each [`MARK_EVERY`]th segment starts, in units (see [`Self::units_before`]).
    #[serde(skip)]
    marks: std::sync::OnceLock<Vec<u64>>,
}

/// The segments between two of a tape's marks: the most added up to know where one starts.
const MARK_EVERY: usize = 4096;

/// A block of data of a tape: where it starts and what it is.
#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct TapeBlock {
    /// Where its pilot tone starts, in seconds of tape.
    pub start_seconds: f64,
    /// What it holds: `GAME block 1` for a header of the firmware's format (its file name and
    /// block number), else its size (`data 2048 bytes`).
    pub label: String,
}

/// What a block of `data` is, for [`TapeBlock::label`]. A record of the firmware starts with a
/// synchronisation byte: &2C for a header, whose first 16 bytes are the file's name and the 17th
/// the block's number; &16 for the data that follows it.
fn block_label(data: &[u8]) -> String {
    if data.len() >= 18 && data[0] == 0x2c {
        let name: String = data[1..17]
            .iter()
            .take_while(|byte| **byte != 0)
            .map(|byte| char::from(*byte & 0x7f))
            .filter(|c| !c.is_control())
            .collect();
        let name = name.trim();
        let name = if name.is_empty() { "Unnamed file" } else { name };
        return format!("{name} block {}", data[17]);
    }
    format!("data {} bytes", data.len())
}

/// The most a tape is made of: some hours of data, far more than a cassette holds.
const MAX_SEGMENTS: usize = 32 << 20;

/// Builds the signal: each pulse inverts the level.
#[derive(Default)]
struct Signal {
    /// The pulses made, those of no length too.
    pulses: usize,
    segments: Vec<Segment>,
    high: bool,
    /// How long the signal is so far, in [`Segment`] units.
    length: u64,
    blocks: Vec<TapeBlock>,
}

impl Signal {
    fn pulse(&mut self, t_states: u32) {
        self.pulses += 1;
        self.high = !self.high;
        self.hold(t_states * 2);
    }

    /// The current level, for `units`.
    fn hold(&mut self, units: u32) {
        if units == 0 {
            return;
        }
        self.length += u64::from(units);
        match self.segments.last_mut() {
            Some(Segment::Level { high, units: last }) if *high == self.high => {
                *last = last.saturating_add(units)
            }
            _ => self.segments.push(Segment::Level {
                high: self.high,
                units,
            }),
        }
    }

    /// The current level, for a time that may be longer than a [`Segment`] says.
    fn hold_long(&mut self, mut units: u64) {
        while units > 0 {
            let part = units.min(u64::from(u32::MAX / 2)) as u32;
            self.hold(part);
            units -= u64::from(part);
        }
    }

    /// A block of `data` starts here.
    fn block(&mut self, data: &[u8]) {
        self.blocks.push(TapeBlock {
            start_seconds: self.length as f64 / (f64::from(UNITS_PER_MS) * 1000.0),
            label: block_label(data),
        });
    }

    fn data(&mut self, data: &[u8], used_bits: u8, zero: u32, one: u32) {
        for (i, byte) in data.iter().enumerate() {
            let bits = if i + 1 == data.len() {
                used_bits.clamp(1, 8)
            } else {
                8
            };
            for bit in 0..bits {
                let length = if byte & (0x80 >> bit) != 0 { one } else { zero };
                self.pulse(length);
                self.pulse(length);
            }
        }
    }

    /// A block's pause, as the TZX specification has it: an edge ends the block's last pulse
    /// (a pulse lasts until the next edge: without it, a loader measuring that pulse waits for
    /// an edge only the next block brings, and after the tape's last block none comes), the
    /// level it gives held for a millisecond, then low.
    fn pause(&mut self, ms: u16) {
        if ms == 0 {
            return;
        }
        self.high = !self.high;
        self.hold(UNITS_PER_MS);
        self.high = false;
        self.hold((u32::from(ms) - 1) * UNITS_PER_MS);
    }
}

/// Reads the blocks of a file.
struct Reader<'a> {
    bytes: &'a [u8],
    at: usize,
}

impl<'a> Reader<'a> {
    fn take(&mut self, n: usize) -> Result<&'a [u8], String> {
        let slice = self
            .bytes
            .get(self.at..self.at + n)
            .ok_or_else(|| format!("the file ends inside a block (at {:#x})", self.at))?;
        self.at += n;
        Ok(slice)
    }

    fn u8(&mut self) -> Result<u8, String> {
        Ok(self.take(1)?[0])
    }

    fn u16(&mut self) -> Result<u16, String> {
        let b = self.take(2)?;
        Ok(u16::from_le_bytes([b[0], b[1]]))
    }

    fn u24(&mut self) -> Result<usize, String> {
        let b = self.take(3)?;
        Ok(usize::from(b[0]) | usize::from(b[1]) << 8 | usize::from(b[2]) << 16)
    }

    fn u32(&mut self) -> Result<usize, String> {
        let b = self.take(4)?;
        Ok(u32::from_le_bytes([b[0], b[1], b[2], b[3]]) as usize)
    }
}

impl Tape {
    /// The tape of a file: a CDT, or a recording of a cassette's sound (WAV or VOC), told by its
    /// first bytes.
    pub fn from_bytes(bytes: &[u8]) -> Result<Self, String> {
        if sound::is_wav(bytes) {
            sound::from_wav(bytes)
        } else if sound::is_voc(bytes) {
            sound::from_voc(bytes)
        } else {
            Self::from_cdt(bytes)
        }
    }

    /// Whether `bytes` start as a tape does.
    pub fn is_tape(bytes: &[u8]) -> bool {
        bytes.starts_with(b"ZXTape!") || sound::is_wav(bytes) || sound::is_voc(bytes)
    }

    /// The tape of a CDT (or TZX) file.
    pub fn from_cdt(bytes: &[u8]) -> Result<Self, String> {
        if bytes.len() < 10 || &bytes[..8] != b"ZXTape!\x1a" {
            return Err("not a CDT file (no \"ZXTape!\" header)".to_owned());
        }
        let mut reader = Reader { bytes, at: 10 };
        // the blocks, by where they start (for the loops)
        let mut signal = Signal::default();
        let mut notes = Vec::new();
        let mut loop_start: Option<(usize, u16)> = None;
        while reader.at < bytes.len() {
            // (a loop around a tone is a few bytes for hours of tape)
            if signal.segments.len() > MAX_SEGMENTS || signal.pulses > 2 * MAX_SEGMENTS {
                return Err("the tape is too long (a loop of its blocks?)".to_owned());
            }
            let id = reader.u8()?;
            match id {
                0x10 => {
                    let pause = reader.u16()?;
                    let length = usize::from(reader.u16()?);
                    let data = reader.take(length)?;
                    let pilots = if data.first().is_some_and(|flag| *flag < 0x80) {
                        8063
                    } else {
                        3223
                    };
                    signal.block(data);
                    for _ in 0..pilots {
                        signal.pulse(2168);
                    }
                    signal.pulse(667);
                    signal.pulse(735);
                    signal.data(data, 8, 855, 1710);
                    signal.pause(pause);
                }
                0x11 => {
                    let pilot = u32::from(reader.u16()?);
                    let sync = (u32::from(reader.u16()?), u32::from(reader.u16()?));
                    let (zero, one) = (u32::from(reader.u16()?), u32::from(reader.u16()?));
                    let pilots = reader.u16()?;
                    let used_bits = reader.u8()?;
                    let pause = reader.u16()?;
                    let length = reader.u24()?;
                    let data = reader.take(length)?;
                    signal.block(data);
                    for _ in 0..pilots {
                        signal.pulse(pilot);
                    }
                    signal.pulse(sync.0);
                    signal.pulse(sync.1);
                    signal.data(data, used_bits, zero, one);
                    signal.pause(pause);
                }
                0x12 => {
                    let length = u32::from(reader.u16()?);
                    for _ in 0..reader.u16()? {
                        signal.pulse(length);
                    }
                }
                0x13 => {
                    for _ in 0..reader.u8()? {
                        let length = u32::from(reader.u16()?);
                        signal.pulse(length);
                    }
                }
                0x14 => {
                    let (zero, one) = (u32::from(reader.u16()?), u32::from(reader.u16()?));
                    let used_bits = reader.u8()?;
                    let pause = reader.u16()?;
                    let length = reader.u24()?;
                    let data = reader.take(length)?;
                    signal.block(data);
                    signal.data(data, used_bits, zero, one);
                    signal.pause(pause);
                }
                0x15 => {
                    let per_sample = u32::from(reader.u16()?) * 2;
                    let pause = reader.u16()?;
                    let used_bits = reader.u8()?;
                    let length = reader.u24()?;
                    let data = reader.take(length)?;
                    for (i, byte) in data.iter().enumerate() {
                        let bits = if i + 1 == data.len() {
                            used_bits.clamp(1, 8)
                        } else {
                            8
                        };
                        for bit in 0..bits {
                            signal.high = byte & (0x80 >> bit) != 0;
                            signal.hold(per_sample);
                        }
                    }
                    signal.pause(pause);
                }
                0x20 => match reader.u16()? {
                    0 => signal.segments.push(Segment::Stop),
                    ms => signal.pause(ms),
                },
                0x21 => {
                    let length = usize::from(reader.u8()?);
                    reader.take(length)?;
                }
                0x22 | 0x25 | 0x27 => {
                    if id == 0x25 {
                        if let Some((start, count)) = loop_start.take() {
                            if count > 1 {
                                // play the loop's blocks again, one time fewer
                                loop_start = Some((start, count - 1));
                                reader.at = start;
                            }
                        }
                    }
                }
                0x24 => {
                    let count = reader.u16()?;
                    loop_start = Some((reader.at, count));
                }
                0x23 => {
                    reader.u16()?;
                    notes.push("a jump block (0x23) is ignored".to_owned());
                }
                0x26 => {
                    let calls = usize::from(reader.u16()?);
                    reader.take(calls * 2)?;
                    notes.push("a call sequence (0x26) is ignored".to_owned());
                }
                0x28 | 0x32 => {
                    let length = usize::from(reader.u16()?);
                    reader.take(length)?;
                }
                0x2a => {
                    let length = reader.u32()?;
                    reader.take(length)?;
                }
                0x2b => {
                    let length = reader.u32()?;
                    let data = reader.take(length)?;
                    signal.high = data.first().is_some_and(|level| *level != 0);
                }
                0x30 => {
                    let length = usize::from(reader.u8()?);
                    reader.take(length)?;
                }
                0x31 => {
                    reader.u8()?;
                    let length = usize::from(reader.u8()?);
                    reader.take(length)?;
                }
                0x33 => {
                    let entries = usize::from(reader.u8()?);
                    reader.take(entries * 3)?;
                }
                0x35 => {
                    reader.take(16)?;
                    let length = reader.u32()?;
                    reader.take(length)?;
                }
                0x5a => {
                    reader.take(9)?;
                }
                0x18 | 0x19 => {
                    // CSW recording, generalised data: skipped (rare on the CPC)
                    let length = reader.u32()?;
                    reader.take(length)?;
                    notes.push(format!("a block {id:#04x} is not played"));
                }
                other => {
                    // TZX 1.10+: every unknown block starts with its length
                    let length = reader.u32()?;
                    reader.take(length)?;
                    notes.push(format!("an unknown block {other:#04x} is skipped"));
                }
            }
        }
        Ok(Tape {
            segments: signal.segments,
            notes,
            blocks: signal.blocks,
            ..Tape::default()
        })
    }

    /// Its blocks of data, in the order they are played.
    pub fn blocks(&self) -> &[TapeBlock] {
        &self.blocks
    }

    /// How long the whole tape plays, in seconds.
    pub fn duration_seconds(&self) -> f64 {
        self.units_before(self.segments.len()) as f64 / (UNITS_PER_MS as f64 * 1000.0)
    }

    /// Where the segment `index` starts (the last one ends, past it), in units. The windows ask it
    /// at each picture, of tapes of millions of segments.
    fn units_before(&self, index: usize) -> u64 {
        let units = |segments: &[Segment]| -> u64 {
            segments
                .iter()
                .map(|segment| match segment {
                    Segment::Level { units, .. } => u64::from(*units),
                    Segment::Stop => 0,
                })
                .sum()
        };
        let index = index.min(self.segments.len());
        let marks = self.marks.get_or_init(|| {
            let mut at = 0;
            let starts = self.segments.chunks(MARK_EVERY).map(|segments| {
                at += units(segments);
                at
            });
            std::iter::once(0).chain(starts).collect()
        });
        let mark = index / MARK_EVERY;
        marks[mark] + units(&self.segments[mark * MARK_EVERY..index])
    }
}

/// A CDT holding `data` as the CPC firmware writes a binary file on tape (as 2CDT converts
/// one): 2K blocks, each a header record then a data record, at `baud` (1000 or 2000 for the
/// firmware's own speeds), each record after 3 s of blank tape. `RUN"` loads it at `load` and
/// calls `entry`.
pub fn cdt_of_binary(name: &str, load: u16, entry: u16, data: &[u8], baud: u32) -> Vec<u8> {
    // a zero bit is two pulses of `zero` T-states (at 3.5 MHz), a one two of twice that
    let zero = (3_500_000 / (baud * 3)) as u16;
    let one = zero * 2;
    let mut cdt = b"ZXTape!\x1a\x01\x14".to_vec();
    // blank tape first, for the motor's spin-up
    cdt.extend_from_slice(&[0x20, 0xb8, 0x0b]);
    let record = |cdt: &mut Vec<u8>, sync: u8, payload: &[u8]| {
        let mut bytes = vec![sync];
        for segment in payload.chunks(256) {
            let mut segment = segment.to_vec();
            segment.resize(256, 0);
            let crc = !crate::hfe::crc16(&segment);
            bytes.extend_from_slice(&segment);
            bytes.extend_from_slice(&crc.to_be_bytes());
        }
        bytes.extend_from_slice(&[0xff; 4]); // trailer
        cdt.push(0x11);
        for value in [one, zero, zero, zero, one, 4096] {
            cdt.extend_from_slice(&value.to_le_bytes());
        }
        cdt.push(8);
        // blank tape after each record: the firmware stops the motor after one and spins it up
        // for 2.5 s before reading the next
        cdt.extend_from_slice(&3000u16.to_le_bytes());
        cdt.extend_from_slice(&(bytes.len() as u32).to_le_bytes()[..3]);
        cdt.extend_from_slice(&bytes);
    };
    let blocks: Vec<&[u8]> = if data.is_empty() {
        vec![&[]]
    } else {
        data.chunks(2048).collect()
    };
    for (i, block) in blocks.iter().enumerate() {
        let mut header = [0u8; 64];
        for (slot, byte) in header.iter_mut().zip(name.bytes().take(16)) {
            *slot = byte.to_ascii_uppercase();
        }
        header[16] = i as u8 + 1;
        header[17] = u8::from(i + 1 == blocks.len()) * 0xff;
        header[18] = 2; // binary
        header[19..21].copy_from_slice(&(block.len() as u16).to_le_bytes());
        header[21..23].copy_from_slice(&(load.wrapping_add(i as u16 * 2048)).to_le_bytes());
        header[23] = u8::from(i == 0) * 0xff;
        header[24..26].copy_from_slice(&(data.len() as u16).to_le_bytes());
        header[26..28].copy_from_slice(&entry.to_le_bytes());
        record(&mut cdt, 0x2c, &header);
        record(&mut cdt, 0x16, block);
    }
    cdt
}

/// The cassette recorder: what the CPC writes on its cassette port (PPI port C, bit 5) while its
/// motor runs (port C, bit 4), sampled every 2 µs (7 T-states of the CDT's 3.5 MHz clock). The
/// tape only moves with the motor: what is recorded is one stream, written by [`Self::to_cdt`]
/// as direct recording blocks (0x15) - what a firmware `SAVE` records, at any speed, whatever
/// the encoding.
#[derive(Clone, Debug, Default)]
pub struct TapeRecorder {
    /// The samples, 8 a byte, the first in bit 7.
    bytes: Vec<u8>,
    samples: usize,
    /// Every other microsecond is sampled.
    odd: bool,
}

/// T-states (at 3.5 MHz) of a sample: 2 µs.
const RECORDED_SAMPLE_T_STATES: u16 = 7;

impl TapeRecorder {
    /// One microsecond: the motor `motor`, the cassette output at `level`.
    #[inline]
    pub fn advance_us(&mut self, motor: bool, level: bool) {
        if !motor {
            return;
        }
        self.odd = !self.odd;
        if self.odd {
            return;
        }
        if self.samples.is_multiple_of(8) {
            self.bytes.push(0);
        }
        if level {
            *self.bytes.last_mut().unwrap() |= 0x80 >> (self.samples % 8);
        }
        self.samples += 1;
    }

    /// Seconds of tape recorded (while the motor ran).
    pub fn seconds(&self) -> f64 {
        self.samples as f64 * 2e-6
    }

    /// The recording as a CDT, a second of blank tape after it.
    pub fn to_cdt(&self) -> Vec<u8> {
        let mut cdt = b"ZXTape!\x1a\x01\x14".to_vec();
        // a block's length is 24 bits: a long recording takes several
        const BLOCK: usize = 0xff_ffff;
        let blocks = self.bytes.len().div_ceil(BLOCK);
        for (i, chunk) in self.bytes.chunks(BLOCK).enumerate() {
            let last = i + 1 == blocks;
            let used = if last && !self.samples.is_multiple_of(8) {
                self.samples % 8
            } else {
                8
            };
            cdt.push(0x15);
            cdt.extend_from_slice(&RECORDED_SAMPLE_T_STATES.to_le_bytes());
            cdt.extend_from_slice(&(if last { 1000u16 } else { 0 }).to_le_bytes());
            cdt.push(used as u8);
            cdt.extend_from_slice(&(chunk.len() as u32).to_le_bytes()[..3]);
            cdt.extend_from_slice(chunk);
        }
        cdt
    }
}

/// Where a deck's head is on its tape: what a saved machine keeps of the deck (the tape itself is
/// the media's).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct TapeHead {
    pub index: usize,
    pub remaining: i64,
    pub high: bool,
    pub playing: bool,
    /// Microseconds the motor has run since its relay closed (to [`MOTOR_SPIN_UP_US`]).
    pub spun: u32,
    /// Microseconds since the relay opened, the tape still running on (to [`MOTOR_COAST_US`]).
    pub coasting: u32,
}

/// How long the deck's motor takes, once the CPC closes its relay, to move the tape: it stays
/// still until then. The 464's firmware starts the motor, then waits some 2.6 s before it
/// listens (the motor up to speed, ROM &2A72); a tape with a short silence before its first
/// block (Sugarlumps: 0.75 s, the header gone by 2.1 s) needs more than 1.1 s here to load.
pub const MOTOR_SPIN_UP_US: u32 = 1_500_000;

/// How long the tape runs on once the relay opens: a motor and its capstan do not stop at once
/// (the firmware's keyboard scan lets the relay go for a few microseconds every 20 ms).
pub const MOTOR_COAST_US: u32 = 2_000;

/// The cassette deck: a tape, its position, and whether PLAY is down.
#[derive(Clone, Debug, Default)]
pub struct TapeDeck {
    tape: Tape,
    /// The segment under the head.
    index: usize,
    /// What remains of it, in [`Segment`] units.
    remaining: i64,
    high: bool,
    playing: bool,
    /// See [`TapeHead::spun`].
    spun: u32,
    /// See [`TapeHead::coasting`].
    coasting: u32,
}

impl TapeDeck {
    /// `tape` inserted, rewound, PLAY down.
    pub fn new(tape: Tape) -> Self {
        let mut deck = Self {
            tape,
            playing: true,
            ..Self::default()
        };
        deck.rewind();
        deck
    }

    pub fn tape(&self) -> &Tape {
        &self.tape
    }

    /// Where the head is.
    pub fn head(&self) -> TapeHead {
        TapeHead {
            index: self.index,
            remaining: self.remaining,
            high: self.high,
            playing: self.playing,
            spun: self.spun,
            coasting: self.coasting,
        }
    }

    /// The head back where [`Self::head`] said.
    pub fn set_head(&mut self, head: TapeHead) {
        self.index = head.index;
        self.remaining = head.remaining;
        self.high = head.high;
        self.playing = head.playing;
        self.spun = head.spun;
        self.coasting = head.coasting;
    }

    /// PLAY down (`true`) or STOP.
    pub fn set_playing(&mut self, playing: bool) {
        self.playing = playing;
    }

    /// Whether PLAY is down (a stop block or the tape's end pops it up).
    pub fn playing(&self) -> bool {
        self.playing
    }

    pub fn rewind(&mut self) {
        self.index = 0;
        self.remaining = 0;
        self.high = false;
        self.enter_segment();
    }

    /// Where the head is, in seconds of tape from the start.
    pub fn position_seconds(&self) -> f64 {
        let before = self.tape.units_before(self.index);
        let current = match self.tape.segments.get(self.index) {
            Some(Segment::Level { units, .. }) => i64::from(*units) - self.remaining,
            _ => 0,
        };
        (before as i64 + current) as f64 / (f64::from(UNITS_PER_MS) * 1000.0)
    }

    /// The head moved to `seconds` of tape from the start (wound there with the deck's fast
    /// forward or rewind): PLAY stays as it is, unless the tape's end is reached.
    pub fn seek_seconds(&mut self, seconds: f64) {
        let target = (seconds.max(0.0) * f64::from(UNITS_PER_MS) * 1000.0) as i64;
        let mut start = 0i64;
        for (index, segment) in self.tape.segments.iter().enumerate() {
            if let Segment::Level { high, units } = *segment {
                let end = start + i64::from(units);
                if end > target {
                    self.index = index;
                    self.remaining = end - target;
                    self.high = high;
                    return;
                }
                start = end;
            }
        }
        self.index = self.tape.segments.len();
        self.remaining = 0;
        self.playing = false;
    }

    /// The block under the head: its number from 0, the last that starts at or before the head
    /// (`None` before the first, and for a tape with no block of data).
    pub fn block(&self) -> Option<usize> {
        // winding stops a fraction of a millisecond short of a block's start
        let at = self.position_seconds() + 0.002;
        self.tape.blocks.iter().rposition(|block| block.start_seconds <= at)
    }

    /// Wind to the start of the next block (`forward`), or back to the start of the block under
    /// the head, or of the one before when the head is within a second of it (as a player's
    /// "previous" key). Returns the block reached, `None` when there is none that way.
    pub fn seek_block(&mut self, forward: bool) -> Option<usize> {
        let at = self.position_seconds();
        let blocks = &self.tape.blocks;
        let target = if forward {
            blocks.iter().position(|block| block.start_seconds > at + 0.002)?
        } else {
            blocks.iter().rposition(|block| block.start_seconds < at - 1.0).or((!blocks.is_empty()).then_some(0))?
        };
        let start = blocks[target].start_seconds;
        self.seek_seconds(start);
        Some(target)
    }

    /// Whether the head is past the tape's end.
    pub fn at_end(&self) -> bool {
        self.index >= self.tape.segments.len()
    }

    /// The level the head reads.
    pub fn level(&self) -> bool {
        self.high
    }

    /// Whether the tape is moving under the head: PLAY down, and the motor up to speed (or
    /// coasting).
    pub fn running(&self) -> bool {
        self.playing && self.spun >= MOTOR_SPIN_UP_US
    }

    /// One microsecond with the motor's relay `motor` (closed: `true`): the motor spins up, then
    /// the tape moves if PLAY is down; the relay opened, the tape stops a moment later.
    #[inline]
    pub fn advance_us(&mut self, motor: bool) {
        if motor {
            self.coasting = 0;
        } else if self.spun == 0 {
            return;
        } else {
            // the relay open: the motor runs on a moment (a drop shorter than that goes unseen)
            self.coasting += 1;
            if self.coasting >= MOTOR_COAST_US {
                self.spun = 0;
                self.coasting = 0;
                return;
            }
        }
        if self.spun < MOTOR_SPIN_UP_US {
            self.spun += 1;
            return;
        }
        if !self.playing {
            return;
        }
        self.remaining -= UNITS_PER_US;
        while self.remaining <= 0 && self.playing {
            self.index += 1;
            self.enter_segment();
        }
    }

    /// Take the segment under the head.
    fn enter_segment(&mut self) {
        match self.tape.segments.get(self.index) {
            Some(Segment::Level { high, units }) => {
                self.high = *high;
                self.remaining += i64::from(*units);
            }
            Some(Segment::Stop) => {
                // PLAY pops up; the next PLAY goes on after the stop
                self.playing = false;
                self.remaining = 0;
            }
            None => {
                self.playing = false;
                self.remaining = 0;
            }
        }
    }
}

#[cfg(test)]
mod test {
    use super::*;

    /// A few bytes that say hours of tape: refused, not unrolled into memory.
    #[test]
    fn a_loop_without_end_is_refused() {
        // 65535 times a tone of 65535 pulses
        let blocks = [0x24, 0xff, 0xff, 0x12, 0x01, 0x00, 0xff, 0xff, 0x25];
        let bytes = [&b"ZXTape!\x1a\x01\x14"[..], &blocks].concat();
        assert!(Tape::from_cdt(&bytes).is_err_and(|e| e.contains("too long")));
        // pulses of no length make no tape, but take the time
        let blocks = [0x24, 0xff, 0xff, 0x12, 0x00, 0x00, 0xff, 0xff, 0x25];
        let bytes = [&b"ZXTape!\x1a\x01\x14"[..], &blocks].concat();
        assert!(Tape::from_cdt(&bytes).is_err_and(|e| e.contains("too long")));
    }

    /// Where a segment starts, whatever the marks.
    #[test]
    fn the_segments_are_where_their_lengths_say() {
        for nb in [0, 1, MARK_EVERY - 1, MARK_EVERY, 2 * MARK_EVERY + 7] {
            let segments = (0..nb).map(|i| match i % 5 {
                0 => Segment::Stop,
                _ => Segment::Level { high: i % 2 == 0, units: i as u32 },
            });
            let tape = Tape { segments: segments.collect(), ..Tape::default() };
            let mut at = 0;
            for index in 0..=nb {
                assert_eq!(tape.units_before(index), at, "{index} of {nb}");
                at += if index % 5 == 0 { 0 } else { index as u64 };
            }
            assert_eq!(tape.units_before(nb + 1), tape.units_before(nb));
        }
    }

    /// The motor started and up to speed: the tape has not moved yet.
    fn spin_up(deck: &mut TapeDeck) {
        let at = deck.position_seconds();
        for _ in 0..MOTOR_SPIN_UP_US {
            deck.advance_us(true);
        }
        assert_eq!(deck.position_seconds(), at, "still while the motor spins up");
    }

    #[test]
    fn the_motor_spins_up_then_coasts() {
        // a 10 s tone
        let mut blocks = vec![0x12];
        blocks.extend_from_slice(&35000u16.to_le_bytes());
        blocks.extend_from_slice(&1000u16.to_le_bytes());
        let mut deck = TapeDeck::new(Tape::from_cdt(&cdt(&blocks)).unwrap());
        // the relay let go for a few microseconds every 20 ms (the firmware's keyboard scan sets
        // the PPI's mode, which clears port C): the motor does not notice
        let relay = |deck: &mut TapeDeck, us: u32| {
            for t in 0..us {
                deck.advance_us(t % 20_000 >= 12);
            }
        };
        relay(&mut deck, MOTOR_SPIN_UP_US);
        assert_eq!(deck.position_seconds(), 0.0);
        assert!(!deck.running());
        relay(&mut deck, 100_000);
        assert!(deck.running());
        assert!((deck.position_seconds() - 0.1).abs() < 1e-3, "{}", deck.position_seconds());
        // the relay open: the tape runs on, then stops
        let at = deck.position_seconds();
        for _ in 0..MOTOR_COAST_US + 10 {
            deck.advance_us(false);
        }
        assert!(!deck.running());
        let moved = deck.position_seconds() - at;
        assert!((moved - f64::from(MOTOR_COAST_US) / 1e6).abs() < 1e-5, "{moved}");
        // closed again: from a standstill
        deck.advance_us(true);
        assert!(!deck.running());
    }

    fn cdt(blocks: &[u8]) -> Vec<u8> {
        let mut bytes = b"ZXTape!\x1a\x01\x14".to_vec();
        bytes.extend_from_slice(blocks);
        bytes
    }

    #[test]
    fn a_turbo_block_is_its_pulses() {
        // pilot 1000 x2, syncs 300/400, zero 500, one 1000, one byte 0b1000_0000 (1 bit used)
        let mut block = vec![0x11];
        for value in [1000u16, 300, 400, 500, 1000, 2] {
            block.extend_from_slice(&value.to_le_bytes());
        }
        block.push(1); // used bits
        block.extend_from_slice(&0u16.to_le_bytes()); // pause
        block.extend_from_slice(&[1, 0, 0, 0x80]);
        let tape = Tape::from_cdt(&cdt(&block)).unwrap();
        let levels: Vec<_> = tape
            .segments
            .iter()
            .map(|s| match s {
                Segment::Level { high, units } => (*high, *units / 2),
                Segment::Stop => panic!(),
            })
            .collect();
        assert_eq!(
            levels,
            vec![
                (true, 1000),
                (false, 1000),
                (true, 300),
                (false, 400),
                (true, 1000),
                (false, 1000)
            ]
        );
    }

    #[test]
    fn a_recording_plays_back_what_was_written() {
        let mut recorder = TapeRecorder::default();
        // the motor off: nothing recorded
        recorder.advance_us(false, true);
        // a square wave of 100 µs, 10 periods
        for us in 0..1000 {
            recorder.advance_us(true, us / 50 % 2 == 1);
        }
        recorder.advance_us(false, false);
        assert!((recorder.seconds() - 0.001).abs() < 1e-9);
        let mut deck = TapeDeck::new(Tape::from_cdt(&recorder.to_cdt()).unwrap());
        spin_up(&mut deck);
        let mut levels = Vec::new();
        for _ in 0..1000 {
            deck.advance_us(true);
            levels.push(deck.level());
        }
        let edges = levels.windows(2).filter(|w| w[0] != w[1]).count();
        assert!((18..=20).contains(&edges), "{edges} edges");
    }

    #[test]
    fn the_deck_moves_only_with_the_motor_and_stops_at_a_stop_block() {
        // a 35000 T-state tone (10 ms), stop, another
        let mut blocks = vec![0x12];
        blocks.extend_from_slice(&35000u16.to_le_bytes());
        blocks.extend_from_slice(&1u16.to_le_bytes());
        blocks.extend_from_slice(&[0x20, 0, 0]);
        blocks.extend_from_slice(&[0x12]);
        blocks.extend_from_slice(&35000u16.to_le_bytes());
        blocks.extend_from_slice(&1u16.to_le_bytes());
        let mut deck = TapeDeck::new(Tape::from_cdt(&cdt(&blocks)).unwrap());
        assert!(deck.level());
        for _ in 0..20_000 {
            deck.advance_us(false);
        }
        assert_eq!(deck.position_seconds(), 0.0);
        spin_up(&mut deck);
        for _ in 0..10_000 {
            deck.advance_us(true);
        }
        assert!(!deck.playing(), "stopped by the stop block");
        deck.set_playing(true);
        deck.advance_us(true);
        assert!(!deck.level(), "the second tone's level");
        assert!(
            (deck.position_seconds() - 0.010001).abs() < 1e-6,
            "{}",
            deck.position_seconds()
        );
        for _ in 0..10_000 {
            deck.advance_us(true);
        }
        assert!(deck.at_end() && !deck.playing());
    }

    #[test]
    fn the_head_is_wound_to_a_position() {
        // two 10 ms tones (high, then low) with a stop between them
        let mut blocks = vec![0x12];
        blocks.extend_from_slice(&35000u16.to_le_bytes());
        blocks.extend_from_slice(&1u16.to_le_bytes());
        blocks.extend_from_slice(&[0x20, 0, 0]);
        blocks.extend_from_slice(&[0x12]);
        blocks.extend_from_slice(&35000u16.to_le_bytes());
        blocks.extend_from_slice(&1u16.to_le_bytes());
        let mut deck = TapeDeck::new(Tape::from_cdt(&cdt(&blocks)).unwrap());
        deck.seek_seconds(0.015);
        assert!((deck.position_seconds() - 0.015).abs() < 1e-6);
        assert!(!deck.level() && deck.playing(), "in the second tone, PLAY still down");
        // what remains of the second tone, and the tape's end
        spin_up(&mut deck);
        for _ in 0..5_000 {
            deck.advance_us(true);
        }
        assert!(deck.at_end() && !deck.playing());
        deck.seek_seconds(0.004);
        assert!(deck.level() && (deck.position_seconds() - 0.004).abs() < 1e-6);
        deck.seek_seconds(-1.0);
        assert_eq!(deck.position_seconds(), 0.0);
        deck.seek_seconds(1.0);
        assert!(deck.at_end() && !deck.playing(), "past the end");
        assert!((deck.position_seconds() - 0.020).abs() < 1e-6);
    }

    #[test]
    fn loops_repeat_their_blocks() {
        let mut blocks = vec![0x24, 3, 0, 0x13, 1];
        blocks.extend_from_slice(&100u16.to_le_bytes());
        blocks.push(0x25);
        let tape = Tape::from_cdt(&cdt(&blocks)).unwrap();
        assert_eq!(tape.segments.len(), 3);
    }

    #[test]
    fn not_a_cdt() {
        assert!(Tape::from_cdt(b"MV - SNA").is_err());
    }

    /// A tape knows its blocks: a file of the firmware's format gives a header and its data for
    /// each 2K, named; the deck says which is under the head and winds from one to the next.
    #[test]
    fn a_tape_lists_its_blocks_and_the_deck_winds_between_them() {
        let cdt = cdt_of_binary("GAME", 0x4000, 0x4000, &[0x55; 3000], 1000);
        let tape = Tape::from_cdt(&cdt).unwrap();
        let labels: Vec<&str> = tape.blocks().iter().map(|block| block.label.as_str()).collect();
        assert_eq!(labels.len(), 4, "{labels:?}");
        assert_eq!(labels[0], "GAME block 1");
        assert_eq!(labels[2], "GAME block 2");
        assert!(labels[1].starts_with("data "), "{labels:?}");
        let starts: Vec<f64> = tape.blocks().iter().map(|block| block.start_seconds).collect();
        assert!(starts.windows(2).all(|pair| pair[0] < pair[1]), "{starts:?}");
        let mut deck = TapeDeck::new(tape);
        // blank tape first
        assert_eq!(deck.block(), None);
        assert_eq!(deck.seek_block(true), Some(0));
        assert_eq!(deck.seek_block(true), Some(1));
        assert!((deck.position_seconds() - starts[1]).abs() < 0.001);
        assert_eq!(deck.block(), Some(1));
        assert_eq!(deck.seek_block(true), Some(2));
        // well inside a block: back to its start; at its start: to the one before
        deck.seek_seconds(starts[2] + 2.0);
        assert_eq!(deck.seek_block(false), Some(2));
        assert_eq!(deck.seek_block(false), Some(1));
        deck.seek_seconds(starts[3] + 0.5);
        assert_eq!(deck.seek_block(true), None);
    }
}
