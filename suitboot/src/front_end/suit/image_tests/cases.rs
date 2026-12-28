// SPDX-License-Identifier: Apache-2.0

//! What is accepted of whole images, for the samples in `docs/suit/samples`. The
//! tests in `sim` sign images of their own.
//!
//! This is separate from what runs it, so that the implementation in C can have the
//! same cases. The module that it is in has the types, and a `System` that opens
//! and boots images.

use std::cell::RefCell;

use p256::ecdsa::signature::hazmat::PrehashSigner;
use p256::ecdsa::{Signature, SigningKey};

use super::*;

const PAGE: usize = 64;

/// Flash that is only read. The image is at the start, and must be all that is
/// read of the first `limit` bytes.
pub(crate) struct Rom {
    pub(crate) data: Vec<u8>,
    pub(crate) limit: usize,
    /// How many reads succeed before one fails, and what with.
    fails: Option<(usize, Error)>,
    /// How many reads there are before the flash has something else in it.
    changes: Option<(usize, Vec<u8>)>,
    /// The offset and the length of each read.
    reads: RefCell<Vec<(usize, usize)>>,
}

impl Flash for Rom {
    fn size(&self) -> u32 {
        self.data.len() as u32
    }

    fn erase_size(&self) -> u32 {
        PAGE as u32
    }

    fn write_size(&self) -> u32 {
        8
    }

    fn erased_value(&self) -> Option<u8> {
        Some(0xff)
    }

    fn has_ecc(&self) -> bool {
        false
    }

    fn can_read_erased(&self) -> bool {
        true
    }

    fn read(&self, offset: u32, buf: &mut [u8]) -> Result<(), Error> {
        self.read_unstable(offset, buf)
    }

    fn read_unstable(&self, offset: u32, buf: &mut [u8]) -> Result<(), Error> {
        let start = offset as usize;
        assert!(start + buf.len() <= self.limit, "read outside of the image");
        let mut reads = self.reads.borrow_mut();
        let count = reads.len();
        reads.push((start, buf.len()));
        if let Some((number, error)) = self.fails
            && count == number
        {
            return Err(error);
        }
        let data = match &self.changes {
            Some((number, other)) if count >= *number => other,
            _ => &self.data,
        };
        buf.copy_from_slice(&data[start..][..buf.len()]);
        Ok(())
    }

    fn write(&mut self, _offset: u32, _data: &[u8]) -> Result<(), Error> {
        panic!("nothing should be written");
    }

    fn erase(&mut self, _offset: u32, _len: u32) -> Result<(), Error> {
        panic!("nothing should be erased");
    }
}

impl Rom {
    /// Room for a primary slot that is just large enough for an image, up to the
    /// limit, and an empty upgrade slot.
    pub(crate) fn new(image: &[u8]) -> Self {
        let mut data = image.to_vec();
        data.resize(image.len().next_multiple_of(PAGE), 0xff);
        let limit = data.len();
        // This is more than the trailer needs, so it does not limit the image.
        data.resize(limit * 5 + 64 * PAGE, 0xff);
        Rom {
            data,
            limit,
            fails: None,
            changes: None,
            reads: RefCell::new(Vec::new()),
        }
    }

    /// The primary slot, and then the upgrade slot.
    pub(crate) fn slots(&self) -> [Slot; 2] {
        let (limit, size) = (self.limit as u32, self.data.len() as u32);
        [Slot::new(0, 0, limit), Slot::new(0, limit, size - limit)]
    }
}

macro_rules! sample {
    ($name:literal) => {
        sample!($name, "suit-image.bin")
    };
    ($name:literal, $file:literal) => {
        include_bytes!(concat!(
            "../../../../../docs/suit/samples/",
            $name,
            "/",
            $file
        ))
    };
}

const HEADER: u32 = 0x200;
const BODY: u32 = 4096;
const BODY_END: usize = (HEADER + BODY) as usize;

