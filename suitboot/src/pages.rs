// SPDX-License-Identifier: Apache-2.0

//! The pages of both slots, and how they are read.

use crate::error::Error;
use crate::flash::Flash;
use crate::hash::{Hasher, PageHash};
use crate::layout::{Layout, Slot};
use crate::trailer::Trailers;

/// One page of a slot, or the part of it that can hold an image.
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

    /// How much of the page can hold an image.
    pub(crate) fn len(&self) -> u32 {
        self.len
    }

    /// The same page, but no longer than `other`.
    pub(crate) fn limited_to(self, other: &Page) -> Self {
        Page {
            len: self.len.min(other.len),
            ..self
        }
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

/// What a page was found to hold.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Contents {
    hash: PageHash,
    /// The value of every byte, if they are all the same.
    uniform: Option<u8>,
}

impl Contents {
    /// The hash of the page.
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
/// the trailer, if the image has the largest size. That page, and the one in
/// the primary slot that it comes from, are only used up to where the trailer
/// starts.
///
/// The hash always covers the contents of a whole page. What cannot be used
/// counts as erased, without being read. The upgrade slot also has a page
/// that holds the end of the new image but is all available, and there the
/// rest really is erased. A page can then be compared with one that is used in
/// full, which would not work if the hash covered less.
#[derive(Clone, Debug)]
pub(crate) struct Pages {
    primary: Slot,
    upgrade: Slot,
    page_size: u32,
    /// How many pages the largest image has.
    largest_count: u32,
    /// How much of its last page can be used.
    last_len: u32,
    /// The value that stands for what is not used. That only happens if the
    /// upgrade slot has to be erased, and this is then its erased value.
    fill: u8,
}

impl Pages {
    pub(crate) fn new(devices: &[&mut dyn Flash], layout: &Layout, trailers: &Trailers) -> Self {
        let page_size = layout.page_size();
        let upgrade = *layout.upgrade();
        Pages {
            primary: *layout.primary(),
            upgrade,
            page_size,
            largest_count: trailers.largest_count(),
            last_len: trailers.upgrade().image_end().unwrap_or(page_size),
            fill: devices[upgrade.device()].erased_value().unwrap_or(0),
        }
    }

    /// Find the pages of both slots. This fails with [`Error::SlotTooSmall`] if
    /// there is no room for an image.
    pub(crate) fn from_layout(devices: &[&mut dyn Flash], layout: &Layout) -> Result<Self, Error> {
        Ok(Self::new(devices, layout, &Trailers::new(layout)?))
    }

    /// How many pages the largest image has.
    pub(crate) fn largest_count(&self) -> u32 {
        self.largest_count
    }

    /// How many pages an image of `size` bytes takes. Even an empty one counts as
    /// one, and none has more than the largest.
    pub(crate) fn count_for(&self, size: u32) -> u32 {
        size.div_ceil(self.page_size).clamp(1, self.largest_count)
    }

    /// The size in bytes of a page.
    pub(crate) fn page_size(&self) -> u32 {
        self.page_size
    }

    /// The slot that images run from.
    pub(crate) fn primary_slot(&self) -> &Slot {
        &self.primary
    }

    /// What is left of the last page of a new image with `count` pages, after
    /// the most that the page it is swapped with can use. It is empty unless
    /// that is limited.
    pub(crate) fn rest_of_last(&self, count: u32) -> Page {
        let page = self.upgrade(Image::New, count - 1);
        let used = self.primary(count - 1).len;
        Page {
            device: page.device,
            offset: page.offset + used,
            len: page.len - used,
        }
    }

    /// Whether a page of the upgrade slot also holds part of the trailer. It
    /// can then only be erased along with that.
    pub(crate) fn is_shared(&self, page: &Page) -> bool {
        page.len < self.page_size
    }

    /// The slot that has the trailer.
    pub(crate) fn upgrade_slot(&self) -> &Slot {
        &self.upgrade
    }

    /// A page of the primary slot, which must be less than `largest_count`.
    pub(crate) fn primary(&self, index: u32) -> Page {
        self.page(&self.primary, index, self.largest_count - 1)
    }

    /// Where the upgrade slot has a page of an image that is there, which must
    /// be less than `largest_count`. The new image starts at the first page, and
    /// the old one at the second.
    pub(crate) fn upgrade(&self, image: Image, index: u32) -> Page {
        let index = match image {
            Image::Old => index + 1,
            Image::New => index,
        };
        self.page(&self.upgrade, index, self.largest_count)
    }

    /// A page of a slot, where `last` is the last one that a swap uses.
    fn page(&self, slot: &Slot, index: u32, last: u32) -> Page {
        debug_assert!(index <= last);
        Page {
            device: slot.device(),
            offset: slot.offset() + index * self.page_size,
            len: if index == last {
                self.last_len
            } else {
                self.page_size
            },
        }
    }

    /// Find what a page holds, reading it in pieces of the size of `buf`,
    /// which can be any size but zero.
    pub(crate) fn contents(
        &self,
        devices: &[&mut dyn Flash],
        page: &Page,
        reading: Reading,
        buf: &mut [u8],
    ) -> Result<Contents, Error> {
        let flash = &*devices[page.device];
        let mut hasher = Hasher::new();
        let mut uniform = None;
        let mut done = 0;
        while done < page.len {
            let len = buf.len().min((page.len - done) as usize);
            let piece = &mut buf[..len];
            reading.read(flash, page.offset + done, piece)?;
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
            hash: self.finish(hasher, page),
            uniform,
        })
    }

    /// Finish the hash of a page, once all that can be used of it was added.
    pub(crate) fn finish(&self, mut hasher: Hasher, page: &Page) -> PageHash {
        let fill = [self.fill; 64];
        let mut left = (self.page_size - page.len) as usize;
        while left > 0 {
            let len = left.min(fill.len());
            hasher.update(&fill[..len]);
            left -= len;
        }
        hasher.finish()
    }

    /// The value to pad a write with.
    pub(crate) fn fill(&self) -> u8 {
        self.fill
    }
}
