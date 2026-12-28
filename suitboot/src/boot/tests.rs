// SPDX-License-Identifier: Apache-2.0

//! What runs the cases on the Rust.

extern crate std;

use std::vec;
use std::vec::Vec;

use super::*;
use crate::application;
use crate::digest::{Digest, DigestHasher};
use crate::image::ImageView;
use crate::layout::Slot;
use crate::test_flash::TestFlash;

mod cases;

use cases::PAGE;

/// The front end calls this with what it is given for each command.
pub(crate) fn watch(devices: &[&mut dyn Flash], image: &ImageView<'_>, matches: bool) {
    if cases::is_watched() {
        let mut contents = vec![0; image.size() as usize];
        image.read(devices, 0, &mut contents).unwrap();
        cases::watch(&contents, matches);
    }
}

fn with_layout<R>(
    flash: &mut dyn Flash,
    [primary, upgrade]: [Slot; 2],
    call: impl FnOnce(&mut [&mut dyn Flash], &Layout, &mut Buffer<'_>) -> R,
) -> R {
    let devices: &mut [&mut dyn Flash] = &mut [flash];
    let layout = Layout::new(devices, primary, upgrade).unwrap();
    let mut data = [0; PAGE];
    let mut buffer = Buffer::new(&layout, &mut data).unwrap();
    call(devices, &layout, &mut buffer)
}

/// Boot, with a list of the digests and sizes of the images to accept.
fn run_boot(
    flash: &mut dyn Flash,
    slots: [Slot; 2],
    accepted: &[(Digest, u32)],
) -> Result<(), Error> {
    // Each image is newer than the one before it.
    let anchors: Vec<_> = (accepted.iter().zip(0..))
        .map(|(&(digest, size), counter)| TrustAnchor::new(digest, size, 0).with_counter(counter))
        .collect();
    with_layout(flash, slots, |devices, layout, buffer| {
        boot(devices, layout, &anchors, buffer).map(|_| ())
    })
}

fn request(flash: &mut dyn Flash, slots: [Slot; 2]) -> Result<(), Error> {
    with_layout(flash, slots, application::request)
}