/// Where the manifest starts in an envelope of these samples, with its head.
const HASHED: usize = 157;

const BOOT_ONLY: &[u8] = sample!("02-ecdsa-p256");
const SWAP: &[u8] = sample!("21-swap");

/// The digest of the body, which is the same in both.
const DIGEST: Digest = Digest::Sha256([
    0x49, 0xc8, 0xc2, 0xf4, 0x54, 0xff, 0x22, 0xa1, 0xbb, 0x74, 0x10, 0x60, 0x48, 0x6e, 0x05, 0x73,
    0xdb, 0xe5, 0x33, 0xbe, 0x42, 0x9d, 0x95, 0xca, 0xdc, 0x38, 0xd8, 0xa6, 0x66, 0xc5, 0x9b, 0xed,
]);

/// The key that signed the P-256 samples. It is the data of the PUBKEY TLV of
/// sample 03 for MCUboot, which comes after the digest.
fn trusted_spki() -> &'static [u8] {
    &sample!("03-ecdsa-p256-pubkey", "mcuboot-signed.bin")[BODY_END + 4 + 36 + 4..][..91]
}

fn trusted() -> Anchor {
    from_spki(trusted_spki(), HEADER).unwrap()
}

fn open(image: &[u8]) -> Result<Opened, Error> {
    System::new(image).open(&[trusted()])
}

#[test]
fn a_key_knows_its_id() {
    // This is the kid in `suit.edn` for sample 02.
    let expected = [
        0xe3, 0x04, 0x66, 0xf6, 0xb8, 0x47, 0x0c, 0x1f, 0x29, 0x07, 0x0b, 0x17, 0xf1, 0xe2, 0xd3,
        0xe9, 0x4d, 0x44, 0x5e, 0x3f, 0x60, 0x80, 0x87, 0xfd, 0xc7, 0x11, 0xe4, 0x38, 0x2b, 0xb5,
        0x38, 0xb6,
    ];
    assert_eq!(key_id_of(&trusted()), Digest::Sha256(expected));
}

#[test]
fn a_key_has_to_be_valid_and_leave_room_for_the_header() {
    for size in [12, 13, HEADER, u32::MAX] {
        assert!(from_spki(trusted_spki(), size).is_some(), "{size}");
    }
    for size in [0, 1, 11] {
        assert!(from_spki(trusted_spki(), size).is_none(), "{size}");
    }
    for at in 0..trusted_spki().len() {
        let mut wrong = trusted_spki().to_vec();
        wrong[at] ^= 1;
        assert!(from_spki(&wrong, HEADER).is_none(), "byte {at}");
        assert!(from_spki(&wrong[..at], HEADER).is_none(), "{at} bytes");
    }
}

/// Every sample, and whether it is accepted.
const SAMPLES: [(&str, &[u8], bool); 23] = [
    ("01", sample!("01-hash-only"), false),
    ("02", BOOT_ONLY, true),
    ("03", sample!("03-ecdsa-p256-pubkey"), false),
    ("04", sample!("04-ecdsa-p384"), false),
    ("05", sample!("05-ed25519"), false),
    ("06", sample!("06-ed25519-pure"), false),
    ("07", sample!("07-rsa-2048"), false),
    ("08", sample!("08-rsa-3072"), false),
    ("09", sample!("09-enc-kw128"), false),
    ("10", sample!("10-enc-kw256"), false),
    ("11", sample!("11-enc-ec256"), false),
    ("12", sample!("12-enc-x25519"), false),
    ("13", sample!("13-enc-rsa2048"), false),
    // This only has another sequence number, which nothing compares yet.
    ("14", sample!("14-security-counter"), true),
    ("15", sample!("15-uuid-vid-cid"), false),
    ("16", sample!("16-dependency"), false),
    ("17", sample!("17-boot-record"), false),
    ("18", sample!("18-compression"), false),
    ("19", sample!("19-custom-tlv"), false),
    // This can start, but not be installed, as it says to copy it. A sequence is
    // only read when it is run.
    ("20", sample!("20-overwrite"), true),
    ("21", SWAP, true),
    ("22", sample!("22-direct-xip"), false),
    ("23", sample!("23-ram-load"), false),
];

