// SPDX-License-Identifier: Apache-2.0

//! What a signature has to be, and which key it is for.

use sim::{CCode, Implementation, Machine, RustCode};
use simflash::Unstable;

use crate::check::{assert_accepted, assert_refused, starts, system};
use crate::image::{
    Envelope, Item, Key, Manifest, PROTECTED, body, map, sha256, to_be_signed, with_envelope,
};
use crate::{configs, sectored};

fn manifest() -> Vec<u8> {
    Manifest::swap(&body(1, 45)).encode()
}

fn image(envelope: &Envelope) -> Vec<u8> {
    with_envelope(&body(1, 45), envelope)
}

/// The same envelope, with this in its unprotected header.
fn with_header(envelope: &Envelope, unprotected: Item) -> Vec<u8> {
    image(&Envelope {
        unprotected,
        ..envelope.clone()
    })
}

fn with_signature(envelope: &Envelope, signature: Vec<u8>) -> Vec<u8> {
    image(&Envelope {
        signature,
        ..envelope.clone()
    })
}

#[test]
fn the_key_id_has_to_be_that_of_the_key() {
    let key = Key::new(1);
    let good = Envelope::new(manifest(), &key);
    let id = key.id();
    for config in configs() {
        let system = system(config);
        assert_accepted(&system, &image(&good), "good");
        let missing = with_header(&good, map(vec![]));
        assert_refused(&system, &missing, "missing");
        for len in [0, 1, 16, 31, 33, 64] {
            let mut wrong = id.to_vec();
            wrong.resize(len, 0);
            let wrong = with_header(&good, Envelope::key_id(&wrong));
            assert_refused(&system, &wrong, &format!("{len} bytes"));
        }
        let unknown = with_header(&good, Envelope::key_id(&Key::new(3).id()));
        assert_refused(&system, &unknown, "unknown");
    }
    let system = system(sectored());
    for bit in 0..256 {
        let mut wrong = id;
        wrong[bit / 8] ^= 1 << (bit % 8);
        let wrong = with_header(&good, Envelope::key_id(&wrong));
        assert!(!starts(&system, &wrong), "bit {bit}");
    }
}

#[test]
fn each_key_is_only_used_for_its_own_id() {
    let (first, second) = (Key::new(1), Key::new(2));
    let mut system = system(sectored());
    let by = |key| Envelope::new(manifest(), key);
    let id = |key: &Key| Envelope::key_id(&key.id());
    assert_refused(&system, &image(&by(&second)), "the second is not trusted");
    system.anchors.push(second.anchor());
    assert_accepted(&system, &image(&by(&first)), "the first");
    assert_accepted(&system, &image(&by(&second)), "the second");
    let mixed = with_header(&by(&first), id(&second));
    assert_refused(&system, &mixed, "the first, for the second");
    let mixed = with_header(&by(&second), id(&first));
    assert_refused(&system, &mixed, "the second, for the first");

    // An image cannot bring a key.
    system.anchors.clear();
    for key in [&first, &second] {
        assert!(!starts(&system, &image(&by(key))));
    }
}

/// The numbers are there, but not in the encoding of COSE.
#[test]
fn a_signature_is_not_in_der() {
    let key = Key::new(1);
    let system = system(sectored());
    // The size of the DER depends on the numbers.
    for number in 0..16 {
        let mut manifest = Manifest::swap(&body(1, 45));
        manifest.number = number;
        let good = Envelope::new(manifest.encode(), &key);
        assert!(starts(&system, &image(&good)));
        let der = key.sign_der(&Envelope::signed_part(&good.digest));
        assert_refused(&system, &with_signature(&good, der.clone()), "DER");
        // The decoder would let these through.
        assert_refused(&system, &with_signature(&good, der[..64].to_vec()), "cut");
        let end = der[der.len() - 64..].to_vec();
        assert_refused(&system, &with_signature(&good, end), "the end");
    }
}

