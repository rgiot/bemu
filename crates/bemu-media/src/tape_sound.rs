//! Tapes given as the sound of a cassette: WAV files, and Creative's VOC files.
//!
//! The CPC's cassette input is a comparator: it gives the side of the middle the sound is on. The
//! level of the tape changes here where the sound crosses its middle, the time of the crossing
//! worked out between two samples (at 22 kHz one lasts 45 us, a fifth of a fast loader's pulse).
//!
//! - The middle is the mean of the sound around each sample ([`CENTRE_SECONDS`]): a card's offset
//!   and a recorder's slow drift do not move the edges.
//! - The sound must go some way past the middle for the crossing to count, a share of its loudness
//!   at that moment ([`HYSTERESIS`], [`NOISE_FLOOR`]): the hiss between two blocks gives no pulse.

use super::{Reader, Signal, Tape, TapeBlock, UNITS_PER_US};

/// Half the stretch of sound the middle is the mean of.
const CENTRE_SECONDS: f64 = 0.005;
/// How far past the middle a crossing counts, as a share of the loudness of the moment...
const HYSTERESIS: f32 = 0.15;
/// ... and at least this share of the loudest sound of the recording.
const NOISE_FLOOR: f32 = 0.04;
/// How long the loudness takes to fall to a third once the sound stops.
const LOUDNESS_SECONDS: f64 = 0.02;
/// A level that lasts longer is a silence between two blocks.
const SILENCE_SECONDS: f64 = 0.25;
/// The longest recording read: a C120's two sides, at 96 kHz.
const MAX_SAMPLES: usize = 7200 * 96_000;

/// How a sample is written.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Format {
    U8,
    S16,
    S24,
    S32,
    F32,
    F64,
}

impl Format {
    fn bytes(self) -> usize {
        match self {
            Format::U8 => 1,
            Format::S16 => 2,
            Format::S24 => 3,
            Format::S32 | Format::F32 => 4,
            Format::F64 => 8,
        }
    }

    /// The sample at the start of `b`, -1 to 1.
    fn sample(self, b: &[u8]) -> f32 {
        let value = match self {
            Format::U8 => (f32::from(b[0]) - 128.0) / 128.0,
            Format::S16 => f32::from(i16::from_le_bytes([b[0], b[1]])) / 32768.0,
            Format::S24 => i32::from_le_bytes([0, b[0], b[1], b[2]]) as f32 / 2_147_483_648.0,
            Format::S32 => i32::from_le_bytes([b[0], b[1], b[2], b[3]]) as f32 / 2_147_483_648.0,
            Format::F32 => f32::from_le_bytes([b[0], b[1], b[2], b[3]]),
            Format::F64 => f64::from_le_bytes([b[0], b[1], b[2], b[3], b[4], b[5], b[6], b[7]]) as f32,
        };
        // a sample that is no number would silence everything after it
        if value.is_finite() {
            value.clamp(-8.0, 8.0)
        } else {
            0.0
        }
    }
}

/// A stretch of sound at one rate.
struct Sound<'a> {
    rate: u32,
    channels: usize,
    format: Format,
    bytes: std::borrow::Cow<'a, [u8]>,
}

