// SPDX-License-Identifier: Apache-2.0

//! The pages of both slots, and how they are read.

use crate::error::Error;
use crate::flash::Flash;
use crate::hash::{Hasher, PageHash};
use crate::layout::{Layout, Slot};
use crate::trailer::Trailers;

/// One page of a slot, or as much of it as an image has there.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Page {
    device: usize,
    offset: u32,
    len: u32,
}

impl Page {
    /// The position of the device in the list of devices.
    pub(crate) fn device(&self) -> usize {
        self.device
    }

    /// Where the page starts in its device.
    pub(crate) fn offset(&self) -> u32 {
        self.offset
    }

    /// How much of the page the image has. What comes after that is unknown, and
    /// is never read.
    pub(crate) fn len(&self) -> u32 {
        self.len
    }

    /// Find what the page holds, reading it in pieces of the size of `buf`,
    /// which can be any size but zero. Nothing after what the image has there is
    /// read, not even in the same write unit.
    pub(crate) fn contents(
        &self,
        devices: &[&mut dyn Flash],
        reading: Reading,
        buf: &mut [u8],
    ) -> Result<Contents, Error> {
        let flash = &*devices[self.device];
        let mut hasher = Hasher::new();
        let mut uniform = None;
        let mut done = 0;
        while done < self.len {
            let len = buf.len().min((self.len - done) as usize);
            let piece = &mut buf[..len];
            reading.read(flash, self.offset + done, piece)?;
            hasher.update(piece);
            if done == 0 {
                uniform = Some(piece[0]);
            }
            if piece.iter().any(|&byte| Some(byte) != uniform) {
                uniform = None;
            }
            done += len as u32;
        }
        Ok(Contents {
            hash: hasher.finish(),
            uniform,
        })
    }
}

/// What the caller knows about the flash that it reads.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Reading {
    /// It is stable.
    Stable,
    /// It may have been interrupted while it was written or erased.
    Unstable,
}

impl Reading {
    /// Read from a device.
    pub(crate) fn read(self, flash: &dyn Flash, offset: u32, buf: &mut [u8]) -> Result<(), Error> {
        match self {
            Reading::Stable => flash.read(offset, buf),
            Reading::Unstable => flash.read_unstable(offset, buf),
        }
    }
}

/// One of the two images that an upgrade exchanges.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Image {
    /// The one that was in the primary slot before the upgrade.
    Old,
    /// The one that the upgrade installs.
    New,
}

impl Image {
    /// The other one.
    pub(crate) fn other(self) -> Self {
        match self {
            Image::Old => Image::New,
            Image::New => Image::Old,
        }
    }
}

/// The size in bytes of each of the two images, with all of their metadata.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Sizes {
    old: u32,
    new: u32,
}

impl Sizes {
    /// The sizes of the image that was in the primary slot, and of the one that
    /// the upgrade installs.
    pub const fn new(old: u32, new: u32) -> Self {
        Sizes { old, new }
    }

    /// The size of the image that was in the primary slot.
    pub fn old_image(&self) -> u32 {
        self.old
    }

    /// The size of the image that the upgrade installs.
    pub fn new_image(&self) -> u32 {
        self.new
    }

    /// The size of one of them.
    pub(crate) fn of(&self, image: Image) -> u32 {
        match image {
            Image::Old => self.old,
            Image::New => self.new,
        }
    }
}

/// What a page was found to hold.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Contents {
    hash: PageHash,
    /// The value of every byte, if they are all the same.
    uniform: Option<u8>,
}

impl Contents {
    /// The hash of what the image has in the page.
    pub(crate) fn hash(&self) -> PageHash {
        self.hash
    }

    /// Whether erasing a page of `flash` is enough to give it these contents.
    ///
    /// With ECC, erased flash is not the same as flash that was written with
    /// the erased value. If the device needs no erase, erasing it does nothing.
    pub(crate) fn is_blank_on(&self, flash: &dyn Flash) -> bool {
        self.uniform.is_some() && self.uniform == flash.erased_value() && !flash.has_ecc()
    }
}

