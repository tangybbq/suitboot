// SPDX-License-Identifier: Apache-2.0

//! What is accepted, for the samples in `docs/suit/samples` and for metadata
//! that is put together here. The tests in `sim` sign images of their own.
//!
//! This is used twice, so that both implementations have the same cases: in the
//! unit tests of this crate, and in `sim/tests/mcuboot/front_end.rs`, which runs
//! the C. The module that it is in has the types, and a `System` that opens and
//! boots images.
//!
//! Opening an image does not compare it with its digest. So the metadata here
//! can be changed in any way without signing it again, as long as the digest
//! stays what it was.

use std::cell::RefCell;

use super::*;

pub(crate) const PAGE: usize = 64;

/// Flash that is only read. The image is at the start, and must be all that is
/// read of the first `limit` bytes.
pub(crate) struct Rom {
    pub(crate) data: Vec<u8>,
    pub(crate) limit: usize,
    /// How many reads succeed before one fails, and what with.
    fails: Option<(usize, Error)>,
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
        let number = reads.len();
        reads.push((start, buf.len()));
        if let Some((count, error)) = self.fails
            && number == count
        {
            return Err(error);
        }
        buf.copy_from_slice(&self.data[start..][..buf.len()]);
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
            reads: RefCell::new(Vec::new()),
        }
    }

    /// The primary slot, and then the upgrade slot.
    pub(crate) fn slots(&self) -> [Slot; 2] {
        let (limit, size) = (self.limit as u32, self.data.len() as u32);
        [Slot::new(0, 0, limit), Slot::new(0, limit, size - limit)]
    }
}

fn open(image: &[u8]) -> Result<Opened, Error> {
    System::new(image).open(&[trusted()])
}

/// Whether the image is refused by `open`, and with an error that
/// says that the image is wrong, and not the device.
fn is_refused(image: &[u8]) -> bool {
    match open(image) {
        Ok(_) => false,
        Err(Error::NotAuthenticated | Error::ImageBounds) => true,
        Err(error) => panic!("unexpected {error:?}"),
    }
}

macro_rules! sample {
    ($name:literal) => {
        include_bytes!(concat!(
            "../../../../../docs/suit/samples/",
            $name,
            "/mcuboot-signed.bin"
        ))
    };
}

/// Where the body of the samples ends.
const SAMPLE_BODY_END: usize = 0x200 + 4096;

/// The key that signed the P-256 samples. It is the data of the PUBKEY TLV of
/// sample 03, which comes after the digest.
fn trusted_spki() -> &'static [u8] {
    &sample!("03-ecdsa-p256-pubkey")[SAMPLE_BODY_END + 4 + 36 + 4..][..91]
}

fn trusted() -> Anchor {
    from_spki(trusted_spki()).unwrap()
}

#[test]
fn a_key_knows_its_hash() {
    // This is the KEYHASH that `mcuboot.txt` shows for sample 02.
    let expected = [
        0xe3, 0x04, 0x66, 0xf6, 0xb8, 0x47, 0x0c, 0x1f, 0x29, 0x07, 0x0b, 0x17, 0xf1, 0xe2, 0xd3,
        0xe9, 0x4d, 0x44, 0x5e, 0x3f, 0x60, 0x80, 0x87, 0xfd, 0xc7, 0x11, 0xe4, 0x38, 0x2b, 0xb5,
        0x38, 0xb6,
    ];
    assert_eq!(hash_of(&trusted()), Digest::Sha256(expected));
}

#[test]
fn a_key_has_to_be_valid() {
    let good = trusted_spki();
    // Change each bit. That either breaks the structure or moves the point off
    // the curve, as no other point has one coordinate the same and the other
    // only one bit away from this one.
    for at in 0..good.len() * 8 {
        let mut spki = good.to_vec();
        spki[at / 8] ^= 1 << (at % 8);
        assert!(from_spki(&spki).is_none(), "bit {at}");
    }
    for len in 0..good.len() {
        assert!(from_spki(&good[..len]).is_none(), "{len} bytes");
    }
    let mut longer = good.to_vec();
    longer.push(0);
    assert!(from_spki(&longer).is_none());
    // The compressed point, with the lengths that it would have.
    let mut compressed = good[..59].to_vec();
    compressed[1] = 0x39;
    compressed[24] = 0x22;
    compressed[26] = 0x02 | good[90] & 1;
    assert!(from_spki(&compressed).is_none());
    // The same point, but with the lengths of the other form.
    compressed[..26].copy_from_slice(&good[..26]);
    assert!(from_spki(&compressed).is_none());
    // The point at infinity, padded to the right length.
    let mut infinity = good.to_vec();
    infinity[26..].fill(0);
    assert!(from_spki(&infinity).is_none());
}

