// SPDX-License-Identifier: Apache-2.0

//! What is accepted, for the samples in `docs/suit/samples` and for envelopes
//! that are put together here.
//!
//! This is used twice, so that both implementations have the same cases: in the
//! unit tests of this crate, and in `sim/tests/suit/main.rs`, which runs the C.
//! The module that it is in has the types, and `decode`, which reads the
//! envelope in a [`Rom`].

use std::cell::{Cell, RefCell};

use super::*;

#[path = "item.rs"]
pub(crate) mod item;
#[path = "malformed.rs"]
pub(crate) mod malformed;
#[path = "rules.rs"]
mod rules;

use item::{Item, Mistake};

pub(crate) const PAGE: usize = 64;

/// Where the envelope is in the image. The heads of some items are then in two
/// pages.
pub(crate) const OFFSET: u32 = 44;

/// The sequences that are read, in this order.
pub(crate) const SEQUENCES: [Sequence; 3] =
    [Sequence::Install, Sequence::Validate, Sequence::Invoke];

/// The offset and the size of a part of the envelope. In what was decoded, the
/// offset is from the start of that.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Place {
    pub(crate) offset: u32,
    pub(crate) len: u32,
}

impl Place {
    pub(crate) const fn new(offset: u32, len: u32) -> Self {
        Place { offset, len }
    }
}

/// Where everything is that opening an envelope finds.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Places {
    pub(crate) digest: Place,
    pub(crate) digest_bytes: Place,
    pub(crate) protected: Place,
    pub(crate) key_id: Place,
    pub(crate) signature: Place,
    pub(crate) hashed: Place,
    pub(crate) manifest: Place,
}

/// All that was read before the first error.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Outcome {
    pub(crate) places: Option<Places>,
    /// The sequence number, and how many components there are.
    pub(crate) header: Option<(u64, u32)>,
    /// The commands of each of the [`SEQUENCES`].
    pub(crate) commands: [Vec<Command>; 3],
    pub(crate) result: Result<(), Error>,
}

impl Default for Outcome {
    fn default() -> Self {
        Outcome {
            places: None,
            header: None,
            commands: [const { Vec::new() }; 3],
            result: Ok(()),
        }
    }
}

/// Flash that is only read, with the same image in both slots.
pub(crate) struct Rom {
    data: Vec<u8>,
    /// The size of the primary slot. The upgrade slot has the rest.
    limit: usize,
    /// Where the envelope is in the image. Nothing else may be read.
    pub(crate) range: Place,
    /// How many commands of each sequence are read from the upgrade slot, before
    /// the image is in the primary slot.
    pub(crate) moves_after: usize,
    /// How many reads succeed before one fails, and what with.
    fails: Option<(usize, Error)>,
    /// The offset and the length of each read.
    reads: RefCell<Vec<(u32, usize)>>,
    /// Whether anything else was read. This does not panic, as C cannot.
    is_outside: Cell<bool>,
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
        true
    }

    fn can_read_erased(&self) -> bool {
        true
    }

    fn read(&self, offset: u32, buf: &mut [u8]) -> Result<(), Error> {
        self.read_unstable(offset, buf)
    }

    fn read_unstable(&self, offset: u32, buf: &mut [u8]) -> Result<(), Error> {
        let start = offset as usize;
        let mut reads = self.reads.borrow_mut();
        reads.push((offset, buf.len()));
        let first = start % self.limit;
        let from = self.range.offset as usize;
        let is_inside = start < 2 * self.limit
            && first >= from
            && first + buf.len() <= from + self.range.len as usize;
        if !is_inside {
            self.is_outside.set(true);
            return Err(Error::Device);
        }
        if let Some((count, error)) = self.fails
            && reads.len() == count + 1
        {
            return Err(error);
        }
        buf.copy_from_slice(&self.data[start..][..buf.len()]);
        Ok(())
    }

    fn write(&mut self, _offset: u32, _data: &[u8]) -> Result<(), Error> {
        self.is_outside.set(true);
        Err(Error::Device)
    }

    fn erase(&mut self, _offset: u32, _len: u32) -> Result<(), Error> {
        self.is_outside.set(true);
        Err(Error::Device)
    }
}

