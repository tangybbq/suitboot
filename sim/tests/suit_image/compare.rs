// SPDX-License-Identifier: Apache-2.0

//! That every reader makes the same of a signed image that was changed at random.
//!
//! The two implementations have to give the same results, with the same calls to the
//! flash. The third one, in `reader`, was written on its own. It has to agree on
//! whether the image starts and whether it is installed, and with the front end in C on
//! what that finds. The one in Rust is private.
//!
//! Nearly every change to what is signed is found by the signature. So most of the
//! images here are signed after the change, and the rest of the checks have to do
//! without it.
//!
//! The third reader knows of these limits, which are not in the drafts:
//!
//! - What is not listed in `docs/commands.md` is refused, even where the drafts allow
//!   it to be there. This includes text, floats, and what is too deep to be any of it.
//! - The number of items in a sequence has at most 32 bits.
//! - A sequence is only read as far as it is run, so what comes before a mistake has
//!   been done by then. Nothing is looked at once the image is started.
//! - If there is something after the last command, that one is not done either.

use sim::internals::{self, AnchorInC, Command, Parameters, Sequence};
use sim::{Config, Machine, Rng};
use simflash::Unstable;
use suitboot::digest::Digest;
use suitboot::flash::Error;

use crate::image::{
    Envelope, HEADER, Item, Key, Manifest, PROTECTED, body, image_match, invoke, lay_out, map,
    set_all, set_content, set_index, set_source, sha256, swap, swap_image, to_be_signed,
};
use crate::reader::{self, Trusted, reference};
use crate::sectored;
use crate::system::System;
use change::change;

#[path = "../suit/change.rs"]
mod change;

/// Where the images of the second key have their body.
const OTHER_HEADER: u32 = HEADER + 32;

const BODY: usize = 45;

/// What came of the images.
#[derive(Debug, Default)]
struct Counts {
    images: usize,
    /// The metadata is accepted.
    opened: usize,
    started: usize,
    installed: usize,
    /// It was swapped in, and then could not be started.
    stuck: usize,
}

struct Comparison {
    system: System,
    trusted: Vec<Trusted>,
    in_c: Vec<AnchorInC>,
    old: Vec<u8>,
    counts: Counts,
}

/// The same command, as the front end in C gives it.
fn to_command(command: &reference::Command) -> Command {
    match *command {
        reference::Command::SetComponentIndex(index) => Command::SetComponentIndex(index),
        reference::Command::SetAllComponents => Command::SetAllComponents,
        reference::Command::OverrideParameters {
            image_digest,
            image_size,
            source_component,
        } => Command::OverrideParameters(Parameters {
            image_digest: image_digest.map(Digest::Sha256),
            image_size,
            source_component,
        }),
        reference::Command::ImageMatch => Command::ImageMatch,
        reference::Command::Swap => Command::Swap,
        reference::Command::Invoke => Command::Invoke,
    }
}

impl Comparison {
    fn new(config: Config) -> Self {
        let anchors = vec![Key::new(1).anchor(), Key::new(2).anchor_at(OTHER_HEADER)];
        let trusted = (anchors.iter()).map(|anchor| Trusted {
            spki: anchor.spki.clone(),
            header_size: anchor.header_size,
        });
        let in_c = (anchors.iter()).map(|anchor| AnchorInC::new(anchor).unwrap().unwrap());
        Comparison {
            trusted: trusted.collect(),
            in_c: in_c.collect(),
            system: System::new(&sim::RustCode, config, anchors),
            old: swap_image(&body(9, 30), &Key::new(1)),
            counts: Counts::default(),
        }
    }

    /// Whatever is wrong with an image, it is refused with one of these.
    fn check_start(&self, result: Result<u32, Error>, expected: Option<u32>, image: &[u8]) {
        match result {
            Ok(start) => assert_eq!(Some(start), expected, "{image:02x?}"),
            Err(Error::NotAuthenticated | Error::ImageBounds | Error::CommandRefused) => {
                assert_eq!(None, expected, "{image:02x?}");
            }
            Err(error) => panic!("{error:?}: {image:02x?}"),
        }
    }

