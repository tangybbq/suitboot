// SPDX-License-Identifier: Apache-2.0

//! A signed image that was moved in its slot. Nothing that is signed changes, so
//! only the offset that the bootloader is configured with shows it. See
//! `docs/security.md`.

use crate::check::{assert_accepted, assert_refused, system};
use crate::configs;
use crate::image::{Envelope, HEADER, Key, Manifest, body, lay_out};

/// What someone put in the padding, where the addresses in the image point to.
const CODE: &[u8] = &[0xde, 0xad, 0xbe, 0xef];

/// An image that is signed by a key, with the body at this offset.
fn image_at(header_size: u32, key: &Key) -> Vec<u8> {
    let body = body(1, 45);
    let envelope = Envelope::new(Manifest::swap(&body).encode(), key);
    lay_out(header_size, CODE, &body, &envelope.encode())
}

/// Every multiple of the alignment that a vector table could have, and others.
fn offsets() -> impl Iterator<Item = u32> {
    [12, 16, 32, HEADER - 4, HEADER - 1, HEADER + 1, HEADER + 4]
        .into_iter()
        .chain((96..=256).step_by(32))
}

#[test]
fn an_image_that_was_moved_is_refused() {
    let key = Key::new(1);
    for config in configs() {
        let system = system(config);
        assert_accepted(&system, &image_at(HEADER, &key), "not moved");
        for offset in offsets() {
            let what = format!("moved to {offset}");
            assert_refused(&system, &image_at(offset, &key), &what);
        }
    }
}

/// Everything else in those images is good, so the offset is why they were refused.
#[test]
fn it_is_only_refused_for_its_offset() {
    let key = Key::new(1);
    for config in configs() {
        for offset in offsets() {
            let mut system = system(config.clone());
            system.anchors = vec![key.anchor_at(offset)];
            let image = image_at(offset, &key);
            assert!(crate::check::starts(&system, &image), "{offset}");
            assert!(!crate::check::starts(&system, &image_at(HEADER, &key)));
            // The old one has another body, in the same place.
            let old = body(9, 30);
            let envelope = Envelope::new(Manifest::swap(&old).encode(), &key);
            let old = lay_out(offset, &[0], &old, &envelope.encode());
            assert!(crate::check::installs_over(&system, &old, &image));
        }
    }
}

/// The offset goes with the key that signed the image, and not with any other.
#[test]
fn the_offset_is_that_of_the_key() {
    let (key, other) = (Key::new(1), Key::new(2));
    let mut system = system(crate::sectored());
    system.anchors.push(other.anchor_at(HEADER + 64));
    assert_accepted(&system, &image_at(HEADER, &key), "not moved");
    assert_refused(&system, &image_at(HEADER + 64, &key), "to the other");
    assert_refused(&system, &image_at(HEADER, &other), "from the other");
}