/// Every sample, and whether it is accepted.
const SAMPLES: [(&str, &[u8], bool); 23] = [
    // There is no signature.
    ("01", sample!("01-hash-only"), false),
    ("02", sample!("02-ecdsa-p256"), true),
    // The key is only in the metadata, and no key hash says which it is.
    ("03", sample!("03-ecdsa-p256-pubkey"), false),
    // The digest is SHA-384, and the key is not one that this build can have.
    ("04", sample!("04-ecdsa-p384"), false),
    // The same goes for the signatures of these.
    ("05", sample!("05-ed25519"), false),
    ("06", sample!("06-ed25519-pure"), false),
    ("07", sample!("07-rsa-2048"), false),
    ("08", sample!("08-rsa-3072"), false),
    // These have a flag that says that they are encrypted.
    ("09", sample!("09-enc-kw128"), false),
    ("10", sample!("10-enc-kw256"), false),
    ("11", sample!("11-enc-ec256"), false),
    ("12", sample!("12-enc-x25519"), false),
    ("13", sample!("13-enc-rsa2048"), false),
    // Nothing compares the security counter yet.
    ("14", sample!("14-security-counter"), true),
    // The other protected TLVs that only add information are ignored.
    ("15", sample!("15-uuid-vid-cid"), true),
    ("16", sample!("16-dependency"), false),
    ("17", sample!("17-boot-record"), true),
    // The flag says that it is compressed.
    ("18", sample!("18-compression"), false),
    ("19", sample!("19-custom-tlv"), true),
    // How to install it is not in the metadata, so this is like 21.
    ("20", sample!("20-overwrite"), true),
    ("21", sample!("21-swap"), true),
    // The flags say that these run from another address, or from RAM.
    ("22", sample!("22-direct-xip"), false),
    ("23", sample!("23-ram-load"), false),
];

#[test]
fn the_samples_are_accepted_or_refused() {
    for (name, image, is_accepted) in SAMPLES {
        assert_eq!(open(image).is_ok(), is_accepted, "{name}");
        let started = System::new(image).boot(&[trusted()]);
        let expected = if is_accepted {
            Ok(0x200)
        } else {
            Err(Error::NotAuthenticated)
        };
        assert_eq!(started, expected, "{name}");

        // Nothing is accepted without the key.
        assert!(System::new(image).open(&[]).is_err(), "{name}");
    }
}

/// These are signed by the trusted key, and only have one thing that is not
/// supported. Without that, the signature is good, but the digest covers it.
#[test]
fn the_samples_are_refused_for_the_right_reason() {
    const FLAGS: usize = 16;
    for (name, image, at) in [
        ("09", sample!("09-enc-kw128").as_slice(), FLAGS),
        ("10", sample!("10-enc-kw256"), FLAGS),
        ("11", sample!("11-enc-ec256"), FLAGS),
        ("16", sample!("16-dependency"), SAMPLE_BODY_END + 4),
        ("18", sample!("18-compression"), FLAGS),
        ("22", sample!("22-direct-xip"), FLAGS),
        ("23", sample!("23-ram-load"), FLAGS),
    ] {
        let mut image = image.to_vec();
        // This also makes the type of the dependency one that is ignored.
        image[at..at + 2].fill(0);
        assert!(open(&image).is_ok(), "{name}");
        let started = System::new(&image).boot(&[trusted()]);
        assert_eq!(started, Err(Error::NotAuthenticated), "{name}");
    }
}

/// The commands for `docs/suit/samples/21-swap` are those in its `suit.edn`,
/// with these differences:
///
/// - The digest and the size cover the header as well as the body.
/// - That sets them for both components at once, in a shared sequence that is
///   run before each of the others. Here, each sequence sets what it uses.
#[test]
fn the_commands_are_those_of_a_manifest() {
    let opened = open(sample!("21-swap")).unwrap();
    let content = Parameters {
        // The SHA256 TLV in `mcuboot.txt`.
        image_digest: Some(Digest::Sha256([
            0x40, 0xc6, 0xe4, 0x17, 0x98, 0x09, 0xb2, 0xe7, 0xc0, 0x3c, 0xd6, 0x00, 0x0c, 0x8d,
            0xbc, 0x64, 0xa0, 0x6e, 0x34, 0x23, 0xf1, 0xdc, 0xa3, 0x18, 0x23, 0x9a, 0xb5, 0x81,
            0x69, 0xa1, 0x2a, 0xea,
        ])),
        image_size: Some(0x200 + 4096),
        source_component: None,
    };
    let with_source = Parameters {
        source_component: Some(UPGRADE),
        ..content
    };
    let install = [
        // From the shared sequence, and the source that is set just before the
        // swap in the manifest.
        Command::SetComponentIndex(PRIMARY),
        Command::OverrideParameters(with_source),
        Command::SetComponentIndex(UPGRADE),
        Command::OverrideParameters(content),
        Command::ImageMatch,
        Command::SetComponentIndex(PRIMARY),
        Command::Swap,
        Command::ImageMatch,
    ];
    let validate = [
        Command::SetComponentIndex(PRIMARY),
        Command::OverrideParameters(content),
        Command::ImageMatch,
    ];
    let invoke = [Command::SetComponentIndex(PRIMARY), Command::Invoke];
    for (sequence, expected) in [
        (Sequence::Install, &install[..]),
        (Sequence::Validate, &validate),
        (Sequence::Invoke, &invoke),
    ] {
        assert_eq!(opened.sequence(sequence), expected, "{sequence:?}");
    }
    let expected = Content {
        offset: 0,
        size: 0x200 + 4096,
        start: 0x200,
    };
    assert_eq!(opened.content, expected);
}