/// The pages of both slots that a swap uses.
///
/// The last page of the old image can share a page of the upgrade slot with
/// the trailer, if the image has as many pages as fit. It then has to end where
/// the trailer starts, which limits the size of every image.
///
/// How much of a page is used depends on the image that is in it, so each page
/// is asked for with the size of that image. This must be from 1 to
/// [`largest_size`](Self::largest_size), and the page must be one that the image
/// has.
#[derive(Clone, Debug)]
pub(crate) struct Pages {
    primary: Slot,
    upgrade: Slot,
    page_size: u32,
    /// How many pages the largest image has.
    largest_count: u32,
    /// How much of its last page can be used.
    last_len: u32,
}

impl Pages {
    pub(crate) fn new(layout: &Layout, trailers: &Trailers) -> Self {
        let page_size = layout.page_size();
        Pages {
            primary: *layout.primary(),
            upgrade: *layout.upgrade(),
            page_size,
            largest_count: trailers.largest_count(),
            last_len: trailers.upgrade().image_end().unwrap_or(page_size),
        }
    }

    /// Find the pages of both slots. This fails with [`Error::SlotTooSmall`] if
    /// there is no room for an image.
    pub(crate) fn from_layout(layout: &Layout) -> Result<Self, Error> {
        Ok(Self::new(layout, &Trailers::new(layout)?))
    }

    /// The size in bytes of the largest image.
    pub(crate) fn largest_size(&self) -> u32 {
        (self.largest_count - 1) * self.page_size + self.last_len
    }

    /// Whether there is room for an image of `size` bytes, which is not empty.
    /// Nothing may be worked out from a size before this.
    pub(crate) fn has_room_for(&self, size: u32) -> bool {
        (1..=self.largest_size()).contains(&size)
    }

    /// The same, for both images.
    pub(crate) fn has_room_for_both(&self, sizes: &Sizes) -> bool {
        self.has_room_for(sizes.old) && self.has_room_for(sizes.new)
    }

    /// How many pages an image of `size` bytes has.
    pub(crate) fn count(&self, size: u32) -> u32 {
        size.div_ceil(self.page_size)
    }

    /// How many pages the larger image has.
    pub(crate) fn larger_count(&self, sizes: &Sizes) -> u32 {
        self.count(sizes.old.max(sizes.new))
    }

    /// The size in bytes of a page.
    pub(crate) fn page_size(&self) -> u32 {
        self.page_size
    }

    /// The slot that images run from.
    pub(crate) fn primary_slot(&self) -> &Slot {
        &self.primary
    }

    /// The slot that has the trailer.
    pub(crate) fn upgrade_slot(&self) -> &Slot {
        &self.upgrade
    }

    /// The part of the upgrade slot that can have the end of the old image, but
    /// can only be erased along with the trailer. It is in the same page. The
    /// result is `None` if the trailer shares no page with an image.
    pub(crate) fn shared(&self) -> Option<Page> {
        (self.last_len < self.page_size).then(|| Page {
            device: self.upgrade.device(),
            offset: self.upgrade.offset() + self.largest_count * self.page_size,
            len: self.last_len,
        })
    }

    /// Where the primary slot has a page of an image with this size.
    pub(crate) fn primary(&self, index: u32, size: u32) -> Page {
        self.page(&self.primary, index, index, size)
    }

    /// Where the upgrade slot has a page of an image with this size. The new image
    /// starts at the first page, and the old one at the second.
    pub(crate) fn upgrade(&self, image: Image, index: u32, size: u32) -> Page {
        let place = match image {
            Image::Old => index + 1,
            Image::New => index,
        };
        self.page(&self.upgrade, place, index, size)
    }

    /// The page at `place` in a slot, which has the page `index` of an image.
    fn page(&self, slot: &Slot, place: u32, index: u32, size: u32) -> Page {
        debug_assert!(self.has_room_for(size) && index < self.count(size));
        Page {
            device: slot.device(),
            offset: slot.offset() + place * self.page_size,
            len: self.page_size.min(size - index * self.page_size),
        }
    }
}
