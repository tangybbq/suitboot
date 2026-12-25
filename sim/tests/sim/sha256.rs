// SPDX-License-Identifier: Apache-2.0

//! The SHA-256 in C, and the page hash that uses it.

use sha2::{Digest, Sha256};
use sim::{Rng, page_hash_in_c, page_hashes_equal_in_c, sha256_in_c};
use suitboot::hash::Hasher;

fn random_bytes(rng: &mut Rng, len: usize) -> Vec<u8> {
    (0..len).map(|_| (rng.next_u64() >> 56) as u8).collect()
}

/// Cut data into random parts, some of them empty.
fn split<'a>(rng: &mut Rng, mut data: &'a [u8]) -> Vec<&'a [u8]> {
    let mut parts = Vec::new();
    while !data.is_empty() {
        let (part, rest) = data.split_at(rng.below(data.len().min(200) + 1));
        parts.push(part);
        data = rest;
    }
    parts
}

/// Compare with the crate, with the data in one part and in several.
fn check(rng: &mut Rng, data: &[u8]) {
    let expected: [u8; 32] = Sha256::digest(data).into();
    assert_eq!(sha256_in_c(&[data]), expected, "{} bytes", data.len());
    for _ in 0..5 {
        let parts = split(rng, data);
        let lens: Vec<_> = parts.iter().map(|part| part.len()).collect();
        assert_eq!(sha256_in_c(&parts), expected, "parts of {lens:?}");
    }
}

/// The examples that NIST gives.
#[test]
fn known_answers() {
    let hex = |parts: &[&[u8]]| -> String {
        let digest = sha256_in_c(parts);
        digest.iter().map(|byte| format!("{byte:02x}")).collect()
    };
    assert_eq!(
        hex(&[]),
        "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855"
    );
    assert_eq!(
        hex(&[b"abc"]),
        "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
    );
    assert_eq!(
        hex(&[b"abcdbcdecdefdefgefghfghighijhijkijkljklmklmnlmnomnopnopq"]),
        "248d6a61d20638b8e5c026930c3e6039a33ce45964ff2167f6ecedd419db06c1"
    );
    assert_eq!(
        hex(&[&[b'a'; 1000][..]; 1000]),
        "cdc76e5c9914fb9281a1c7e284d73e67f1809a48a497200e046d39ccc7112cd0"
    );
}

#[test]
fn agrees_on_every_short_length() {
    let mut rng = Rng::new(1);
    for len in 0..=200 {
        for _ in 0..5 {
            let data = random_bytes(&mut rng, len);
            check(&mut rng, &data);
        }
    }
}

#[test]
fn agrees_on_longer_data() {
    let mut rng = Rng::new(2);
    for _ in 0..200 {
        let len = 200 + rng.below(20_000);
        let data = random_bytes(&mut rng, len);
        check(&mut rng, &data);
    }
}

#[test]
fn page_hashes_agree() {
    let mut rng = Rng::new(3);
    for len in 0..200 {
        let data = random_bytes(&mut rng, len);
        let mut hasher = Hasher::new();
        hasher.update(&data);
        let hash = hasher.finish();
        assert_eq!(page_hash_in_c(&data), hash);
        assert!(page_hashes_equal_in_c(&hash, &hash));
        for index in 0..hash.len() {
            let mut other = hash;
            other[index] ^= 1 << rng.below(8);
            assert!(!page_hashes_equal_in_c(&hash, &other));
        }
    }
}
