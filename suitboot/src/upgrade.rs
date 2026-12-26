// SPDX-License-Identifier: Apache-2.0

//! The upgrade that the marks describe.

use crate::buffer::Buffer;
use crate::error::Error;
use crate::flash::Flash;
use crate::layout::Layout;
use crate::marks::{Found, Mark, Marks};
use crate::swap::Direction;

/// What the bootloader has to do for an upgrade.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Task {
    /// Only what [`Upgrade::settle`] does.
    Settle,
    /// Start or resume a swap in this direction.
    Swap(Direction),
}

/// An upgrade, as the marks showed it when this was opened. They are enough to
/// decide what to do, though a swap also needs the table.
#[derive(Clone, Debug)]
pub(crate) struct Upgrade {
    marks: Marks,
    found: Found,
}

impl Upgrade {
    /// Find the marks.
    pub(crate) fn open(
        devices: &[&mut dyn Flash],
        layout: &Layout,
        buffer: &mut Buffer<'_>,
    ) -> Result<Self, Error> {
        let marks = Marks::new(layout)?;
        let found = marks.find(devices, buffer)?;
        Ok(Upgrade { marks, found })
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

    /// Decide what to do, from the marks. `docs/swap.md` has the reasons.
    pub(crate) fn task(&self) -> Task {
        if self.is_over() {
            return Task::Settle;
        }
        if self.has(Mark::Revert) || (self.has(Mark::Testing) && !self.has(Mark::Confirmed)) {
            return Task::Swap(Direction::Revert);
        }
        if self.has(Mark::Confirmed) {
            return Task::Settle;
        }
        if self.has(Mark::Started) || self.has(Mark::Requested) {
            return Task::Swap(Direction::Install);
        }
        // Nothing was requested, or not completely.
        Task::Settle
    }

    /// Make sure of the marks that show that the images stay where they are,
    /// if there are any.
    pub(crate) fn settle(
        &self,
        devices: &mut [&mut dyn Flash],
        buffer: &mut Buffer<'_>,
    ) -> Result<(), Error> {
        if self.has(Mark::Closed) {
            // "Finished" may be partly erased, so leave it alone.
            return Ok(());
        }
        if self.has(Mark::Finished) {
            return self.complete(devices, Mark::Finished, buffer);
        }
        if self.has(Mark::Confirmed) {
            self.complete(devices, Mark::Confirmed, buffer)?;
            return self.write(devices, Mark::Finished, buffer);
        }
        Ok(())
    }

    /// Write a mark. See [`Marks::write`].
    pub(crate) fn write(
        &self,
        devices: &mut [&mut dyn Flash],
        mark: Mark,
        buffer: &mut Buffer<'_>,
    ) -> Result<(), Error> {
        self.marks.write(devices, mark, buffer)
    }

    /// Write what a mark lacks. See [`Marks::complete`].
    fn complete(
        &self,
        devices: &mut [&mut dyn Flash],
        mark: Mark,
        buffer: &mut Buffer<'_>,
    ) -> Result<(), Error> {
        self.marks.complete(devices, mark, buffer)
    }

    /// Whether the write of a mark had started. See [`Marks::has_begun`].
    pub(crate) fn has_begun(
        &self,
        devices: &[&mut dyn Flash],
        mark: Mark,
        buffer: &mut Buffer<'_>,
    ) -> Result<bool, Error> {
        self.marks.has_begun(devices, mark, buffer)
    }

    /// Write "closed" if it is needed. See [`Marks::close`].
    pub(crate) fn close(
        &self,
        devices: &mut [&mut dyn Flash],
        buffer: &mut Buffer<'_>,
    ) -> Result<(), Error> {
        self.marks.close(devices, buffer)
    }

    /// Erase the table and the marks. See [`Marks::erase_all`].
    pub(crate) fn erase_all(
        &self,
        devices: &mut [&mut dyn Flash],
        buffer: &mut Buffer<'_>,
    ) -> Result<(), Error> {
        self.marks.erase_all(devices, self.is_over(), buffer)
    }

    /// Check that nothing is there. See [`Marks::check_erased`].
    pub(crate) fn check_erased(
        &self,
        devices: &[&mut dyn Flash],
        buffer: &mut Buffer<'_>,
    ) -> Result<(), Error> {
        self.marks.check_erased(devices, buffer)
    }
}