#[test]
fn a_signature_is_two_numbers_in_range() {
    let good = Envelope::new(manifest(), &Key::new(1));
    let system = system(sectored());
    let half = |number: usize| good.signature[number * 32..][..32].to_vec();
    let (r, s) = (half(0), half(1));
    let (zero, most) = (vec![0; 32], vec![0xff; 32]);
    for (name, first, second) in [
        ("swapped", &s, &r),
        ("no r", &zero, &s),
        ("no s", &r, &zero),
        ("nothing", &zero, &zero),
        ("large r", &most, &s),
        ("large s", &r, &most),
        ("large", &most, &most),
    ] {
        let signature = [&first[..], second].concat();
        assert_refused(&system, &with_signature(&good, signature), name);
    }
    for len in [0, 1, 32, 63, 65, 72, 128] {
        let mut signature = good.signature.clone();
        signature.resize(len, 0);
        let what = format!("{len} bytes");
        assert_refused(&system, &with_signature(&good, signature), &what);
    }
}

/// A key may also sign other things, which must not count for an image.
#[test]
fn a_signature_is_for_a_manifest_and_nothing_else() {
    let key = Key::new(1);
    let good = Envelope::new(manifest(), &key);
    let system = system(sectored());
    let digest = [&[0x82, 0x2f, 0x58, 0x20], &good.digest[..]].concat();
    let sign = |context, protected: &[u8], external: &[u8], payload: &[u8]| {
        key.sign(&to_be_signed(context, protected, external, payload))
    };
    assert_eq!(sign("Signature1", &PROTECTED, &[], &digest), good.signature);
    for (name, signature) in [
        ("context", sign("Signature", &PROTECTED, &[], &digest)),
        ("a MAC", sign("MAC0", &PROTECTED, &[], &digest)),
        // ES256, which this is not.
        (
            "algorithm",
            sign("Signature1", &[0xa1, 1, 0x26], &[], &digest),
        ),
        ("no header", sign("Signature1", &[], &[], &digest)),
        ("external", sign("Signature1", &PROTECTED, &[0], &digest)),
        (
            "only the hash",
            sign("Signature1", &PROTECTED, &[], &good.digest),
        ),
        (
            "the manifest",
            sign("Signature1", &PROTECTED, &[], &good.manifest),
        ),
        ("no structure", key.sign(&digest)),
        ("the hash alone", key.sign(&good.digest)),
        ("the manifest alone", key.sign(&good.manifest)),
    ] {
        assert_refused(&system, &with_signature(&good, signature), name);
    }
}

/// The digest is signed, but is not that of the manifest.
#[test]
fn the_digest_has_to_be_that_of_the_manifest() {
    let key = Key::new(1);
    let good = Envelope::new(manifest(), &key);
    let with_digest = |digest: [u8; 32]| {
        image(&Envelope {
            digest,
            signature: key.sign(&Envelope::signed_part(&digest)),
            ..good.clone()
        })
    };
    for config in configs() {
        let system = system(config);
        assert_accepted(&system, &with_digest(good.digest), "good");
        // It also covers the head of the byte string that the manifest is in.
        let bare = with_digest(sha256(&good.manifest));
        assert_refused(&system, &bare, "without the head");
        assert_refused(&system, &with_digest([0; 32]), "zero");
    }
    let system = system(sectored());
    for bit in 0..256 {
        let mut wrong = good.digest;
        wrong[bit / 8] ^= 1 << (bit % 8);
        assert!(!starts(&system, &with_digest(wrong)), "bit {bit}");
    }
}

/// It is read in one piece, even if a page is smaller.
#[test]
fn a_signature_fits_in_the_smallest_buffer() {
    let mut sizes = Vec::new();
    for config in configs() {
        let mut machine = Machine::new(&config, 1, Unstable::Varying);
        let both: [&dyn Implementation; 2] = [&RustCode, &CCode];
        let [rust, c] = both.map(|code| {
            let size = code.minimum_buffer(&mut machine.devices(), config.slots());
            size.unwrap()
        });
        assert_eq!(rust, c, "{config}");
        assert!(rust >= 64, "{config}");
        sizes.push(rust);
    }
    assert!(sizes.contains(&64));
}
