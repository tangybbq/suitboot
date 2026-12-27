// SPDX-License-Identifier: Apache-2.0

//! The table with the hash of each page of both images.
//!
//! It has a header of 16 bytes, a hash, and an entry for each page. All
//! numbers are little-endian.
//!
//! | Offset | Size | Contents |
//! |---|---|---|
//! | 0 | 1 | the version of the format, which is 1 |
//! | 1 | 1 | the hash function, [`HASH_FUNCTION`] |
//! | 2 | 6 | reserved, and zero |
//! | 8 | 4 | the number of pages |
//! | 12 | 4 | reserved, and zero |
//! | 16 | 8 | the hash of the header and every entry |
//! | 24 + 16 * i | 8 | the hash of page i of the old image |
//! | 32 + 16 * i | 8 | the hash of page i of the new image |
//!
//! A table where anything reserved is not zero is not valid. If that gets a
//! meaning later, code that does not know it then does not use the table.
//!
//! Only the bootloader reads or writes this. An application may not be able to
//! see what the pages hold.
//!
//! It starts at the beginning of the space that the trailer sets aside for
//! the largest table. That does not depend on the number of pages, so the
//! header can be found first. A smaller table leaves the end of the space
//! unused.

use crate::blank;
use crate::buffer::Buffer;
use crate::error::Error;
use crate::flash::Flash;
use crate::hash::{HASH_FUNCTION, Hasher, PAGE_HASH_SIZE, PageHash};
use crate::layout::Layout;
use crate::pages::{Image, Pages, Reading};
use crate::trailer::{TABLE_ENTRY_SIZE, TABLE_HASH_SIZE, TABLE_HEADER_SIZE, Trailers, table_size};

/// The version of the format. This is neither value that erased flash has.
const VERSION: u8 = 1;

/// Where the entries start.
const ENTRIES: u32 = TABLE_HEADER_SIZE + TABLE_HASH_SIZE;

type Header = [u8; TABLE_HEADER_SIZE as usize];

fn encode_header(count: u32) -> Header {
    let mut header = [0; TABLE_HEADER_SIZE as usize];
    header[0] = VERSION;
    header[1] = HASH_FUNCTION;
    header[8..12].copy_from_slice(&count.to_le_bytes());
    header
}

/// The number of pages, which has not been checked, or `None` if the header is
/// not what this version writes for it, with this hash function.
fn decode_header(header: &Header) -> Option<u32> {
    let count = u32::from_le_bytes([header[8], header[9], header[10], header[11]]);
    (*header == encode_header(count)).then_some(count)
}

/// A table in flash that was found to be valid.
///
/// This holds what decides where flash is read and written, so that it cannot
/// change after it was checked. The entries stay in flash. They only decide
/// whether a page is copied.
#[derive(Clone, Debug)]
pub struct Table {
    pages: Pages,
    /// Where the table starts in the device of the upgrade slot.
    offset: u32,
    count: u32,
}

impl Table {
    /// Find the table in the upgrade slot, and check it.
    ///
    /// This treats it as hostile, and as possibly interrupted while it was
    /// written or erased. It fails with [`Error::InvalidTable`] if there is
    /// no table, or nothing that can be used. Success does not show that the
    /// table is stable, or that it came from the bootloader.
    pub fn open(
        devices: &[&mut dyn Flash],
        layout: &Layout,
        buffer: &mut Buffer<'_>,
    ) -> Result<Self, Error> {
        Self::check(devices, layout, buffer).map_err(|error| match error {
            Error::Ecc => Error::InvalidTable,
            error => error,
        })
    }

