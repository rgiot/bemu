//! The last levels of a sound, to draw them.

/// How many levels are kept.
pub const TRACE_LENGTH: usize = 4096;

/// The last [`TRACE_LENGTH`] levels of `N` channels.
#[derive(Clone, Default)]
pub struct Trace<const N: usize> {
    levels: Vec<[f32; N]>,
    /// Where the next one goes: the oldest is there.
    next: usize,
}

impl<const N: usize> Trace<N> {
    #[inline]
    pub fn push(&mut self, levels: [f32; N]) {
        if self.levels.is_empty() {
            self.levels.resize(TRACE_LENGTH, [0.0; N]);
        }
        self.levels[self.next] = levels;
        self.next = (self.next + 1) % TRACE_LENGTH;
    }

    /// The levels of `channel`, the oldest first (none before the first [`Self::push`]).
    pub fn channel(&self, channel: usize) -> impl Iterator<Item = f32> + '_ {
        let (new, old) = self.levels.split_at(self.next.min(self.levels.len()));
        old.iter().chain(new).map(move |levels| levels[channel])
    }
}

#[cfg(test)]
mod test {
    use super::*;

    #[test]
    fn the_last_levels_come_the_oldest_first() {
        let mut trace = Trace::<2>::default();
        assert_eq!(trace.channel(0).count(), 0);
        for i in 0..TRACE_LENGTH + 3 {
            trace.push([i as f32, 0.5]);
        }
        let levels: Vec<f32> = trace.channel(0).collect();
        assert_eq!((levels.len(), levels[0]), (TRACE_LENGTH, 3.0));
        assert_eq!(levels.last(), Some(&((TRACE_LENGTH + 2) as f32)));
        assert!(trace.channel(1).all(|level| level == 0.5));
    }
}
