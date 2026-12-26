// SPDX-License-Identifier: Apache-2.0

//! The exchange of the images in the two slots, and its recovery.
//!
//! The design, and the reasons that it is safe, are in `docs/swap.md`.

use crate::blank;
use crate::buffer::Buffer;
use crate::error::Error;
use crate::flash::Flash;
use crate::hash::{Hasher, PageHash};
use crate::operations::{Operation, Operations, Progress, first_copy};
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

    /// The other direction.
    pub(crate) fn opposite(self) -> Self {
        match self {
            Direction::Install => Direction::Revert,
            Direction::Revert => Direction::Install,
        }
    }
}

/// Make the first copy of an install, as the application: put the last page of
/// the old image at the end of the upgrade slot. `count` is the number of pages
/// in the larger image, which must be from 1 to the number that the largest
/// has.
///
/// The bootloader never writes that page, and relies on it being complete. So
/// this has to come before "requested", and be done again if it is interrupted.
///
/// If the page is shared with the trailer, it can only be erased along with
/// that. This fails with [`Error::NotErased`] if it does not look erased, and
/// then writes nothing.
pub(crate) fn save_last_page(
    devices: &mut [&mut dyn Flash],
    pages: &Pages,
    count: u32,
    buffer: &mut Buffer<'_>,
) -> Result<(), Error> {
    let (source, dest) = first_copy(pages, count);
    let contents = pages.contents(devices, &source, Reading::Stable, buffer.data())?;
    let flash = &mut *devices[dest.device()];
    if pages.is_shared(&dest) {
        blank::check(flash, dest.offset(), dest.len(), buffer.data())?;
    } else {
        flash.erase(dest.offset(), pages.page_size())?;
    }
    copy_contents(devices, pages, (&source, &dest), &contents, buffer)
}

/// Start a swap, or resume one in the same direction that was interrupted.
///
/// An install relies on the copy of the last page of the old image that
/// [`request`](crate::application::request) makes.
///
/// If a swap had already completed, this only repeats the last copy, which may
/// have been interrupted. It must not be called again once something else
/// shows that the swap has completed.
///
/// This fails with [`Error::PageMismatch`] if a page is not what the table
/// says. Nothing is written over unless the page to replace it was found to be
/// good.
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
    /// The last copy that looks complete, if it has to be repeated.
    redo: Option<Operation>,
    /// The first copy that is not complete.
    next: Option<Operation>,
    /// Those after it.
    operations: Operations<'a>,
}

impl<'a> Swap<'a> {
    /// Find how far a swap in this direction got.
    pub(crate) fn find(
        devices: &[&mut dyn Flash],
        table: &'a Table,
        direction: Direction,
        buffer: &mut Buffer<'_>,
    ) -> Result<Self, Error> {
        let pages = table.pages();
        let mut operations = Operations::new(table, direction);

        // Find the last copy that looks complete, before the first that does
        // not. It may be only partly complete, unless the one after it had
        // started.
        let mut redo = None;
        let mut next = operations.next(devices)?;
        while let Some(operation) = next {
            let found = hash_unstable(devices, pages, operation.dest(), buffer)?;
            if found != Some(operation.contents()) {
                if found != Some(operation.before()) {
                    redo = None;
                }
                break;
            }
            redo = next;
            next = operations.next(devices)?;
        }
        Ok(Swap {
            table,
            direction,
            redo,
            next,
            operations,
        })
    }

    /// Where every page is now.
    pub(crate) fn progress(&self) -> Progress {
        let first = self.redo.as_ref().or(self.next.as_ref());
        Progress::new(self.table, self.direction, first)
    }

    /// The table that it goes by.
    pub(crate) fn table(&self) -> &'a Table {
        self.table
    }

    /// Do what is left of it.
    pub(crate) fn run(
        mut self,
        devices: &mut [&mut dyn Flash],
        buffer: &mut Buffer<'_>,
    ) -> Result<(), Error> {
        let pages = self.table.pages();
        if let Some(operation) = self.redo {
            copy(devices, pages, &operation, buffer)?;
        }
        while let Some(operation) = self.next {
            copy(devices, pages, &operation, buffer)?;
            self.next = self.operations.next(devices)?;
        }
        Ok(())
    }
}

