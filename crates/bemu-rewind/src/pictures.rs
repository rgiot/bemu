//! The pictures of the past: what the monitor showed, kept small, for the timeline bar.
//!
//! A picture is the frame the monitor drew, as it drew it: nothing is made again from the
//! machine's state, so a demo's CRTC tricks and rasters are in it as they were seen. It is
//! scaled down ([`PICTURE_WIDTH`] × [`PICTURE_HEIGHT`], the mean of each 4 × 2), its colours
//! indexed and packed (lz4), within [`PICTURES_BUDGET`]; one is kept every [`RECENT_EVERY`] T-states in the last
//! [`RECENT_T_STATES`](crate::RECENT_T_STATES), every [`SPARSE_EVERY`] before (as the RAM).
//! They go with the past: to a branch and back, and the oldest with the oldest checkpoints.

use std::collections::BTreeMap;

use crate::{Timeline, FRAME_T_STATES, SECOND_T_STATES};

/// A picture's size: a quarter of the monitor's width, half its height.
pub const PICTURE_WIDTH: usize = 192;
pub const PICTURE_HEIGHT: usize = 136;

/// In the recent past, a picture every 5 frames (a tenth of a second).
const RECENT_EVERY: usize = 5 * FRAME_T_STATES;
/// Before, a picture a second.
const SPARSE_EVERY: usize = SECOND_T_STATES;

/// The memory the pictures may take (within the past's): the oldest go beyond.
const PICTURES_BUDGET: usize = 32 << 20;

/// A picture kept: its RGB pixels, packed.
#[derive(Clone)]
pub(crate) struct Picture {
    bytes: Vec<u8>,
}

/// The pictures of a timeline, by the T-state of their frame's end.
#[derive(Clone, Default)]
pub(crate) struct Pictures {
    kept: BTreeMap<usize, Picture>,
    /// What they take.
    bytes: usize,
    /// The pictures up to this T-state were thinned.
    thinned_until: usize,
}

impl Pictures {
    pub(crate) fn bytes(&self) -> usize {
        self.bytes
    }

    pub(crate) fn clear(&mut self) {
        *self = Self::default();
    }

    /// Those from `t_state` on, taken out (a branch's).
    pub(crate) fn split_off(&mut self, t_state: usize) -> Pictures {
        let kept = self.kept.split_off(&t_state);
        let bytes = kept.values().map(|p| p.bytes.len()).sum();
        self.bytes -= bytes;
        // (what comes in their place is to be thinned in turn)
        let thinned_until = self.thinned_until;
        self.thinned_until = thinned_until.min(t_state);
        Pictures {
            kept,
            bytes,
            thinned_until,
        }
    }

    /// Those of `other` (after these) added.
    pub(crate) fn append(&mut self, mut other: Pictures) {
        self.bytes += other.bytes;
        self.kept.append(&mut other.kept);
    }

    /// The pictures before `t_state` forgotten (the oldest past): what that freed.
    pub(crate) fn forget_before(&mut self, t_state: usize) -> usize {
        let kept = self.kept.split_off(&t_state);
        let freed: usize = self.kept.values().map(|p| p.bytes.len()).sum();
        self.kept = kept;
        self.bytes -= freed;
        freed
    }

    /// Keep one a [`SPARSE_EVERY`] at most before `cutoff`: what that freed.
    fn thin(&mut self, cutoff: usize) -> usize {
        if cutoff <= self.thinned_until {
            return 0;
        }
        let mut last: Option<usize> = self.kept.range(..self.thinned_until).next_back().map(|(&t, _)| t);
        let gone: Vec<usize> = self
            .kept
            .range(self.thinned_until..cutoff)
            .filter_map(|(&t, _)| match last {
                Some(before) if t - before < SPARSE_EVERY => Some(t),
                _ => {
                    last = Some(t);
                    None
                }
            })
            .collect();
        let mut freed = 0;
        for t in gone {
            if let Some(picture) = self.kept.remove(&t) {
                freed += picture.bytes.len();
            }
        }
        self.bytes -= freed;
        self.thinned_until = cutoff;
        freed
    }
}

/// `rgb` (`width` × `height`, 3 bytes a pixel) scaled down to a picture: each of its pixels the
/// mean of the block it covers (4 × 2 of the monitor's). One pixel taken from each block kept
/// one column in four of a mode 2 text and half the lines: a text came out as noise, nothing
/// like the screen. A mean of the few colours of a block is still one of a few values, so the
/// colours pack as before for most screens (`encode` keeps the pixels as they are beyond 256).
fn scale_down(rgb: &[u8], width: usize, height: usize) -> Vec<u8> {
    let mut out = vec![0u8; PICTURE_WIDTH * PICTURE_HEIGHT * 3];
    if width == 0 || height == 0 || rgb.len() < width * height * 3 {
        return out;
    }
    for y in 0..PICTURE_HEIGHT {
        let rows = (y * height / PICTURE_HEIGHT)..((y + 1) * height / PICTURE_HEIGHT).clamp(y * height / PICTURE_HEIGHT + 1, height);
        for x in 0..PICTURE_WIDTH {
            let first = x * width / PICTURE_WIDTH;
            let columns = first..((x + 1) * width / PICTURE_WIDTH).clamp(first + 1, width);
            let mut sum = [0usize; 3];
            for row in rows.clone() {
                for column in columns.clone() {
                    let from = (row * width + column) * 3;
                    for (total, &value) in sum.iter_mut().zip(&rgb[from..from + 3]) {
                        *total += usize::from(value);
                    }
                }
            }
            let count = rows.len() * columns.len();
            let to = (y * PICTURE_WIDTH + x) * 3;
            for (pixel, total) in out[to..to + 3].iter_mut().zip(sum) {
                *pixel = ((total + count / 2) / count) as u8;
            }
        }
    }
    out
}

