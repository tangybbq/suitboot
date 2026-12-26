// SPDX-License-Identifier: Apache-2.0

//! What the bootloader writes before a swap: the copy of the last page of the
//! old image, the table, and then "started".
//!
//! Neither image changes until all of this is done, so it can be done again if
//! power is lost. How depends on whether the table has pages of its own:
//!
//! - **If it does**, the copy does too. Both are replaced, whatever is there.
//! - **If not**, the table shares a page with "requested", and the copy may as
//!   well, so that page cannot be erased. It was blank when the upgrade was
//!   requested. The copy and the table are written to it in order, in pieces
//!   that are the same on every boot. The last piece with anything in it may
//!   have been interrupted, so it is written again. Those before it are
//!   complete, and are only compared. A device may not allow them to be written
//!   again.
//!
//! In the second case the copy can still have a page of its own. That is only
//! complete if something shows that the table had been started, as it may hold
//! something old.

use crate::blank;
use crate::buffer::Buffer;
use crate::error::Error;
use crate::flash::Flash;
use crate::hash::PageHash;
use crate::layout::Layout;
use crate::marks::Mark;
use crate::operations::first_copy;
use crate::pages::{Page, Pages, Reading};
use crate::swap::copy_contents;
use crate::table::{Place, Table, compare, hash_all};
use crate::trailer::Trailers;
use crate::upgrade::Upgrade;

/// The two images may be unstable, though they are as they were. On paged
/// flash, "started" can be lost after the first page to change was interrupted.
/// If that page still reads as it did, this starts again.
const IMAGES: Reading = Reading::Unstable;

/// What is left to write, once what is there was found to be good.
#[derive(Debug)]
pub(crate) struct Preparation<'a> {
    pages: &'a Pages,
    /// The number of pages in the larger image.
    count: u32,
    /// The last page of the old image, and where its copy goes.
    source: Page,
    dest: Page,
    /// Where in the device to go on with the copy, or `None` if it is complete.
    copy_from: Option<u32>,
    place: Place,
    /// The hash of the table.
    hash: PageHash,
    /// Where in the device to go on with the table. This is its end if it is
    /// complete.
    table_from: u32,
}

impl<'a> Preparation<'a> {
    /// Find what is left to do for images of up to `count` pages, which must be
    /// from 1 to the number that the largest has. This writes nothing.
    ///
    /// It fails with [`Error::PageMismatch`] if an image cannot be read, or if
    /// something is there that the bootloader did not write. In particular, what
    /// the new image has in a page that it cannot use has to be blank.
    pub(crate) fn find(
        devices: &[&mut dyn Flash],
        layout: &Layout,
        pages: &'a Pages,
        upgrade: &Upgrade,
        count: u32,
        buffer: &mut Buffer<'_>,
    ) -> Result<Self, Error> {
        Self::check(devices, layout, pages, upgrade, count, buffer).map_err(as_mismatch)
    }

    fn check(
        devices: &[&mut dyn Flash],
        layout: &Layout,
        pages: &'a Pages,
        upgrade: &Upgrade,
        count: u32,
        buffer: &mut Buffer<'_>,
    ) -> Result<Self, Error> {
        // This would not be copied, and the page would not match its hash.
        let rest = pages.rest_of_last(count);
        let flash = &*devices[rest.device()];
        blank::check(flash, rest.offset(), rest.len(), buffer.data())?;

        let (source, dest) = first_copy(pages, count);
        let place = Place::new(layout, &Trailers::new(layout)?, count);
        let mut found = Preparation {
            pages,
            count,
            source,
            dest,
            copy_from: Some(dest.offset()),
            place,
            hash: PageHash::default(),
            table_from: place.offset(),
        };
        if !place.has_own_pages() {
            found.look(devices, upgrade, buffer)?;
            found.check_copy(devices, buffer)?;
        }
        found.hash = hash_all(devices, pages, count, IMAGES, buffer)?;
        if found.table_from > place.offset() {
            let until = (found.table_from, buffer.piece_size());
            place.check_until(devices, pages, &found.hash, until, IMAGES, buffer)?;
        }
        Ok(found)
    }

    /// Find how far it got, in the space that is shared with the marks.
    fn look(
        &mut self,
        devices: &[&mut dyn Flash],
        upgrade: &Upgrade,
        buffer: &mut Buffer<'_>,
    ) -> Result<(), Error> {
        let flash = &*devices[self.dest.device()];
        let (table, end) = (self.place.offset(), self.place.end());
        blank::check(flash, end, self.place.space_end() - end, buffer.data())?;
        if upgrade.has_begun(devices, Mark::Started, buffer)? {
            self.copy_from = None;
            self.table_from = end;
        } else if let Some(last) = last_piece(flash, table, end, buffer)? {
            self.copy_from = None;
            self.table_from = last;
        } else if self.pages.is_shared(&self.dest) {
            let start = self.dest.offset();
            let last = last_piece(flash, start, start + self.dest.len(), buffer)?;
            self.copy_from = Some(last.unwrap_or(start));
        }
        Ok(())
    }

