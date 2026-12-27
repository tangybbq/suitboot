// SPDX-License-Identifier: Apache-2.0

//! What the Rust decoder reads an image with here, as the real one is private to
//! `suitboot`. Its unit tests use the real one.

use suitboot::flash::{Error, Flash};
use suitboot::layout::Slot;

/// An image that is in one of the slots, in order.
#[derive(Clone, Copy)]
pub(crate) struct ImageView<'a> {
    slot: &'a Slot,
    /// How much of it an image can take.
    size: u32,
}

impl<'a> ImageView<'a> {
    pub(crate) fn new(slot: &'a Slot, size: u32) -> Self {
        ImageView { slot, size }
    }

    /// Read a page at a time, as the real one does.
    pub(crate) fn read(
        &self,
        devices: &[&mut dyn Flash],
        offset: u32,
        buf: &mut [u8],
    ) -> Result<(), Error> {
        let len = buf.len() as u32;
        if offset > self.size || len > self.size - offset {
            return Err(Error::ImageBounds);
        }
        let device = &devices[self.slot.device()];
        let page_size = device.erase_size();
        let mut done = 0;
        while done < len {
            let at = offset + done;
            let piece = (page_size - at % page_size).min(len - done);
            let buf = &mut buf[done as usize..(done + piece) as usize];
            device.read_unstable(self.slot.offset() + at, buf)?;
            done += piece;
        }
        Ok(())
    }
}