    fn check(
        devices: &[&mut dyn Flash],
        layout: &Layout,
        buffer: &mut Buffer<'_>,
    ) -> Result<Self, Error> {
        let trailers = Trailers::new(layout)?;
        let pages = Pages::new(devices, layout, &trailers);
        let slot = pages.upgrade_slot();
        let offset = slot.offset() + trailers.table().offset();
        let flash = &*devices[slot.device()];

        let mut header = [0; TABLE_HEADER_SIZE as usize];
        flash.read_unstable(offset, &mut header)?;
        let mut expected = PageHash::default();
        flash.read_unstable(offset + TABLE_HEADER_SIZE, &mut expected)?;

        let count = decode_header(&header).ok_or(Error::InvalidTable)?;
        if count == 0 || count > pages.largest_count() {
            return Err(Error::InvalidTable);
        }

        let mut hasher = Hasher::new();
        hasher.update(&header);
        let buf = buffer.data();
        let mut at = ENTRIES;
        let end = table_size(count);
        while at < end {
            let len = buf.len().min((end - at) as usize);
            flash.read_unstable(offset + at, &mut buf[..len])?;
            hasher.update(&buf[..len]);
            at += len as u32;
        }
        if hasher.finish() != expected {
            return Err(Error::InvalidTable);
        }
        Ok(Table {
            pages,
            offset,
            count,
        })
    }

    /// The number of pages in the larger of the two images.
    pub fn count(&self) -> u32 {
        self.count
    }

    /// The pages that the table describes.
    pub(crate) fn pages(&self) -> &Pages {
        &self.pages
    }

    /// The hash of a page of the old image, which must be less than `count`.
    ///
    /// This and [`new_hash`](Self::new_hash) fail with [`Error::InvalidTable`]
    /// if it cannot be read. The table may be partly erased: "finished" may have
    /// been interrupted, and go bad once cleaning up has started to erase the
    /// table. If the table still reads as valid, a revert is then done again
    /// from it.
    pub(crate) fn old_hash(
        &self,
        devices: &[&mut dyn Flash],
        page: u32,
    ) -> Result<PageHash, Error> {
        self.read_hash(devices, page, 0)
    }

    /// The hash of a page of the new image, which must be less than `count`.
    pub(crate) fn new_hash(
        &self,
        devices: &[&mut dyn Flash],
        page: u32,
    ) -> Result<PageHash, Error> {
        self.read_hash(devices, page, PAGE_HASH_SIZE as u32)
    }

    fn read_hash(
        &self,
        devices: &[&mut dyn Flash],
        page: u32,
        within_entry: u32,
    ) -> Result<PageHash, Error> {
        debug_assert!(page < self.count);
        let offset = self.offset + ENTRIES + page * TABLE_ENTRY_SIZE + within_entry;
        let mut hash = PageHash::default();
        let flash = &*devices[self.pages.upgrade_slot().device()];
        match flash.read_unstable(offset, &mut hash) {
            Err(Error::Ecc) => Err(Error::InvalidTable),
            result => result.map(|()| hash),
        }
    }
}

/// Write the table for images of up to `count` pages.
///
/// The old image is in the primary slot, and the new one is at the start of the
/// upgrade slot. Both must be complete, and stable. `count` is the number of
/// pages in the larger one.
///
/// If the table has pages of its own, this erases them. If not, which is when
/// the upgrade slot has to be erased and can be written in units smaller than
/// a page, they are shared with the marks, and possibly with the copy of the end
/// of the old image. The caller then has to erase every page of the trailer
/// ([`Trailer::pages`](crate::trailer::Trailer::pages)) first. This fails with
/// [`Error::NotErased`], and writes nothing, if the place for the table does not
/// look erased. That it does look erased is not proof, as the erase may have
/// been interrupted, so it is still up to the caller.
///
/// [`boot`](crate::boot::boot) does not use this. It can also go on with a table
/// that it had started to write.
pub fn write(
    devices: &mut [&mut dyn Flash],
    layout: &Layout,
    count: u32,
    buffer: &mut Buffer<'_>,
) -> Result<(), Error> {
    let trailers = Trailers::new(layout)?;
    if count == 0 || count > trailers.largest_count() {
        return Err(Error::PageCount);
    }
    let pages = Pages::new(devices, layout, &trailers);
    let place = Place::new(layout, &trailers, count);
    if !place.own_pages {
        blank::check(
            &*devices[place.device],
            place.offset,
            place.size,
            buffer.data(),
        )?;
    }
    let hash = hash_all(devices, &pages, count, Reading::Stable, buffer)?;
    if place.own_pages {
        place.erase(devices)?;
    }
    let piece = buffer.data().len();
    for at in (place.offset..place.end()).step_by(piece) {
        let part = (at, piece);
        let data = place.fill(devices, &pages, &hash, part, Reading::Stable, buffer)?;
        devices[place.device].write(at, data)?;
    }
    Ok(())
}