#[test]
fn the_samples_are_accepted_or_refused() {
    for (name, image, is_accepted) in SAMPLES {
        let started = System::new(image).boot(&[trusted()]);
        let expected = if is_accepted {
            Ok(HEADER)
        } else {
            Err(Error::NotAuthenticated)
        };
        assert_eq!(started, expected, "{name}");

        // Nothing is accepted without the key.
        let result = System::new(image).open(&[]);
        assert_eq!(result.unwrap_err(), Error::NotAuthenticated, "{name}");
    }
}

#[test]
fn an_image_says_where_its_parts_are() {
    for image in [BOOT_ONLY, SWAP] {
        let opened = open(image).unwrap();
        let expected = Content {
            offset: HEADER,
            size: BODY,
            start: HEADER,
        };
        assert_eq!(opened.content, expected);
        // This has the envelope, as a swap moves that as well.
        assert_eq!(opened.size as usize, image.len());
    }
}

/// What a sequence does, with the parameters that each command uses at that point.
fn effects(commands: &[Command]) -> Vec<(Command, u32, Parameters)> {
    let mut parameters = [Parameters::default(); 2];
    let mut selected = 0..0;
    let mut effects = Vec::new();
    for command in commands {
        match command {
            Command::SetComponentIndex(index) => {
                let index = *index as usize;
                selected = index..index + 1;
            }
            Command::SetAllComponents => selected = 0..2,
            Command::OverrideParameters(new) => {
                for component in &mut parameters[selected.clone()] {
                    component.set(new);
                }
            }
            command => {
                assert_eq!(selected.len(), 1);
                let mut used = parameters[selected.start];
                match command {
                    // Only a swap uses its source, and it uses nothing else.
                    Command::Swap => {
                        used.image_digest = None;
                        used.image_size = None;
                    }
                    Command::ImageMatch => used.source_component = None,
                    _ => used = Parameters::default(),
                }
                effects.push((*command, selected.start as u32, used));
            }
        }
    }
    effects
}

/// The manifest of sample 21 does the same as the commands for its MCUboot image,
/// apart from the digest and the size, which only cover the body here. Sample 02
/// does not say how to install it.
#[test]
fn the_commands_do_the_same_as_for_mcuboot() {
    for (image, sequences) in [
        (
            SWAP,
            &[Sequence::Install, Sequence::Validate, Sequence::Invoke][..],
        ),
        (BOOT_ONLY, &[Sequence::Validate, Sequence::Invoke]),
    ] {
        let mut system = System::new(image);
        let opened = system.open(&[trusted()]).unwrap();
        for &sequence in sequences {
            let found = effects(&system.sequence(&opened, sequence));
            let expected = effects(&synthesized(sequence, DIGEST, BODY));
            assert!(!expected.is_empty());
            assert_eq!(found, expected, "{sequence:?}");
        }
    }
    let mut system = System::new(BOOT_ONLY);
    let opened = system.open(&[trusted()]).unwrap();
    assert_eq!(system.sequence(&opened, Sequence::Install), []);
}

