// SPDX-License-Identifier: Apache-2.0

//! The exchange of the images in the two slots, and its recovery.
//!
//! The design, and the reasons that it is safe, are in `docs/swap.md`.

use crate::blank;
use crate::buffer::Buffer;
use crate::error::Error;
use crate::flash::Flash;
use crate::hash::{Hasher, PageHash};
use crate::image::ImageView;
use crate::operations::{Copies, Operation, Operations, Progress};
use crate::pages::{Contents, Image, Page, Pages, Reading};
use crate::table::Table;

/// Which way to swap.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Direction {
    /// Put the new image in the primary slot.
    Install,
    /// Put the old image back, once an install has completed.
    Revert,
}

impl Direction {
    /// The image that ends up in the primary slot.
    pub(crate) fn target(self) -> Image {
        match self {
            Direction::Install => Image::New,
            Direction::Revert => Image::Old,
        }
    }
}

/// Start a swap, or resume one in the same direction that was interrupted.
///
/// An install relies on copies that overwrite neither image, which have to be made
/// before the table is written. [`boot`](crate::boot::boot) does that. A revert
/// ends by copying the end of a longer old image again.
///
/// If a swap had already completed, this only repeats the last copy, which may
/// have been interrupted, and what comes after the swap. It must not be called
/// again once something else shows that the swap has completed.
///
/// This fails with [`Error::PageMismatch`] if a page is not what the table
/// says. Nothing is written over unless the page to replace it was found to be
/// good. But a page that is damaged, or that reads wrong once, can look as if the
/// swap had got that far, and the copies before it are then left out. So `boot`
/// compares every page with the table first.
pub fn swap(
    devices: &mut [&mut dyn Flash],
    table: &Table,
    direction: Direction,
    buffer: &mut Buffer<'_>,
) -> Result<(), Error> {
    Swap::find(devices, table, direction, buffer)?.run(devices, buffer)
}

/// A swap that has yet to be started or resumed, and how far it got.
///
/// This is worked out once, so that whatever is checked before the swap is
/// what the swap then relies on.
#[derive(Debug)]
pub(crate) struct Swap<'a> {
    table: &'a Table,
    direction: Direction,
    /// The first copy to do. It may have been done, or partly.
    first: Option<Operation>,
    /// Those after it.
    rest: Operations<'a>,
}

impl<'a> Swap<'a> {
    /// All of a swap in this direction, when nothing has been moved yet.
    ///
    /// This does not look at any page. One that reads wrong could otherwise make it
    /// look as if the swap had got further than it did.
    pub(crate) fn whole(
        devices: &[&mut dyn Flash],
        table: &'a Table,
        direction: Direction,
    ) -> Result<Self, Error> {
        let mut rest = Operations::new(table, direction);
        Ok(Swap {
            table,
            direction,
            first: rest.next(devices)?,
            rest,
        })
    }

    /// Find how far a swap in this direction got.
    ///
    /// The last copy whose destination lost its old contents had started, so
    /// those before it are complete. It may not be, even if it looks like it, so
    /// this goes on from there. If there is none, it goes on from the first.
    ///
    /// What looks complete shows nothing. Two pages can be the same as far as the
    /// shorter one goes, or what is past the end of an image can happen to match.
    pub(crate) fn find(
        devices: &[&mut dyn Flash],
        table: &'a Table,
        direction: Direction,
        buffer: &mut Buffer<'_>,
    ) -> Result<Self, Error> {
        let mut swap = Self::whole(devices, table, direction)?;
        let mut next = swap.first;
        let mut operations = swap.rest;
        while let Some(operation) = next {
            if has_begun(devices, &operation, buffer)? {
                swap.first = next;
                swap.rest = operations;
            }
            next = operations.next(devices)?;
        }
        Ok(swap)
    }

    /// Whether an install of this table seems to have started. That is so if any
    /// page that it changes no longer has its old contents.
    ///
    /// The first of them is not enough. If the old page is shorter, and the new one
    /// has the same data that far, it still has its old contents after the copy.
    pub(crate) fn has_started(
        devices: &[&mut dyn Flash],
        table: &Table,
        buffer: &mut Buffer<'_>,
    ) -> Result<bool, Error> {
        let mut operations = Operations::new(table, Direction::Install);
        while let Some(operation) = operations.next(devices)? {
            if has_begun(devices, &operation, buffer)? {
                return Ok(true);
            }
        }
        Ok(false)
    }

    /// Where every page is now.
    pub(crate) fn progress(&self) -> Progress {
        Progress::new(self.table, self.direction, self.first.as_ref())
    }