/// An image that is put together from its parts. It does not match its digest.
#[derive(Clone)]
struct Parts {
    header: [u8; 32],
    body: Vec<u8>,
    /// The TLVs of each area, without what it starts with.
    protected: Option<Vec<u8>>,
    unprotected: Vec<u8>,
}

fn tlv(kind: u16, data: &[u8]) -> Vec<u8> {
    let mut tlv = kind.to_le_bytes().to_vec();
    tlv.extend((data.len() as u16).to_le_bytes());
    tlv.extend(data);
    tlv
}

fn area(magic: u16, tlvs: &[u8]) -> Vec<u8> {
    let mut area = magic.to_le_bytes().to_vec();
    area.extend((tlvs.len() as u16 + 4).to_le_bytes());
    area.extend(tlvs);
    area
}

/// The three TLVs of sample 02: the digest, the key hash and the signature.
fn good_tlvs() -> [Vec<u8>; 3] {
    let tlvs = &sample!("02-ecdsa-p256")[SAMPLE_BODY_END + 4..];
    [
        tlvs[..36].to_vec(),
        tlvs[36..72].to_vec(),
        tlvs[72..].to_vec(),
    ]
}

impl Parts {
    fn new() -> Self {
        let mut header = [0; 32];
        header[..4].copy_from_slice(&MAGIC.to_le_bytes());
        header[8..10].copy_from_slice(&32u16.to_le_bytes());
        Parts {
            header,
            body: vec![0xa5; 16],
            protected: None,
            unprotected: good_tlvs().concat(),
        }
    }

    fn with(tlvs: &[&[u8]]) -> Self {
        Parts {
            unprotected: tlvs.concat(),
            ..Self::new()
        }
    }

    fn protecting(tlvs: &[u8]) -> Self {
        Parts {
            protected: Some(tlvs.to_vec()),
            ..Self::new()
        }
    }

    fn build(&self) -> Vec<u8> {
        let mut image = self.header.to_vec();
        image[12..16].copy_from_slice(&(self.body.len() as u32).to_le_bytes());
        image.extend(&self.body);
        if let Some(tlvs) = &self.protected {
            image[10..12].copy_from_slice(&(tlvs.len() as u16 + 4).to_le_bytes());
            image.extend(area(PROTECTED_MAGIC, tlvs));
        }
        image.extend(area(UNPROTECTED_MAGIC, &self.unprotected));
        image
    }

    /// Add a TLV that is ignored, so that the image ends with its last page.
    fn build_full(mut self) -> Vec<u8> {
        let len = self.build().len() + 4;
        let rest = len.next_multiple_of(PAGE) - len;
        self.unprotected.extend(tlv(0xa0, &vec![0; rest]));
        let image = self.build();
        assert!(image.len().is_multiple_of(PAGE));
        image
    }

    fn is_refused(&self) -> bool {
        is_refused(&self.build())
    }
}

#[test]
fn the_parts_can_have_any_size() {
    for body in 1..100 {
        for protected in [None, Some(0), Some(1), Some(77)] {
            let mut parts = Parts::new();
            parts.body.resize(body, 0);
            parts.protected = protected.map(|len| tlv(0xa0, &vec![0; len]));
            let opened = open(&parts.build()).unwrap();
            let size = 32 + body + protected.map_or(0, |len| 8 + len);
            let expected = Content {
                offset: 0,
                size: size as u32,
                start: 32,
            };
            assert_eq!(opened.content, expected);
        }
    }
    // An area can be empty.
    assert!(!Parts::protecting(&[]).is_refused());
    // This checks that nothing is read after the end of the slot.
    assert!(open(&Parts::new().build_full()).is_ok());
}