/// Every field that is not signed, with other values.
#[test]
fn the_fields_have_to_agree() {
    let mut image = SWAP.to_vec();
    // The slot ends a few bytes after the image, so these all differ.
    assert!(!image.len().is_multiple_of(PAGE));
    let size = image.len() as u32;
    let slot = size.next_multiple_of(PAGE as u32);
    for (what, at) in [
        ("magic", 0),
        ("header size", 4),
        ("body size", 8),
        ("envelope magic", BODY_END),
        ("envelope size", BODY_END + 4),
    ] {
        let right = image[at..at + 4].to_vec();
        let number = u32::from_le_bytes(right.clone().try_into().unwrap());
        let bits = (0..32).map(|bit| number ^ 1 << bit);
        let near = (1..64).flat_map(|by| [number.wrapping_sub(by), number.wrapping_add(by)]);
        // Sums of these are just before or past the end of a u32, or of the slot.
        let ends = [HEADER, BODY, HEADER + BODY, HEADER + BODY + 8, 0]
            .into_iter()
            .flat_map(|before| {
                (0..12).flat_map(move |by| {
                    let end = u32::MAX - before;
                    [end - by, end.wrapping_add(by), slot - before - by]
                })
            });
        for value in bits.chain(near).chain(ends).chain(0..32) {
            if value == number {
                continue;
            }
            image[at..at + 4].copy_from_slice(&value.to_le_bytes());
            match open(&image) {
                Err(Error::NotAuthenticated | Error::ImageBounds) => {}
                result => panic!("{what} {value:#x}: {result:?}"),
            }
        }
        image[at..at + 4].copy_from_slice(&right);
    }
    assert!(open(&image).is_ok());
}

/// The size of the body wraps around the end of a u32, to an envelope that is in the
/// padding. All that is signed is good.
#[test]
fn a_body_cannot_end_before_it_starts() {
    let envelope = &SWAP[BODY_END..];
    let end = 16u32;
    let mut image = SWAP.to_vec();
    image[end as usize..][..envelope.len()].copy_from_slice(envelope);
    image[8..12].copy_from_slice(&end.wrapping_sub(HEADER).to_le_bytes());
    assert_eq!(open(&image).unwrap_err(), Error::ImageBounds);
}

#[test]
fn an_image_ends_in_its_slot() {
    for len in (0..SWAP.len()).step_by(PAGE).skip(1) {
        let result = open(&SWAP[..len]);
        assert_eq!(result.unwrap_err(), Error::ImageBounds, "{len} bytes");
    }
}

/// If the device fails, that is not the fault of the image.
#[test]
fn a_failed_read_is_passed_up() {
    let mut system = System::new(SWAP);
    system.open(&[trusted()]).unwrap();
    let reads = system.rom.reads.take().len();
    assert!(reads > 50);
    for count in 0..reads {
        for (error, expected) in [
            (Error::Device, Error::Device),
            (Error::PowerLoss, Error::PowerLoss),
            // This is bad contents, which cannot be trusted.
            (Error::Ecc, Error::NotAuthenticated),
        ] {
            system.rom.fails = Some((count, error));
            let result = system.open(&[trusted()]);
            assert_eq!(result.unwrap_err(), expected, "read {count}");
            assert_eq!(system.rom.reads.take().len(), count + 1);
        }
    }
}

/// The digest that is compared with the manifest is the one that was signed, even if
/// flash gives another one later, that is right for another manifest.
#[test]
fn the_manifest_that_is_hashed_is_the_one_that_is_signed() {
    let envelope = BODY_END + 8;
    let mut other = SWAP.to_vec();
    // What to report in the last command, which is ignored.
    let last = SWAP.len() - 1;
    assert_eq!(other[last - 1..], [3, 15]);
    other[last] = 14;
    let digest = sha256(&other[envelope + HASHED..]);
    other[envelope + 13..][..32].copy_from_slice(&digest);
    // Only the signature is wrong.
    assert_eq!(open(&other).unwrap_err(), Error::NotAuthenticated);

    let mut system = System::new(SWAP);
    system.open(&[trusted()]).unwrap();
    let reads = system.rom.reads.take();
    let mut data = system.rom.data.clone();
    data[..other.len()].copy_from_slice(&other);
    let mut accepted = 0;
    for count in 0..=reads.len() {
        system.rom.changes = Some((count, data.clone()));
        if system.open(&[trusted()]).is_ok() {
            accepted += 1;
            // What differs was read before that.
            let is_read = |(from, len): &(usize, usize)| (*from..from + len).contains(&last);
            assert!(reads[..count].iter().any(is_read), "after {count} reads");
        }
        system.rom.reads.take();
    }
    assert!(accepted > 0);
}