    /// Compare what the front end in C finds.
    fn check_front_end(&self, machine: &mut Machine, read: Option<&reader::Image>, image: &[u8]) {
        let slots = self.system.config.slots();
        let anchors: Vec<_> = self.in_c.iter().collect();
        let buffer = &mut [0; 256];
        let opened = internals::open(&mut machine.devices(), slots, &anchors, buffer);
        let (Ok(opened), Some(read)) = (&opened, read) else {
            assert_eq!(opened.is_ok(), read.is_some(), "{opened:?}: {image:02x?}");
            return;
        };
        let content = internals::Content {
            offset: read.header_size,
            size: read.body.len() as u32,
            start: read.header_size,
        };
        assert_eq!(opened.content, content, "{image:02x?}");
        assert_eq!(opened.size, read.size, "{image:02x?}");
        let counter = opened.counter(&mut machine.devices(), slots, false, true);
        assert_eq!(counter, Ok(read.sequence_number), "{image:02x?}");
        for (sequence, (expected, is_whole)) in [
            (Sequence::Install, &read.install),
            (Sequence::Validate, &read.validate),
            (Sequence::Invoke, &read.invoke),
        ] {
            let expected: Vec<_> = expected.iter().map(to_command).collect();
            let (commands, result) =
                opened.sequence(&mut machine.devices(), slots, buffer, sequence);
            assert_eq!(commands, expected, "{sequence:?}: {image:02x?}");
            let expected = if *is_whole {
                Ok(())
            } else {
                Err(Error::NotAuthenticated)
            };
            assert_eq!(result, expected, "{sequence:?}: {image:02x?}");
        }
    }

    fn compare(&mut self, image: &[u8]) {
        let system = &self.system;
        let read = reader::read(image, &self.trusted);
        let read = read.as_ref();
        let start = read.filter(|it| it.starts()).map(|it| it.header_size);

        // In the primary slot.
        let load = || {
            let mut machine = Machine::new(&system.config, 1, Unstable::Varying);
            system.load(&mut machine, image);
            machine
        };
        let (_, result) = system.boot_both(false, load);
        self.check_start(result, start, image);
        self.check_front_end(&mut load(), read, image);

        // As an upgrade.
        let (machine, result) = system.boot_both(true, || {
            let mut machine = Machine::new(&system.config, 1, Unstable::Varying);
            system.load(&mut machine, &self.old);
            system.upgrade(&mut machine, image).unwrap();
            machine
        });
        let is_installed = read.is_some_and(|it| it.is_installed());
        let (expected, present) = if is_installed {
            (start, image)
        } else {
            (Some(HEADER), &self.old[..])
        };
        assert!(system.has(&machine, present), "{image:02x?}");
        self.check_start(result, expected, image);

        self.counts.images += 1;
        self.counts.opened += usize::from(read.is_some());
        self.counts.started += usize::from(start.is_some());
        self.counts.installed += usize::from(is_installed);
        self.counts.stuck += usize::from(is_installed && start.is_none());
    }
}

/// A key, and where its images have their body.
fn random_key(rng: &mut Rng) -> (Key, u32) {
    match rng.below(4) {
        0 => (Key::new(2), OTHER_HEADER),
        _ => (Key::new(1), HEADER),
    }
}

fn image(header_size: u32, body: &[u8], envelope: &[u8]) -> Vec<u8> {
    lay_out(header_size, &[0xff], body, envelope)
}

/// An image that was signed before it was changed.
fn changed_after(rng: &mut Rng) -> Vec<u8> {
    let (key, header_size) = random_key(rng);
    let body = body(1, BODY);
    let mut envelope = Envelope::new(random_manifest(rng, &body).encode(), &key).encode();
    let changes = 1 + rng.below(2);
    if rng.below(2) == 0 {
        // The length is right again after this.
        (0..changes).for_each(|_| change(rng, &mut envelope));
        return image(header_size, &body, &envelope);
    }
    let mut image = image(header_size, &body, &envelope);
    (0..changes).for_each(|_| change(rng, &mut image));
    image
}

/// An image whose manifest was changed before it was signed.
fn changed_manifest(rng: &mut Rng) -> Vec<u8> {
    let (key, header_size) = random_key(rng);
    let body = body(1, BODY);
    let mut manifest = random_manifest(rng, &body).encode();
    for _ in 0..1 + rng.below(3) {
        change(rng, &mut manifest);
    }
    let envelope = Envelope::new(manifest, &key);
    image(header_size, &body, &envelope.encode())
}