#[test]
fn the_header_has_to_be_supported() {
    for bit in 0..32 {
        let mut magic = Parts::new();
        magic.header[bit / 8] ^= 1 << (bit % 8);
        assert!(magic.is_refused(), "magic bit {bit}");
        let mut flags = Parts::new();
        flags.header[16 + bit / 8] ^= 1 << (bit % 8);
        assert!(flags.is_refused(), "flag {bit}");
    }
    // The load address, the version and the padding do not matter here.
    let mut parts = Parts::new();
    parts.header[4..8].fill(0xff);
    parts.header[20..].fill(0xff);
    assert!(!parts.is_refused());

    // The body starts in the header, but the TLVs are where they should be.
    let mut image = Parts::new().build();
    image[8..10].copy_from_slice(&31u16.to_le_bytes());
    image[12..16].copy_from_slice(&17u32.to_le_bytes());
    assert!(is_refused(&image));
    // There is no body.
    let mut parts = Parts::new();
    parts.body.clear();
    assert!(parts.is_refused());
    parts.protected = Some(tlv(0xa0, &[0; 16]));
    assert!(parts.is_refused());
}

#[test]
fn the_sizes_have_to_agree() {
    // Every other size of either area, or of the body, moves something.
    let image = Parts::protecting(&tlv(0xa0, &[0xff; 16])).build_full();
    assert!(!is_refused(&image));
    let protected = 32 + 16;
    let unprotected = protected + 24;
    for (what, at) in [
        ("header", 8),
        ("protected", 10),
        ("body, low", 12),
        ("body, high", 14),
        ("protected magic", protected),
        ("protected area", protected + 2),
        ("protected TLV", protected + 4 + 2),
        ("unprotected magic", unprotected),
        ("unprotected area", unprotected + 2),
        ("digest", unprotected + 4 + 2),
    ] {
        let right = u16::from_le_bytes([image[at], image[at + 1]]);
        for value in (0..512).chain(0x6900..0x6910).chain(0xff00..=0xffff) {
            let mut image = image.clone();
            image[at..at + 2].copy_from_slice(&u16::to_le_bytes(value));
            // The unprotected area may also end before the TLV that is ignored.
            let shorter = 4 + good_tlvs().concat().len() as u16;
            let is_good = value == right || (what == "unprotected area" && value == shorter);
            assert_eq!(is_refused(&image), !is_good, "{what} {value:#x}");
        }
    }

    // One of the two says that there is a protected area.
    let mut parts = Parts::protecting(&[]).build();
    parts[10..12].fill(0);
    assert!(is_refused(&parts));
    let mut parts = Parts::new().build();
    parts[10] = 4;
    assert!(is_refused(&parts));

    // The sum of these is past the end of a u32.
    let mut parts = Parts::new().build();
    parts[12..16].fill(0xff);
    assert_eq!(open(&parts).unwrap_err(), Error::ImageBounds);
    parts[12..16].copy_from_slice(&(u32::MAX - 32).to_le_bytes());
    assert_eq!(open(&parts).unwrap_err(), Error::ImageBounds);
    parts[12..16].copy_from_slice(&(u32::MAX - 34).to_le_bytes());
    assert_eq!(open(&parts).unwrap_err(), Error::ImageBounds);
}

#[test]
fn an_image_ends_in_its_slot() {
    let image = Parts::new().build_full();
    for len in (0..image.len()).step_by(PAGE).skip(1) {
        assert!(is_refused(&image[..len]), "{len} bytes");
    }
    // The area ends one byte after the slot.
    let mut parts = image.clone();
    let area = 32 + 16;
    let size = (image.len() - area) as u16;
    parts[area + 2..area + 4].copy_from_slice(&(size + 1).to_le_bytes());
    assert_eq!(open(&parts).unwrap_err(), Error::ImageBounds);
    // The last TLV does as well, which is only ignored.
    let last = area + 4 + good_tlvs().concat().len();
    assert_eq!(parts[last], 0xa0);
    parts[last + 2] += 1;
    assert_eq!(open(&parts).unwrap_err(), Error::ImageBounds);
    // The body fills it, up to where there is no longer room for an area.
    for left in 0..8 {
        let mut parts = image.clone();
        let body = image.len() as u32 - 32 - left;
        parts[12..16].copy_from_slice(&body.to_le_bytes());
        let at = image.len() - left as usize;
        for (index, byte) in area_start(UNPROTECTED_MAGIC, left as u16)
            .iter()
            .enumerate()
        {
            if let Some(place) = parts.get_mut(at + index) {
                *place = *byte;
            }
        }
        assert!(is_refused(&parts), "{left} left");
    }
}

fn area_start(magic: u16, size: u16) -> [u8; 4] {
    let ([a, b], [c, d]) = (magic.to_le_bytes(), size.to_le_bytes());
    [a, b, c, d]
}