    /// The image that ends up in the primary slot, wherever its pages are now.
    pub(crate) fn image(&self) -> ImageView<'a> {
        ImageView::swapped(self.table.pages(), self.direction.target(), self.progress())
    }

    /// The table that it goes by.
    pub(crate) fn table(&self) -> &'a Table {
        self.table
    }

    /// Do what is left of it.
    pub(crate) fn run(
        self,
        devices: &mut [&mut dyn Flash],
        buffer: &mut Buffer<'_>,
    ) -> Result<(), Error> {
        let (table, mut rest) = (self.table, self.rest);
        let mut next = self.first;
        while let Some(operation) = next {
            let places = (operation.source(), operation.dest());
            copy(devices, table, places, operation.contents(), buffer)?;
            next = rest.next(devices)?;
        }
        if self.direction == Direction::Revert {
            repair(devices, table, buffer)?;
        }
        Ok(())
    }
}

/// Copy the end of a longer old image to the primary slot again, all of it.
///
/// The new image may have written there. A page that looks right may not be
/// stable, and nothing would show that, so this does not look. It is not evidence
/// of how far a swap got either.
fn repair(
    devices: &mut [&mut dyn Flash],
    table: &Table,
    buffer: &mut Buffer<'_>,
) -> Result<(), Error> {
    let copies = Copies::to_repair(table.pages(), table.sizes());
    for page in copies.range() {
        let (source, dest) = copies.places(table.pages(), page);
        let contents = table.hash(devices, copies.image(), page)?;
        copy(devices, table, (&source, &dest), contents, buffer)?;
    }
    Ok(())
}

/// Whether a copy had started, as its destination no longer has its old contents.
/// What cannot be read does not either.
fn has_begun(
    devices: &[&mut dyn Flash],
    operation: &Operation,
    buffer: &mut Buffer<'_>,
) -> Result<bool, Error> {
    let found = hash_unstable(devices, operation.replaced(), buffer)?;
    Ok(found != Some(operation.before()))
}

/// What a page holds, or `None` if it cannot be read. It may be unstable.
///
/// This is right for the source of every copy, and not only of the first. If
/// recovery is itself interrupted, it can go back by one copy each time, and
/// leave a row of pages that were interrupted but still read correctly.
fn contents_unstable(
    devices: &[&mut dyn Flash],
    page: &Page,
    buffer: &mut Buffer<'_>,
) -> Result<Option<Contents>, Error> {
    match page.contents(devices, Reading::Unstable, buffer.data()) {
        Ok(contents) => Ok(Some(contents)),
        Err(Error::Ecc) => Ok(None),
        Err(error) => Err(error),
    }
}

/// The hash of a page, or `None` if it cannot be read. It may be unstable.
pub(crate) fn hash_unstable(
    devices: &[&mut dyn Flash],
    page: &Page,
    buffer: &mut Buffer<'_>,
) -> Result<Option<PageHash>, Error> {
    let contents = contents_unstable(devices, page, buffer)?;
    Ok(contents.map(|contents| contents.hash()))
}

/// Copy a page, if the source has what it should.
fn copy(
    devices: &mut [&mut dyn Flash],
    table: &Table,
    (source, dest): (&Page, &Page),
    expected: PageHash,
    buffer: &mut Buffer<'_>,
) -> Result<(), Error> {
    // The destination may be the only other copy of something, so do not touch
    // it before this is known to be good.
    let contents = contents_unstable(devices, source, buffer)?
        .filter(|contents| contents.hash() == expected)
        .ok_or(Error::PageMismatch)?;
    replace_page(devices, table.pages(), (source, dest), &contents, buffer)
}

/// Replace a page with what another was found to hold. This fails with
/// [`Error::PageMismatch`] if that now reads differently.
///
/// Only what the image has there is read. The last write is padded. The rest of the
/// page stays erased, or if the device needs no erase, it is overwritten, so that
/// nothing is left of a write that was interrupted.
pub(crate) fn replace_page(
    devices: &mut [&mut dyn Flash],
    pages: &Pages,
    (source, dest): (&Page, &Page),
    contents: &Contents,
    buffer: &mut Buffer<'_>,
) -> Result<(), Error> {
    let flash = &mut *devices[dest.device()];
    flash.erase(dest.offset(), pages.page_size())?;
    if contents.is_blank_on(flash) {
        return Ok(());
    }

    let padding = blank::value(flash);
    let end = if flash.erased_value().is_some() {
        source.len().next_multiple_of(flash.write_size())
    } else {
        pages.page_size()
    };
    let buf = buffer.data();
    let mut hasher = Hasher::new();
    let mut done = 0;
    while done < end {
        let len = buf.len().min((end - done) as usize);
        let piece = &mut buf[..len];
        let used = len.min(source.len().saturating_sub(done) as usize);
        if used > 0 {
            let data = &mut piece[..used];
            devices[source.device()]
                .read_unstable(source.offset() + done, data)
                .map_err(|error| match error {
                    Error::Ecc => Error::PageMismatch,
                    error => error,
                })?;
            hasher.update(data);
        }
        piece[used..].fill(padding);
        devices[dest.device()].write(dest.offset() + done, piece)?;
        done += len as u32;
    }
    if hasher.finish() != contents.hash() {
        return Err(Error::PageMismatch);
    }
    Ok(())
}