    /// Check what is there of the copy, other than the piece to write again.
    fn check_copy(&self, devices: &[&mut dyn Flash], buffer: &mut Buffer<'_>) -> Result<(), Error> {
        let Some(from) = self.copy_from else {
            let pages = self.pages;
            let source = pages.contents(devices, &self.source, IMAGES, buffer.data())?;
            let copy = pages.contents(devices, &self.dest, Reading::Stable, buffer.data())?;
            return if copy.hash() == source.hash() {
                Ok(())
            } else {
                Err(Error::PageMismatch)
            };
        };
        if !self.pages.is_shared(&self.dest) {
            // Whatever it has is replaced.
            return Ok(());
        }
        let flash = &*devices[self.dest.device()];
        for at in self.pieces(buffer) {
            let piece = self.read_piece(devices, at, buffer)?;
            if at < from {
                compare(flash, at, piece)?;
            } else if at == from && blank::is_value(flash, piece) {
                // This would not have been written.
                let len = piece.len() as u32;
                blank::check(flash, at, len, buffer.data())?;
            }
        }
        Ok(())
    }

    /// Where the pieces of a copy in shared space start.
    fn pieces(&self, buffer: &Buffer<'_>) -> impl Iterator<Item = u32> + use<> {
        let start = self.dest.offset();
        (start..start + self.dest.len()).step_by(buffer.piece_size())
    }

    /// Read what goes in the piece at `at`.
    fn read_piece<'b>(
        &self,
        devices: &[&mut dyn Flash],
        at: u32,
        buffer: &'b mut Buffer<'_>,
    ) -> Result<&'b [u8], Error> {
        let done = at - self.dest.offset();
        let len = buffer.piece_size().min((self.dest.len() - done) as usize);
        let piece = &mut buffer.data()[..len];
        let source = &*devices[self.source.device()];
        IMAGES.read(source, self.source.offset() + done, piece)?;
        Ok(piece)
    }

    /// Whether a later boot could write all of this again. If not, it can only
    /// add to it.
    pub(crate) fn can_be_replaced(&self) -> bool {
        self.place.has_own_pages()
    }

    /// Write what is left, and then "started". The result is the table.
    ///
    /// This fails with [`Error::PageMismatch`] if something reads differently
    /// than it did, or if a write next to the marks fails. A device can refuse to
    /// repeat one again. It then does not write "started".
    pub(crate) fn run(
        self,
        devices: &mut [&mut dyn Flash],
        layout: &Layout,
        upgrade: &Upgrade,
        buffer: &mut Buffer<'_>,
    ) -> Result<Table, Error> {
        self.write_copy(devices, buffer).map_err(as_mismatch)?;
        if self.place.has_own_pages() {
            self.place.erase(devices)?;
        }
        self.write_table(devices, buffer)?;

        let table = match Table::open(devices, layout, buffer) {
            Err(Error::InvalidTable) => Err(Error::PageMismatch),
            result => result,
        }?;
        let copy = self
            .pages
            .contents(devices, &self.dest, Reading::Stable, buffer.data())
            .map_err(as_mismatch)?;
        if copy.hash() != table.old_hash(devices, self.count - 1)? {
            return Err(Error::PageMismatch);
        }
        upgrade.write(devices, Mark::Started, buffer)?;
        Ok(table)
    }

    fn write_copy(
        &self,
        devices: &mut [&mut dyn Flash],
        buffer: &mut Buffer<'_>,
    ) -> Result<(), Error> {
        let Some(from) = self.copy_from else {
            return Ok(());
        };
        let (pages, dest) = (self.pages, &self.dest);
        if !pages.is_shared(dest) {
            let contents = pages.contents(devices, &self.source, IMAGES, buffer.data())?;
            devices[dest.device()].erase(dest.offset(), pages.page_size())?;
            return copy_contents(devices, pages, (&self.source, dest), &contents, buffer);
        }
        for at in self.pieces(buffer).filter(|&at| at >= from) {
            let piece = self.read_piece(devices, at, buffer)?;
            let flash = &mut *devices[dest.device()];
            // Even with ECC, a blank piece is left out. Nothing would show
            // whether it had been written.
            if !blank::is_value(flash, piece) {
                flash.write(at, piece).map_err(cannot_repeat)?;
            }
        }
        Ok(())
    }

    fn write_table(
        &self,
        devices: &mut [&mut dyn Flash],
        buffer: &mut Buffer<'_>,
    ) -> Result<(), Error> {
        let (place, piece) = (&self.place, buffer.piece_size());
        for at in (self.table_from..place.end()).step_by(piece) {
            let part = (at, piece);
            let data = place
                .fill(devices, self.pages, &self.hash, part, IMAGES, buffer)
                .map_err(as_mismatch)?;
            let result = devices[self.dest.device()].write(at, data);
            if place.has_own_pages() {
                result?;
            } else {
                result.map_err(cannot_repeat)?;
            }
        }
        Ok(())
    }
}

/// The start of the last piece that has anything in it, from `start` to `end`.
fn last_piece(
    flash: &dyn Flash,
    start: u32,
    end: u32,
    buffer: &mut Buffer<'_>,
) -> Result<Option<u32>, Error> {
    let piece = buffer.piece_size();
    let mut last = None;
    for at in (start..end).step_by(piece) {
        let len = (end - at).min(piece as u32);
        if !blank::is_blank(flash, at, len, buffer.data())? {
            last = Some(at);
        }
    }
    Ok(last)
}

/// What cannot be read, or should be blank, is not what it has to be.
fn as_mismatch(error: Error) -> Error {
    match error {
        Error::Ecc | Error::NotErased => Error::PageMismatch,
        error => error,
    }
}

/// A write next to the marks failed. Each boot repeats the last one, and the
/// device may not allow that any more. To try yet again could go on for ever, so
/// this counts as something that is wrong.
fn cannot_repeat(error: Error) -> Error {
    match error {
        Error::PowerLoss => Error::PowerLoss,
        _ => Error::PageMismatch,
    }
}