impl Rom {
    /// An image with this envelope in it. After its end, there is `rest`.
    fn new(envelope: &[u8], rest: &[u8]) -> Self {
        let mut data = vec![0xff; OFFSET as usize];
        data.extend(envelope);
        data.extend(rest);
        data.resize(data.len().next_multiple_of(PAGE), 0xff);
        let limit = data.len();
        data.extend_from_within(..);
        // This is more than the trailer needs, so it does not limit the image.
        data.resize(limit * 5 + 64 * PAGE, 0xff);
        Rom {
            data,
            limit,
            range: Place::new(OFFSET, envelope.len() as u32),
            moves_after: 0,
            fails: None,
            reads: RefCell::new(Vec::new()),
            is_outside: Cell::new(false),
        }
    }

    /// The primary slot, and then the upgrade slot.
    pub(crate) fn slots(&self) -> [Slot; 2] {
        let (limit, size) = (self.limit as u32, self.data.len() as u32);
        [Slot::new(0, 0, limit), Slot::new(0, limit, size - limit)]
    }

    /// Everything that was read since the last call to [`Rom::check`].
    pub(crate) fn reads(&self) -> Vec<(u32, usize)> {
        self.reads.borrow().clone()
    }

    /// Read the envelope, and check what is read for that.
    fn decode(&mut self) -> Outcome {
        self.check(decode)
    }

    /// The same, with one of the decoders.
    pub(crate) fn check(&mut self, decode: impl FnOnce(&mut Rom) -> Outcome) -> Outcome {
        self.reads.borrow_mut().clear();
        let outcome = decode(self);
        assert!(!self.is_outside.get(), "a read outside of the envelope");
        // A count that is too large must not be followed further than the data.
        let most = 8 * self.range.len as usize + 8;
        let count = self.reads.borrow().len();
        assert!(count <= most, "{count} reads");
        outcome
    }
}

/// Read an envelope with one of the decoders.
pub(crate) fn decode_with(envelope: &[u8], decode: impl FnOnce(&mut Rom) -> Outcome) -> Outcome {
    Rom::new(envelope, &[]).check(decode)
}

fn read(envelope: &[u8]) -> Outcome {
    decode_with(envelope, decode)
}

fn read_item(envelope: &Item) -> Outcome {
    read(&envelope.encode())
}

/// Read one that has to be accepted, and give the commands.
fn commands(envelope: &Item) -> [Vec<Command>; 3] {
    let outcome = read_item(envelope);
    assert_eq!(outcome.result, Ok(()));
    outcome.commands
}

fn is_refused(envelope: &Item) -> bool {
    match read_item(envelope).result {
        Ok(()) => false,
        Err(Error::NotAuthenticated) => true,
        Err(error) => panic!("unexpected {error:?}"),
    }
}

macro_rules! sample {
    ($name:literal) => {
        include_bytes!(concat!(
            "../../../../../docs/suit/samples/",
            $name,
            "/suit.cbor"
        ))
    };
}

const BOOT_ONLY: &[u8] = sample!("02-ecdsa-p256");
const SWAP: &[u8] = sample!("21-swap");
const COUNTER: &[u8] = sample!("14-security-counter");

/// The image-digest of all three.
const IMAGE_DIGEST: [u8; 32] = [
    0x49, 0xc8, 0xc2, 0xf4, 0x54, 0xff, 0x22, 0xa1, 0xbb, 0x74, 0x10, 0x60, 0x48, 0x6e, 0x05, 0x73,
    0xdb, 0xe5, 0x33, 0xbe, 0x42, 0x9d, 0x95, 0xca, 0xdc, 0x38, 0xd8, 0xa6, 0x66, 0xc5, 0x9b, 0xed,
];

