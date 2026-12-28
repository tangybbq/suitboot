// SPDX-License-Identifier: Apache-2.0

//! What the bootloader writes before a swap: the copies that overwrite neither
//! image, the table, and then "started".
//!
//! Neither image changes until all of this is done, so it can be done again if
//! power is lost. How depends on whether the table has pages of its own:
//!
//! - **If it does**, so do all of the copies. Everything is replaced, whatever is
//!   there.
//! - **If not**, the table shares a page with "requested", and the last of the
//!   copies may as well, so that page cannot be erased. It was blank when the
//!   upgrade was requested. That copy and the table are written to it in order, in
//!   pieces that are the same on every boot. The last piece with anything in it
//!   may have been interrupted, so it is written again. Those before it are
//!   complete, and are only compared. A device may not allow them to be written
//!   again.
//!
//! In the second case the other copies still have pages of their own, which may
//! hold something old. They are only complete if there is something in the shared
//! page, as that is written after them. If not, they are all made again.

use crate::blank;
use crate::buffer::Buffer;
use crate::error::Error;
use crate::flash::Flash;
use crate::hash::PageHash;
use crate::layout::Layout;
use crate::marks::Mark;
use crate::operations::Copies;
use crate::pages::{Page, Pages, Reading, Sizes};
use crate::swap::replace_page;
use crate::table::{Place, Table, compare, hash_all};
use crate::trailer::Trailers;
use crate::upgrade::Upgrade;

/// The two images may be unstable, though they are as they were. On paged
/// flash, "started" can be lost after the first page to change was interrupted.
/// If that page still reads as it did, this starts again.
const IMAGES: Reading = Reading::Unstable;

/// A copy in the page that has the table and the marks.
#[derive(Clone, Copy, Debug)]
struct SharedCopy {
    source: Page,
    dest: Page,
    /// Where it ends in the device, in whole write units.
    end: u32,
}

impl SharedCopy {
    /// Where its pieces start.
    fn pieces(&self, buffer: &Buffer<'_>) -> impl Iterator<Item = u32> + use<> {
        (self.dest.offset()..self.end).step_by(buffer.piece_size())
    }

    /// Read what goes in the piece at `at`. The last one is padded to a whole write
    /// unit.
    fn read_piece<'b>(
        &self,
        devices: &[&mut dyn Flash],
        at: u32,
        buffer: &'b mut Buffer<'_>,
    ) -> Result<&'b [u8], Error> {
        let done = at - self.dest.offset();
        let len = buffer.piece_size().min((self.end - at) as usize);
        let used = len.min((self.source.len() - done) as usize);
        let piece = &mut buffer.data()[..len];
        let source = &*devices[self.source.device()];
        IMAGES.read(source, self.source.offset() + done, &mut piece[..used])?;
        piece[used..].fill(blank::value(&*devices[self.dest.device()]));
        Ok(piece)
    }
}

/// What is left to write, once what is there was found to be good.
#[derive(Debug)]
pub(crate) struct Preparation<'a> {
    pages: &'a Pages,
    sizes: Sizes,
    copies: Copies,
    /// The last of the copies, if it is in the page that has the table.
    shared: Option<SharedCopy>,
    /// Whether the others are complete.
    are_copied: bool,
    /// Where in the device to go on with the shared copy, if there is one. This is
    /// its end if it is complete.
    copy_from: u32,
    place: Place,
    /// The hash of the table.
    hash: PageHash,
    /// Where in the device to go on with the table. This is its end if it is
    /// complete.
    table_from: u32,
}

impl<'a> Preparation<'a> {
    /// Find what is left to do for images of these sizes. This writes nothing.
    ///
    /// It fails with [`Error::PageMismatch`] if there is no room for an image, if one
    /// cannot be read, or if something is there that the bootloader did not write.
    pub(crate) fn find(
        devices: &[&mut dyn Flash],
        layout: &Layout,
        pages: &'a Pages,
        upgrade: &Upgrade,
        sizes: &Sizes,
        buffer: &mut Buffer<'_>,
    ) -> Result<Self, Error> {
        if !pages.has_room_for_both(sizes) {
            return Err(Error::PageMismatch);
        }
        Self::check(devices, layout, pages, upgrade, sizes, buffer).map_err(as_mismatch)
    }

    fn check(
        devices: &[&mut dyn Flash],
        layout: &Layout,
        pages: &'a Pages,
        upgrade: &Upgrade,
        sizes: &Sizes,
        buffer: &mut Buffer<'_>,
    ) -> Result<Self, Error> {
        let copies = Copies::in_advance(pages, sizes);
        let shared = find_shared(pages, &copies, layout);
        let place = Place::new(layout, &Trailers::new(layout)?, sizes);
        let mut found = Preparation {
            pages,
            sizes: *sizes,
            copies,
            shared,
            are_copied: false,
            copy_from: shared.map_or(0, |copy| copy.dest.offset()),
            place,
            hash: PageHash::default(),
            table_from: place.offset(),
        };
        if !place.has_own_pages() {
            found.look(devices, upgrade, buffer)?;
            found.check_copies(devices, buffer)?;
        }
        found.hash = hash_all(devices, pages, sizes, IMAGES, buffer)?;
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
        let flash = &*devices[self.pages.upgrade_slot().device()];
        let (table, end) = (self.place.offset(), self.place.end());
        blank::check(flash, end, self.place.space_end() - end, buffer.data())?;
        let table_from = if upgrade.has_begun(devices, Mark::Started, buffer)? {
            Some(end)
        } else {
            last_piece(flash, table, end, buffer)?
        };
        if let Some(from) = table_from {
            self.are_copied = true;
            self.copy_from = self.shared.map_or(0, |copy| copy.end);
            self.table_from = from;
        } else if let Some(copy) = &self.shared {
            let start = copy.dest.offset();
            if let Some(from) = last_piece(flash, start, copy.end, buffer)? {
                self.are_copied = true;
                self.copy_from = from;
            }
        }
        Ok(())
    }

