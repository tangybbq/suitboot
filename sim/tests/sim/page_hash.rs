// SPDX-License-Identifier: Apache-2.0

//! The page hash in C, which PSA calculates.

use sha2::{Digest, Sha256};
use sim::{CryptoFailure, Rng, page_hash_in_c, page_hashes_equal_in_c, with_crypto_failure};
use suitboot::flash::Error;
use suitboot::hash::{Hasher, PageHash};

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

/// The start of what the crate gives.
fn expected(data: &[u8]) -> PageHash {
    let digest: [u8; 32] = Sha256::digest(data).into();
    digest[..size_of::<PageHash>()].try_into().unwrap()
}

/// Compare with the crate, with the data in one part and in several.
fn check(rng: &mut Rng, data: &[u8]) {
    let expected = Ok(expected(data));
    assert_eq!(page_hash_in_c(&[data]), expected, "{} bytes", data.len());
    for _ in 0..5 {
        let parts = split(rng, data);
        let lens: Vec<_> = parts.iter().map(|part| part.len()).collect();
        assert_eq!(page_hash_in_c(&parts), expected, "parts of {lens:?}");
    }
}

/// The examples that NIST gives, cut to the first 8 bytes.
#[test]
fn known_answers() {
    let hash = |parts: &[&[u8]]| u64::from_be_bytes(page_hash_in_c(parts).unwrap());
    assert_eq!(hash(&[]), 0xe3b0_c442_98fc_1c14);
    assert_eq!(hash(&[b"abc"]), 0xba78_16bf_8f01_cfea);
    let long = b"abcdbcdecdefdefgefghfghighijhijkijkljklmklmnlmnomnopnopq";
    assert_eq!(hash(&[long]), 0x248d_6a61_d206_38b8);
    assert_eq!(hash(&[&[b'a'; 1000][..]; 1000]), 0xcdc7_6e5c_9914_fb92);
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
fn agrees_with_rust() {
    let mut rng = Rng::new(3);
    for len in 0..200 {
        let data = random_bytes(&mut rng, len);
        let mut hasher = Hasher::new();
        hasher.update(&data);
        let hash = hasher.finish();
        assert_eq!(page_hash_in_c(&[&data]), Ok(hash));
        assert!(page_hashes_equal_in_c(&hash, &hash));
        for index in 0..hash.len() {
            let mut other = hash;
            other[index] ^= 1 << rng.below(8);
            assert!(!page_hashes_equal_in_c(&hash, &other));
        }
    }
}

/// Whichever call to PSA fails, that is the result, and nothing stays open.
#[test]
fn reports_a_failure() {
    let parts: [&[u8]; 3] = [b"a", b"b", b"c"];
    // One to set up, one for each part, and one to finish.
    for kind in CryptoFailure::ALL {
        for number in 0..5 {
            let result = with_crypto_failure(number, kind, || page_hash_in_c(&parts));
            assert_eq!(result, Some(Err(Error::Crypto)), "call {number}");
        }
        let result = with_crypto_failure(5, kind, || page_hash_in_c(&parts));
        assert_eq!(result, None);
    }
    assert_eq!(page_hash_in_c(&parts), Ok(expected(b"abc")));
}