/// An image whose envelope was changed, and signed as it is then. All of the lengths are
/// right. Without the check of what is in there, some of these would be accepted.
fn changed_envelope(rng: &mut Rng) -> Vec<u8> {
    let (key, header_size) = random_key(rng);
    let body = body(1, BODY);
    let manifest = random_manifest(rng, &body).encode();
    let digest = Envelope::digest_of(&manifest);
    let mut digest = Item::Array(vec![Item::Negative(15), Item::Bytes(digest.to_vec())]).encode();
    let mut protected = PROTECTED.to_vec();
    let mut unprotected = Envelope::key_id(&key.id()).encode();
    let which = rng.below(4);
    if which == 0 {
        change(rng, &mut digest);
    }
    if which == 1 {
        change(rng, &mut protected);
    }
    let mut signature = key.sign(&to_be_signed("Signature1", &protected, &[], &digest));
    if which == 2 {
        change(rng, &mut unprotected);
    }
    if which == 3 {
        change(rng, &mut signature);
    }
    let sign1 = Item::Array(vec![
        Item::Bytes(protected),
        Item::Raw(unprotected),
        Item::Simple(22),
        Item::Bytes(signature),
    ]);
    let wrapper = Item::Array(vec![
        Item::Bytes(digest),
        Item::Wrap(vec![Item::Tag(18, vec![sign1])]),
    ]);
    let members = map(vec![
        (2, Item::Wrap(vec![wrapper])),
        (3, Item::Bytes(manifest)),
    ]);
    let envelope = Item::Tag(107, vec![members]).encode();
    image(header_size, &body, &envelope)
}

/// Change some of the commands of a sequence, for others that are well formed.
fn change_commands(rng: &mut Rng, commands: &mut Vec<Item>, body: &[u8]) {
    let at = 2 * rng.below(commands.len() / 2 + 1);
    let new = match rng.below(9) {
        0 | 1 => set_index(rng.below(2) as u64),
        2 => set_all(),
        3 => set_content(sha256(body), body.len() as u32),
        4 => set_content(sha256(&body[1..]), body.len() as u32),
        5 => set_source(rng.below(2) as u64),
        6 => image_match(),
        7 => swap(),
        _ => invoke(),
    };
    match rng.below(3) {
        // A command and its argument.
        0 if at < commands.len() => {
            commands.drain(at..at + 2);
        }
        1 if at < commands.len() => {
            commands.splice(at..at + 2, new);
        }
        _ => {
            commands.splice(at..at, new);
        }
    }
}

/// A manifest that is well formed, and most often one that `suitsign` makes.
fn random_manifest(rng: &mut Rng, body: &[u8]) -> Manifest {
    let mut manifest = match rng.below(4) {
        0 => Manifest::boot_only(body),
        _ => Manifest::swap(body),
    };
    // One for each size that it can have.
    manifest.number = rng.next_u64() >> [0, 32, 48, 56, 60][rng.below(5)];
    if rng.below(8) == 0 {
        manifest.payload_fetch = Some(set_index(1));
    }
    manifest
}

/// An image that is signed, with other commands.
fn changed_commands(rng: &mut Rng) -> Vec<u8> {
    let (key, header_size) = random_key(rng);
    let body = body(1, BODY);
    let mut manifest = random_manifest(rng, &body);
    for _ in 0..1 + rng.below(3) {
        let sequence = match rng.below(4) {
            0 => Some(&mut manifest.shared),
            1 => manifest.validate.as_mut(),
            2 => manifest.invoke.as_mut(),
            _ => manifest.install.as_mut(),
        };
        if let Some(commands) = sequence {
            change_commands(rng, commands, &body);
        }
    }
    let envelope = Envelope::new(manifest.encode(), &key);
    image(header_size, &body, &envelope.encode())
}

/// Compare this many random images. The seed says which.
fn compare_all(seed: u64, count: usize, make: fn(&mut Rng) -> Vec<u8>) -> Counts {
    let mut rng = Rng::new(seed);
    let mut comparison = Comparison::new(sectored());
    while comparison.counts.images < count {
        let image = make(&mut rng);
        if image.len() <= comparison.system.largest as usize {
            comparison.compare(&image);
        }
    }
    println!("{:?}", comparison.counts);
    comparison.counts
}

const COUNT: usize = 1500;

#[test]
fn images_changed_after_signing() {
    let counts = compare_all(1, COUNT, changed_after);
    // Only the padding can change.
    assert!(counts.opened > COUNT / 20 && counts.opened < COUNT / 4);
}

#[test]
fn manifests_changed_before_signing() {
    let counts = compare_all(2, COUNT, changed_manifest);
    assert!(counts.opened > COUNT / 4);
}

#[test]
fn envelopes_changed_before_signing() {
    let counts = compare_all(3, COUNT, changed_envelope);
    assert!(counts.opened < COUNT / 10);
}

#[test]
fn commands_changed_before_signing() {
    let counts = compare_all(4, COUNT, changed_commands);
    assert!(counts.started > COUNT / 10);
    assert!(counts.installed > COUNT / 10);
    assert!(counts.stuck > COUNT / 50);
}
