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
//! | 2 | 2 | reserved, written as zero |
//! | 4 | 4 | reserved, written as zero |
//! | 8 | 4 | the number of pages |
//! | 12 | 4 | reserved, written as zero |
//! | 16 | 8 | the hash of the header and every entry |
//! | 24 + 16 * i | 8 | the hash of page i of the old image |
//! | 32 + 16 * i | 8 | the hash of page i of the new image |
//!
//! The hash is also the ID of the upgrade, which ties the marks to the table.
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
use crate::pages::{Pages, Reading};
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
/// not from this version, with this hash function.
fn decode_header(header: &Header) -> Option<u32> {
    let count = u32::from_le_bytes([header[8], header[9], header[10], header[11]]);
    (header[0] == VERSION && header[1] == HASH_FUNCTION).then_some(count)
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
    id: PageHash,
    count: u32,
    /// What is known about the entries.
    reading: Reading,
}

impl Table {
    /// Find the table in the upgrade slot, and check it.
    ///
    /// This treats it as hostile, and as possibly interrupted while it was
    /// written or erased. It fails with [`Error::InvalidTable`] if there is
    /// no table, or nothing that can be used. Success does not show that the
    /// table is stable, or that it came from the application.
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
            id: expected,
            count,
            reading: Reading::Stable,
        })
    }

    /// The same table, when it may be partly erased.
    ///
    /// A revert can be repeated after it has finished. "Finished" may have
    /// been interrupted, and go bad once cleaning up has started to erase the
    /// table. If the table still reads as valid, it has what the revert needs.
    pub(crate) fn maybe_unstable(self) -> Self {
        Table {
            reading: Reading::Unstable,
            ..self
        }
    }

    /// The ID of the upgrade that the table is for, which is the hash of the
    /// table.
    pub(crate) fn id(&self) -> PageHash {
        self.id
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
    /// This and [`new_hash`](Self::new_hash) are for a table that is stable,
    /// unless [`maybe_unstable`](Self::maybe_unstable) says otherwise.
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
        match (self.reading.read(flash, offset, &mut hash), self.reading) {
            (Err(Error::Ecc), Reading::Unstable) => Err(Error::InvalidTable),
            (result, _) => result.map(|()| hash),
        }
    }
}

/// Write the table, as the application, for images of up to `count` pages.
///
/// The running image is in the primary slot, and the new one starts at the
/// second page of the upgrade slot. Both must be complete, and stable. `count`
/// is the number of pages in the larger one.
///
/// The same images always give the same table. Any marks that were made for it
/// would then count again, so they have to be erased first.
///
/// If the table has pages of its own, this erases them. If not, which is when
/// the upgrade slot has to be erased and can be written in units smaller than
/// a page, they are shared with the marks, and possibly with the end of the
/// new image. The caller then has to erase every page of the trailer
/// ([`Trailer::pages`](crate::trailer::Trailer::pages)) first, and write the
/// end of the image again if it is there. That includes any earlier attempt
/// that was interrupted. This fails with [`Error::NotErased`], and writes
/// nothing, if the place for the table does not look erased. That it does look
/// erased is not proof, as the erase may have been interrupted, so it is still
/// up to the caller.
///
/// This hashes each page twice. The hash of the table comes before the
/// entries, and the buffer may not have room for them all.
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
    let space = trailers.table();
    let slot = pages.upgrade_slot();
    let offset = slot.offset() + space.offset();
    let size = table_size(count).next_multiple_of(layout.upgrade_write_size());
    if !space.has_own_pages() {
        blank::check(&*devices[slot.device()], offset, size, buffer.data())?;
    }

    let header = encode_header(count);
    let mut hasher = Hasher::new();
    hasher.update(&header);
    for index in 0..count {
        for page in [pages.primary(index), pages.upgrade(index + 1)] {
            let contents = pages.contents(devices, &page, Reading::Stable, buffer.data())?;
            hasher.update(&contents.hash());
        }
    }

    if space.has_own_pages() {
        devices[slot.device()].erase(offset, space.size())?;
    }
    let mut writer = Writer {
        device: slot.device(),
        offset,
        buf: buffer.data(),
        filled: 0,
    };
    writer.push(devices, &header)?;
    writer.push(devices, &hasher.finish())?;
    for index in 0..count {
        for page in [pages.primary(index), pages.upgrade(index + 1)] {
            let contents = pages.contents(devices, &page, Reading::Stable, writer.unused())?;
            writer.push(devices, &contents.hash())?;
        }
    }
    writer.finish(devices, pages.fill())
}

/// Collects data until there is enough to fill a buffer, and then writes it.
struct Writer<'a> {
    device: usize,
    /// Where the buffer will be written.
    offset: u32,
    /// A multiple of the write size.
    buf: &'a mut [u8],
    filled: usize,
}

impl Writer<'_> {
    /// The rest of the buffer, which is free until the next call. It is never
    /// empty, as a full buffer is written immediately.
    fn unused(&mut self) -> &mut [u8] {
        &mut self.buf[self.filled..]
    }

    fn push(&mut self, devices: &mut [&mut dyn Flash], mut data: &[u8]) -> Result<(), Error> {
        while !data.is_empty() {
            let len = data.len().min(self.buf.len() - self.filled);
            self.buf[self.filled..self.filled + len].copy_from_slice(&data[..len]);
            self.filled += len;
            data = &data[len..];
            if self.filled == self.buf.len() {
                self.write(devices)?;
            }
        }
        Ok(())
    }

    /// Write what is left, padded to a whole write unit.
    fn finish(mut self, devices: &mut [&mut dyn Flash], fill: u8) -> Result<(), Error> {
        let write_size = devices[self.device].write_size() as usize;
        let padded = self.filled.next_multiple_of(write_size);
        if padded == 0 {
            return Ok(());
        }
        self.buf[self.filled..padded].fill(fill);
        self.filled = padded;
        self.write(devices)
    }

    fn write(&mut self, devices: &mut [&mut dyn Flash]) -> Result<(), Error> {
        devices[self.device].write(self.offset, &self.buf[..self.filled])?;
        self.offset += self.filled as u32;
        self.filled = 0;
        Ok(())
    }
}

/// These cover what needs to know the format. The rest is tested in `sim`.
#[cfg(test)]
mod tests {
    use super::*;
    use crate::layout::Slot;
    use crate::test_flash::{SIZE, TestFlash};

    /// The table is at this offset: the marks take 192 bytes, and a table for
    /// the largest image, of 5 pages, takes 104.
    const START: usize = SIZE - 192 - 104;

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
        expected[32..40].copy_from_slice(&hash(&new[PAGE..2 * PAGE]));
        expected[40..48].copy_from_slice(&hash(&old[PAGE..2 * PAGE]));
        expected[48..56].copy_from_slice(&hash(&new[2 * PAGE..3 * PAGE]));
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
        assert_eq!(table.id(), expected[16..24]);
        assert_eq!(table.count(), 2);
    }

    /// The last page of the largest image ends where the table starts, and
    /// the rest of it counts as erased.
    #[test]
    fn the_last_page_is_hashed_up_to_the_table() {
        let mut setup = Setup::new();
        setup
            .run(|devices, layout, buffer| write(devices, layout, LARGEST, buffer))
            .unwrap();
        let last = LARGEST as usize - 1;
        let len = START - (last + 1) * PAGE;
        for (within, data) in [
            (0, &setup.primary.data[last * PAGE..]),
            (8, &setup.upgrade.data[(last + 1) * PAGE..]),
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
        assert_eq!((setup.primary.changes, setup.upgrade.changes), (0, 0));
    }
}