/// A picture's pixels packed: with 256 colours at most (a CPC shows 27), a byte a pixel and
/// the colours (`1`, the count less one, the colours, the indices); else the same once their
/// colours are brought down to 256.
fn encode(pixels: &[u8]) -> Vec<u8> {
    let mut colours: Vec<[u8; 3]> = Vec::new();
    let mut indices = Vec::with_capacity(pixels.len() / 3);
    for pixel in pixels.chunks_exact(3) {
        let pixel = [pixel[0], pixel[1], pixel[2]];
        let index = match colours.iter().position(|&c| c == pixel) {
            Some(index) => index,
            None if colours.len() < 256 => {
                colours.push(pixel);
                colours.len() - 1
            }
            None => {
                // more than 256 colours (the means of a busy screen): 8 levels of red and of
                // green, 4 of blue, which is 256 colours at most and a byte a pixel again
                let level = |value: u8, levels: u16| {
                    let step = (u16::from(value) * (levels - 1) + 127) / 255;
                    (step * 255 / (levels - 1)) as u8
                };
                let fewer: Vec<u8> = pixels
                    .chunks_exact(3)
                    .flat_map(|pixel| [level(pixel[0], 8), level(pixel[1], 8), level(pixel[2], 4)])
                    .collect();
                return encode(&fewer);
            }
        };
        indices.push(index as u8);
    }
    let mut packed = vec![1, colours.len().saturating_sub(1) as u8];
    packed.extend(colours.iter().flatten());
    packed.extend(indices);
    lz4_flex::compress_prepend_size(&packed)
}

/// The pixels of [`encode`].
fn decode(bytes: &[u8]) -> Vec<u8> {
    let packed = crate::unpack(bytes);
    match packed.split_first() {
        Some((1, rest)) => {
            let count = usize::from(rest[0]) + 1;
            let (colours, indices) = rest[1..].split_at(count * 3);
            indices
                .iter()
                .flat_map(|&i| colours[usize::from(i) * 3..usize::from(i) * 3 + 3].iter().copied())
                .collect()
        }
        Some((_, raw)) => raw.to_vec(),
        None => Vec::new(),
    }
}

impl Timeline {
    /// The monitor showed a frame (`rgb`, `width` × `height`, 3 bytes a pixel) ending at
    /// `t_state`: kept when the last picture is far enough.
    pub fn keep_picture(&mut self, t_state: usize, rgb: &[u8], width: usize, height: usize) {
        if self.is_empty() || self.oldest_t_state().is_some_and(|oldest| t_state < oldest) {
            return;
        }
        let last = self.pictures.kept.range(..=t_state).next_back().map(|(&t, _)| t);
        if last.is_some_and(|last| t_state - last < RECENT_EVERY) {
            return;
        }
        // a picture of a run in the past replaces the one of the future it leaves there
        let bytes = encode(&scale_down(rgb, width, height));
        let added = bytes.len();
        if let Some(old) = self.pictures.kept.insert(t_state, Picture { bytes }) {
            self.pictures.bytes -= old.bytes.len();
            self.count(-(old.bytes.len() as isize));
        }
        self.pictures.bytes += added;
        self.count(added as isize);
        let cutoff = t_state.saturating_sub(self.recent);
        let mut freed = self.pictures.thin(cutoff);
        // beyond their own budget, the oldest go
        while self.pictures.bytes > PICTURES_BUDGET {
            let Some((_, picture)) = self.pictures.kept.pop_first() else { break };
            self.pictures.bytes -= picture.bytes.len();
            freed += picture.bytes.len();
        }
        self.count(-(freed as isize));
    }

    /// The picture shown at `t_state` (the last kept at or before it, within some a second): its
    /// T-state and its RGB pixels, [`PICTURE_WIDTH`] × [`PICTURE_HEIGHT`].
    pub fn picture_at(&self, t_state: usize) -> Option<(usize, Vec<u8>)> {
        let (&at, picture) = self.pictures.kept.range(..=t_state).next_back()?;
        (t_state - at <= SPARSE_EVERY + 2 * RECENT_EVERY).then(|| (at, decode(&picture.bytes)))
    }

    /// The pictures kept, and what they take.
    pub fn pictures(&self) -> (usize, usize) {
        (self.pictures.kept.len(), self.pictures.bytes())
    }
}

#[cfg(test)]
mod test {
    use super::*;

    fn filled(pictures: &mut Pictures, from: usize, to: usize) {
        for t in (from..to).step_by(RECENT_EVERY) {
            pictures.kept.insert(t, Picture { bytes: vec![0] });
            pictures.bytes += 1;
        }
    }

    /// The pictures of a branch are thinned as those they replace were.
    #[test]
    fn a_branch_is_thinned_too() {
        let end = 10 * SPARSE_EVERY;
        let mut pictures = Pictures::default();
        filled(&mut pictures, 0, end);
        pictures.thin(end);
        let thin = pictures.kept.len();
        pictures.split_off(5 * SPARSE_EVERY);
        filled(&mut pictures, 5 * SPARSE_EVERY, end);
        pictures.thin(end);
        assert!(pictures.kept.len() <= thin + 1, "{} for {thin}", pictures.kept.len());
        // and none is too far to be shown
        let far = pictures.kept.keys().zip(pictures.kept.keys().skip(1)).map(|(a, b)| b - a).max().unwrap();
        assert!(far <= SPARSE_EVERY + 2 * RECENT_EVERY, "{far}");
    }
}
