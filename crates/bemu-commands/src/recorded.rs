//! What the sounds recorded on a real CPC share (its disc drive's, its keyboard's).

/// The samples a second of the recordings.
pub(crate) const RATE: f64 = 44_100.0;

/// The sounds of `file` with the kind of each: a byte for the kind, one for the take, two bytes 0, how many
/// samples it has (32 bits), then they, 16 bits, mono, little-endian. None empty, nothing after them.
pub(crate) fn sounds(mut file: &[u8]) -> Option<Vec<(u8, Vec<f32>)>> {
    let mut sounds = Vec::new();
    while let Some((&[kind, _, _, _, a, b, c, d], rest)) = file.split_first_chunk::<8>() {
        let bytes = (u32::from_le_bytes([a, b, c, d]) as usize).checked_mul(2)?;
        let (samples, rest) = rest.split_at_checked(bytes).filter(|_| bytes > 0)?;
        sounds.push((kind, samples.chunks_exact(2).map(|s| f32::from(i16::from_le_bytes([s[0], s[1]])) / 32_768.0).collect()));
        file = rest;
    }
    file.is_empty().then_some(sounds)
}

/// `sound` at `at`, between two samples of it.
pub(crate) fn at(sound: &[f32], at: f64) -> f32 {
    let index = at as usize;
    let of = |index: usize| sound.get(index).copied().unwrap_or(0.0);
    of(index) + (of(index + 1) - of(index)) * at.fract() as f32
}
