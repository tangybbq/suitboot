// SPDX-License-Identifier: Apache-2.0

//! Images that someone changed after they were signed.
//!
//! Each of them is tried on both implementations, which have to agree on all of
//! the calls to the flash as well.

use sim::{CCode, Machine, RustCode};
use simflash::Unstable;
use suitboot::flash::Error;

use crate::image::{COUNTER, ECDSA_SIGNATURE};
use crate::image::{CUSTOM, Content, KEY_HASH, Key, SHA256, sha256, signature_tlvs, tlv};
use crate::system::{System, configs, sectored, two_devices};

const START: u32 = 40;

/// An image with every kind of TLV, and where the unprotected ones are.
struct Signed {
    key: Key,
    content: Content,
    image: Vec<u8>,
    tlvs: usize,
}

impl Signed {
    fn new() -> Self {
        let key = Key::new(1);
        let mut content = Content::new(1, START as u16, 45);
        content.protected = [tlv(COUNTER, &[1, 0, 0, 0]), tlv(CUSTOM, &[9; 3])].concat();
        let covered = content.build();
        let mut tlvs = signature_tlvs(&sha256(&covered), &key);
        // Nothing depends on this one.
        tlvs.extend(tlv(CUSTOM, &[0xff; 5]));
        Signed {
            key,
            image: content.with_tlvs(&tlvs),
            content,
            tlvs: covered.len(),
        }
    }

    fn system(&self) -> System {
        System::new(&CCode, sectored(), vec![self.key.anchor()])
    }
}

/// Whether an image in the primary slot starts. If not, the image has to be the
/// reason. The upgrade slot is blank.
fn starts(system: &System, image: &[u8]) -> bool {
    let (_, result) = system.boot_both(false, || {
        let mut machine = Machine::new(&system.config, 1, Unstable::Varying);
        system.load(&mut machine, image);
        machine
    });
    match result {
        Ok(start) => {
            assert_eq!(start, START);
            true
        }
        Err(Error::NotAuthenticated | Error::ImageBounds) => false,
        Err(error) => panic!("unexpected {error:?}"),
    }
}

/// Only these bytes of an image can change: the type and the data of an
/// unprotected TLV that is ignored, and what comes after the image.
#[test]
fn no_changed_bit_is_accepted() {
    let signed = Signed::new();
    let system = signed.system();
    let end = signed.image.len();
    let mut image = signed.image.clone();
    image.resize(end + 16, 0xff);
    assert!(starts(&system, &image));

    let ignored = end - 9;
    let free: Vec<usize> = [ignored, ignored + 1]
        .into_iter()
        .chain(ignored + 4..image.len())
        .collect();
    for at in 0..image.len() {
        for bit in 0..8 {
            let mut changed = image.clone();
            changed[at] ^= 1 << bit;
            let is_free = free.contains(&at);
            assert_eq!(starts(&system, &changed), is_free, "byte {at}, bit {bit}");
        }
    }
}

/// The same for an image that is to be installed. The old one is started
/// instead, and the application can then clean up.
#[test]
fn no_changed_byte_is_installed() {
    let signed = Signed::new();
    for config in [sectored(), two_devices()] {
        let system = System::new(&RustCode, config, vec![signed.key.anchor()]);
        let old = Content::new(9, 64, 30).signed(&signed.key);
        let end = signed.image.len() - 9;
        for at in 0..=end {
            let mut changed = signed.image.clone();
            // After the last of these, only bytes that do not matter are left.
            changed[at] ^= 0x10;
            let is_good = at == end;
            let (mut machine, start) = system.boot_both(true, || {
                let mut machine = Machine::new(&system.config, 1, Unstable::Varying);
                system.load(&mut machine, &old);
                system.upgrade(&mut machine, &changed).unwrap();
                machine
            });
            assert_eq!(start, Ok(if is_good { START } else { 64 }), "byte {at}");
            assert!(system.has(&machine, if is_good { &changed } else { &old }));
            assert_eq!(system.clean_up(&mut machine).is_ok(), !is_good);
        }
    }
}

