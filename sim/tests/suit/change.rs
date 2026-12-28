// SPDX-License-Identifier: Apache-2.0

//! Random changes to metadata, which `suit_image` makes as well.

use sim::Rng;

/// Make one random change, which can also be to the length.
pub(crate) fn change(rng: &mut Rng, data: &mut Vec<u8>) {
    let at = rng.below(data.len());
    match rng.below(8) {
        0 => {
            data.remove(at);
        }
        1 => data.insert(at, rng.next_u64() as u8),
        // Copy a few bytes from somewhere else.
        2 => {
            let from = rng.below(data.len());
            let len = (1 + rng.below(8)).min(data.len() - at.max(from));
            data.copy_within(from..from + len, at);
        }
        3 | 4 => data[at] = rng.next_u64() as u8,
        // The number in a head is often only a little different.
        5 => data[at] = data[at].wrapping_add(1),
        6 => data[at] = data[at].wrapping_sub(1),
        _ => data[at] ^= 1 << rng.below(8),
    }
}
