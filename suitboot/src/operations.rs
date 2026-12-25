// SPDX-License-Identifier: Apache-2.0

//! The copies that make up a swap.

use crate::error::Error;
use crate::flash::Flash;
use crate::hash::PageHash;
use crate::pages::Page;
use crate::swap::Direction;
use crate::table::Table;

/// The copy of one page to another.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Operation {
    source: Page,
    dest: Page,
    contents: PageHash,
    before: Option<PageHash>,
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

    /// The hash of what the destination holds before the copy, if the table
    /// has it.
    pub(crate) fn before(&self) -> Option<PageHash> {
        self.before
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
            next: match direction {
                Direction::Install => 0,
                // The first copy of a revert would be of a page that is still
                // where it is copied to, next to the table.
                Direction::Revert => 1,
            },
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
            if operation.before != Some(operation.contents) {
                return Ok(Some(operation));
            }
        }
        Ok(None)
    }

    /// Each pair of copies moves a page of the old image out of the way, and
    /// then the same page of the new image into its place.
    fn install(&self, devices: &[&mut dyn Flash], position: u32) -> Result<Operation, Error> {
        let (table, pages) = (self.table, self.table.pages());
        let page = position / 2;
        let old = table.old_hash(devices, page)?;
        if position.is_multiple_of(2) {
            let before = if page == 0 {
                None
            } else {
                Some(table.new_hash(devices, page - 1)?)
            };
            let (source, dest) = (pages.primary(page), pages.upgrade(page));
            Ok(Self::operation(source, dest, old, before))
        } else {
            let new = table.new_hash(devices, page)?;
            let (source, dest) = (pages.upgrade(page + 1), pages.primary(page));
            Ok(Self::operation(source, dest, new, Some(old)))
        }
    }

    /// This undoes the copies of an install, starting from the last.
    fn revert(&self, devices: &[&mut dyn Flash], position: u32) -> Result<Operation, Error> {
        let (table, pages) = (self.table, self.table.pages());
        let page = table.count() - 1 - position / 2;
        let new = table.new_hash(devices, page)?;
        if position.is_multiple_of(2) {
            // The last page never gets here, as its copy is left out.
            let before = table.old_hash(devices, page + 1)?;
            let (source, dest) = (pages.primary(page), pages.upgrade(page + 1));
            Ok(Self::operation(source, dest, new, Some(before)))
        } else {
            let old = table.old_hash(devices, page)?;
            let (source, dest) = (pages.upgrade(page), pages.primary(page));
            Ok(Self::operation(source, dest, old, Some(new)))
        }
    }

    fn operation(
        source: Page,
        dest: Page,
        contents: PageHash,
        before: Option<PageHash>,
    ) -> Operation {
        Operation {
            // The two can only differ for the last page of the largest image,
            // which is no longer than the shorter of them.
            source: source.limited_to(&dest),
            dest,
            contents,
            before,
        }
    }
}
