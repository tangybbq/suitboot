// SPDX-License-Identifier: Apache-2.0

//! The upgrade that the table and the marks describe.

use crate::buffer::Buffer;
use crate::error::Error;
use crate::flash::Flash;
use crate::layout::Layout;
use crate::marks::{Found, Mark, Marks};
use crate::table::Table;

/// An upgrade that has a valid table, and the marks that it had when it was
/// opened.
#[derive(Clone, Debug)]
pub(crate) struct Upgrade {
    table: Table,
    marks: Marks,
    found: Found,
}

impl Upgrade {
    /// Find the table, and then the marks that belong to it. This fails with
    /// [`Error::InvalidTable`] if there is no valid table. No mark means
    /// anything without one.
    pub(crate) fn open(
        devices: &[&mut dyn Flash],
        layout: &Layout,
        buffer: &mut Buffer<'_>,
    ) -> Result<Self, Error> {
        let marks = Marks::new(layout)?;
        let table = Table::open(devices, layout, buffer)?.maybe_unstable();
        let found = marks.find(devices, &table.id(), buffer)?;
        Ok(Upgrade {
            table,
            marks,
            found,
        })
    }

    /// The table.
    pub(crate) fn table(&self) -> &Table {
        &self.table
    }

    /// Whether it had a mark.
    pub(crate) fn has(&self, mark: Mark) -> bool {
        self.found.has(mark)
    }

    /// Whether nothing is left to do.
    pub(crate) fn is_over(&self) -> bool {
        self.has(Mark::Finished) || self.has(Mark::Closed)
    }

    /// Whether it was requested, and something is left to do.
    pub(crate) fn is_under_way(&self) -> bool {
        !self.is_over() && !self.found.is_empty()
    }

    /// Write a mark. See [`Marks::write`].
    pub(crate) fn write(
        &self,
        devices: &mut [&mut dyn Flash],
        mark: Mark,
        buffer: &mut Buffer<'_>,
    ) -> Result<(), Error> {
        self.marks.write(devices, &self.table.id(), mark, buffer)
    }

    /// Write what a mark lacks. See [`Marks::complete`].
    pub(crate) fn complete(
        &self,
        devices: &mut [&mut dyn Flash],
        mark: Mark,
        buffer: &mut Buffer<'_>,
    ) -> Result<(), Error> {
        self.marks.complete(devices, &self.table.id(), mark, buffer)
    }

    /// Write "closed" if it is needed. See [`Marks::close`].
    pub(crate) fn close(
        &self,
        devices: &mut [&mut dyn Flash],
        buffer: &mut Buffer<'_>,
    ) -> Result<(), Error> {
        self.marks.close(devices, &self.table.id(), buffer)
    }
}