/// What sets the digest and the size in all three.
const CONTENT: Command = Command::OverrideParameters(Parameters {
    image_digest: Some(Digest::Sha256(IMAGE_DIGEST)),
    image_size: Some(4096),
    source_component: None,
});

const FROM_UPGRADE: Command = Command::OverrideParameters(Parameters {
    image_digest: None,
    image_size: None,
    source_component: Some(1),
});

/// Where everything is in the samples, given the size of the manifest.
const fn places(manifest: u32) -> Places {
    Places {
        digest: Place::new(9, 36),
        digest_bytes: Place::new(13, 32),
        protected: Place::new(50, 3),
        key_id: Place::new(57, 32),
        signature: Place::new(92, 64),
        hashed: Place::new(157, manifest + 2),
        manifest: Place::new(159, manifest),
    }
}

/// The commands of a manifest that only starts an image.
fn boot_only_commands() -> [Vec<Command>; 3] {
    let index = Command::SetComponentIndex(0);
    [
        vec![],
        vec![index, CONTENT, Command::ImageMatch],
        vec![index, CONTENT, Command::Invoke],
    ]
}

fn swap_commands() -> [Vec<Command>; 3] {
    let (all, primary) = (Command::SetAllComponents, Command::SetComponentIndex(0));
    [
        vec![
            all,
            CONTENT,
            Command::SetComponentIndex(1),
            Command::ImageMatch,
            primary,
            FROM_UPGRADE,
            Command::Swap,
            Command::ImageMatch,
        ],
        vec![all, CONTENT, primary, Command::ImageMatch],
        vec![all, CONTENT, primary, Command::Invoke],
    ]
}

#[test]
fn the_samples_have_the_right_commands() {
    for (sample, manifest, header, commands) in [
        (BOOT_ONLY, 82, (0, 1), boot_only_commands()),
        (SWAP, 111, (0, 2), swap_commands()),
        // This only has another sequence number.
        (COUNTER, 82, (3, 1), boot_only_commands()),
    ] {
        let expected = Outcome {
            places: Some(places(manifest)),
            header: Some(header),
            commands,
            result: Ok(()),
        };
        assert_eq!(read(sample), expected);
    }
}

#[test]
fn the_digest_is_that_of_the_manifest() {
    for sample in [BOOT_ONLY, SWAP, COUNTER] {
        let places = read(sample).places.unwrap();
        let part = |place: Place| &sample[place.offset as usize..][..place.len as usize];
        let mut hasher = DigestHasher::like(&Digest::Sha256([0; 32]));
        hasher.update(part(places.hashed));
        let digest = part(places.digest_bytes).try_into().unwrap();
        assert_eq!(hasher.finish(), Digest::Sha256(digest));
    }
}

#[test]
fn the_other_samples_are_refused() {
    for (name, sample) in [
        ("01", sample!("01-hash-only").as_slice()),
        ("03", sample!("03-ecdsa-p256-pubkey")),
        ("04", sample!("04-ecdsa-p384")),
        ("05", sample!("05-ed25519")),
        ("06", sample!("06-ed25519-pure")),
        ("07", sample!("07-rsa-2048")),
        ("08", sample!("08-rsa-3072")),
        ("09", sample!("09-enc-kw128")),
        ("10", sample!("10-enc-kw256")),
        ("11", sample!("11-enc-ec256")),
        ("12", sample!("12-enc-x25519")),
        ("13", sample!("13-enc-rsa2048")),
        ("15", sample!("15-uuid-vid-cid")),
        ("16", sample!("16-dependency")),
        ("17", sample!("17-boot-record")),
        ("18", sample!("18-compression")),
        ("19", sample!("19-custom-tlv")),
        ("20", sample!("20-overwrite")),
        ("22", sample!("22-direct-xip")),
        ("23", sample!("23-ram-load")),
    ] {
        let result = read(sample).result;
        assert_eq!(result, Err(Error::NotAuthenticated), "{name}");
    }
}

// The parts that envelopes are put together from.

fn wrapped_array(items: Vec<Item>) -> Item {
    Item::Wrap(vec![Item::Array(items)])
}