#[test]
fn a_tlv_ends_in_its_area() {
    let good = good_tlvs().concat();
    // A few bytes that are not a TLV, and one that is longer than what is left.
    for rest in [
        &[0xa0][..],
        &[0xa0, 0],
        &[0xa0, 0, 0],
        &[0xa0, 0, 1, 0],
        &[0xa0, 0, 2, 0, 0],
        &[0xa0, 0, 0xff, 0xff, 0],
    ] {
        assert!(Parts::with(&[&good, rest]).is_refused(), "{rest:x?}");
        assert!(Parts::protecting(rest).is_refused(), "{rest:x?}");
    }
    for rest in [&[0xa0, 0, 0, 0][..], &[0xa0, 0, 1, 0, 0]] {
        assert!(!Parts::with(&[&good, rest]).is_refused(), "{rest:x?}");
        assert!(!Parts::protecting(rest).is_refused(), "{rest:x?}");
    }
}

#[test]
fn there_is_one_digest() {
    let [digest, hash, signature] = &good_tlvs();
    assert!(Parts::with(&[hash, signature]).is_refused());
    assert!(Parts::with(&[digest, digest, hash, signature]).is_refused());
    assert!(Parts::with(&[digest, hash, signature, digest]).is_refused());
    for (kind, len) in [(SHA384, 48), (SHA512, 64)] {
        let other = &tlv(kind, &[0; 64][..len]);
        assert!(Parts::with(&[digest, other, hash, signature]).is_refused());
        assert!(Parts::with(&[other, hash, signature]).is_refused());
    }
    // The order does not matter.
    assert!(!Parts::with(&[hash, signature, digest]).is_refused());

    for len in [0, 31, 33, 64] {
        let mut data = digest[4..].to_vec();
        data.resize(len, 0);
        let wrong = tlv(SHA256, &data);
        assert!(
            Parts::with(&[&wrong, hash, signature]).is_refused(),
            "{len}"
        );
    }
    // One that is too short is not completed with what comes after it.
    let short = tlv(SHA256, &digest[4..35]);
    let next = tlv(0x5000 | u16::from(digest[35]), &[]);
    assert!(Parts::with(&[&short, &next, hash, signature]).is_refused());
    // The signature is over all of it.
    for bit in 0..256 {
        let mut wrong = digest.clone();
        wrong[4 + bit / 8] ^= 1 << (bit % 8);
        assert!(
            Parts::with(&[&wrong, hash, signature]).is_refused(),
            "{bit}"
        );
    }
}

#[test]
fn a_signature_needs_the_hash_of_a_trusted_key() {
    let [digest, hash, signature] = &good_tlvs();
    let is_refused = |tlvs: &[&[u8]]| Parts::with(tlvs).is_refused();
    assert!(!is_refused(&[digest, hash, signature]));
    assert!(is_refused(&[digest]));
    assert!(is_refused(&[digest, hash]));
    assert!(is_refused(&[digest, signature]));
    assert!(is_refused(&[digest, signature, hash]));
    // A key in the metadata says nothing.
    let key = &tlv(0x02, trusted_spki());
    assert!(is_refused(&[digest, key, signature]));
    assert!(!is_refused(&[digest, hash, key, signature]));

    for bit in 0..256 {
        let mut wrong = hash.clone();
        wrong[4 + bit / 8] ^= 1 << (bit % 8);
        assert!(is_refused(&[digest, &wrong, signature]), "{bit}");
    }
    for len in [0, 1, 31, 33, 72, 73, 1000] {
        let mut data = hash[4..].to_vec();
        data.resize(len, 0);
        let wrong = tlv(KEY_HASH, &data);
        assert!(is_refused(&[digest, &wrong, signature]), "{len}");
        // One that is not known replaces the one before.
        assert!(is_refused(&[digest, hash, &wrong, signature]), "{len}");
    }
}

#[test]
fn one_good_signature_is_enough() {
    let [digest, hash, signature] = &good_tlvs();
    let is_refused = |tlvs: &[&[u8]]| Parts::with(tlvs).is_refused();
    let mut wrong = signature.clone();
    *wrong.last_mut().unwrap() ^= 1;
    let other_hash = &tlv(KEY_HASH, &[7; 32]);
    let good = &[&hash[..], signature].concat();
    let bad = &[&hash[..], &wrong].concat();
    let other = &[&other_hash[..], signature].concat();
    assert!(is_refused(&[digest, bad]));
    assert!(is_refused(&[digest, other]));
    for before in [bad, other] {
        assert!(!is_refused(&[digest, before, good]));
        assert!(!is_refused(&[digest, good, before]));
    }
    // Each hash is only for one signature.
    assert!(is_refused(&[digest, bad, signature]));

    // There is a limit to how many are tried, but those of other keys do not
    // count.
    let most = MOST_TRIES as usize - 1;
    assert!(!is_refused(&[digest, &bad.repeat(most), good]));
    assert!(is_refused(&[digest, &bad.repeat(most + 1), good]));
    assert!(!is_refused(&[digest, &other.repeat(100), good]));
}