/// Where the table is for images of a given size.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Place {
    device: usize,
    /// The start of the table in that device.
    offset: u32,
    /// The size of the table, in whole write units.
    size: u32,
    /// The size of the space that is set aside for it.
    space: u32,
    own_pages: bool,
    /// The number of pages in the larger image.
    count: u32,
}

impl Place {
    /// `count` must be from 1 to the number of pages that the largest image has.
    pub(crate) fn new(layout: &Layout, trailers: &Trailers, count: u32) -> Self {
        let (slot, space) = (layout.upgrade(), trailers.table());
        Place {
            device: slot.device(),
            offset: slot.offset() + space.offset(),
            size: table_size(count).next_multiple_of(layout.upgrade_write_size()),
            space: space.size(),
            own_pages: space.has_own_pages(),
            count,
        }
    }

    /// Where it starts in the device of the upgrade slot.
    pub(crate) fn offset(&self) -> u32 {
        self.offset
    }

    /// Where it ends in the device, in whole write units.
    pub(crate) fn end(&self) -> u32 {
        self.offset + self.size
    }

    /// Erase it, if it has pages of its own.
    pub(crate) fn erase(&self, devices: &mut [&mut dyn Flash]) -> Result<(), Error> {
        devices[self.device].erase(self.offset, self.space)
    }

    /// Whether it has pages of its own, which can be erased.
    pub(crate) fn has_own_pages(&self) -> bool {
        self.own_pages
    }

    /// The end of the space that is set aside for it.
    pub(crate) fn space_end(&self) -> u32 {
        self.offset + self.space
    }

    /// Check the pieces of the table before `until`, which are known to be
    /// stable. This fails with [`Error::PageMismatch`] if one is not what
    /// [`fill`](Self::fill) gives. `until` has to be where a piece starts, or the end.
    pub(crate) fn check_until(
        &self,
        devices: &[&mut dyn Flash],
        pages: &Pages,
        hash: &PageHash,
        (until, piece): (u32, usize),
        reading: Reading,
        buffer: &mut Buffer<'_>,
    ) -> Result<(), Error> {
        for at in (self.offset..until).step_by(piece) {
            let data = self.fill(devices, pages, hash, (at, piece), reading, buffer)?;
            compare(&*devices[self.device], at, data)?;
        }
        Ok(())
    }

    /// Work out the piece of the table for the place `at` in the device. It has `len`
    /// bytes, unless the table ends first. `len` must be a multiple of the write size,
    /// and no more than the buffer copies at once. The rest of the buffer is used to
    /// read pages. `hash` is from [`hash_all`].
    pub(crate) fn fill<'b>(
        &self,
        devices: &[&mut dyn Flash],
        pages: &Pages,
        hash: &PageHash,
        (at, len): (u32, usize),
        reading: Reading,
        buffer: &'b mut Buffer<'_>,
    ) -> Result<&'b [u8], Error> {
        let buf = buffer.data();
        let len = len.min((self.end() - at) as usize);
        let mut start = [0; ENTRIES as usize];
        start[..TABLE_HEADER_SIZE as usize].copy_from_slice(&encode_header(self.count));
        start[TABLE_HEADER_SIZE as usize..].copy_from_slice(hash);

        let mut done = 0;
        while done < len {
            // The part of the table that this comes from, which can start before
            // this piece, or go on after it.
            let offset = at - self.offset + done as u32;
            let page_hash;
            let (part, within) = if offset < ENTRIES {
                (&start[..], offset)
            } else if offset < table_size(self.count) {
                let entry = (offset - ENTRIES) / TABLE_ENTRY_SIZE;
                let within = (offset - ENTRIES) % TABLE_ENTRY_SIZE;
                let page = if within < PAGE_HASH_SIZE as u32 {
                    pages.primary(entry)
                } else {
                    pages.upgrade(Image::New, entry)
                };
                // This is never empty, as there is something to fill.
                let contents = pages.contents(devices, &page, reading, &mut buf[done..])?;
                page_hash = contents.hash();
                (&page_hash[..], within % PAGE_HASH_SIZE as u32)
            } else {
                // It is padded to a whole write unit.
                buf[done..len].fill(pages.fill());
                break;
            };
            let part = &part[within as usize..];
            let count = part.len().min(len - done);
            buf[done..done + count].copy_from_slice(&part[..count]);
            done += count;
        }
        Ok(&buf[..len])
    }
}

