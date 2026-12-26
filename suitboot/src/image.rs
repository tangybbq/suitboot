// SPDX-License-Identifier: Apache-2.0

//! An image, wherever its pages are.

use crate::buffer::Buffer;
use crate::digest::DigestHasher;
use crate::error::Error;
use crate::flash::Flash;
use crate::operations::Progress;
use crate::pages::{Image, Page, Pages, Reading};
use crate::table::Table;

/// Where the pages of both images of a swap are, and how to read them.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Located {
    progress: Progress,
    /// How to read what the swap has moved.
    moved: Reading,
}

impl Located {
    /// `moved` is what is known about the pages that the swap has moved. They
    /// are stable if this is the way that it was going, as the copy after each
    /// of them has started.
    ///
    /// The rest have yet to be copied, or copied again. They may be unstable,
    /// for the same reason as the sources of those copies.
    pub(crate) fn new(progress: Progress, moved: Reading) -> Self {
        Located { progress, moved }
    }

    fn page(&self, pages: &Pages, image: Image, index: u32) -> (Page, Reading) {
        let (page, moved) = self.progress.place(pages, image, index);
        (page, if moved { self.moved } else { Reading::Unstable })
    }
}

/// Where the pages of one image are.
#[derive(Clone, Copy, Debug)]
enum Place {
    /// All in the primary slot, in order.
    Primary(Reading),
    /// Wherever a swap has got to with them.
    Swapped(Image, Located),
}

/// An image to read, whose pages may be in either slot.
///
/// The offsets are from the beginning of the image. Nothing outside of the
/// pages that it can use is ever read.
#[derive(Clone, Copy, Debug)]
pub(crate) struct ImageView<'a> {
    pages: &'a Pages,
    /// How many pages it can have.
    count: u32,
    place: Place,
}

impl<'a> ImageView<'a> {
    /// The image in the primary slot. It ends where the largest image that can
    /// be swapped does.
    pub(crate) fn primary(pages: &'a Pages, reading: Reading) -> Self {
        ImageView {
            pages,
            count: pages.largest_count(),
            place: Place::Primary(reading),
        }
    }

    /// One of the images of a swap. It ends with the last page that the table
    /// has.
    pub(crate) fn swapped(pages: &'a Pages, image: Image, located: &Located) -> Self {
        ImageView {
            pages,
            count: located.progress.count(),
            place: Place::Swapped(image, *located),
        }
    }

    /// The pages of the slots that it is in.
    pub(crate) fn pages(&self) -> &'a Pages {
        self.pages
    }

    /// The most that the image can take, in bytes.
    pub(crate) fn size(&self) -> u32 {
        let last = self.count - 1;
        last * self.pages.page_size() + self.pages.primary(last).len()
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
            Place::Primary(reading) => (self.pages.primary(index), reading),
            Place::Swapped(image, located) => located.page(self.pages, image, index),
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
/// Those are the pages that the rest of the swap copies from, and those that
/// swapping back would. Before an install, that includes the copy of the last
/// page of the old image that the application made. The one in the primary slot
/// is about to be replaced, and nothing depends on it. It cannot be checked
/// either, as an install that was interrupted there may have left no mark of
/// its own. The first page of the new image is the same for a revert.
///
/// To find how far it got, a swap stops at the first copy that is not
/// complete. It would only find a wrong entry after that once it got there,
/// with part of the primary slot already replaced.
pub(crate) fn check_pages(
    devices: &[&mut dyn Flash],
    table: &Table,
    located: &Located,
    buffer: &mut Buffer<'_>,
) -> Result<(), Error> {
    let pages = table.pages();
    for index in 0..table.count() {
        for image in [Image::Old, Image::New] {
            let expected = match image {
                Image::Old => table.old_hash(devices, index)?,
                Image::New => table.new_hash(devices, index)?,
            };
            let (page, reading) = located.page(pages, image, index);
            let contents = pages
                .contents(devices, &page, reading, buffer.data())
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