fn sha256(data: &[u8]) -> [u8; 32] {
    let mut hasher = DigestHasher::like(&DIGEST);
    hasher.update(data);
    let Digest::Sha256(digest) = hasher.finish();
    digest
}

/// Sample 21 with another sequence number, and the key that it is signed with then.
fn numbered(number: u64) -> (Vec<u8>, Anchor) {
    let key = SigningKey::from_slice(&[1; 32]).unwrap();
    let point = key.verifying_key().to_sec1_point(false);
    let spki = [&trusted_spki()[..26], point.as_bytes()].concat();

    let (start, envelope) = SWAP.split_at(BODY_END + 8);
    let (before, hashed) = envelope.split_at(HASHED);
    // The head, the map, the version, and a number that takes one byte.
    assert_eq!(hashed[..7], [0x58, 111, 0xa7, 1, 1, 2, 0]);
    let encoded = match number {
        0..24 => vec![number as u8],
        _ => {
            assert!(number > u32::MAX.into(), "this would have a shorter form");
            [&[0x1b][..], &number.to_be_bytes()].concat()
        }
    };
    let mut hashed = [&hashed[..6], &encoded, &hashed[7..]].concat();
    hashed[1] = (hashed.len() - 2) as u8;

    let mut before = before.to_vec();
    before[13..45].copy_from_slice(&sha256(&hashed));
    before[57..89].copy_from_slice(&sha256(&spki));
    // The `Sig_structure`, which ends with the `SUIT_Digest`.
    let signed = [
        &b"\x84\x6aSignature1\x43\xa1\x01\x28\x40\x58\x24"[..],
        &before[9..45],
    ];
    let signature: Signature = key.sign_prehash(&sha256(&signed.concat())).unwrap();
    before[92..156].copy_from_slice(&signature.to_bytes());

    let envelope = [before, hashed].concat();
    let mut image = [start, &envelope].concat();
    image[BODY_END + 4..][..4].copy_from_slice(&(envelope.len() as u32).to_le_bytes());
    (image, from_spki(&spki, HEADER).unwrap())
}

/// It was read when the image was opened, and nothing is read for it after that.
#[test]
fn the_counter_is_the_sequence_number() {
    let sample = |image: &[u8]| (image.to_vec(), trusted());
    let numbers = [0, 1, 1 << 32, 0x0102_0304_0506_0708, u64::MAX];
    let mut cases = vec![
        (sample(BOOT_ONLY), 0),
        (sample(sample!("14-security-counter")), 3),
    ];
    cases.extend(numbers.map(|number| (numbered(number), number)));
    for ((image, anchor), number) in cases {
        let mut system = System::new(&image);
        let opened = system.open(&[anchor]).unwrap();
        system.rom.reads.take();
        assert_eq!(system.counter(&opened, true), Ok(number));
        // The other formats need a match, so this one does as well.
        let result = system.counter(&opened, false);
        assert_eq!(result, Err(Error::CommandRefused), "{number}");
        assert_eq!(system.rom.reads.take(), []);
    }
}

/// This is how a new image is compared with the current one.
#[test]
fn an_image_in_the_upgrade_slot_has_a_counter() {
    let (image, anchor) = numbered(5);
    let mut system = System::new(&image);
    let limit = system.rom.limit;
    let opened = system.open(&[anchor]).unwrap();
    system.rom.data.copy_within(..limit, limit);
    system.rom.data[..limit].fill(0);
    system.rom.limit = system.rom.data.len();
    assert_eq!(system.counter_in_upgrade(&opened), Ok(5));
}
