// SPDX-License-Identifier: Apache-2.0

//! The unit tests of the front end in Rust, on the one in C. Most of what they
//! look at is private.

use sim::internals::{AnchorInC, Command, Content, Parameters, Sequence, synthesize};
use sim::{CCode, Implementation, Slots, TrustAnchor, internals};
use suitboot::digest::{Digest, DigestHasher};
use suitboot::flash::{Error, Flash};
use suitboot::layout::Slot;

#[path = "../../../suitboot/src/front_end/suit/image_tests/cases.rs"]
mod cases;

use cases::Rom;

struct System {
    rom: Rom,
    slots: Slots,
}

/// A trust anchor that C accepted.
struct Anchor {
    in_c: AnchorInC,
    from: TrustAnchor,
}

/// What the front end found in an image that it accepted.
type Opened = internals::Opened;

fn from_spki(der: &[u8], header_size: u32) -> Option<Anchor> {
    let from = TrustAnchor {
        spki: der.to_vec(),
        header_size,
    };
    // The unit tests also have everything that the Rust refuses.
    let in_c = AnchorInC::new(&from).unwrap()?;
    Some(Anchor { in_c, from })
}

fn key_id_of(anchor: &Anchor) -> Digest {
    anchor.in_c.key_id()
}

/// The commands for an image with this content in a format that has none.
fn synthesized(sequence: Sequence, digest: Digest, size: u32) -> Vec<Command> {
    synthesize(sequence, digest, size)
}

/// What only the Rust has for these, as nothing else in the tests needs it.
trait Set {
    fn set(&mut self, new: &Self);
}

impl Set for Parameters {
    fn set(&mut self, new: &Self) {
        self.image_digest = new.image_digest.or(self.image_digest);
        self.image_size = new.image_size.or(self.image_size);
        self.source_component = new.source_component.or(self.source_component);
    }
}

impl System {
    fn new(image: &[u8]) -> Self {
        let rom = Rom::new(image);
        let [primary, upgrade] = rom.slots();
        let slots = Slots::new(primary, upgrade);
        System { rom, slots }
    }

    fn buffer(&mut self) -> Vec<u8> {
        let size = CCode.minimum_buffer(&mut [&mut self.rom], &self.slots);
        vec![0; size.unwrap() as usize]
    }

    fn open(&mut self, anchors: &[Anchor]) -> Result<Opened, Error> {
        let mut buffer = self.buffer();
        let anchors: Vec<_> = anchors.iter().map(|anchor| &anchor.in_c).collect();
        internals::open(&mut [&mut self.rom], &self.slots, &anchors, &mut buffer)
    }

    /// The commands of a sequence, for the image that was opened.
    fn sequence(&mut self, opened: &Opened, sequence: Sequence) -> Vec<Command> {
        let mut buffer = self.buffer();
        let devices: &mut [&mut dyn Flash] = &mut [&mut self.rom];
        let (commands, result) = opened.sequence(devices, &self.slots, &mut buffer, sequence);
        assert_eq!(result, Ok(()));
        commands
    }

    /// The security counter of the image that was opened.
    fn counter(&mut self, opened: &Opened, matches: bool) -> Result<u64, Error> {
        opened.counter(&mut [&mut self.rom], &self.slots, false, matches)
    }

    /// The security counter of the image that was opened, once it is in the upgrade slot
    /// and matches.
    fn counter_in_upgrade(&mut self, opened: &Opened) -> Result<u64, Error> {
        opened.counter(&mut [&mut self.rom], &self.slots, true, true)
    }

    /// Boot, and give where in the image it starts.
    fn boot(&mut self, anchors: &[Anchor]) -> Result<u32, Error> {
        self.rom.limit = self.rom.data.len();
        let mut buffer = self.buffer();
        let anchors: Vec<_> = anchors.iter().map(|anchor| anchor.from.clone()).collect();
        CCode
            .boot(&mut [&mut self.rom], &self.slots, &anchors, &mut buffer)
            .map(|start| start.offset())
    }
}