/// The hash of the table for images of up to `count` pages.
///
/// It comes before the entries, and the buffer may not have room for them all.
/// So every page is hashed for this, and again as the entries are written.
pub(crate) fn hash_all(
    devices: &[&mut dyn Flash],
    pages: &Pages,
    count: u32,
    reading: Reading,
    buffer: &mut Buffer<'_>,
) -> Result<PageHash, Error> {
    let mut hasher = Hasher::new();
    hasher.update(&encode_header(count));
    for index in 0..count {
        for page in [pages.primary(index), pages.upgrade(Image::New, index)] {
            let contents = pages.contents(devices, &page, reading, buffer.data())?;
            hasher.update(&contents.hash());
        }
    }
    Ok(hasher.finish())
}

/// Check that flash, which is known to be stable, has this data. This fails with
/// [`Error::PageMismatch`] if not.
pub(crate) fn compare(flash: &dyn Flash, offset: u32, data: &[u8]) -> Result<(), Error> {
    let mut found = [0; 32];
    for (part, at) in data
        .chunks(found.len())
        .zip((offset..).step_by(found.len()))
    {
        let found = &mut found[..part.len()];
        flash.read(at, found)?;
        if found != part {
            return Err(Error::PageMismatch);
        }
    }
    Ok(())
}

/// These cover what needs to know the format. The rest is tested in `sim`.
#[cfg(test)]
mod tests {
    use super::*;
    use crate::layout::Slot;
    use crate::test_flash::{SIZE, TestFlash};

    /// The table is at this offset: the marks take 224 bytes, and a table for
    /// the largest image, of 5 pages, takes 104.
    const START: usize = SIZE - 224 - 104;

    const PAGE: usize = 128;
    const LARGEST: u32 = 5;

    struct Setup {
        primary: TestFlash,
        upgrade: TestFlash,
    }

    impl Setup {
        /// Slots that fill two devices, with pages of 128 bytes.
        fn new() -> Self {
            let mut primary = TestFlash::new(PAGE as u32, 8);
            let mut upgrade = primary.clone();
            for (index, byte) in primary.data.iter_mut().enumerate() {
                *byte = (index / 5) as u8;
            }
            for (index, byte) in upgrade.data[..START].iter_mut().enumerate() {
                *byte = (index / 3) as u8;
            }
            Setup { primary, upgrade }
        }

        fn run<R>(
            &mut self,
            call: impl FnOnce(&mut [&mut dyn Flash], &Layout, &mut Buffer<'_>) -> R,
        ) -> R {
            let slot = |device| Slot::new(device, 0, SIZE as u32);
            let devices: &mut [&mut dyn Flash] = &mut [&mut self.primary, &mut self.upgrade];
            let layout = Layout::new(devices, slot(0), slot(1)).unwrap();
            let mut data = [0; PAGE];
            let mut buffer = Buffer::new(&layout, &mut data).unwrap();
            call(devices, &layout, &mut buffer)
        }

        fn open(&mut self) -> Result<Table, Error> {
            self.run(|devices, layout, buffer| Table::open(devices, layout, buffer))
        }

        /// Write a header, with a hash that matches it and as many entries as
        /// there are. The table goes on past the end of the device if `count`
        /// is too large.
        fn forge(&mut self, header: &Header, count: u32) {
            let table = &mut self.upgrade.data[START..];
            table[..16].copy_from_slice(header);
            let end = table.len().min(24 + 16 * count as usize);
            let mut hasher = Hasher::new();
            hasher.update(header);
            hasher.update(&table[24..end]);
            table[16..24].copy_from_slice(&hasher.finish());
        }
    }

