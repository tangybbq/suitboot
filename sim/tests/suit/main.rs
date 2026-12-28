// SPDX-License-Identifier: Apache-2.0

//! Tests of the decoder for SUIT. The unit tests of the one in Rust are run on
//! the one in C here. Then the two are compared, also with a third that uses a
//! library.
//!
//! The front end that uses it has tests of its own, in `suit_image`. These run with
//! the default features.

use sim::internals::{Command, Parameters, Sequence, SuitRange, read_suit};
use sim::{Rng, Slots};
use suitboot::digest::{Digest, DigestHasher};
use suitboot::flash::{Error, Flash};
use suitboot::layout::Slot;
/// The Rust decoder uses these paths, which are also those in `suitboot`.
use suitboot::{digest, error, flash};

#[path = "../../../suitboot/src/front_end/suit/tests/cases.rs"]
mod cases;
mod change;
mod compare;
mod image;
mod reference;

use cases::{OFFSET, Outcome, Place, Places, Rom, SEQUENCES};

/// The commands, for the Rust decoder. Those of `suitboot` are private, and
/// these are the ones that C gives as well.
mod command {
    pub(crate) use sim::internals::{Command, PRIMARY, Parameters, Sequence};
}

/// Read the envelope in this image, in C.
fn decode(rom: &mut Rom) -> Outcome {
    let [primary, upgrade] = rom.slots();
    let slots = Slots::new(primary, upgrade);
    let range = SuitRange {
        offset: rom.range.offset,
        len: rom.range.len,
    };
    let moves_after = rom.moves_after;
    let read = read_suit(&mut [rom], &slots, range, moves_after);
    let place = |range: SuitRange| Place::new(range.offset - OFFSET, range.len);
    Outcome {
        places: read.envelope.map(|envelope| Places {
            digest: place(envelope.digest),
            digest_bytes: place(envelope.digest_bytes),
            protected: place(envelope.protected_header),
            key_id: place(envelope.key_id),
            signature: place(envelope.signature),
            hashed: place(envelope.hashed),
            manifest: place(envelope.manifest),
        }),
        header: read.manifest,
        commands: SEQUENCES.map(|sequence| read.sequence(sequence)),
        result: read.result,
    }
}
