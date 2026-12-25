// SPDX-License-Identifier: Apache-2.0

//! A small source of repeatable random numbers.

/// A pseudo-random sequence that depends only on its seed.
///
/// This is SplitMix64, by Sebastiano Vigna, which is in the public domain.
#[derive(Clone, Debug)]
pub struct Rng(u64);

impl Rng {
    /// The sequence for `seed`.
    pub fn new(seed: u64) -> Self {
        Rng(seed)
    }

    /// The next 64 bits.
    pub fn next_u64(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9e37_79b9_7f4a_7c15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
        z ^ (z >> 31)
    }

    /// A number less than `limit`, which must not be zero.
    pub fn below(&mut self, limit: usize) -> usize {
        // The bias is negligible for the small limits used here.
        (self.next_u64() % limit as u64) as usize
    }
}