#[test]
fn a_signature_has_to_be_strict_der() {
    let [digest, hash, signature] = &good_tlvs();
    let is_refused = |signature: &[u8]| {
        let signature = tlv(ECDSA_SIGNATURE, signature);
        Parts::with(&[digest, hash, &signature]).is_refused()
    };
    let good = &signature[4..];
    assert!(!is_refused(good));
    for len in 0..good.len() {
        assert!(is_refused(&good[..len]), "{len}");
    }
    for bit in 0..good.len() * 8 {
        let mut wrong = good.to_vec();
        wrong[bit / 8] ^= 1 << (bit % 8);
        assert!(is_refused(&wrong), "bit {bit}");
    }
    for len in 1..200 {
        assert!(is_refused(&[good, &vec![0; len]].concat()), "{len} more");
    }

    let encode = |r: &[u8], s: &[u8]| {
        let number = |value: &[u8]| [&[2, value.len() as u8], value].concat();
        let numbers = [number(r), number(s)].concat();
        [&[0x30, numbers.len() as u8][..], &numbers].concat()
    };
    let r = &good[4..][..good[3] as usize];
    let s = &good[4 + r.len() + 2..];
    assert!(!is_refused(&encode(r, s)));
    // A zero in front that is not needed.
    assert!(is_refused(&encode(&[&[0], r].concat(), s)));
    assert!(is_refused(&encode(r, &[&[0], s].concat())));
    // A length with more bytes than it needs.
    let long = [&[0x30, 0x81][..], &good[1..]].concat();
    assert!(is_refused(&long));
    // Numbers that are out of range, or negative.
    for wrong in [&[][..], &[0], &[1], &[0x80], &[0xff; 32], &[0x7f; 33]] {
        assert!(is_refused(&encode(wrong, s)), "{wrong:x?}");
        assert!(is_refused(&encode(r, wrong)), "{wrong:x?}");
        assert!(is_refused(&encode(wrong, wrong)), "{wrong:x?}");
    }
    let order = [
        0, 0xff, 0xff, 0xff, 0xff, 0, 0, 0, 0, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff,
        0xbc, 0xe6, 0xfa, 0xad, 0xa7, 0x17, 0x9e, 0x84, 0xf3, 0xb9, 0xca, 0xc2, 0xfc, 0x63, 0x25,
        0x51,
    ];
    assert!(is_refused(&encode(&order, s)));
    assert!(is_refused(&encode(r, &order)));

    // If (r, s) is good, so is (r, n - s). Signers use either.
    let mut negated = order;
    let mut borrow = 0;
    let padded = [&vec![0; 33 - s.len()], s].concat();
    for index in (0..33).rev() {
        let digit = i32::from(order[index]) - i32::from(padded[index]) - borrow;
        borrow = i32::from(digit < 0);
        negated[index] = digit as u8;
    }
    let start = negated.iter().position(|&byte| byte != 0).unwrap();
    let start = start - usize::from(negated[start] >= 0x80);
    assert_ne!(s, &negated[start..]);
    assert!(!is_refused(&encode(r, &negated[start..])));
}

#[test]
fn what_is_in_the_wrong_area_is_refused() {
    let [digest, hash, signature] = &good_tlvs();
    let good = [&digest[..], hash, signature];
    for (index, tlv) in good.into_iter().enumerate() {
        assert!(Parts::protecting(tlv).is_refused(), "{index}");
        let mut rest = good;
        rest[index] = &[];
        let parts = Parts {
            protected: Some(tlv.to_vec()),
            ..Parts::with(&rest)
        };
        assert!(parts.is_refused(), "{index}");
    }
    assert!(Parts::protecting(&good.concat()).is_refused());
    for kind in [SHA384, SHA512] {
        assert!(Parts::protecting(&tlv(kind, &[0; 64])).is_refused());
    }
}

#[test]
fn an_image_that_depends_on_another_is_refused() {
    let good = &good_tlvs().concat();
    let dependency = &tlv(DEPENDENCY, &[0; 12]);
    assert!(Parts::protecting(dependency).is_refused());
    assert!(Parts::protecting(&[&tlv(COUNTER, &[0; 4])[..], dependency].concat()).is_refused());
    assert!(Parts::with(&[dependency, good]).is_refused());
    assert!(Parts::with(&[good, dependency]).is_refused());
}