fn uint_map<const N: usize>(members: [(u64, Item); N]) -> Item {
    let pairs = members.map(|(key, value)| [Item::Uint(key), value]);
    Item::Map(pairs.into_iter().flatten().collect())
}

fn digest(bytes: &[u8]) -> Item {
    wrapped_array(vec![Item::Negative(15), Item::Bytes(bytes.to_vec())])
}

/// An envelope, with the authentication wrapper of a sample.
fn envelope(sample: &[u8], manifest: Item) -> Item {
    let part = |offset: usize, len| sample[offset..][..len].to_vec();
    let sign1 = Item::Array(vec![
        Item::Wrap(vec![uint_map([(1, Item::Negative(8))])]),
        uint_map([(4, Item::Bytes(part(57, 32)))]),
        Item::Simple(22),
        Item::Bytes(part(92, 64)),
    ]);
    let authentication = vec![
        digest(&part(13, 32)),
        Item::Wrap(vec![Item::Tag(18, vec![sign1])]),
    ];
    let members = uint_map([
        (2, wrapped_array(authentication)),
        (3, Item::Wrap(vec![manifest])),
    ]);
    Item::Tag(107, vec![members])
}

/// The commands that set the digest and the size.
fn content() -> [Item; 2] {
    let size = Item::Uint(4096);
    [
        Item::Uint(20),
        uint_map([(3, digest(&IMAGE_DIGEST)), (14, size)]),
    ]
}

/// The first three members of a manifest, which are required.
fn required(components: u8, number: u64, shared: Vec<Item>) -> Vec<Item> {
    let name = |slot| Item::Array(vec![Item::Bytes(vec![0]), Item::Bytes(vec![slot])]);
    let common = uint_map([
        (2, Item::Array((0..components).map(name).collect())),
        (4, wrapped_array(shared)),
    ]);
    vec![
        Item::Uint(1),
        Item::Uint(1),
        Item::Uint(2),
        Item::Uint(number),
        Item::Uint(3),
        Item::Wrap(vec![common]),
    ]
}

fn with(mut members: Vec<Item>, key: u64, value: Item) -> Vec<Item> {
    members.extend([Item::Uint(key), value]);
    members
}

fn numbers(numbers: &[u64]) -> Vec<Item> {
    numbers.iter().copied().map(Item::Uint).collect()
}

fn version() -> Item {
    wrapped_array(numbers(&[1, 2, 3, 0]))
}

/// The same as sample 02.
fn boot_only() -> Item {
    let members = required(1, 0, content().to_vec());
    let members = with(members, 6, version());
    let members = with(members, 7, wrapped_array(numbers(&[3, 15])));
    let members = with(members, 9, wrapped_array(numbers(&[23, 2])));
    envelope(BOOT_ONLY, Item::Map(members))
}

/// The same as sample 21, but with a payload-fetch if there is one to add.
fn swap(payload_fetch: Option<&[u8]>) -> Item {
    let mut shared = vec![Item::Uint(12), Item::Simple(21)];
    shared.extend(content());
    let mut members = required(2, 0, shared);
    members = with(members, 6, version());
    members = with(members, 7, wrapped_array(numbers(&[12, 0, 3, 15])));
    members = with(members, 9, wrapped_array(numbers(&[12, 0, 23, 2])));
    if let Some(bytes) = payload_fetch {
        members = with(members, 16, Item::Bytes(bytes.to_vec()));
    }
    let mut install = numbers(&[12, 1, 3, 15, 12, 0, 20]);
    install.push(uint_map([(22, Item::Uint(1))]));
    install.extend(numbers(&[31, 2, 3, 15]));
    members = with(members, 20, wrapped_array(install));
    envelope(SWAP, Item::Map(members))
}

/// Envelopes to change, which are all accepted and have everything that can be
/// in one.
pub(crate) fn good() -> [Item; 3] {
    // What is in the payload-fetch is not CBOR.
    [boot_only(), swap(None), swap(Some(&[0xff, 0x5f, 0x1c]))]
}