impl Sound<'_> {
    fn frames(&self) -> usize {
        self.bytes.len() / (self.channels * self.format.bytes())
    }

    fn sample(&self, frame: usize, channel: usize) -> f32 {
        let size = self.format.bytes();
        let at = (frame * self.channels + channel) * size;
        self.format.sample(&self.bytes[at..at + size])
    }

    /// The channel with the most sound: a cassette recorded in stereo may have one side empty, or
    /// the two in opposite phase, which a mix would silence.
    fn loudest_channel(&self) -> usize {
        let step = (self.frames() / 200_000).max(1);
        let power = |channel: usize| {
            let (mut sum, mut squares, mut count) = (0f64, 0f64, 0f64);
            for frame in (0..self.frames()).step_by(step) {
                let value = f64::from(self.sample(frame, channel));
                sum += value;
                squares += value * value;
                count += 1.0;
            }
            squares / count - (sum / count).powi(2)
        };
        let mut best = (0, f64::MIN);
        for channel in 0..self.channels {
            let power = power(channel);
            // by a margin: of two alike, the first
            if power > best.1 * 1.05 + 1e-12 || channel == 0 {
                best = (channel, power);
            }
        }
        best.0
    }

    /// Adds the levels of this sound to `signal`.
    fn play(&self, signal: &mut Signal) {
        let frames = self.frames();
        if frames == 0 {
            return;
        }
        let channel = self.loudest_channel();
        let sample = |frame: usize| self.sample(frame, channel);
        let rate = f64::from(self.rate);
        let half = ((rate * CENTRE_SECONDS) as usize).max(1);
        // the sum of the samples around, kept as whole numbers: a sum of floats would drift
        let whole = |frame: usize| (sample(frame) * 1_048_576.0) as i64;
        // `each(frame, value)` with the sound around its middle
        let centred = |each: &mut dyn FnMut(usize, f32)| {
            let mut sum: i64 = (0..half.min(frames)).map(whole).sum();
            let mut count = half.min(frames) as i64;
            for frame in 0..frames {
                if frame + half < frames {
                    sum += whole(frame + half);
                    count += 1;
                }
                if frame > half {
                    sum -= whole(frame - half - 1);
                    count -= 1;
                }
                each(frame, sample(frame) - (sum as f64 / count as f64 / 1_048_576.0) as f32);
            }
        };
        let mut loudest = 0f32;
        centred(&mut |_, value| loudest = loudest.max(value.abs()));
        let floor = loudest * NOISE_FLOOR;
        let decay = (-1.0 / (rate * LOUDNESS_SECONDS)).exp() as f32;

        let units_per_frame = UNITS_PER_US as f64 * 1e6 / rate;
        let mut loudness = 0f32;
        let mut before = 0f32;
        // where the sound last crossed its middle, in frames
        let mut crossing = 0f64;
        // where the current level started, in units
        let mut start = 0u64;
        let mut first = true;
        centred(&mut |frame, value| {
            if frame > 0 && (value > 0.0) != (before > 0.0) {
                let between = f64::from(before / (before - value));
                crossing = (frame - 1) as f64 + between.clamp(0.0, 1.0);
            }
            before = value;
            loudness = (loudness * decay).max(value.abs());
            let past = value.abs() > floor.max(loudness * HYSTERESIS) && value != 0.0;
            if past && (value > 0.0) != signal.high {
                let at = (crossing * units_per_frame) as u64;
                // the sound before its first edge had the other level, whatever was held here
                if !(first && at == 0) {
                    signal.hold_long(at - start);
                }
                start = at;
                signal.high = value > 0.0;
            }
            first &= !past;
        });
        let end = (frames as f64 * units_per_frame) as u64;
        signal.hold_long(end - start);
    }
}

/// The tape these sounds are, one after the other.
fn tape(sounds: &[Sound], notes: Vec<String>) -> Result<Tape, String> {
    let mut signal = Signal::default();
    for sound in sounds {
        sound.play(&mut signal);
    }
    signal.blocks = blocks(&signal);
    if signal.blocks.is_empty() {
        return Err("a recording with no sound in it".to_owned());
    }
    Ok(Tape {
        segments: signal.segments,
        notes,
        blocks: signal.blocks,
        ..Tape::default()
    })
}

/// Where the sound starts again after a silence: the records of the tape. What is in them is not
/// known without decoding them, and each loader has its own way.
fn blocks(signal: &Signal) -> Vec<TapeBlock> {
    let seconds = |units: u64| units as f64 / (UNITS_PER_US as f64 * 1e6);
    let mut blocks: Vec<TapeBlock> = Vec::new();
    let mut at = 0u64;
    // the current record: its start, its edges
    let mut record: Option<(u64, usize)> = None;
    let mut close = |record: &mut Option<(u64, usize)>, end: u64| {
        // a click is not a record
        if let Some((start, _)) = record.take().filter(|(_, edges)| *edges >= 16) {
            blocks.push(TapeBlock {
                start_seconds: seconds(start),
                label: format!("sound of {:.1} s", seconds(end - start)),
            });
        }
    };
    for segment in &signal.segments {
        let super::Segment::Level { units, .. } = segment else {
            continue;
        };
        if seconds(u64::from(*units)) >= SILENCE_SECONDS {
            close(&mut record, at);
        } else {
            record.get_or_insert((at, 0)).1 += 1;
        }
        at += u64::from(*units);
    }
    close(&mut record, at);
    blocks
}