#[test]
fn other_tlvs_are_ignored() {
    let refused = [KEY_HASH, SHA256, SHA384, SHA512, ECDSA_SIGNATURE];
    let good = &good_tlvs().concat();
    for kind in (0..0x100).chain([0x1010, 0x4000, 0xffff]) {
        if refused.contains(&kind) || [DEPENDENCY, COUNTER].contains(&kind) {
            continue;
        }
        let other = &tlv(kind, &[0x22; 9]);
        assert!(!Parts::protecting(other).is_refused(), "{kind:#x}");
        assert!(!Parts::with(&[other, good]).is_refused(), "{kind:#x}");
    }
}

/// If the device fails, that is not the fault of the image.
#[test]
fn a_failed_read_is_passed_up() {
    let image = Parts::protecting(&tlv(0xa0, &[0; 70])).build();
    let mut system = System::new(&image);
    system.open(&[trusted()]).unwrap();
    let reads = system.rom.reads.take().len();
    assert!(reads > 10);
    for count in 0..reads {
        for (error, expected) in [
            (Error::Device, Error::Device),
            (Error::PowerLoss, Error::PowerLoss),
            // This is bad contents, which cannot be trusted.
            (Error::Ecc, Error::NotAuthenticated),
        ] {
            system.rom.fails = Some((count, error));
            assert_eq!(system.open(&[trusted()]).unwrap_err(), expected, "{count}");
            assert_eq!(system.rom.reads.take().len(), count + 1);
        }
    }
}

/// A security counter with this value.
fn counter(value: u32) -> Vec<u8> {
    tlv(COUNTER, &value.to_le_bytes())
}

/// The counter of an image, once it matches.
fn counter_of(image: &[u8]) -> Result<u64, Error> {
    let mut system = System::new(image);
    let opened = system.open(&[trusted()]).unwrap();
    system.counter(&opened, true)
}

#[test]
fn an_image_has_a_counter() {
    assert_eq!(counter_of(sample!("14-security-counter")), Ok(3));
    // There is no protected area, or none in it.
    assert_eq!(counter_of(sample!("02-ecdsa-p256")), Ok(0));
    assert_eq!(counter_of(&Parts::new().build()), Ok(0));
    let other = &tlv(0xa0, &[7; 4])[..];
    for tlvs in [&[][..], other] {
        assert_eq!(counter_of(&Parts::protecting(tlvs).build()), Ok(0));
    }
    for value in [0, 1, 0x0102_0304, 1 << 31, u32::MAX] {
        let counter = &counter(value)[..];
        for tlvs in [
            &[counter][..],
            &[counter, other],
            &[other, counter],
            // This one and the next are in two pages.
            &[&tlv(0xa0, &[7; 6]), counter],
            &[&tlv(0xa0, &[7; 2]), counter, other],
        ] {
            let image = Parts::protecting(&tlvs.concat()).build();
            assert_eq!(counter_of(&image), Ok(value.into()), "{tlvs:x?}");
        }
    }
}

/// This is how a new image is compared with the current one.
#[test]
fn an_image_in_the_upgrade_slot_has_a_counter() {
    let mut system = System::new(&Parts::protecting(&counter(5)).build());
    let limit = system.rom.limit;
    let opened = system.open(&[trusted()]).unwrap();
    system.rom.data.copy_within(..limit, limit);
    system.rom.data[..limit].fill(0);
    system.rom.limit = system.rom.data.len();
    assert_eq!(system.counter_in_upgrade(&opened), Ok(5));
}

#[test]
fn the_counter_needs_a_match() {
    for image in [Parts::new(), Parts::protecting(&counter(5))] {
        let mut system = System::new(&image.build());
        let opened = system.open(&[trusted()]).unwrap();
        system.rom.reads.take();
        let result = system.counter(&opened, false);
        assert_eq!(result, Err(Error::CommandRefused));
        assert_eq!(system.rom.reads.take(), []);
    }
}

/// Another reader of the image could take another one of them, or make something
/// else of it.
#[test]
fn a_counter_that_is_not_clear_is_refused() {
    let refuses = |parts: Parts| {
        let result = open(&parts.build());
        assert_eq!(
            result.unwrap_err(),
            Error::NotAuthenticated,
            "{:x?}",
            parts.protected
        );
    };
    let (one, other) = (&counter(5)[..], &tlv(0xa0, &[7; 9])[..]);
    for second in [5, 6] {
        let second = &counter(second)[..];
        refuses(Parts::protecting(&[one, second].concat()));
        refuses(Parts::protecting(&[one, other, second].concat()));
    }
    for len in [0, 1, 2, 3, 5, 8] {
        let wrong = &tlv(COUNTER, &[1; 8][..len])[..];
        for tlvs in [&[wrong][..], &[other, wrong], &[one, wrong], &[wrong, one]] {
            refuses(Parts::protecting(&tlvs.concat()));
        }
    }
    let good = &good_tlvs().concat()[..];
    for wrong in [one, &tlv(COUNTER, &[])] {
        for tlvs in [[wrong, good], [good, wrong]] {
            refuses(Parts::with(&tlvs));
            let parts = Parts {
                protected: Some(one.to_vec()),
                ..Parts::with(&tlvs)
            };
            refuses(parts);
        }
    }
}