#[test]
fn an_envelope_can_be_put_together() {
    assert_eq!(boot_only().encode(), BOOT_ONLY);
    assert_eq!(swap(None).encode(), SWAP);
}

/// Check every case for this envelope.
fn check_cases(whole: &Item) {
    let cases = malformed::cases(whole);
    let accepted = cases.iter().filter(|case| case.is_accepted).count();
    // These would be close to zero if it was put together wrong.
    assert!(accepted > 100, "only {accepted} are accepted");
    assert!(cases.len() - accepted > 5000, "too few are refused");
    for case in cases {
        let expected = if case.is_accepted {
            Ok(())
        } else {
            Err(Error::NotAuthenticated)
        };
        let result = read(&case.data).result;
        assert_eq!(result, expected, "{}: {:x?}", case.name, case.data);
    }
}

#[test]
fn every_mistake_is_refused_with_one_component() {
    check_cases(&boot_only());
}

#[test]
fn every_mistake_is_refused_with_two_components() {
    check_cases(&swap(None));
}

#[test]
fn every_mistake_is_refused_with_a_payload_fetch() {
    let [.., whole] = good();
    check_cases(&whole);
}

#[test]
fn an_envelope_ends_where_it_should() {
    for whole in good() {
        let data = whole.encode();
        for len in 0..data.len() {
            // The rest is there, but is not part of it.
            let result = Rom::new(&data[..len], &data[len..]).decode().result;
            assert_eq!(result, Err(Error::NotAuthenticated), "{len} bytes");
        }
        for rest in [&[0][..], &[0xf6], &[0xff], &data] {
            let longer = [&data, rest].concat();
            let result = read(&longer).result;
            assert_eq!(result, Err(Error::NotAuthenticated), "with {rest:x?}");
            assert_eq!(Rom::new(&data, rest).decode().result, Ok(()));
        }
    }
}

/// An error from reading is never taken for something in the data, and nothing
/// else is read after it.
#[test]
fn an_error_from_reading_is_passed_up() {
    for whole in good() {
        let mut rom = Rom::new(&whole.encode(), &[]);
        assert_eq!(rom.decode().result, Ok(()));
        let count = rom.reads().len();
        assert!(count > 50, "only {count} reads");
        for at in 0..count {
            for (error, expected) in [
                (Error::PowerLoss, Error::PowerLoss),
                (Error::Device, Error::Device),
                // The image does this, as nothing like that can be trusted.
                (Error::Ecc, Error::NotAuthenticated),
            ] {
                rom.fails = Some((at, error));
                assert_eq!(rom.decode().result, Err(expected), "read {at}");
                assert_eq!(rom.reads().len(), at + 1, "it went on after {error:?}");
            }
        }
    }
}

#[test]
fn a_swap_can_move_the_image() {
    for whole in good() {
        let mut rom = Rom::new(&whole.encode(), &[]);
        let expected = rom.decode();
        for moves_after in 1..10 {
            rom.moves_after = moves_after;
            assert_eq!(rom.decode(), expected, "after {moves_after}");
        }
    }
}

#[test]
fn an_envelope_is_within_the_image() {
    let mut rom = Rom::new(BOOT_ONLY, &[]);
    // The end of each of these is past the end of a u32, or just before it.
    for (offset, len) in [
        (u32::MAX, 1),
        (1, u32::MAX),
        (OFFSET, u32::MAX - OFFSET + 1),
    ] {
        rom.range = Place::new(offset, len);
        assert_eq!(rom.decode().result, Err(Error::ImageBounds));
        assert_eq!(rom.reads(), []);
    }
    let limit = rom.limit as u32;
    for (offset, len) in [(u32::MAX, 0), (limit, 0), (limit + 1, 0)] {
        rom.range = Place::new(offset, len);
        assert_eq!(rom.decode().result, Err(Error::NotAuthenticated));
    }
    for (offset, len) in [(limit, 1), (limit - 1, 2), (u32::MAX - 1, 1)] {
        rom.range = Place::new(offset, len);
        assert_eq!(rom.decode().result, Err(Error::ImageBounds));
    }
}