/// What a page holds, or `None` if it cannot be read. It may be unstable.
///
/// This is right for the source of every copy, and not only of the first. If
/// recovery is itself interrupted, it can go back by one copy each time, and
/// leave a row of pages that were interrupted but still read correctly.
fn contents_unstable(
    devices: &[&mut dyn Flash],
    pages: &Pages,
    page: &Page,
    buffer: &mut Buffer<'_>,
) -> Result<Option<Contents>, Error> {
    match pages.contents(devices, page, Reading::Unstable, buffer.data()) {
        Ok(contents) => Ok(Some(contents)),
        Err(Error::Ecc) => Ok(None),
        Err(error) => Err(error),
    }
}

/// The hash of a page, or `None` if it cannot be read. It may be unstable.
fn hash_unstable(
    devices: &[&mut dyn Flash],
    pages: &Pages,
    page: &Page,
    buffer: &mut Buffer<'_>,
) -> Result<Option<PageHash>, Error> {
    let contents = contents_unstable(devices, pages, page, buffer)?;
    Ok(contents.map(|contents| contents.hash()))
}

/// Copy a page, if the source is good.
fn copy(
    devices: &mut [&mut dyn Flash],
    pages: &Pages,
    operation: &Operation,
    buffer: &mut Buffer<'_>,
) -> Result<(), Error> {
    let (source, dest) = (operation.source(), operation.dest());

    // The destination may be the only other copy of something, so do not touch
    // it before this is known to be good.
    let contents = contents_unstable(devices, pages, source, buffer)?
        .filter(|contents| contents.hash() == operation.contents())
        .ok_or(Error::PageMismatch)?;

    devices[dest.device()].erase(dest.offset(), pages.page_size())?;
    copy_contents(devices, pages, (source, dest), &contents, buffer)
}

/// Copy what a page was found to hold to another, which was erased. This fails
/// with [`Error::PageMismatch`] if it now reads differently.
fn copy_contents(
    devices: &mut [&mut dyn Flash],
    pages: &Pages,
    (source, dest): (&Page, &Page),
    contents: &Contents,
    buffer: &mut Buffer<'_>,
) -> Result<(), Error> {
    if contents.is_blank_on(devices[dest.device()]) {
        return Ok(());
    }

    let write_size = devices[dest.device()].write_size() as usize;
    let buf = buffer.data();
    let mut hasher = Hasher::new();
    let mut done = 0;
    while done < source.len() {
        let len = buf.len().min((source.len() - done) as usize);
        let piece = &mut buf[..len];
        devices[source.device()]
            .read_unstable(source.offset() + done, piece)
            .map_err(|error| match error {
                Error::Ecc => Error::PageMismatch,
                error => error,
            })?;
        hasher.update(piece);
        // Only the last piece can end within a write unit. The buffer is a
        // multiple of the write size, so there is room to pad it.
        let padded = len.next_multiple_of(write_size);
        buf[len..padded].fill(pages.fill());
        devices[dest.device()].write(dest.offset() + done, &buf[..padded])?;
        done += len as u32;
    }
    if pages.finish(hasher, source) != contents.hash() {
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
    use crate::layout::{Layout, Slot};
    use crate::table;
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

    /// Whichever read is wrong, a swap either fails or gives the right result.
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
            // The application saves the last page of the old image.
            data[4 * PAGE..5 * PAGE].copy_from_slice(&old[PAGE..]);

            let devices: &mut [&mut dyn Flash] = &mut [&mut flash];
            let primary = Slot::new(0, 0, 2 * PAGE as u32);
            let upgrade = Slot::new(0, 2 * PAGE as u32, 14 * PAGE as u32);
            let layout = Layout::new(devices, primary, upgrade).unwrap();
            let mut data = [0; PAGE];
            let mut buffer = Buffer::new(&layout, &mut data).unwrap();
            table::write(devices, &layout, 2, &mut buffer).unwrap();
            let table = Table::open(devices, &layout, &mut buffer).unwrap();

            // The devices are borrowed, so start again with what was written.
            let mut flash = Fickle {
                flash: flash.flash.clone(),
                good_reads: Cell::new(Some(good_reads)),
            };
            let result = swap(&mut [&mut flash], &table, Direction::Install, &mut buffer);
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
