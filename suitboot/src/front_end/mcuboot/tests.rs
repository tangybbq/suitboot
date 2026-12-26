// SPDX-License-Identifier: Apache-2.0

//! What is accepted, for the samples in `docs/suit/samples` and for metadata
//! that is put together here. The tests in `sim` sign images of their own.
//!
//! Opening an image does not compare it with its digest. So the metadata here
//! can be changed in any way without signing it again, as long as the digest
//! stays what it was.

extern crate std;

use core::cell::Cell;
use std::vec;
use std::vec::Vec;

use super::*;
use crate::boot::boot;
use crate::command::{PRIMARY, Parameters, UPGRADE};
use crate::layout::{Layout, Slot};
use crate::pages::{Pages, Reading};

const PAGE: usize = 64;

/// Flash that is only read. The image is at the start, and must be all that is
/// read of the first `limit` bytes.
struct Rom {
    data: Vec<u8>,
    limit: usize,
    /// How many reads succeed before one fails, and what with.
    fails: Option<(usize, Error)>,
    reads: Cell<usize>,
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

    fn read(&self, offset: u32, buf: &mut [u8]) -> Result<(), Error> {
        self.read_unstable(offset, buf)
    }

    fn read_unstable(&self, offset: u32, buf: &mut [u8]) -> Result<(), Error> {
        let start = offset as usize;
        assert!(start + buf.len() <= self.limit, "read outside of the image");
        let reads = self.reads.replace(self.reads.get() + 1);
        if let Some((count, error)) = self.fails
            && reads == count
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

/// A primary slot that is just large enough for an image, and an empty upgrade
/// slot.
struct System {
    rom: Rom,
    layout: Layout,
}

impl System {
    fn new(image: &[u8]) -> Self {
        let mut data = image.to_vec();
        data.resize(image.len().next_multiple_of(PAGE), 0xff);
        let limit = data.len();
        // This is more than the trailer needs, so it does not limit the image.
        data.resize(limit * 5 + 64 * PAGE, 0xff);
        let size = data.len();
        let mut rom = Rom {
            data,
            limit,
            fails: None,
            reads: Cell::new(0),
        };
        let primary = Slot::new(0, 0, limit as u32);
        let upgrade = Slot::new(0, limit as u32, (size - limit) as u32);
        let layout = Layout::new(&[&mut rom], primary, upgrade).unwrap();
        System { rom, layout }
    }

    fn open(&mut self, anchors: &[TrustAnchor]) -> Result<FrontEnd, Error> {
        let pages = {
            let devices: &[&mut dyn Flash] = &[&mut self.rom];
            Pages::from_layout(devices, &self.layout).unwrap()
        };
        let image = ImageView::primary(&pages, Reading::Stable);
        assert_eq!(image.size() as usize, self.rom.limit);
        let mut data = vec![0; Buffer::minimum_size(&self.layout) as usize];
        let mut buffer = Buffer::new(&self.layout, &mut data).unwrap();
        FrontEnd::open(&[&mut self.rom], &image, anchors, &mut buffer)
    }

    /// Boot, and give where in the image it starts.
    fn boot(&mut self, anchors: &[TrustAnchor]) -> Result<u32, Error> {
        self.rom.limit = self.rom.data.len();
        let mut data = vec![0; Buffer::minimum_size(&self.layout) as usize];
        let mut buffer = Buffer::new(&self.layout, &mut data).unwrap();
        boot(&mut [&mut self.rom], &self.layout, anchors, &mut buffer).map(|start| start.offset())
    }
}

fn open(image: &[u8]) -> Result<FrontEnd, Error> {
    System::new(image).open(&[trusted()])
}

/// Whether the image is refused by [`FrontEnd::open`], and with an error that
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
            "../../../../docs/suit/samples/",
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

fn trusted() -> TrustAnchor {
    TrustAnchor::from_spki(trusted_spki()).unwrap()
}

#[test]
fn a_key_knows_its_hash() {
    // This is the KEYHASH that `mcuboot.txt` shows for sample 02.
    let expected = [
        0xe3, 0x04, 0x66, 0xf6, 0xb8, 0x47, 0x0c, 0x1f, 0x29, 0x07, 0x0b, 0x17, 0xf1, 0xe2, 0xd3,
        0xe9, 0x4d, 0x44, 0x5e, 0x3f, 0x60, 0x80, 0x87, 0xfd, 0xc7, 0x11, 0xe4, 0x38, 0x2b, 0xb5,
        0x38, 0xb6,
    ];
    assert_eq!(trusted().hash, Digest::Sha256(expected));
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
        assert_eq!(TrustAnchor::from_spki(&spki), None, "bit {at}");
    }
    for len in 0..good.len() {
        assert_eq!(TrustAnchor::from_spki(&good[..len]), None, "{len} bytes");
    }
    let mut longer = good.to_vec();
    longer.push(0);
    assert_eq!(TrustAnchor::from_spki(&longer), None);
    // The compressed point, with the lengths that it would have.
    let mut compressed = good[..59].to_vec();
    compressed[1] = 0x39;
    compressed[24] = 0x22;
    compressed[26] = 0x02 | good[90] & 1;
    assert_eq!(TrustAnchor::from_spki(&compressed), None);
    // The same point, but with the lengths of the other form.
    compressed[..26].copy_from_slice(&good[..26]);
    assert_eq!(TrustAnchor::from_spki(&compressed), None);
    // The point at infinity, padded to the right length.
    let mut infinity = good.to_vec();
    infinity[26..].fill(0);
    assert_eq!(TrustAnchor::from_spki(&infinity), None);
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
    // The security counter is ignored for now.
    ("14", sample!("14-security-counter"), true),
    // So are the other protected TLVs that only add information.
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
    let front_end = open(sample!("21-swap")).unwrap();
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
        let mut system = System::new(&[0; PAGE]);
        let mut data = [0; 256];
        let mut buffer = Buffer::new(&system.layout, &mut data).unwrap();
        let mut commands = front_end.commands(sequence);
        let devices: &[&mut dyn Flash] = &[&mut system.rom];
        for command in expected {
            let next = front_end.next(&mut commands, devices, None, &mut buffer);
            assert_eq!(next, Ok(Some(*command)), "{sequence:?}");
        }
        let end = front_end.next(&mut commands, devices, None, &mut buffer);
        assert_eq!(end, Ok(None), "{sequence:?}");
    }
    let expected = Content {
        offset: 0,
        size: 0x200 + 4096,
        start: 0x200,
    };
    assert_eq!(front_end.content(), expected);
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
            let front_end = open(&parts.build()).unwrap();
            let size = 32 + body + protected.map_or(0, |len| 8 + len);
            let expected = Content {
                offset: 0,
                size: size as u32,
                start: 32,
            };
            assert_eq!(front_end.content(), expected);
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
    assert!(Parts::protecting(&[&tlv(0x50, &[0; 4])[..], dependency].concat()).is_refused());
    assert!(Parts::with(&[dependency, good]).is_refused());
    assert!(Parts::with(&[good, dependency]).is_refused());
}

#[test]
fn other_tlvs_are_ignored() {
    let refused = [KEY_HASH, SHA256, SHA384, SHA512, ECDSA_SIGNATURE];
    let good = &good_tlvs().concat();
    for kind in (0..0x100).chain([0x1010, 0x4000, 0xffff]) {
        if refused.contains(&kind) || kind == DEPENDENCY {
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
    let reads = system.rom.reads.get();
    assert!(reads > 10);
    for count in 0..reads {
        for (error, expected) in [
            (Error::Device, Error::Device),
            (Error::PowerLoss, Error::PowerLoss),
            // This is bad contents, which cannot be trusted.
            (Error::Ecc, Error::NotAuthenticated),
        ] {
            system.rom.reads.set(0);
            system.rom.fails = Some((count, error));
            assert_eq!(system.open(&[trusted()]).unwrap_err(), expected, "{count}");
        }
    }
}