    #[test]
    fn has_the_documented_format() {
        let mut setup = Setup::new();
        setup
            .run(|devices, layout, buffer| write(devices, layout, 2, buffer))
            .unwrap();
        let hash = |data: &[u8]| {
            let mut hasher = Hasher::new();
            hasher.update(data);
            hasher.finish()
        };
        let (old, new) = (&setup.primary.data, &setup.upgrade.data);
        let mut expected = [0; 24 + 2 * 16];
        expected[..16].copy_from_slice(&[1, 1, 0, 0, 0, 0, 0, 0, 2, 0, 0, 0, 0, 0, 0, 0]);
        expected[24..32].copy_from_slice(&hash(&old[..PAGE]));
        expected[32..40].copy_from_slice(&hash(&new[..PAGE]));
        expected[40..48].copy_from_slice(&hash(&old[PAGE..2 * PAGE]));
        expected[48..56].copy_from_slice(&hash(&new[PAGE..2 * PAGE]));
        let mut hasher = Hasher::new();
        hasher.update(&expected[..16]);
        hasher.update(&expected[24..]);
        expected[16..24].copy_from_slice(&hasher.finish());
        assert_eq!(new[START..START + expected.len()], expected);
        assert!(
            new[START + expected.len()..]
                .iter()
                .all(|&byte| byte == 0xff)
        );

        let table = setup.open().unwrap();
        assert_eq!(table.count(), 2);
    }

    /// The last page of the old image is only used up to where the table would
    /// start after the swap, and the rest counts as erased. For the new image,
    /// the hash covers the whole page.
    #[test]
    fn the_last_page_is_hashed_up_to_the_table() {
        let mut setup = Setup::new();
        setup
            .run(|devices, layout, buffer| write(devices, layout, LARGEST, buffer))
            .unwrap();
        let last = LARGEST as usize - 1;
        let len = START - (last + 1) * PAGE;
        assert!(len < PAGE);
        for (within, data, len) in [
            (0, &setup.primary.data[last * PAGE..], len),
            (8, &setup.upgrade.data[last * PAGE..], PAGE),
        ] {
            let mut page = [0xff; PAGE];
            page[..len].copy_from_slice(&data[..len]);
            let mut hasher = Hasher::new();
            hasher.update(&page);
            let entry = START + 24 + last * 16 + within;
            assert_eq!(setup.upgrade.data[entry..entry + 8], hasher.finish());
        }
    }

    #[test]
    fn rejects_a_bad_header_with_a_valid_hash() {
        let mut setup = Setup::new();
        let good = encode_header;
        for count in 1..=LARGEST {
            setup.forge(&good(count), count);
            assert_eq!(setup.open().unwrap().count(), count);
        }
        let mut reject = |header: Header, count| {
            setup.forge(&header, count);
            assert!(
                matches!(setup.open(), Err(Error::InvalidTable)),
                "{header:?}"
            );
        };
        for count in [
            0,
            LARGEST + 1,
            LARGEST + 2,
            1000,
            // The size of the table overflows to that of a small one.
            1 << 28,
            (1 << 28) + 1,
            1 << 31,
            u32::MAX - 1,
            u32::MAX,
        ] {
            reject(good(count), count.min(1000));
            // The hash is that of a small table.
            reject(good(count), 1);
        }
        for (at, value) in [(0, 0), (0, 2), (0, 0xff), (1, 0), (1, 2), (1, 0xff)] {
            let mut header = good(1);
            header[at] = value;
            reject(header, 1);
        }
        // What is reserved, in any bit.
        for at in (2..8).chain(12..16) {
            for bit in 0..8 {
                let mut header = good(1);
                header[at] = 1 << bit;
                reject(header, 1);
            }
        }
        assert_eq!((setup.primary.changes, setup.upgrade.changes), (0, 0));
    }
}
