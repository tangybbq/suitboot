// SPDX-License-Identifier: Apache-2.0

//! That the C reads signatures and keys as strictly as the crates that the Rust
//! uses.

use p256::ecdsa::{DerSignature, Signature};
use sim::Rng;
use sim::internals::{AnchorInC, signature_from_der};
use suitboot::front_end::TrustAnchor;

use crate::image::Key;

/// What the Rust makes of a signature.
fn expected(der: &[u8]) -> Option<[u8; 64]> {
    let signature = DerSignature::try_from(der).ok()?;
    let signature = Signature::try_from(signature).ok()?;
    Some(signature.to_bytes().into())
}

/// Compare the two, and give whether it was accepted.
fn check(der: &[u8]) -> bool {
    let expected = expected(der);
    assert_eq!(signature_from_der(der), expected, "{der:02x?}");
    expected.is_some()
}

fn random_bytes(rng: &mut Rng, len: usize) -> Vec<u8> {
    (0..len).map(|_| (rng.next_u64() >> 56) as u8).collect()
}

/// The order of the group. The numbers have to be less.
const ORDER: [u8; 32] = [
    0xff, 0xff, 0xff, 0xff, 0, 0, 0, 0, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xbc, 0xe6,
    0xfa, 0xad, 0xa7, 0x17, 0x9e, 0x84, 0xf3, 0xb9, 0xca, 0xc2, 0xfc, 0x63, 0x25, 0x51,
];

/// An integer with these contents, whether or not that is how it should be.
fn integer(contents: &[u8]) -> Vec<u8> {
    [&[2, contents.len() as u8], contents].concat()
}

fn sequence(contents: &[u8]) -> Vec<u8> {
    [&[0x30, contents.len() as u8], contents].concat()
}

/// How a number should be encoded.
fn minimal(number: &[u8]) -> Vec<u8> {
    let start = number.iter().take_while(|&&byte| byte == 0).count();
    let rest = &number[start..];
    match rest.first() {
        Some(byte) if *byte < 0x80 => rest.to_vec(),
        _ => [&[0], rest].concat(),
    }
}

/// Numbers around each limit, with every length, and with zeros in front that
/// should not be there.
#[test]
fn numbers_at_the_limits_are_read_in_the_same_way() {
    let mut contents: Vec<Vec<u8>> = vec![vec![], vec![0x80, 0], vec![0xff; 33]];
    for (at, change) in [
        (31, 0i8),
        (31, 1),
        (31, -1),
        (0, -1),
        (4, 1),
        (15, 1),
        (16, -1),
    ] {
        let mut number = ORDER;
        number[at] = number[at].wrapping_add_signed(change);
        contents.push(number.to_vec());
        contents.push(minimal(&number));
        contents.push([&[0, 0][..], &number].concat());
        contents.push([&[1][..], &number].concat());
    }
    for len in 1..=34 {
        for first in [0, 1, 0x7f, 0x80, 0xff] {
            for rest in [0, 1, 0x7f, 0x80, 0xff] {
                let mut number = vec![rest; len];
                number[0] = first;
                contents.push(number);
            }
        }
    }
    let good = integer(&[1]);
    let mut accepted = 0;
    for contents in &contents {
        let number = &integer(contents);
        for (r, s) in [(number, &good), (&good, number), (number, number)] {
            accepted += u32::from(check(&sequence(&[&r[..], s].concat())));
        }
    }
    assert!(accepted > 100);
}

