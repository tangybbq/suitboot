// SPDX-License-Identifier: Apache-2.0

//! How much of each slot the trailer takes.
//!
//! This is the only thing that is public about the trailer. The values are
//! placeholders until its encoding is chosen, and nothing may rely on them.

use crate::layout::Layout;

/// The space that the trailer takes at the end of one slot.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Trailer {
    pages: u32,
    image_end: Option<u32>,
}

impl Trailer {
    /// A placeholder for the trailer of a slot.
    ///
    /// `paged` is how many pages it takes on a paged device, where a page
    /// cannot hold both a mark and part of the image. On a sectored device,
    /// it takes 1 / `share` of the last page.
    fn placeholder(page_size: u32, write_size: u32, paged: u32, share: u32) -> Self {
        if write_size == page_size {
            return Trailer {
                pages: paged,
                image_end: None,
            };
        }
        // A page has at least two write units, so rounding down to a whole
        // unit always leaves some room for the image.
        let end = page_size - page_size / share;
        Trailer {
            pages: 1,
            image_end: Some(end - end % write_size),
        }
    }

    /// The number of pages that hold any part of the trailer. They are the
    /// last ones in the slot.
    pub fn pages(&self) -> u32 {
        self.pages
    }

    /// Where image data has to end in the earliest of the pages, as an
    /// offset in that page, or `None` if the page cannot hold image data.
    pub fn image_end(&self) -> Option<u32> {
        self.image_end
    }
}

/// The trailers of both slots.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Trailers {
    primary: Trailer,
    upgrade: Trailer,
}

impl Trailers {
    /// Find the space that the trailers take in `layout`.
    pub fn new(layout: &Layout) -> Self {
        let page_size = layout.page_size();
        // The slots are given different values so that a test can tell them
        // apart.
        Trailers {
            primary: Trailer::placeholder(page_size, layout.primary_write_size(), 1, 4),
            upgrade: Trailer::placeholder(page_size, layout.upgrade_write_size(), 3, 2),
        }
    }

    /// The trailer in the primary slot.
    pub fn primary(&self) -> &Trailer {
        &self.primary
    }

    /// The trailer in the upgrade slot.
    pub fn upgrade(&self) -> &Trailer {
        &self.upgrade
    }
}
