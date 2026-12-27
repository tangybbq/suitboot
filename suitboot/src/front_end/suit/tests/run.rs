// SPDX-License-Identifier: Apache-2.0

//! What runs the Rust decoder. The test in `sim` that compares it with the C
//! uses this too.

use super::*;

fn place(range: Range) -> Place {
    Place::new(range.offset() - OFFSET, range.len())
}

/// Read an envelope, and then the commands of every sequence, up to the first
/// error. The image moves from the first view to the second after some of the
/// commands of each sequence.
pub(crate) fn run(
    devices: &[&mut dyn Flash],
    views: [ImageView<'_>; 2],
    range: Place,
    moves_after: usize,
) -> Outcome {
    let mut outcome = Outcome::default();
    outcome.result = read(devices, views, range, moves_after, &mut outcome);
    outcome
}

fn read(
    devices: &[&mut dyn Flash],
    views: [ImageView<'_>; 2],
    range: Place,
    moves_after: usize,
    outcome: &mut Outcome,
) -> Result<(), Error> {
    let range = Range::new(range.offset, range.len)?;
    let envelope = Envelope::open(devices, &views[0], range)?;
    outcome.places = Some(Places {
        digest: place(envelope.digest),
        digest_bytes: place(envelope.digest_bytes),
        protected: place(envelope.protected),
        key_id: place(envelope.key_id),
        signature: place(envelope.signature),
        hashed: place(envelope.hashed),
        manifest: place(envelope.manifest),
    });
    let manifest = Manifest::open(devices, &views[0], envelope.manifest)?;
    outcome.header = Some((manifest.sequence_number(), manifest.components()));
    for (index, sequence) in SEQUENCES.into_iter().enumerate() {
        let mut commands = manifest.commands(sequence);
        loop {
            let has_moved = outcome.commands[index].len() >= moves_after;
            let view = &views[usize::from(has_moved)];
            let Some(command) = commands.next(devices, view)? else {
                break;
            };
            outcome.commands[index].push(command);
        }
        // It stays at the end.
        assert_eq!(commands.next(devices, &views[1]), Ok(None));
    }
    Ok(())
}
