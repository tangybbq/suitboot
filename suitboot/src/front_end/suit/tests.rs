// SPDX-License-Identifier: Apache-2.0

//! What runs the cases on the Rust.

extern crate std;

use std::vec;
use std::vec::Vec;

use super::cbor::Range;
use super::metadata::{Envelope, Manifest};
use crate::command::{Command, Parameters, Sequence};
use crate::digest::{Digest, DigestHasher};
use crate::error::Error;
use crate::flash::Flash;
use crate::image::ImageView;
use crate::layout::{Layout, Slot};
use crate::pages::{Pages, Reading};

mod cases;
mod run;

use cases::{OFFSET, Outcome, Place, Places, Rom, SEQUENCES};

/// Read the envelope in this image.
fn decode(rom: &mut Rom) -> Outcome {
    let [primary, upgrade] = rom.slots();
    let (range, moves_after) = (rom.range, rom.moves_after);
    let devices: &[&mut dyn Flash] = &[rom];
    let layout = Layout::new(devices, primary, upgrade).unwrap();
    let pages = Pages::from_layout(devices, &layout).unwrap();
    let views = [
        ImageView::requested(&pages),
        ImageView::primary(&pages, Reading::Stable),
    ];
    assert_eq!(views[0].size(), primary.size());
    run::run(devices, views, range, moves_after)
}