/// A TLV that is ignored is still part of the image. If it cannot be read, the image is
/// accepted but cannot be copied. That is found before anything is written, whether or not
/// there is an old image to keep.
#[test]
fn an_ignored_tlv_that_cannot_be_read_changes_nothing() {
    let key = Key::new(1);
    let content = Content::new(1, START as u16, 45);
    let covered = content.build();
    let mut tlvs = signature_tlvs(&sha256(&covered), &key);
    tlvs.extend(tlv(CUSTOM, &[0x5a; 70]));
    let image = content.with_tlvs(&tlvs);
    let old = Content::new(9, 64, 30).signed(&key);
    for config in [sectored().with_ecc(), two_devices()] {
        let system = System::new(&RustCode, config, vec![key.anchor()]);
        let slots = system.config.slots();
        let unit = system.config.devices()[slots.upgrade().device()].write_size();
        for has_old in [false, true] {
            for is_damaged in [false, true] {
                let (mut machine, start) = system.boot_both(true, || {
                    let mut machine = Machine::new(&system.config, 1, Unstable::Varying);
                    system.load(&mut machine, &old);
                    if !has_old {
                        machine.corrupt(slots.primary(), 70, 1);
                    }
                    system.upgrade(&mut machine, &image).unwrap();
                    if is_damaged {
                        // The last whole unit only has data of that TLV.
                        let end = image.len() as u32;
                        machine.damage(slots.upgrade(), end - end % unit - unit);
                    }
                    machine
                });
                let what = format!("{has_old}, {is_damaged}: {}", system.config);
                if !is_damaged {
                    assert_eq!(start, Ok(START), "{what}");
                    assert!(system.has(&machine, &image), "{what}");
                    continue;
                }
                if has_old {
                    assert_eq!(start, Ok(64), "{what}");
                    assert!(system.has(&machine, &old), "{what}");
                    system.clean_up(&mut machine).unwrap();
                } else {
                    assert_eq!(start, Err(Error::NotAuthenticated), "{what}");
                    let mut changed = old.clone();
                    changed[70] ^= 1;
                    assert!(system.has(&machine, &changed), "{what}");
                    // Nothing can run, so the request stays as well.
                    assert_eq!(machine.board().points(), 0, "{what}");
                }
            }
        }
    }
}

#[test]
fn a_truncated_image_is_not_accepted() {
    let signed = Signed::new();
    let system = signed.system();
    // The last five bytes are what is there anyway.
    for len in 0..signed.image.len() - 5 {
        assert!(!starts(&system, &signed.image[..len]), "{len} bytes");
    }
    assert!(starts(&system, &signed.image[..signed.image.len() - 5]));
}

#[test]
fn no_other_length_is_accepted() {
    let signed = Signed::new();
    let system = signed.system();
    let image = &signed.image;
    let protected = usize::from(START as u16) + 45;
    let first = signed.tlvs + 4;
    let signature = first + 36 + 36;
    let custom = image.len() - 9;
    assert_eq!(image[signature], ECDSA_SIGNATURE as u8);
    let extremes = [
        0, 1, 2, 3, 4, 5, 7, 8, 31, 32, 33, 64, 72, 73, 0xff, 0x100, 0x7fff, 0x8000, 0xfffb,
        0xfffc, 0xfffd, 0xfffe, 0xffff,
    ];
    for at in [
        8,
        10,
        12,
        14,
        protected + 2,
        protected + 4 + 2,
        protected + 12 + 2,
        signed.tlvs + 2,
        first + 2,
        first + 36 + 2,
        signature + 2,
        custom + 2,
    ] {
        let right = u16::from_le_bytes([image[at], image[at + 1]]);
        let near = [right.wrapping_sub(1), right.wrapping_add(1)];
        for value in extremes.into_iter().chain(near) {
            let mut changed = image.clone();
            changed[at..at + 2].copy_from_slice(&u16::to_le_bytes(value));
            assert_eq!(starts(&system, &changed), value == right, "{at}: {value}");
        }
    }
    for size in [u32::MAX, u32::MAX - 39, u32::MAX - 40, 1 << 31, 1 << 16] {
        let mut changed = image.clone();
        changed[12..16].copy_from_slice(&size.to_le_bytes());
        assert!(!starts(&system, &changed), "{size:#x}");
    }
}