/// What a sound must be to be read.
fn check(rate: u32, channels: usize, frames: usize) -> Result<(), String> {
    if !(4_000..=1_000_000).contains(&rate) {
        return Err(format!("a recording at {rate} samples a second"));
    }
    if channels == 0 {
        return Err("a recording with no channel".to_owned());
    }
    if frames > MAX_SAMPLES {
        return Err("a recording longer than a cassette".to_owned());
    }
    Ok(())
}

pub(super) fn is_wav(bytes: &[u8]) -> bool {
    bytes.starts_with(b"RIFF") && bytes.get(8..12) == Some(b"WAVE")
}

pub(super) fn is_voc(bytes: &[u8]) -> bool {
    bytes.starts_with(b"Creative Voice File")
}

/// The tape recorded in a WAV file.
pub(super) fn from_wav(bytes: &[u8]) -> Result<Tape, String> {
    let mut at = 12;
    let mut format = None;
    while let Some(head) = bytes.get(at..at + 8) {
        let size = u32::from_le_bytes([head[4], head[5], head[6], head[7]]) as usize;
        let body = at + 8;
        // a file cut short, or written by a program that never came back to say the size
        let end = body.saturating_add(size).min(bytes.len());
        let chunk = &bytes[body..end];
        match &head[..4] {
            b"fmt " => {
                if chunk.len() < 16 {
                    return Err("a WAV file whose format is cut short".to_owned());
                }
                let word = |n: usize| u16::from_le_bytes([chunk[n], chunk[n + 1]]);
                let mut code = word(0);
                // WAVE_FORMAT_EXTENSIBLE: the code is the start of its GUID
                if code == 0xfffe && chunk.len() >= 26 {
                    code = word(24);
                }
                let samples = match (code, word(14)) {
                    (1, 8) => Format::U8,
                    (1, 16) => Format::S16,
                    (1, 24) => Format::S24,
                    (1, 32) => Format::S32,
                    (3, 32) => Format::F32,
                    (3, 64) => Format::F64,
                    (code, bits) => {
                        return Err(format!(
                            "a WAV file whose sound is compressed (format {code}, {bits} bits): save it as PCM"
                        ))
                    }
                };
                let rate = u32::from_le_bytes([chunk[4], chunk[5], chunk[6], chunk[7]]);
                format = Some((rate, usize::from(word(2)), samples));
            }
            b"data" => {
                let (rate, channels, format) = format.ok_or("a WAV file with no format before its sound")?;
                let chunk = if size == 0 { &bytes[body..] } else { chunk };
                let sound = Sound { rate, channels, format, bytes: chunk.into() };
                check(rate, channels, if channels == 0 { 0 } else { sound.frames() })?;
                return tape(&[sound], Vec::new());
            }
            _ => {}
        }
        // chunks start on even addresses
        at = end + (size & 1);
    }
    Err("a WAV file with no sound".to_owned())
}

