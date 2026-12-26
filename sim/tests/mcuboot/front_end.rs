// SPDX-License-Identifier: Apache-2.0

//! The unit tests of the front end in Rust, on the one in C. Most of what they
//! look at is private.

use sim::internals::{AnchorInC, Command, Content, Opened, PRIMARY, Parameters, Sequence, UPGRADE};
use sim::{CCode, Implementation, Slots, TrustAnchor, internals};
use suitboot::digest::Digest;
use suitboot::flash::{Error, Flash};
use suitboot::layout::Slot;

use crate::image::{ECDSA_SIGNATURE, KEY_HASH, SHA256};

#[path = "../../../suitboot/src/front_end/mcuboot/tests/cases.rs"]
mod cases;

use cases::Rom;

// The numbers are given again, as the C has its own.
const MAGIC: u32 = 0x96f3_b83d;
const PROTECTED_MAGIC: u16 = 0x6908;
const UNPROTECTED_MAGIC: u16 = 0x6907;
const SHA384: u16 = 0x11;
const SHA512: u16 = 0x12;
const DEPENDENCY: u16 = 0x40;
const MOST_TRIES: u32 = 8;

struct System {
    rom: Rom,
    slots: Slots,
}

/// A key that C accepted.
struct Anchor {
    in_c: AnchorInC,
    spki: Vec<u8>,
}

fn from_spki(der: &[u8]) -> Option<Anchor> {
    // The unit tests also have everything that the Rust refuses.
    let in_c = AnchorInC::from_spki(der).unwrap()?;
    Some(Anchor {
        in_c,
        spki: der.to_vec(),
    })
}

fn hash_of(anchor: &Anchor) -> Digest {
    anchor.in_c.hash()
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

    /// Boot, and give where in the image it starts.
    fn boot(&mut self, anchors: &[Anchor]) -> Result<u32, Error> {
        self.rom.limit = self.rom.data.len();
        let mut buffer = self.buffer();
        let anchors: Vec<_> = (anchors.iter())
            .map(|anchor| TrustAnchor {
                spki: anchor.spki.clone(),
            })
            .collect();
        CCode
            .boot(&mut [&mut self.rom], &self.slots, &anchors, &mut buffer)
            .map(|start| start.offset())
    }
}