#[test]
fn a_changed_body_needs_a_new_signature() {
    let signed = Signed::new();
    let (key, other_key) = (&signed.key, Key::new(2));
    let mut changed = signed.content.clone();
    changed.body[20] ^= 1;
    let old_digest = sha256(&signed.content.build());
    let digest = sha256(&changed.build());
    let image = |key_hash: [u8; 32], signature: Vec<u8>| {
        changed.with_tlvs(
            &[
                tlv(SHA256, &digest),
                tlv(KEY_HASH, &key_hash),
                tlv(ECDSA_SIGNATURE, &signature),
            ]
            .concat(),
        )
    };
    for config in configs() {
        let mut system = System::new(&CCode, config, vec![key.anchor()]);
        let old_signature = image(key.hash(), key.sign(&old_digest));
        assert!(!starts(&system, &old_signature));
        // Only the digest of the old one is signed.
        let old_tlvs = signature_tlvs(&old_digest, key);
        assert!(!starts(&system, &changed.with_tlvs(&old_tlvs)));

        let by_other = image(other_key.hash(), other_key.sign(&digest));
        assert!(!starts(&system, &by_other));
        assert!(!starts(
            &system,
            &image(key.hash(), other_key.sign(&digest))
        ));
        assert!(!starts(
            &system,
            &image(other_key.hash(), key.sign(&digest))
        ));

        assert!(starts(&system, &image(key.hash(), key.sign(&digest))));
        system.anchors.push(other_key.anchor());
        assert!(starts(&system, &by_other));
        // Each key is only used for its own hash.
        assert!(!starts(
            &system,
            &image(key.hash(), other_key.sign(&digest))
        ));
        system.anchors.remove(0);
        assert!(starts(&system, &by_other));
        assert!(!starts(&system, &image(key.hash(), key.sign(&digest))));
    }
}

/// The same goes for its security counter, if another reader could find another one.
#[test]
fn a_signed_image_needs_a_clear_counter() {
    let signed = Signed::new();
    let system = signed.system();
    let counter = tlv(COUNTER, &[1, 0, 0, 0]);
    for (protected, is_good) in [
        (vec![], true),
        (counter.clone(), true),
        (counter.repeat(2), false),
        (tlv(COUNTER, &[]), false),
        (tlv(COUNTER, &[1, 0, 0]), false),
        (tlv(COUNTER, &[1, 0, 0, 0, 0]), false),
        (tlv(COUNTER, &[1, 0, 0, 0, 0, 0, 0, 0]), false),
    ] {
        let mut content = signed.content.clone();
        content.protected = protected;
        let image = content.signed(&signed.key);
        assert_eq!(starts(&system, &image), is_good, "{:x?}", content.protected);
    }
    let covered = signed.content.build();
    let tlvs = signature_tlvs(&sha256(&covered), &signed.key);
    let unprotected = signed.content.with_tlvs(&[tlvs, counter].concat());
    assert!(!starts(&system, &unprotected));
}

/// An image is refused because of its flags even if they are signed.
#[test]
fn no_flag_is_supported() {
    let signed = Signed::new();
    let system = signed.system();
    for bit in 0..32 {
        let mut content = signed.content.clone();
        content.flags = 1 << bit;
        assert!(!starts(&system, &content.signed(&signed.key)), "{bit}");
    }
    assert!(starts(&system, &signed.content.signed(&signed.key)));
}
