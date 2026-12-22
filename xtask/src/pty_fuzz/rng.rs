//! Deterministic 64-bit PRNG (xorshift64*) for reproducible PTY fuzzing.

/// A lightweight, seedable PRNG so any failing fuzz run can be replayed with `--seed`.
#[derive(Debug, Clone)]
pub(crate) struct Rng {
    state: u64,
}

impl Rng {
    /// Create a generator from a 64-bit seed (zero is mapped to a fixed non-zero constant).
    pub(crate) fn new(seed: u64) -> Self {
        let state = if seed == 0 { 0x9e37_79b9_7f4a_7c15 } else { seed };
        Self { state }
    }

    /// Next 64-bit pseudo-random integer.
    pub(crate) fn next_u64(&mut self) -> u64 {
        let mut x = self.state;
        x ^= x >> 12;
        x ^= x << 25;
        x ^= x >> 27;
        self.state = x;
        x.wrapping_mul(0x2545_f491_4f6c_dd1d)
    }

    /// Uniform integer in `0..upper` (returns `0` when `upper == 0`).
    pub(crate) fn gen_below(&mut self, upper: usize) -> usize {
        if upper == 0 {
            return 0;
        }
        (self.next_u64() % (upper as u64)) as usize
    }

    /// Uniform `u16` in `min..=max` (swaps if `min > max`).
    pub(crate) fn gen_u16_range(&mut self, min: u16, max: u16) -> u16 {
        let (lo, hi) = if min <= max { (min, max) } else { (max, min) };
        let span = usize::from(hi - lo) + 1;
        lo + (self.gen_below(span) as u16)
    }

    /// Pick one element from a non-empty slice.
    pub(crate) fn choose<'a, T>(&mut self, items: &'a [T]) -> &'a T {
        let idx = self.gen_below(items.len());
        &items[idx]
    }

    /// Pick and copy one element from a non-empty slice.
    pub(crate) fn choose_copy<T: Copy>(&mut self, items: &[T]) -> T {
        let idx = self.gen_below(items.len());
        items[idx]
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn same_seed_produces_identical_sequence() {
        let mut a = Rng::new(42);
        let mut b = Rng::new(42);
        let seq_a: Vec<u64> = (0..32).map(|_| a.next_u64()).collect();
        let seq_b: Vec<u64> = (0..32).map(|_| b.next_u64()).collect();
        assert_eq!(seq_a, seq_b);
    }

    #[test]
    fn zero_seed_is_still_non_degenerate() {
        let mut r = Rng::new(0);
        let first = r.next_u64();
        let second = r.next_u64();
        assert_ne!(first, 0);
        assert_ne!(first, second);
    }

    #[test]
    fn gen_u16_range_respects_bounds() {
        let mut r = Rng::new(123);
        for _ in 0..200 {
            let v = r.gen_u16_range(40, 120);
            assert!((40..=120).contains(&v));
        }
    }
}
