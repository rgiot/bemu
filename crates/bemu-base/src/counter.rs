//! Counting related stuff

#[derive(Copy, Clone, Debug, Default, serde::Serialize, serde::Deserialize)]
pub struct Counter(usize);

impl From<usize> for Counter {
    fn from(val: usize) -> Self {
        Counter(val)
    }
}

impl From<&Counter> for usize {
    fn from(val: &Counter) -> Self {
        val.0
    }
}

/// Whether a counter at `now` has reached `at`, less than half its range away: a 32-bit one
/// (a web page) starts again from 0 after some 18 minutes of T-states.
#[inline(always)]
pub const fn reached(now: usize, at: usize) -> bool {
    now.wrapping_sub(at) as isize >= 0
}

impl Counter {
    pub fn inc(&mut self) {
        self.0 = self.0.wrapping_add(1);
    }

    pub fn reset(&mut self) {
        self.0 = 0;
    }

    pub fn value(&self) -> usize {
        self.into()
    }
}
