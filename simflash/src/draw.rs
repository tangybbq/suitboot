// SPDX-License-Identifier: Apache-2.0

//! Pseudo-random values that do not depend on the order they are used in.

/// A point in a tree of pseudo-random values.
///
/// A conventional generator gives each value to whoever asks next, so
/// reading flash in a different order would change its contents. Here, a
/// value depends only on the seed and on the path of keys leading to it.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Draw(u64);

impl Draw {
    /// The root of the tree for `seed`.
    pub(crate) fn new(seed: u64) -> Self {
        Draw(scramble(seed))
    }

    /// The branch for `key`.
    pub(crate) fn branch(self, key: u64) -> Self {
        // Scrambling the key first keeps `a` then `b` distinct from `b`
        // then `a`.
        Draw(scramble(self.0 ^ scramble(key)))
    }

    /// The value here. All of its bits are equally good.
    pub(crate) fn value(self) -> u64 {
        self.0
    }
}

/// One step of SplitMix64, by Sebastiano Vigna, which is in the public
/// domain.
fn scramble(value: u64) -> u64 {
    let mut z = value.wrapping_add(0x9e37_79b9_7f4a_7c15);
    z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
    z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
    z ^ (z >> 31)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The first outputs of the reference SplitMix64 with a seed of zero.
    #[test]
    fn matches_the_reference() {
        assert_eq!(scramble(0), 0xe220_a839_7b1d_cdaf);
        assert_eq!(scramble(0x9e37_79b9_7f4a_7c15), 0x6e78_9e6a_a1b9_65f4);
    }

    #[test]
    fn paths_are_distinct() {
        let root = Draw::new(1);
        assert_ne!(root.branch(1).value(), root.branch(2).value());
        assert_ne!(
            root.branch(1).branch(2).value(),
            root.branch(2).branch(1).value()
        );
        assert_ne!(root.branch(1).value(), Draw::new(2).branch(1).value());
    }

    #[test]
    fn small_choices_are_even() {
        let root = Draw::new(7);
        let mut counts = [0; 4];
        for key in 0..4000 {
            counts[(root.branch(key).value() % 4) as usize] += 1;
        }
        assert!(
            counts.iter().all(|&n| (850..1150).contains(&n)),
            "{counts:?}"
        );
    }
}
