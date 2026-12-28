// SPDX-License-Identifier: Apache-2.0

//! An image, wherever its pages are.

use crate::buffer::Buffer;
use crate::digest::DigestHasher;
use crate::error::Error;
use crate::flash::Flash;
use crate::operations::Progress;
use crate::pages::{Image, Page, Pages, Reading};
use crate::table::Table;

/// Where the pages of one image are.
#[derive(Clone, Copy, Debug)]
enum Place {
    /// All in the primary slot, in order.
    Primary(Reading),
    /// All at the start of the upgrade slot, in order, where they were written.
    Upgrade,
    /// Wherever a swap has got to with them.
    Swapped(Image, Progress),
}

/// An image to read, whose pages may be in either slot.
///
/// The offsets are from the beginning of the image. Nothing after the most that it
/// can take is ever read. For an image of a swap, that is where it ends. For the
/// others, only their metadata says where that is.
#[derive(Clone, Copy, Debug)]
pub(crate) struct ImageView<'a> {
    pages: &'a Pages,
    /// The most that it can take, in bytes.
    size: u32,
    place: Place,
}

impl<'a> ImageView<'a> {
    /// The image in the primary slot. It ends where the largest image that can
    /// be swapped does.
    pub(crate) fn primary(pages: &'a Pages, reading: Reading) -> Self {
        ImageView {
            pages,
            size: pages.largest_size(),
            place: Place::Primary(reading),
        }
    }

    /// The new image, before a swap has started. Its size has the same limit, as
    /// it is to be moved to the primary slot.
    ///
    /// All of it was written before the upgrade was requested. But the swap may
    /// have started, if the mark that showed it was lost. The end of the image
    /// can then be unstable, if it reads as it did.
    pub(crate) fn requested(pages: &'a Pages) -> Self {
        ImageView {
            pages,
            size: pages.largest_size(),
            place: Place::Upgrade,
        }
    }

    /// One of the images of a swap, which has the size that is in the table.
    pub(crate) fn swapped(pages: &'a Pages, image: Image, progress: Progress) -> Self {
        ImageView {
            pages,
            size: progress.size(image),
            place: Place::Swapped(image, progress),
        }
    }

    /// The pages of the slots that it is in.
    pub(crate) fn pages(&self) -> &'a Pages {
        self.pages
    }

    /// The most that the image can take, in bytes.
    pub(crate) fn size(&self) -> u32 {
        self.size
    }

    /// Fail with [`Error::ImageBounds`] if a range is not within the image.
    fn check_range(&self, offset: u32, len: u32) -> Result<(), Error> {
        let size = self.size();
        // Written so that it cannot overflow.
        if offset > size || len > size - offset {
            return Err(Error::ImageBounds);
        }
        Ok(())
    }

    fn page(&self, index: u32) -> (Page, Reading) {
        match self.place {
            Place::Primary(reading) => (self.pages.primary(index, self.size), reading),
            Place::Upgrade => {
                let page = self.pages.upgrade(Image::New, index, self.size);
                (page, Reading::Unstable)
            }
            Place::Swapped(image, progress) => progress.place(self.pages, image, index),
        }
    }

    /// Read part of the image. This fails with [`Error::NotAuthenticated`] if
    /// it has bad ECC, as nothing like that can be trusted.
    pub(crate) fn read(
        &self,
        devices: &[&mut dyn Flash],
        offset: u32,
        buf: &mut [u8],
    ) -> Result<(), Error> {
        let len = u32::try_from(buf.len()).map_err(|_| Error::ImageBounds)?;
        self.check_range(offset, len)?;
        let page_size = self.pages.page_size();
        let mut done = 0;
        while done < len {
            let at = offset + done;
            let (page, reading) = self.page(at / page_size);
            let within = at % page_size;
            let piece = (page.len() - within).min(len - done);
            let buf = &mut buf[done as usize..(done + piece) as usize];
            reading
                .read(&*devices[page.device()], page.offset() + within, buf)
                .map_err(|error| match error {
                    Error::Ecc => Error::NotAuthenticated,
                    error => error,
                })?;
            done += piece;
        }
        Ok(())
    }

    /// Add part of the image to a digest.
    pub(crate) fn hash(
        &self,
        devices: &[&mut dyn Flash],
        offset: u32,
        len: u32,
        hasher: &mut DigestHasher,
        buffer: &mut Buffer<'_>,
    ) -> Result<(), Error> {
        self.check_range(offset, len)?;
        let buf = buffer.data();
        let mut done = 0;
        while done < len {
            let piece = buf.len().min((len - done) as usize);
            self.read(devices, offset + done, &mut buf[..piece])?;
            hasher.update(&buf[..piece]);
            done += piece as u32;
        }
        Ok(())
    }
}

/// Check that every page of both images is what the table says, wherever it
/// is. This fails with [`Error::PageMismatch`] if one is not.
///
/// Those are the pages that the rest of the swap copies from, and those that a
/// later revert would. If a page is in both slots, [`Progress::place`] says which
/// one is looked at. The other one may be about to be replaced, and cannot be
/// checked, as an install that was interrupted there may have left no mark of its
/// own. Or the new image may have written over it, and it is repaired.
///
/// To find how far it got, a swap only looks at what its copies replace. It would
/// only find a wrong source once it got there, with part of the primary slot
/// already replaced.
pub(crate) fn check_pages(
    devices: &[&mut dyn Flash],
    table: &Table,
    progress: &Progress,
    buffer: &mut Buffer<'_>,
) -> Result<(), Error> {
    let pages = table.pages();
    for index in 0..table.count() {
        for image in [Image::Old, Image::New] {
            if index >= pages.count(progress.size(image)) {
                continue;
            }
            let expected = table.hash(devices, image, index)?;
            let (page, reading) = progress.place(pages, image, index);
            let contents = page
                .contents(devices, reading, buffer.data())
                .map_err(|error| match error {
                    Error::Ecc => Error::PageMismatch,
                    error => error,
                })?;
            if contents.hash() != expected {
                return Err(Error::PageMismatch);
            }
        }
    }
    Ok(())
}