/// The tape recorded in a VOC file.
pub(super) fn from_voc(bytes: &[u8]) -> Result<Tape, String> {
    let start = bytes.get(20..22).ok_or("a VOC file cut short")?;
    let mut reader = Reader { bytes, at: usize::from(u16::from_le_bytes([start[0], start[1]])) };
    let mut sounds: Vec<Sound> = Vec::new();
    let mut notes = Vec::new();
    // rate and channels a block 8 gives for the block 1 after it
    let mut extended: Option<(u32, usize)> = None;
    let mut repeat: Option<(usize, u16)> = None;
    let mut total = 0usize;
    let old_rate = |constant: u8| 1_000_000 / (256 - u32::from(constant));
    let format = |codec: u16| match codec {
        0 => Ok(Format::U8),
        4 => Ok(Format::S16),
        other => Err(format!("a VOC file whose sound is compressed (codec {other})")),
    };
    // a block: its type, then (but for the end's) the length of what follows, on 24 bits
    while let Ok(id) = reader.u8() {
        if id == 0 {
            break;
        }
        let length = reader.u24()?;
        // a file cut short gives what it has
        let data = reader.take(length.min(bytes.len() - reader.at))?;
        let need = |n: usize| data.get(..n).ok_or("a VOC block cut short");
        let sound = match id {
            1 => {
                let head = need(2)?;
                let (rate, channels) = extended.take().unwrap_or((old_rate(head[0]), 1));
                Some((rate, channels, format(u16::from(head[1]))?, std::borrow::Cow::Borrowed(&data[2..])))
            }
            2 => {
                let last = sounds.last().ok_or("a VOC file that goes on with no sound before")?;
                Some((last.rate, last.channels, last.format, data.into()))
            }
            3 => {
                let head = need(3)?;
                let frames = usize::from(u16::from_le_bytes([head[0], head[1]])) + 1;
                Some((old_rate(head[2]), 1, Format::U8, vec![128; frames].into()))
            }
            6 => {
                let head = need(2)?;
                repeat = Some((reader.at, u16::from_le_bytes([head[0], head[1]])));
                None
            }
            7 => {
                match repeat.take() {
                    Some((_, u16::MAX)) => notes.push("an endless repeat is played once".to_owned()),
                    // the count is the times it is played again
                    Some((back, count)) if count > 0 => {
                        repeat = Some((back, count - 1));
                        reader.at = back;
                    }
                    _ => {}
                }
                None
            }
            8 => {
                let head = need(4)?;
                let channels = usize::from(head[3]) + 1;
                let constant = u32::from(u16::from_le_bytes([head[0], head[1]]));
                extended = Some((256_000_000 / (channels as u32 * (65536 - constant)), channels));
                None
            }
            9 => {
                let head = need(12)?;
                let rate = u32::from_le_bytes([head[0], head[1], head[2], head[3]]);
                let codec = u16::from_le_bytes([head[6], head[7]]);
                Some((rate, usize::from(head[5]), format(codec)?, std::borrow::Cow::Borrowed(&data[12..])))
            }
            // a marker, a text
            _ => None,
        };
        let Some((rate, channels, format, data)) = sound else {
            // an empty repeat goes round without ever adding to the total
            total += 1;
            check(8000, 1, total)?;
            continue;
        };
        total += data.len().max(1);
        check(rate, channels, total)?;
        // one sound with the one before if it is the same: the middle is found across them
        match sounds.last_mut() {
            Some(last) if (last.rate, last.channels, last.format) == (rate, channels, format) => {
                last.bytes.to_mut().extend_from_slice(&data);
            }
            _ => sounds.push(Sound { rate, channels, format, bytes: data }),
        }
    }
    tape(&sounds, notes)
}

#[cfg(test)]
mod test {
    use super::super::{cdt_of_binary, Segment, TapeDeck, MOTOR_SPIN_UP_US};
    use super::*;

    /// A WAV file of 16 bits, `channels` interleaved in `samples`.
    fn wav(rate: u32, channels: u16, samples: &[i16]) -> Vec<u8> {
        let data: Vec<u8> = samples.iter().flat_map(|s| s.to_le_bytes()).collect();
        wav_of(1, 16, rate, channels, &data)
    }

    fn wav_of(code: u16, bits: u16, rate: u32, channels: u16, data: &[u8]) -> Vec<u8> {
        let mut file = b"RIFF\0\0\0\0WAVE".to_vec();
        // a chunk of an odd length first, as some programs leave their name
        file.extend_from_slice(b"LIST\x03\0\0\0abc\0fmt \x10\0\0\0");
        file.extend_from_slice(&code.to_le_bytes());
        file.extend_from_slice(&channels.to_le_bytes());
        file.extend_from_slice(&rate.to_le_bytes());
        let frame = channels * bits / 8;
        file.extend_from_slice(&(rate * u32::from(frame)).to_le_bytes());
        file.extend_from_slice(&frame.to_le_bytes());
        file.extend_from_slice(&bits.to_le_bytes());
        file.extend_from_slice(b"data");
        file.extend_from_slice(&(data.len() as u32).to_le_bytes());
        file.extend_from_slice(data);
        file
    }

    /// What a cassette recorder gives of `tape` at `rate`: the edges rounded, some hiss, an offset.
    fn recorded(tape: &Tape, rate: u32, volume: f32, offset: f32) -> Vec<i16> {
        let mut samples = Vec::new();
        let per_sample = UNITS_PER_US as f64 * 1e6 / f64::from(rate);
        let (mut end, mut level, mut filtered, mut noise) = (0f64, 0f32, 0f32, 1u32);
        let mut segments = tape.segments.iter();
        // the filter runs at 8 times the rate, so that an edge between two samples is there
        for step in 0u64.. {
            let at = step as f64 * per_sample / 8.0;
            while at >= end {
                match segments.next() {
                    Some(Segment::Level { high, units }) => {
                        end += f64::from(*units);
                        // a tape holds no level: a long one is silence
                        level = if *units > 70_000 { 0.0 } else if *high { 1.0 } else { -1.0 };
                    }
                    Some(Segment::Stop) => {}
                    None => return samples,
                }
            }
            filtered += (level - filtered) * (f64::from(6.28 * 6000.0) / (f64::from(rate) * 8.0)) as f32;
            if step % 8 == 0 {
                noise = noise.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
                let hiss = ((noise >> 16) as f32 / 32768.0 - 1.0) * 0.01;
                samples.push((((filtered + hiss) * volume + offset) * 32767.0) as i16);
            }
        }
        unreachable!()
    }