/// A manifest with one component, and only a validate sequence.
fn one_component(shared: Vec<Item>, validate: Vec<Item>) -> Item {
    let members = with(required(1, 0, shared), 7, wrapped_array(validate));
    envelope(BOOT_ONLY, Item::Map(members))
}

#[test]
fn the_only_component_does_not_have_to_be_chosen() {
    let index = Command::SetComponentIndex(0);
    let set = |argument| vec![Item::Uint(12), argument];
    // Choosing it is still allowed. All of them is only that one.
    for argument in [Item::Uint(0), Item::Simple(21)] {
        let whole = one_component(set(argument.clone()), set(argument));
        assert_eq!(commands(&whole)[1], [index, index, index]);
    }
    let whole = one_component(set(Item::Uint(0)), set(Item::Uint(1)));
    assert!(is_refused(&whole));
    // It cannot be swapped with a component that is not there.
    for (source, is_good) in [(0, true), (1, false)] {
        let source = uint_map([(22, Item::Uint(source))]);
        let whole = one_component(set(Item::Uint(0)), vec![Item::Uint(20), source]);
        assert_eq!(is_refused(&whole), !is_good);
    }
}

#[test]
fn a_sequence_that_is_missing_has_no_commands() {
    for components in [1, 2] {
        // Not even the shared ones, which are not read then.
        for shared in [numbers(&[12, 0]), vec![]] {
            let members = Item::Map(required(components, 0, shared));
            let outcome = read_item(&envelope(BOOT_ONLY, members));
            assert_eq!(outcome.result, Ok(()));
            assert_eq!(outcome.commands, [const { Vec::new() }; 3]);
        }
    }
}

/// The three members are there, whatever the count says.
#[test]
fn the_required_members_are_counted() {
    let members = Item::Map(required(1, 0, numbers(&[12, 0])));
    assert!(!is_refused(&envelope(BOOT_ONLY, members.clone())));
    for count in [0, 1, 2, 4] {
        let wrong = Item::Broken(vec![members.clone()], Mistake::Count(count));
        assert!(is_refused(&envelope(BOOT_ONLY, wrong)), "{count}");
    }
}

#[test]
fn the_numbers_can_be_as_large_as_they_fit() {
    for number in [23, 24, u32::MAX as u64, 1 << 32, 1 << 63, u64::MAX] {
        let members = Item::Map(required(1, number, numbers(&[3, 0])));
        let outcome = read_item(&envelope(BOOT_ONLY, members));
        assert_eq!(outcome.header, Some((number, 1)));
    }
    let with_size = |size| {
        let size = uint_map([(14, Item::Uint(size))]);
        one_component(numbers(&[12, 0]), vec![Item::Uint(20), size])
    };
    for size in [0, 255, 256, u32::MAX] {
        let expected = Command::OverrideParameters(Parameters {
            image_size: Some(size),
            ..Parameters::default()
        });
        assert_eq!(commands(&with_size(size.into()))[1][2], expected);
    }
    assert!(is_refused(&with_size(1 << 32)));
    assert!(is_refused(&with_size(u64::MAX)));
}

/// The version can have any number of parts, and a sequence of commands too.
#[test]
fn the_counts_can_be_large() {
    let parts = (0..300).map(|part| match part % 2 {
        0 => Item::Uint(u64::MAX - part),
        _ => Item::Negative(u64::MAX - part),
    });
    let members = with(
        required(1, 0, numbers(&[3, 0].repeat(300))),
        6,
        wrapped_array(parts.collect()),
    );
    let members = with(members, 7, wrapped_array(numbers(&[31, 0].repeat(40))));
    let [_, validate, _] = commands(&envelope(BOOT_ONLY, Item::Map(members)));
    let expected = [
        vec![Command::SetComponentIndex(0)],
        vec![Command::ImageMatch; 300],
        vec![Command::Swap; 40],
    ];
    assert_eq!(validate, expected.concat());
}