/// Its value is only read when it is asked for. Everything before it is read again,
/// and nothing else.
#[test]
fn the_reads_for_a_counter() {
    let reads = |kind| {
        let image = Parts::protecting(&[tlv(kind, &[1; 4]), tlv(0xa0, &[])].concat()).build();
        let mut system = System::new(&image);
        let opened = system.open(&[trusted()]).unwrap();
        let first = system.rom.reads.take();
        system.counter(&opened, true).unwrap();
        (first, system.rom.reads.take())
    };
    let (with, reads_with) = reads(COUNTER);
    let (without, reads_without) = reads(0xa0);
    assert_eq!(with, without);
    // The header, the start of the area, each TLV, and the value.
    let area = [(0, 32), (48, 4), (52, 4), (60, 4)];
    assert_eq!(reads_without, area);
    assert_eq!(reads_with, [&area[..], &[(56, 4)]].concat());
}

/// Flash gives something else once the image was opened. The digest was compared by
/// then, so nothing else would find this.
#[test]
fn a_counter_is_checked_when_it_is_read_again() {
    // Each of these has 16 bytes of TLVs, so that the content ends where it did.
    let first = Parts::protecting(&[counter(5), tlv(0xa0, &[7; 4])].concat()).build();
    let protecting = |tlvs: &[Vec<u8>]| {
        let image = Parts::protecting(&tlvs.concat()).build();
        assert_eq!(image.len(), first.len());
        image
    };
    let patched = |at: usize, bytes: &[u8]| {
        let mut image = first.clone();
        image[at..at + bytes.len()].copy_from_slice(bytes);
        image
    };
    let sized = |len: usize| protecting(&[tlv(COUNTER, &[1; 8][..len]), tlv(0xa0, &[7; 8][len..])]);
    let mut longer = Parts::protecting(&counter(5));
    longer.body.push(0);
    let area = 32 + 16;
    let refused = Err(Error::NotAuthenticated);
    let outside = Err(Error::ImageBounds);
    for (what, second, expected) in [
        ("the same", first.clone(), Ok(5)),
        ("another value", patched(area + 8, &[6]), Ok(6)),
        ("none", protecting(&[tlv(0xa0, &[7; 12])]), Ok(0)),
        ("two", protecting(&[counter(5), counter(5)]), refused),
        ("0 bytes", sized(0), refused),
        ("3 bytes", sized(3), refused),
        ("5 bytes", sized(5), refused),
        ("8 bytes", sized(8), refused),
        ("past the area", patched(area + 6, &[13]), outside),
        ("a TLV past the area", patched(area + 14, &[5]), outside),
        ("a digest", patched(area + 12, &[SHA256 as u8]), refused),
        ("no area", patched(area, &[0]), refused),
        ("a longer area", patched(area + 2, &[21]), refused),
        ("no image", patched(0, &[0]), refused),
        ("a flag", patched(16, &[1]), refused),
        ("a body that is too long", patched(12, &[0xff; 4]), outside),
        // These are good, but the digest was for other ranges.
        ("a longer body", longer.build(), refused),
        (
            "a shorter area",
            Parts::protecting(&counter(5)).build(),
            refused,
        ),
        ("no protected area", Parts::new().build(), refused),
        // The header has 40 bytes, and the body 8.
        (
            "a longer header",
            {
                let mut image = patched(8, &[40]);
                image[12] = 8;
                assert!(open(&image).is_ok());
                image
            },
            refused,
        ),
    ] {
        let mut system = System::new(&first);
        let opened = system.open(&[trusted()]).unwrap();
        system.rom.data[..second.len()].copy_from_slice(&second);
        assert_eq!(system.counter(&opened, true), expected, "{what}");
    }
}

#[test]
fn a_failed_read_of_a_counter_is_passed_up() {
    let mut system = System::new(&Parts::protecting(&counter(5)).build());
    let opened = system.open(&[trusted()]).unwrap();
    system.rom.reads.take();
    assert_eq!(system.counter(&opened, true), Ok(5));
    let reads = system.rom.reads.take().len();
    assert_eq!(reads, 4);
    for count in 0..reads {
        for (error, expected) in [
            (Error::Device, Error::Device),
            (Error::PowerLoss, Error::PowerLoss),
            (Error::Ecc, Error::NotAuthenticated),
        ] {
            system.rom.fails = Some((count, error));
            let result = system.counter(&opened, true);
            assert_eq!(result, Err(expected), "{count}");
            assert_eq!(system.rom.reads.take().len(), count + 1);
        }
    }
}
