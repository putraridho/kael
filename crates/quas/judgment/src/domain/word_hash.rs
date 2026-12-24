//! A cheap hasher for the keyword tables: their keys are short fixed words, so SipHash's
//! resistance to chosen collisions buys nothing, and the request's every word is looked up.

use std::hash::{BuildHasherDefault, Hasher};

/// FNV-1a.
pub struct WordHasher(u64);

impl Default for WordHasher {
    fn default() -> Self {
        Self(0xcbf2_9ce4_8422_2325)
    }
}

impl Hasher for WordHasher {
    fn finish(&self) -> u64 {
        self.0
    }

    fn write(&mut self, bytes: &[u8]) {
        for byte in bytes {
            self.0 = (self.0 ^ u64::from(*byte)).wrapping_mul(0x100_0000_01b3);
        }
    }
}

pub type WordHash = BuildHasherDefault<WordHasher>;
