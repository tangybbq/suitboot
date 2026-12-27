// SPDX-License-Identifier: Apache-2.0

//! That every decoder reads the same, whatever is in the envelope.
//!
//! The decoder in Rust is private to `suitboot`, and is compiled again here. The third
//! one, in `reference`, was written on its own, and shares no code with them.

use crate::cases::malformed::cases;
use crate::cases::{decode_with, good};
use crate::image::ImageView;
use crate::*;

#[path = "../../../suitboot/src/front_end/suit/cbor.rs"]
mod cbor;
#[path = "../../../suitboot/src/front_end/suit/metadata.rs"]
mod metadata;
#[path = "../../../suitboot/src/front_end/suit/tests/run.rs"]
mod run;

use cbor::Range;
use metadata::{Envelope, Manifest};

/// Read the envelope in this image, in Rust.
fn decode_in_rust(rom: &mut Rom) -> Outcome {
    let [primary, upgrade] = rom.slots();
    let (range, moves_after) = (rom.range, rom.moves_after);
    let views = [
        ImageView::new(&upgrade, primary.size()),
        ImageView::new(&primary, primary.size()),
    ];
    run::run(&[rom], views, range, moves_after)
}

/// What the reader that uses a library finds, or `None` if it refuses it.
fn decode_with_library(envelope: &[u8]) -> Option<Outcome> {
    let read = reference::read(envelope)?;
    let place = |range: std::ops::Range<usize>| Place::new(range.start as u32, range.len() as u32);
    let command = |command| match command {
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
    };
    Some(Outcome {
        places: Some(Places {
            digest: place(read.digest),
            digest_bytes: place(read.digest_bytes),
            protected: place(read.protected),
            key_id: place(read.kid),
            signature: place(read.signature),
            hashed: place(read.wrapped),
            manifest: place(read.manifest),
        }),
        header: Some((read.sequence_number, read.components as u32)),
        commands: [read.install, read.validate, read.invoke]
            .map(|commands| commands.into_iter().map(command).collect()),
        result: Ok(()),
    })
}

/// Check that all of them read this envelope in the same way, and give what
/// they read.
///
/// The third one does not find a mistake at the same point as the other two. So
/// it only has to refuse the same ones, and to agree on all of the rest.
///
/// It also reads a shared sequence that no other one uses, which the other two
/// never do. They would differ if there is a mistake in that, but nothing here
/// makes such an envelope.
fn compare(envelope: &[u8]) -> Outcome {
    let mut reads = Vec::new();
    let in_rust = decode_with(envelope, |rom| {
        let outcome = decode_in_rust(rom);
        reads = rom.reads();
        outcome
    });
    let in_c = decode_with(envelope, |rom| {
        let outcome = decode(rom);
        assert_eq!(rom.reads(), reads, "{envelope:x?}");
        outcome
    });
    assert_eq!(in_rust, in_c, "{envelope:x?}");
    let accepted = in_c.result.is_ok().then(|| in_c.clone());
    assert_eq!(accepted, decode_with_library(envelope), "{envelope:x?}");
    in_c
}

#[test]
fn all_read_every_case_in_the_same_way() {
    for whole in good() {
        for case in cases(&whole) {
            let outcome = compare(&case.data);
            assert_eq!(outcome.result.is_ok(), case.is_accepted, "{}", case.name);
        }
    }
}

/// Make one random change, which can also be to the length.
fn change(rng: &mut Rng, data: &mut Vec<u8>) {
    let at = rng.below(data.len());
    match rng.below(8) {
        0 => {
            data.remove(at);
        }
        1 => data.insert(at, rng.next_u64() as u8),
        // Copy a few bytes from somewhere else.
        2 => {
            let from = rng.below(data.len());
            let len = (1 + rng.below(8)).min(data.len() - at.max(from));
            data.copy_within(from..from + len, at);
        }
        3 | 4 => data[at] = rng.next_u64() as u8,
        // The number in a head is often only a little different.
        5 => data[at] = data[at].wrapping_add(1),
        6 => data[at] = data[at].wrapping_sub(1),
        _ => data[at] ^= 1 << rng.below(8),
    }
}

/// Where the manifest is in all of the envelopes here. Nearly every change
/// before that is refused at once.
const MANIFEST: usize = 159;

#[test]
fn all_read_random_changes_in_the_same_way() {
    let mut rng = Rng::new(1);
    // Some of what these start with has a change already, but is accepted.
    let mut start: Vec<Vec<u8>> = Vec::new();
    for whole in good() {
        start.push(whole.encode());
        let accepted = cases(&whole).into_iter().filter(|case| case.is_accepted);
        start.extend(accepted.map(|case| case.data));
    }
    let (mut accepted, mut started) = (0, 0);
    for _ in 0..500_000 {
        let mut data = start[rng.below(start.len())].clone();
        let changes = 1 + rng.below(3);
        if rng.below(4) == 0 {
            (0..changes).for_each(|_| change(&mut rng, &mut data));
        } else {
            let mut manifest = data.split_off(MANIFEST);
            (0..changes).for_each(|_| change(&mut rng, &mut manifest));
            // Fit the length, which has one byte after its head.
            data[MANIFEST - 1] = manifest.len() as u8;
            data.extend(manifest);
        }
        let outcome = compare(&data);
        accepted += usize::from(outcome.result.is_ok());
        started += usize::from(outcome.header.is_some());
    }
    // If nearly all were refused at the start, this would not show much.
    assert!(accepted > 50_000, "only {accepted} are accepted");
    assert!(started > 100_000, "only {started} have a manifest");
}