    /// The pulses of a tape, in us, the silences left out.
    fn pulses(tape: &Tape) -> Vec<f64> {
        tape.segments
            .iter()
            .filter_map(|segment| match segment {
                Segment::Level { units, .. } if *units < 70_000 => Some(f64::from(*units) / 7.0),
                _ => None,
            })
            .collect()
    }

    #[test]
    fn a_recorded_tape_gives_its_pulses_back() {
        let tape = Tape::from_cdt(&cdt_of_binary("GAME", 0x4000, 0x4000, &[0x5a; 300], 2000)).unwrap();
        let wanted = pulses(&tape);
        for (rate, volume, offset) in [(44_100, 0.8, 0.0), (22_050, 0.1, 0.3), (48_000, 0.5, -0.4)] {
            let samples = recorded(&tape, rate, volume, offset);
            let read = Tape::from_bytes(&wav(rate, 1, &samples)).unwrap();
            assert_eq!(read.blocks().len(), 2, "{rate} Hz: header and data: {:?}", read.blocks());
            assert!((read.duration_seconds() - tape.duration_seconds()).abs() < 0.001);
            let given = pulses(&read);
            assert!(given.len().abs_diff(wanted.len()) <= 4, "{rate} Hz: {} for {}", given.len(), wanted.len());
            // the pulses of the pilot and the bits: each a sixth of its length off at most
            let short = |list: &[f64]| list.iter().filter(|us| **us < 250.0).count();
            assert!(short(&given).abs_diff(short(&wanted)) <= 4, "{rate} Hz: {} short", short(&given));
        }
    }

    #[test]
    fn an_edge_is_found_between_two_samples() {
        // a 1000 Hz sine at 8 kHz: pulses of 500 us, 4 samples each, the edges off the samples
        let samples: Vec<i16> = (0..8000)
            .map(|i| ((f64::from(i) + 0.3) * std::f64::consts::TAU / 8.0).sin() * 20_000.0)
            .map(|value| value as i16)
            .collect();
        let tape = Tape::from_bytes(&wav(8000, 1, &samples)).unwrap();
        let pulses = pulses(&tape);
        assert!(pulses.len().abs_diff(2000) <= 2, "{}", pulses.len());
        assert!(pulses[100..1900].iter().all(|us| (us - 500.0).abs() < 2.0));
    }

    #[test]
    fn the_channel_with_the_sound_is_read_in_every_format() {
        let square = |i: usize| if i / 20 % 2 == 0 { 0.5f64 } else { -0.5 };
        let mut files = vec![
            ("u8", wav_of(1, 8, 44_100, 1, &(0..9000).map(|i| (square(i) * 100.0 + 128.0) as u8).collect::<Vec<_>>())),
            ("stereo", wav(44_100, 2, &(0..9000).flat_map(|i| [3, (square(i) * 30_000.0) as i16]).collect::<Vec<_>>())),
            (
                "opposite sides",
                wav(44_100, 2, &(0..9000).flat_map(|i| [1.0, -1.0].map(|s| (s * square(i) * 30_000.0) as i16)).collect::<Vec<_>>()),
            ),
        ];
        let int = |i: usize| ((square(i) * 2_000_000_000.0) as i32).to_le_bytes();
        files.push(("s24", wav_of(1, 24, 44_100, 1, &(0..9000).flat_map(|i| int(i)[1..].to_vec()).collect::<Vec<_>>())));
        files.push(("s32", wav_of(1, 32, 44_100, 1, &(0..9000).flat_map(int).collect::<Vec<_>>())));
        files.push(("f32", wav_of(3, 32, 44_100, 1, &(0..9000).flat_map(|i| (square(i) as f32).to_le_bytes()).collect::<Vec<_>>())));
        files.push(("f64", wav_of(3, 64, 44_100, 1, &(0..9000).flat_map(|i| square(i).to_le_bytes()).collect::<Vec<_>>())));
        for (name, file) in files {
            let tape = Tape::from_bytes(&file).unwrap_or_else(|e| panic!("{name}: {e}"));
            assert_eq!(pulses(&tape).len(), 450, "{name}");
        }
    }

