// SPDX-License-Identifier: Apache-2.0

//! Signatures in both encodings: in DER, and raw.
//!
//! This is used twice, so that both implementations have the same cases: in the
//! unit tests of this crate, and in `sim/tests/mcuboot/raw_signature.rs`, which
//! runs the C. The module that it is in has functions to read a key, and to
//! check a signature with it.

use p256::ecdsa::signature::hazmat::PrehashSigner;
use p256::ecdsa::{Signature, SigningKey};

use super::*;

/// The order of the group. Both numbers have to be less.
const ORDER: [u8; 32] = [
    0xff, 0xff, 0xff, 0xff, 0, 0, 0, 0, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xbc, 0xe6,
    0xfa, 0xad, 0xa7, 0x17, 0x9e, 0x84, 0xf3, 0xb9, 0xca, 0xc2, 0xfc, 0x63, 0x25, 0x51,
];

pub(crate) const DIGEST: Digest = Digest::Sha256([0x5a; 32]);

/// The SPKI structure of a key that is always the same for the same number.
pub(crate) fn spki(number: u8) -> Vec<u8> {
    let key = SigningKey::from_slice(&[number; 32]).unwrap();
    let start = [
        0x30, 0x59, 0x30, 0x13, 0x06, 0x07, 0x2a, 0x86, 0x48, 0xce, 0x3d, 0x02, 0x01, 0x06, 0x08,
        0x2a, 0x86, 0x48, 0xce, 0x3d, 0x03, 0x01, 0x07, 0x03, 0x42, 0x00,
    ];
    let point = key.verifying_key().to_sec1_point(false);
    [&start[..], point.as_bytes()].concat()
}

/// A signature of [`DIGEST`] by that key: raw, and then in DER.
pub(crate) fn sign(number: u8) -> [Vec<u8>; 2] {
    let key = SigningKey::from_slice(&[number; 32]).unwrap();
    let Digest::Sha256(digest) = DIGEST;
    let signature: Signature = key.sign_prehash(&digest).unwrap();
    [
        signature.to_bytes().to_vec(),
        signature.to_der().as_bytes().to_vec(),
    ]
}

/// Raw signatures that are refused whatever the key is: with a number that is out
/// of range, or of any other length.
pub(crate) fn hostile_raw() -> Vec<Vec<u8>> {
    let [good, der] = sign(1);
    let mut above = ORDER;
    above[31] += 1;
    let mut all = Vec::new();
    for number in [[0; 32], ORDER, above, [0xff; 32]] {
        all.push([&number[..], &good[32..]].concat());
        all.push([&good[..32], &number[..]].concat());
        all.push([number, number].concat());
    }
    for len in (0..64).chain(65..=130) {
        // The rest is what comes first again.
        all.push(good.iter().cycle().take(len).copied().collect());
    }
    // A zero in front, of both or of each.
    all.push([&[0], &good[..]].concat());
    all.push([&[0], &good[..32], &[0], &good[32..]].concat());
    assert_ne!(der.len(), 64);
    all.push(der);
    all
}

#[test]
fn a_signature_is_good_in_its_own_encoding_only() {
    for number in 1..=8 {
        let key = read_key(&spki(number));
        let [raw, der] = sign(number);
        assert_eq!(raw.len(), 64);
        assert!(verifies(&key, &DIGEST, &raw, true));
        assert!(verifies(&key, &DIGEST, &der, false));
        assert!(!verifies(&key, &DIGEST, &der, true));
        assert!(!verifies(&key, &DIGEST, &raw, false));
    }
}

#[test]
fn a_raw_signature_is_for_one_key_and_digest() {
    let key = read_key(&spki(1));
    let [good, _] = sign(1);
    let [other, _] = sign(2);
    assert!(!verifies(&key, &DIGEST, &other, true));
    assert!(!verifies(&read_key(&spki(2)), &DIGEST, &good, true));
    for bit in 0..256 {
        let mut digest = [0x5a; 32];
        digest[bit / 8] ^= 1 << (bit % 8);
        assert!(!verifies(&key, &Digest::Sha256(digest), &good, true));
    }
    for bit in 0..512 {
        let mut signature = good.clone();
        signature[bit / 8] ^= 1 << (bit % 8);
        assert!(!verifies(&key, &DIGEST, &signature, true), "bit {bit}");
    }
    // The halves the other way around.
    let swapped = [&good[32..], &good[..32]].concat();
    assert!(!verifies(&key, &DIGEST, &swapped, true));
}

#[test]
fn a_raw_signature_has_one_length_and_numbers_in_range() {
    let key = read_key(&spki(1));
    for signature in hostile_raw() {
        let is_good = verifies(&key, &DIGEST, &signature, true);
        assert!(!is_good, "{signature:02x?}");
    }
    // These are in range, but wrong. DER with this length is one of them.
    let mut below = ORDER;
    below[31] -= 1;
    let mut one = [0; 32];
    one[31] = 1;
    let mut der = [0x11; 64];
    der[..4].copy_from_slice(&[0x30, 62, 2, 29]);
    der[33..35].copy_from_slice(&[2, 29]);
    for signature in [[below, below], [one, one], [one, below]] {
        assert!(!verifies(&key, &DIGEST, &signature.concat(), true));
    }
    for is_raw in [true, false] {
        assert!(!verifies(&key, &DIGEST, &der, is_raw));
    }
}