    /// Check what is there of the copies, other than the piece to write again.
    fn check_copies(
        &self,
        devices: &[&mut dyn Flash],
        buffer: &mut Buffer<'_>,
    ) -> Result<(), Error> {
        // If they are not complete, whatever they have is replaced.
        for page in self.own_pages().filter(|_| self.are_copied) {
            let (source, dest) = self.copies.places(self.pages, page);
            check_same(devices, &source, &dest, buffer)?;
        }
        let Some(copy) = &self.shared else {
            return Ok(());
        };
        let flash = &*devices[copy.dest.device()];
        // The old image can end before the space does.
        if let Some(space) = self.pages.shared() {
            let rest = space.offset() + space.len() - copy.end;
            blank::check(flash, copy.end, rest, buffer.data())?;
        }
        if self.copy_from == copy.end {
            return check_same(devices, &copy.source, &copy.dest, buffer);
        }
        for at in copy.pieces(buffer) {
            let piece = copy.read_piece(devices, at, buffer)?;
            if at < self.copy_from {
                // Only the last piece can be padded, so this one is not.
                compare(flash, at, piece)?;
            } else if at == self.copy_from && blank::is_left_out(flash, piece) {
                // This would not have been written.
                let len = piece.len() as u32;
                blank::check(flash, at, len, buffer.data())?;
            }
        }
        Ok(())
    }

    /// The pages of the copies that can be erased.
    fn own_pages(&self) -> core::ops::Range<u32> {
        let all = self.copies.range();
        all.start..all.end - u32::from(self.shared.is_some())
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
        self.write_copies(devices, buffer).map_err(as_mismatch)?;
        if self.place.has_own_pages() {
            self.place.erase(devices)?;
        }
        self.write_table(devices, buffer)?;

        let table = match Table::open(devices, layout, buffer) {
            Err(Error::InvalidTable) => Err(Error::PageMismatch),
            result => result,
        }?;
        if *table.sizes() != self.sizes {
            return Err(Error::PageMismatch);
        }
        for page in self.copies.range() {
            let (_, dest) = self.copies.places(self.pages, page);
            let copy = dest
                .contents(devices, Reading::Stable, buffer.data())
                .map_err(as_mismatch)?;
            if copy.hash() != table.hash(devices, self.copies.image(), page)? {
                return Err(Error::PageMismatch);
            }
        }
        upgrade.write(devices, Mark::Started, buffer)?;
        Ok(table)
    }

    fn write_copies(
        &self,
        devices: &mut [&mut dyn Flash],
        buffer: &mut Buffer<'_>,
    ) -> Result<(), Error> {
        for page in self.own_pages().filter(|_| !self.are_copied) {
            let (source, dest) = self.copies.places(self.pages, page);
            let contents = source.contents(devices, IMAGES, buffer.data())?;
            replace_page(devices, self.pages, (&source, &dest), &contents, buffer)?;
        }
        let Some(copy) = &self.shared else {
            return Ok(());
        };
        for at in copy.pieces(buffer).filter(|&at| at >= self.copy_from) {
            let piece = copy.read_piece(devices, at, buffer)?;
            let flash = &mut *devices[copy.dest.device()];
            // Even with ECC, a blank piece can be left out.
            if !blank::is_left_out(flash, piece) {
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
        let device = self.pages.upgrade_slot().device();
        for at in (self.table_from..place.end()).step_by(piece) {
            let part = (at, piece);
            let data = place
                .fill(devices, self.pages, &self.hash, part, IMAGES, buffer)
                .map_err(as_mismatch)?;
            let result = devices[device].write(at, data);
            if place.has_own_pages() {
                result?;
            } else {
                result.map_err(cannot_repeat)?;
            }
        }
        Ok(())
    }
}

/// The last of the copies, if it is in the page that has the trailer.
fn find_shared(pages: &Pages, copies: &Copies, layout: &Layout) -> Option<SharedCopy> {
    let space = pages.shared()?;
    let (source, dest) = copies.places(pages, copies.range().end - 1);
    let is_there = dest.device() == space.device() && dest.offset() == space.offset();
    is_there.then(|| SharedCopy {
        source,
        dest,
        end: dest.offset() + dest.len().next_multiple_of(layout.upgrade_write_size()),
    })
}

/// Check that a copy, which is stable, is the same as its source. This fails with
/// [`Error::PageMismatch`] if not.
fn check_same(
    devices: &[&mut dyn Flash],
    source: &Page,
    copy: &Page,
    buffer: &mut Buffer<'_>,
) -> Result<(), Error> {
    let expected = source.contents(devices, IMAGES, buffer.data())?;
    let found = copy.contents(devices, Reading::Stable, buffer.data())?;
    if found.hash() == expected.hash() {
        Ok(())
    } else {
        Err(Error::PageMismatch)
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
