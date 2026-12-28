// SPDX-License-Identifier: Apache-2.0

//! Images that someone changed after they were signed.

use crate::check::{assert_accepted, assert_refused, installs, starts, system};
use crate::image::{Envelope, HEADER, Key, Manifest, body, swap_image, with_envelope};
use crate::{configs, sectored};

const BODY: usize = 45;

/// The size of the header without its padding.
const HEADER_FIELDS: usize = 12;

fn image() -> Vec<u8> {
    swap_image(&body(1, BODY), &Key::new(1))
}

/// Only the padding of an image can change, and what comes after it.
fn is_free(image: &[u8], at: usize) -> bool {
    (HEADER_FIELDS..HEADER as usize).contains(&at) || at >= image.len()
}

#[test]
fn no_changed_bit_is_started() {
    let system = system(sectored());
    let image = image();
    let mut longer = image.clone();
    longer.resize(image.len() + 16, 0xff);
    assert!(starts(&system, &longer));
    for at in 0..longer.len() {
        for bit in 0..8 {
            let mut changed = longer.clone();
            changed[at] ^= 1 << bit;
            let expected = is_free(&image, at);
            assert_eq!(starts(&system, &changed), expected, "byte {at}, bit {bit}");
        }
    }
}

/// The padding is installed as it is.
#[test]
fn no_changed_byte_is_installed() {
    let image = image();
    for config in configs() {
        let system = system(config);
        for at in 0..image.len() {
            let mut changed = image.clone();
            changed[at] ^= 0x10;
            let is_installed = installs(&system, &changed);
            assert_eq!(is_installed, is_free(&image, at), "byte {at}");
        }
    }
}

#[test]
fn a_truncated_image_is_refused() {
    let image = image();
    let system = system(sectored());
    for len in 0..image.len() {
        assert_refused(&system, &image[..len], &format!("{len} bytes"));
    }
    assert_accepted(&system, &image, "all of it");
}

/// The envelope ends early, and says so.
#[test]
fn a_truncated_envelope_is_refused() {
    let system = system(sectored());
    let image = image();
    let start = HEADER as usize + BODY + 8;
    for len in 0..image.len() - start {
        let mut changed = image[..start + len].to_vec();
        changed[start - 4..start].copy_from_slice(&(len as u32).to_le_bytes());
        assert_refused(&system, &changed, &format!("{len} bytes"));
    }
}

/// Anything after the envelope would be copied as part of the image.
#[test]
fn an_envelope_with_something_after_it_is_refused() {
    let system = system(sectored());
    let image = image();
    let size_at = HEADER as usize + BODY + 4;
    for extra in [1, 2, 8, 100] {
        let mut changed = image.clone();
        changed.resize(image.len() + extra, 0);
        let size = (changed.len() - size_at - 4) as u32;
        changed[size_at..size_at + 4].copy_from_slice(&size.to_le_bytes());
        assert_refused(&system, &changed, &format!("{extra} more"));
    }
}

/// Someone without the key can only make parts of this fit together.
#[test]
fn a_changed_body_needs_a_new_signature() {
    let (key, other) = (Key::new(1), Key::new(2));
    let (good, bad) = (body(1, BODY), body(2, BODY));
    let signed = Envelope::new(Manifest::swap(&good).encode(), &key);
    let forged = Manifest::swap(&bad).encode();
    let digest = Envelope::digest_of(&forged);
    for config in configs() {
        let system = system(config);
        assert_refused(&system, &with_envelope(&bad, &signed), "the body");
        let mut envelope = signed.clone();
        envelope.manifest = forged.clone();
        assert_refused(&system, &with_envelope(&bad, &envelope), "the manifest");
        envelope.digest = digest;
        assert_refused(&system, &with_envelope(&bad, &envelope), "its digest");
        envelope.signature = other.sign(&Envelope::signed_part(&digest));
        assert_refused(&system, &with_envelope(&bad, &envelope), "the signature");
        envelope.signature = key.sign(&Envelope::signed_part(&digest));
        assert_accepted(&system, &with_envelope(&bad, &envelope), "a good one");
    }
}