/// Signatures of every length, and then with each byte changed to each value,
/// with bytes left out or added, and cut short.
#[test]
fn malformed_signatures_are_refused_in_the_same_way() {
    let mut rng = Rng::new(1);
    let (mut accepted, mut refused) = (0, 0);
    let mut count = |is_accepted| {
        if is_accepted {
            accepted += 1;
        } else {
            refused += 1;
        }
    };
    for lens in [
        [32, 32],
        [32, 31],
        [31, 32],
        [1, 32],
        [32, 1],
        [1, 1],
        [20, 30],
    ] {
        for _ in 0..4 {
            let [r, s] = lens.map(|len| {
                let mut number = random_bytes(&mut rng, len);
                number[0] |= 1;
                integer(&minimal(&number))
            });
            let der = sequence(&[r, s].concat());
            count(check(&der));
            for at in 0..der.len() {
                for value in 0..=255 {
                    let mut changed = der.clone();
                    changed[at] = value;
                    count(check(&changed));
                    // The outer length may be right again after this.
                    let mut longer = der.clone();
                    longer.insert(at, value);
                    count(check(&longer));
                    longer[1] = longer[1].wrapping_add(1);
                    count(check(&longer));
                }
                count(check(&der[..at]));
                let mut shorter = der.clone();
                shorter.remove(at);
                count(check(&shorter));
                shorter[1] = shorter[1].wrapping_sub(1);
                count(check(&shorter));
            }
            // Longer forms of the lengths, and one that is not definite.
            let contents = &der[2..];
            let len = contents.len() as u8;
            for start in [
                &[0x30, 0x81, len][..],
                &[0x30, 0x82, 0, len],
                &[0x30, 0x84, 0, 0, 0, len],
                &[0x30, 0x80],
            ] {
                count(check(&[start, contents].concat()));
                count(check(&[start, contents, &[0, 0]].concat()));
            }
        }
    }
    println!("{accepted} accepted, {refused} refused");
    assert!(accepted > 1000 && refused > 1000);
}

/// Random pieces of what a signature is made of, which are often nearly right.
#[test]
fn random_signatures_are_read_in_the_same_way() {
    let mut rng = Rng::new(2);
    let (mut accepted, mut refused) = (0, 0);
    for _ in 0..200_000 {
        let mut numbers = Vec::new();
        for _ in 0..[2, 2, 2, 2, 2, 2, 1, 3][rng.below(8)] {
            let len = [1, 31, 32, 32, 33, rng.below(40)][rng.below(6)];
            let mut number = random_bytes(&mut rng, len);
            if let Some(first) = number.first_mut() {
                *first = [*first, 0, 0x7f, 0x80, *first & 0x7f][rng.below(5)];
            }
            numbers.extend(integer(&number));
        }
        let mut der = sequence(&numbers);
        if rng.below(8) == 0 {
            let at = rng.below(der.len());
            der[at] ^= 1 << rng.below(8);
        }
        if check(&der) {
            accepted += 1;
        } else {
            refused += 1;
        }
    }
    for len in 0..100 {
        for _ in 0..100 {
            check(&random_bytes(&mut rng, len));
        }
    }
    println!("{accepted} accepted, {refused} refused");
    assert!(accepted > 1000 && refused > 1000);
}

/// Every byte of a key, with every value. The two agree on which are valid, and
/// on the hash of those that are.
#[test]
fn keys_are_read_in_the_same_way() {
    let check = |spki: &[u8]| {
        let is_valid = TrustAnchor::from_spki(spki).is_some();
        let in_c = AnchorInC::from_spki(spki).unwrap();
        assert_eq!(in_c.is_some(), is_valid, "{spki:02x?}");
        is_valid
    };
    let mut valid = 0;
    for number in 1..=2 {
        let key = Key::new(number);
        let good = key.spki();
        assert!(check(&good));
        for at in 0..good.len() {
            for value in 0..=255 {
                let mut spki = good.clone();
                spki[at] = value;
                valid += u32::from(check(&spki));
            }
        }
    }
    // Only the right values, as no other point is that close.
    assert_eq!(valid, 2 * 91);

    let mut rng = Rng::new(3);
    let good = Key::new(1).spki();
    for _ in 0..200 {
        // The coordinates are random, or not less than the order of the field.
        let mut spki = good.clone();
        let coordinates = random_bytes(&mut rng, 64);
        spki[27..].copy_from_slice(&coordinates);
        assert!(!check(&spki));
        spki[27 + rng.below(2) * 32..][..32].fill(0xff);
        assert!(!check(&spki));
    }
}
