// SPDX-License-Identifier: Apache-2.0

//! The copies that make up a swap.

use crate::error::Error;
use crate::flash::Flash;
use crate::hash::PageHash;
use crate::pages::{Image, Page, Pages, Reading};
use crate::swap::Direction;
use crate::table::Table;

/// Where a swap copies a page of an image from, and where to. The page must be
/// less than the number of pages in the table.
fn places(pages: &Pages, direction: Direction, image: Image, page: u32) -> (Page, Page) {
    let (primary, upgrade) = (pages.primary(page), pages.upgrade(image, page));
    let (source, dest) = if image == direction.target() {
        (upgrade, primary)
    } else {
        (primary, upgrade)
    };
    // The two can only differ for the last page of the largest image, which is
    // no longer than the shorter of them.
    (source.limited_to(&dest), dest)
}

/// The position of the copy that moves a page of an image, for images of
/// `count` pages. This counts the copies that are left out.
fn position_of(count: u32, direction: Direction, image: Image, page: u32) -> u32 {
    let pairs = match direction {
        Direction::Install => count - 1 - page,
        Direction::Revert => page,
    };
    // Each pair first moves one image out of the way of the other.
    2 * pairs + u32::from(image == direction.target())
}

/// The copy that an install would start with, as its source and destination.
/// It moves the last page of the old image to the end of the upgrade slot.
///
/// That can be next to the table, where the bootloader could not erase it. So
/// the application makes this copy before it writes the table, for images of
/// `count` pages. This must be from 1 to the number that the largest has.
pub(crate) fn first_copy(pages: &Pages, count: u32) -> (Page, Page) {
    places(pages, Direction::Install, Image::Old, count - 1)
}

/// The copy of one page to another.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Operation {
    /// Where it is among the copies, counting those that are left out.
    position: u32,
    source: Page,
    dest: Page,
    contents: PageHash,
    before: PageHash,
}

impl Operation {
    /// Where to copy from, limited to how much there is to copy.
    pub(crate) fn source(&self) -> &Page {
        &self.source
    }

    /// Where to copy to.
    pub(crate) fn dest(&self) -> &Page {
        &self.dest
    }

    /// The hash of the page that is copied.
    pub(crate) fn contents(&self) -> PageHash {
        self.contents
    }

    /// The hash of what the destination holds before the copy.
    pub(crate) fn before(&self) -> PageHash {
        self.before
    }
}

/// How far a swap got: up to the first copy that it still has to do, or do
/// again.
///
/// What comes before that copy has been moved, and is known to be complete.
/// That includes the first page to move, which is never copied in a swap.
/// Everything else is still where it is to be copied from. That includes the
/// page of a copy that may be incomplete.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Progress {
    direction: Direction,
    /// The number of pages in the larger image.
    count: u32,
    /// The position of that copy, counting those that are left out.
    position: u32,
}

impl Progress {
    /// The first operation that is left, or `None` if they were all done.
    pub(crate) fn new(table: &Table, direction: Direction, first: Option<&Operation>) -> Self {
        Progress {
            direction,
            count: table.count(),
            position: first.map_or(2 * table.count(), |operation| operation.position),
        }
    }

    /// The number of pages in the larger image.
    pub(crate) fn count(&self) -> u32 {
        self.count
    }

    /// Where a page of an image is, and what is known about it. The page must
    /// be less than `count`.
    ///
    /// What the swap has moved is stable, as the copy after each of those pages
    /// has started. The rest have yet to be copied, or copied again. They may
    /// be unstable, for the same reason as the sources of those copies.
    pub(crate) fn place(&self, pages: &Pages, image: Image, page: u32) -> (Page, Reading) {
        let (source, dest) = places(pages, self.direction, image, page);
        if position_of(self.count, self.direction, image, page) < self.position {
            // Not all of it is used, if the source is shorter.
            (dest.limited_to(&source), Reading::Stable)
        } else {
            (source, Reading::Unstable)
        }
    }
}

/// The list of operations in one direction, as `docs/swap.md` gives it.
///
/// It depends only on the table, so it comes out the same on every boot. It
/// is not stored: each operation is worked out when it is asked for.
#[derive(Debug)]
pub(crate) struct Operations<'a> {
    table: &'a Table,
    direction: Direction,
    /// The position of the next one, counting those that are left out.
    next: u32,
}

impl<'a> Operations<'a> {
    pub(crate) fn new(table: &'a Table, direction: Direction) -> Self {
        Operations {
            table,
            direction,
            // The first copy is always left out. For an install, the
            // application has made it. For a revert, the page is still where
            // it would be copied to.
            next: 1,
        }
    }

    /// The next operation, or `None` if there are no more.
    pub(crate) fn next(&mut self, devices: &[&mut dyn Flash]) -> Result<Option<Operation>, Error> {
        while self.next < 2 * self.table.count() {
            let position = self.next;
            self.next += 1;
            let operation = match self.direction {
                Direction::Install => self.install(devices, position)?,
                Direction::Revert => self.revert(devices, position)?,
            };
            // If a copy would change nothing, there is no way to tell whether
            // it has happened, so it is left out.
            if operation.before != operation.contents {
                return Ok(Some(operation));
            }
        }
        Ok(None)
    }

    /// Each pair of copies moves a page of the old image out of the way, and
    /// then the same page of the new image into its place. This starts from the
    /// last page.
    fn install(&self, devices: &[&mut dyn Flash], position: u32) -> Result<Operation, Error> {
        let table = self.table;
        let page = table.count() - 1 - position / 2;
        let old = table.old_hash(devices, page)?;
        if position.is_multiple_of(2) {
            // The last page never gets here, as its copy is left out.
            let before = table.new_hash(devices, page + 1)?;
            Ok(self.operation(position, Image::Old, page, old, before))
        } else {
            let new = table.new_hash(devices, page)?;
            Ok(self.operation(position, Image::New, page, new, old))
        }
    }

    /// This undoes the copies of an install, starting from the first page.
    fn revert(&self, devices: &[&mut dyn Flash], position: u32) -> Result<Operation, Error> {
        let table = self.table;
        let page = position / 2;
        let new = table.new_hash(devices, page)?;
        if position.is_multiple_of(2) {
            // The first page never gets here, as its copy is left out.
            let before = table.old_hash(devices, page - 1)?;
            Ok(self.operation(position, Image::New, page, new, before))
        } else {
            let old = table.old_hash(devices, page)?;
            Ok(self.operation(position, Image::Old, page, old, new))
        }
    }

    fn operation(
        &self,
        position: u32,
        image: Image,
        page: u32,
        contents: PageHash,
        before: PageHash,
    ) -> Operation {
        debug_assert!(position == position_of(self.table.count(), self.direction, image, page));
        let (source, dest) = places(self.table.pages(), self.direction, image, page);
        Operation {
            position,
            source,
            dest,
            contents,
            before,
        }
    }
}
