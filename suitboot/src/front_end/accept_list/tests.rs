// SPDX-License-Identifier: Apache-2.0

//! What runs the cases on the Rust.

extern crate std;

use std::vec::Vec;

use super::*;
use crate::layout::{Layout, Slot};
use crate::pages::{Pages, Reading};
use crate::test_flash::TestFlash;

mod cases;

use cases::{Listed, PAGE};

/// Open the image in the primary slot. Then change all that is in the flash, and give
/// its counter.
fn counter(
    flash: &mut TestFlash,
    [primary, upgrade]: [Slot; 2],
    list: &[Listed],
    matches: bool,
) -> Result<u64, Error> {
    let layout = Layout::new(&[flash], primary, upgrade).unwrap();
    let mut data = [0; PAGE];
    let mut buffer = Buffer::new(&layout, &mut data).unwrap();
    let pages = Pages::from_layout(&layout).unwrap();
    let image = ImageView::primary(&pages, Reading::Stable);
    let anchors: Vec<_> = (list.iter())
        .map(|&(digest, size, counter)| {
            let anchor = TrustAnchor::new(digest, size, 0);
            counter.map_or(anchor, |counter| anchor.with_counter(counter))
        })
        .collect();
    let front_end = FrontEnd::open(&[flash], &image, &anchors, &mut buffer).unwrap();
    flash.data.fill(0);
    front_end.counter(&[flash], &image, matches)
}
