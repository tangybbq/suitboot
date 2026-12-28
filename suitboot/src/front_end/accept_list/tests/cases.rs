// SPDX-License-Identifier: Apache-2.0

//! The security counter of an image, which is that of its trust anchor.
//!
//! This is used twice, so that both implementations have the same cases: in the
//! unit tests of this crate, and in `sim/tests/sim/front_end.rs`, which runs the
//! C. The module that it is in has the types, and `counter`.

use super::*;

pub(crate) const PAGE: usize = 64;

/// The digest and the size of an image to accept, and its counter if that is set.
pub(crate) type Listed = (Digest, u32, Option<u64>);

/// The image has two pages, at the start of the primary slot.
const SIZE: usize = 2 * PAGE;

fn slots() -> [Slot; 2] {
    let page = PAGE as u32;
    [Slot::new(0, 0, 3 * page), Slot::new(0, 3 * page, 12 * page)]
}

fn digest(data: &[u8]) -> Digest {
    let mut hasher = DigestHasher::like(&Digest::Sha256([0; 32]));
    hasher.update(data);
    hasher.finish()
}

/// Give the counter of an image that has this one in the list, between others.
fn counter_of(listed: Option<u64>, matches: bool) -> Result<u64, Error> {
    let mut flash = TestFlash::new(PAGE as u32, 8);
    let image = [0x5a; SIZE];
    flash.data[..SIZE].copy_from_slice(&image);
    let size = SIZE as u32;
    let list = [
        (digest(&[1]), size, Some(11)),
        (digest(&image), size, listed),
        (digest(&[2]), size, Some(12)),
    ];
    counter(&mut flash, slots(), &list, matches)
}

#[test]
fn the_counter_is_that_of_the_trust_anchor() {
    assert_eq!(counter_of(None, true), Ok(0));
    for value in [0, 1, u32::MAX.into(), 1 << 32, u64::MAX] {
        assert_eq!(counter_of(Some(value), true), Ok(value));
    }
}

#[test]
fn the_counter_needs_a_match() {
    for listed in [None, Some(0), Some(7)] {
        assert_eq!(counter_of(listed, false), Err(Error::CommandRefused));
    }
}