/// The tests in `sim` cover the rest. Its flash never reads differently within
/// one boot, so that is tested here.
#[cfg(test)]
mod tests {
    use core::cell::Cell;

    use super::*;
    use crate::image::check_pages;
    use crate::layout::{Layout, Slot};
    use crate::table::{self, Sizes};
    use crate::test_flash::TestFlash;

    const PAGE: usize = 64;

    /// A device where one read gives the wrong data.
    struct Fickle {
        flash: TestFlash,
        /// How many reads are left before that one.
        good_reads: Cell<Option<u32>>,
    }

    impl Flash for Fickle {
        fn size(&self) -> u32 {
            self.flash.size()
        }

        fn erase_size(&self) -> u32 {
            self.flash.erase_size()
        }

        fn write_size(&self) -> u32 {
            self.flash.write_size()
        }

        fn erased_value(&self) -> Option<u8> {
            self.flash.erased_value()
        }

        fn has_ecc(&self) -> bool {
            self.flash.has_ecc()
        }

        fn can_read_erased(&self) -> bool {
            self.flash.can_read_erased()
        }

        fn read(&self, offset: u32, buf: &mut [u8]) -> Result<(), Error> {
            self.read_unstable(offset, buf)
        }

        fn read_unstable(&self, offset: u32, buf: &mut [u8]) -> Result<(), Error> {
            self.flash.read_unstable(offset, buf)?;
            if self.good_reads.get() == Some(0) {
                buf[0] ^= 1;
            }
            let left = self.good_reads.get().and_then(|left| left.checked_sub(1));
            self.good_reads.set(left);
            Ok(())
        }

        fn write(&mut self, offset: u32, data: &[u8]) -> Result<(), Error> {
            self.flash.write(offset, data)
        }

        fn erase(&mut self, offset: u32, len: u32) -> Result<(), Error> {
            self.flash.erase(offset, len)
        }
    }

    /// Whichever read is wrong, a swap either fails or gives the right result. The
    /// pages are compared with the table first, as they are to resume one. A wrong
    /// read can make it look as if the swap got further than it did.
    #[test]
    fn a_wrong_read_is_not_copied() {
        let (old, new) = ([1; 2 * PAGE], [2; 2 * PAGE]);
        let mut failures = 0;
        for good_reads in 0.. {
            let mut flash = Fickle {
                flash: TestFlash::new(PAGE as u32, 8),
                good_reads: Cell::new(None),
            };
            let data = &mut flash.flash.data;
            data[..2 * PAGE].copy_from_slice(&old);
            data[2 * PAGE..4 * PAGE].copy_from_slice(&new);
            // The copy that is made before the table is written.
            data[4 * PAGE..5 * PAGE].copy_from_slice(&old[PAGE..]);

            let devices: &mut [&mut dyn Flash] = &mut [&mut flash];
            let primary = Slot::new(0, 0, 2 * PAGE as u32);
            let upgrade = Slot::new(0, 2 * PAGE as u32, 14 * PAGE as u32);
            let layout = Layout::new(devices, primary, upgrade).unwrap();
            // Only a page of this is used, but a signature may need more.
            let mut data = [0; 2 * PAGE];
            let mut buffer = Buffer::new(&layout, &mut data).unwrap();
            let sizes = Sizes::new(2 * PAGE as u32, 2 * PAGE as u32);
            table::write(devices, &layout, &sizes, &mut buffer).unwrap();
            let table = Table::open(devices, &layout, &mut buffer).unwrap();

            // The devices are borrowed, so start again with what was written.
            let mut flash = Fickle {
                flash: flash.flash.clone(),
                good_reads: Cell::new(Some(good_reads)),
            };
            let devices: &mut [&mut dyn Flash] = &mut [&mut flash];
            let result =
                Swap::find(devices, &table, Direction::Install, &mut buffer).and_then(|swap| {
                    check_pages(devices, &table, &swap.progress(), &mut buffer)?;
                    swap.run(devices, &mut buffer)
                });
            match result {
                Ok(()) => {
                    assert_eq!(flash.flash.data[..2 * PAGE], new);
                    assert_eq!(flash.flash.data[3 * PAGE..5 * PAGE], old);
                }
                Err(error) => {
                    assert_eq!(error, Error::PageMismatch, "read {good_reads}");
                    failures += 1;
                }
            }
            if flash.good_reads.get().is_some() {
                // It finished before the wrong read.
                break;
            }
        }
        // Each of the three pages is read twice to copy it.
        assert!(failures >= 6, "{failures}");
    }
}