    #[test]
    fn a_voc_file_is_its_blocks() {
        let square: Vec<u8> = (0..4000).map(|i| if i / 10 % 2 == 0 { 200 } else { 56 }).collect();
        let block = |id: u8, data: &[u8]| {
            let mut bytes = vec![id];
            bytes.extend_from_slice(&(data.len() as u32).to_le_bytes()[..3]);
            bytes.extend_from_slice(data);
            bytes
        };
        let mut file = b"Creative Voice File\x1a\x1a\0\x0a\x01\x29\x11".to_vec();
        // 20 kHz: 1000000 / (256 - 206)
        file.extend(block(1, &[&[206, 0], &square[..2000]].concat()));
        file.extend(block(2, &square[2000..]));
        // half a second of silence, then the sound again, played twice
        file.extend(block(3, &[&9999u16.to_le_bytes()[..], &[206]].concat()));
        file.extend(block(5, b"a text\0"));
        file.extend(block(6, &[1, 0]));
        file.extend(block(9, &[&20_000u32.to_le_bytes()[..], &[8, 1, 0, 0, 0, 0, 0, 0], &square].concat()));
        file.extend(block(7, &[]));
        file.push(0);
        let tape = Tape::from_bytes(&file).unwrap();
        assert!((tape.duration_seconds() - 1.1).abs() < 0.001, "{}", tape.duration_seconds());
        let starts: Vec<f64> = tape.blocks().iter().map(|block| block.start_seconds).collect();
        assert_eq!(starts.len(), 2, "{starts:?}");
        assert!((starts[1] - 0.7).abs() < 0.002, "{starts:?}");
        assert_eq!(pulses(&tape).len(), 1200 - 1, "the last pulse before the silence is one with it");
    }

    #[test]
    fn what_is_not_a_recording_is_refused_and_a_file_cut_short_is_read() {
        assert!(Tape::from_bytes(b"RIFF\0\0\0\0AMS!").is_err());
        assert!(Tape::from_bytes(b"RIFF\0\0\0\0WAVE").is_err());
        assert!(Tape::from_bytes(b"Creative Voice File\x1a").is_err());
        let error = Tape::from_bytes(&wav_of(85, 0, 44_100, 2, &[0; 400])).unwrap_err();
        assert!(error.contains("compressed"), "{error}");
        assert!(Tape::from_bytes(&wav(44_100, 1, &[0; 40_000])).unwrap_err().contains("no sound"));
        assert!(Tape::from_bytes(&wav(44_100, 0, &[0; 40])).is_err());
        assert!(Tape::from_bytes(&wav(0, 1, &[0; 40])).is_err());
        let samples: Vec<i16> = (0..9000).map(|i| if i / 20 % 2 == 0 { 9000 } else { -9000 }).collect();
        let whole = wav(44_100, 1, &samples);
        assert!(Tape::from_bytes(&whole[..whole.len() - 1001]).is_ok());
        // every length a file can be cut at, for both kinds
        for length in 0..200 {
            let _ = Tape::from_bytes(&whole[..length]);
        }
        // an empty repeat, 65534 times, nested in nothing
        let voc = b"Creative Voice File\x1a\x1a\0\x0a\x01\x29\x11\x06\x02\0\0\xfe\xff\x07\0\0\0\0";
        assert!(Tape::from_bytes(voc).is_err());
    }

    #[test]
    fn the_deck_plays_a_recording() {
        let samples: Vec<i16> = (0..44_100).map(|i| if i / 22 % 2 == 0 { 9000 } else { -9000 }).collect();
        let mut deck = TapeDeck::new(Tape::from_bytes(&wav(44_100, 1, &samples)).unwrap());
        let mut edges = 0;
        for _ in 0..MOTOR_SPIN_UP_US + 100_000 {
            let level = deck.level();
            deck.advance_us(true);
            edges += u32::from(deck.level() != level);
        }
        assert!((198..=202).contains(&edges), "{edges}");
    }
}
