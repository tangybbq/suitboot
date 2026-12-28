// SPDX-License-Identifier: Apache-2.0

//! The table with the hash of each page of both images.
//!
//! It has a header of 16 bytes, a hash, and an entry for each page. All
//! numbers are little-endian.
//!
//! | Offset | Size | Contents |
//! |---|---|---|
//! | 0 | 1 | the version of the format, which is 2 |
//! | 1 | 1 | the hash function, [`HASH_FUNCTION`] |
//! | 2 | 6 | reserved, and zero |
//! | 8 | 4 | the size of the old image in bytes |
//! | 12 | 4 | the size of the new image in bytes |
//! | 16 | 8 | the hash of the header and every entry |
//! | 24 + 16 * i | 8 | the hash of page i of the old image |
//! | 32 + 16 * i | 8 | the hash of page i of the new image |
//!
//! There are as many entries as the larger image has pages. A hash covers only what
//! the image has in that page, so the sizes say how much of it can be read. If one
//! of the images does not have the page, its hash is zero.
//!
//! A table is not valid if anything reserved is not zero, or the hash of a page
//! that an image does not have. If something reserved gets a meaning later, code
//! that does not know it then does not use the table.
//!
//! Only the bootloader reads or writes this. An application may not be able to
//! see what the pages hold.
//!
//! It starts at the beginning of the space that the trailer sets aside for
//! the largest table. That does not depend on the size of the images, so the
//! header can be found first. A smaller table leaves the end of the space
//! unused.

use crate::blank;
use crate::buffer::Buffer;
use crate::error::Error;
use crate::flash::Flash;
use crate::hash::{HASH_FUNCTION, Hasher, PAGE_HASH_SIZE, PageHash};
use crate::layout::Layout;
use crate::pages::{Image, Page, Pages, Reading};
use crate::trailer::{TABLE_ENTRY_SIZE, TABLE_HASH_SIZE, TABLE_HEADER_SIZE, Trailers, table_size};

pub use crate::pages::Sizes;

/// The version of the format. This is neither value that erased flash has.
const VERSION: u8 = 2;

/// Where the entries start.
const ENTRIES: u32 = TABLE_HEADER_SIZE + TABLE_HASH_SIZE;

type Header = [u8; TABLE_HEADER_SIZE as usize];

fn encode_header(sizes: &Sizes) -> Header {
    let mut header = [0; TABLE_HEADER_SIZE as usize];
    header[0] = VERSION;
    header[1] = HASH_FUNCTION;
    header[8..12].copy_from_slice(&sizes.old_image().to_le_bytes());
    header[12..16].copy_from_slice(&sizes.new_image().to_le_bytes());
    header
}

/// The sizes, which have not been checked, or `None` if the header is not what
/// this version writes for them, with this hash function.
fn decode_header(header: &Header) -> Option<Sizes> {
    let old = u32::from_le_bytes([header[8], header[9], header[10], header[11]]);
    let new = u32::from_le_bytes([header[12], header[13], header[14], header[15]]);
    let sizes = Sizes::new(old, new);
    (*header == encode_header(&sizes)).then_some(sizes)
}

/// The page that an entry has a hash of, or `None` if the image does not have that
/// page. This is where both images are before an install.
fn hashed_page(pages: &Pages, sizes: &Sizes, image: Image, index: u32) -> Option<Page> {
    let size = sizes.of(image);
    (index < pages.count(size)).then(|| match image {
        Image::Old => pages.primary(index, size),
        Image::New => pages.upgrade(image, index, size),
    })
}

/// The hash of a page that an image does not have. There is nothing to read.
const NO_PAGE: PageHash = [0; PAGE_HASH_SIZE];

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
    sizes: Sizes,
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
        let pages = Pages::new(layout, &trailers);
        let slot = pages.upgrade_slot();
        let offset = slot.offset() + trailers.table().offset();
        let flash = &*devices[slot.device()];

        let mut header = [0; TABLE_HEADER_SIZE as usize];
        flash.read_unstable(offset, &mut header)?;
        let mut expected = PageHash::default();
        flash.read_unstable(offset + TABLE_HEADER_SIZE, &mut expected)?;

        // Anyone could have written the sizes, so nothing is worked out from them
        // before it is known that both images fit.
        let sizes = decode_header(&header)
            .filter(|sizes| pages.has_room_for_both(sizes))
            .ok_or(Error::InvalidTable)?;

        let mut hasher = Hasher::new();
        hasher.update(&header);
        let buf = buffer.data();
        let mut at = ENTRIES;
        let end = table_size(pages.larger_count(&sizes));
        while at < end {
            let len = buf.len().min((end - at) as usize);
            flash.read_unstable(offset + at, &mut buf[..len])?;
            hasher.update(&buf[..len]);
            at += len as u32;
        }
        if hasher.finish() != expected {
            return Err(Error::InvalidTable);
        }
        let table = Table {
            pages,
            offset,
            sizes,
        };
        table.check_missing(devices)?;
        Ok(table)
    }

    /// Check the hashes of the pages that only the other image has.
    fn check_missing(&self, devices: &[&mut dyn Flash]) -> Result<(), Error> {
        for image in [Image::Old, Image::New] {
            for page in self.pages.count(self.sizes.of(image))..self.count() {
                if self.hash(devices, image, page)? != NO_PAGE {
                    return Err(Error::InvalidTable);
                }
            }
        }
        Ok(())
    }

    /// The size of both images. There is room for each of them.
    pub fn sizes(&self) -> &Sizes {
        &self.sizes
    }

    /// The number of pages in the larger of the two images.
    pub(crate) fn count(&self) -> u32 {
        self.pages.larger_count(&self.sizes)
    }

    /// The pages that the table describes.
    pub(crate) fn pages(&self) -> &Pages {
        &self.pages
    }

    /// The hash of a page of one of the images, which must be less than `count`.
    ///
    /// This fails with [`Error::InvalidTable`] if it cannot be read. The table may
    /// be partly erased: "finished" may have been interrupted, and go bad once
    /// cleaning up has started to erase the table. If the table still reads as
    /// valid, a revert is then done again from it.
    pub(crate) fn hash(
        &self,
        devices: &[&mut dyn Flash],
        image: Image,
        page: u32,
    ) -> Result<PageHash, Error> {
        debug_assert!(page < self.count());
        let within_entry = match image {
            Image::Old => 0,
            Image::New => PAGE_HASH_SIZE as u32,
        };
        let offset = self.offset + ENTRIES + page * TABLE_ENTRY_SIZE + within_entry;
        let mut hash = PageHash::default();
        let flash = &*devices[self.pages.upgrade_slot().device()];
        match flash.read_unstable(offset, &mut hash) {
            Err(Error::Ecc) => Err(Error::InvalidTable),
            result => result.map(|()| hash),
        }
    }
}

/// Write the table for images of these sizes.
///
/// The old image is in the primary slot, and the new one is at the start of the
/// upgrade slot. Both must be complete, and stable. This fails with
/// [`Error::ImageSize`] if there is no room for one of them, or if it is empty.
///
/// If the table has pages of its own, this erases them. If not, which is when
/// the upgrade slot has to be erased and can be written in units smaller than
/// a page, they are shared with the marks, and possibly with a copy of the end of
/// the old image. The caller then has to erase every page of the trailer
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
    sizes: &Sizes,
    buffer: &mut Buffer<'_>,
) -> Result<(), Error> {
    let trailers = Trailers::new(layout)?;
    let pages = Pages::new(layout, &trailers);
    if !pages.has_room_for_both(sizes) {
        return Err(Error::ImageSize);
    }
    let place = Place::new(layout, &trailers, sizes);
    if !place.own_pages {
        blank::check(
            &*devices[place.device],
            place.offset,
            place.size,
            buffer.data(),
        )?;
    }
    let hash = hash_all(devices, &pages, sizes, Reading::Stable, buffer)?;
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

/// Where the table is for images of given sizes.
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
    sizes: Sizes,
}

impl Place {
    /// There must be room for both images.
    pub(crate) fn new(layout: &Layout, trailers: &Trailers, sizes: &Sizes) -> Self {
        let (slot, space) = (layout.upgrade(), trailers.table());
        let count = Pages::new(layout, trailers).larger_count(sizes);
        Place {
            device: slot.device(),
            offset: slot.offset() + space.offset(),
            size: table_size(count).next_multiple_of(layout.upgrade_write_size()),
            space: space.size(),
            own_pages: space.has_own_pages(),
            sizes: *sizes,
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
        start[..TABLE_HEADER_SIZE as usize].copy_from_slice(&encode_header(&self.sizes));
        start[TABLE_HEADER_SIZE as usize..].copy_from_slice(hash);

        let mut done = 0;
        while done < len {
            // The part of the table that this comes from, which can start before
            // this piece, or go on after it.
            let offset = at - self.offset + done as u32;
            let page_hash;
            let (part, within) = if offset < ENTRIES {
                (&start[..], offset)
            } else if offset < table_size(pages.larger_count(&self.sizes)) {
                let entry = (offset - ENTRIES) / TABLE_ENTRY_SIZE;
                let within = (offset - ENTRIES) % TABLE_ENTRY_SIZE;
                let image = if within < PAGE_HASH_SIZE as u32 {
                    Image::Old
                } else {
                    Image::New
                };
                page_hash = match hashed_page(pages, &self.sizes, image, entry) {
                    // The buffer has some left, as there is something to fill.
                    Some(page) => page.contents(devices, reading, &mut buf[done..])?.hash(),
                    None => NO_PAGE,
                };
                (&page_hash[..], within % PAGE_HASH_SIZE as u32)
            } else {
                // It is padded to a whole write unit.
                buf[done..len].fill(blank::value(&*devices[self.device]));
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

/// The hash of the table for images of these sizes.
///
/// It comes before the entries, and the buffer may not have room for them all.
/// So every page is hashed for this, and again as the entries are written.
pub(crate) fn hash_all(
    devices: &[&mut dyn Flash],
    pages: &Pages,
    sizes: &Sizes,
    reading: Reading,
    buffer: &mut Buffer<'_>,
) -> Result<PageHash, Error> {
    let mut hasher = Hasher::new();
    hasher.update(&encode_header(sizes));
    for index in 0..pages.larger_count(sizes) {
        for image in [Image::Old, Image::New] {
            let hash = match hashed_page(pages, sizes, image, index) {
                Some(page) => page.contents(devices, reading, buffer.data())?.hash(),
                None => NO_PAGE,
            };
            hasher.update(&hash);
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
    const LARGEST: usize = 5;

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

    fn hash(data: &[u8]) -> PageHash {
        let mut hasher = Hasher::new();
        hasher.update(data);
        hasher.finish()
    }

    /// The first image ends within its second page, and the other has only one. So
    /// one hash is of part of a page, and one is of none.
    #[test]
    fn has_the_documented_format() {
        for (old_size, new_size) in [(PAGE + 5, PAGE), (PAGE - 1, PAGE + 0x31)] {
            let mut setup = Setup::new();
            let sizes = Sizes::new(old_size as u32, new_size as u32);
            setup
                .run(|devices, layout, buffer| write(devices, layout, &sizes, buffer))
                .unwrap();
            let (old, new) = (&setup.primary.data, &setup.upgrade.data);
            let mut expected = [0; 24 + 2 * 16];
            expected[..8].copy_from_slice(&[2, 1, 0, 0, 0, 0, 0, 0]);
            expected[8..12].copy_from_slice(&[old_size as u8, 0, 0, 0]);
            expected[12..16].copy_from_slice(&[new_size as u8, 0, 0, 0]);
            for (at, data) in [(24, &old[..old_size]), (32, &new[..new_size])] {
                for (index, page) in data.chunks(PAGE).enumerate() {
                    expected[at + 16 * index..][..8].copy_from_slice(&hash(page));
                }
            }
            let mut hasher = Hasher::new();
            hasher.update(&expected[..16]);
            hasher.update(&expected[24..]);
            expected[16..24].copy_from_slice(&hasher.finish());
            assert_eq!(new[START..START + expected.len()], expected);
            let rest = &new[START + expected.len()..];
            assert!(rest.iter().all(|&byte| byte == 0xff));

            let table = setup.open().unwrap();
            assert_eq!((*table.sizes(), table.count()), (sizes, 2));
        }
    }

    /// The table of the largest images takes all of its space, and their last page
    /// ends where it starts.
    #[test]
    fn the_largest_images_end_where_the_table_starts() {
        let size = (START - PAGE) as u32;
        let mut setup = Setup::new();
        let write_for = |setup: &mut Setup, old, new| {
            let sizes = Sizes::new(old, new);
            setup.run(|devices, layout, buffer| write(devices, layout, &sizes, buffer))
        };
        for (old, new) in [
            (size + 1, size),
            (size, size + 1),
            (0, size),
            (size, 0),
            (u32::MAX, 1),
        ] {
            assert_eq!(write_for(&mut setup, old, new), Err(Error::ImageSize));
        }
        assert_eq!((setup.primary.changes, setup.upgrade.changes), (0, 0));
        write_for(&mut setup, size, size).unwrap();
        let last = LARGEST - 1;
        for (within, data) in [(0, &setup.primary.data), (8, &setup.upgrade.data)] {
            let entry = START + 24 + last * 16 + within;
            let expected = hash(&data[last * PAGE..size as usize]);
            assert_eq!(setup.upgrade.data[entry..entry + 8], expected);
        }
        setup.open().unwrap();
    }

    #[test]
    fn rejects_a_bad_header_with_a_valid_hash() {
        let mut setup = Setup::new();
        let good = |old, new| encode_header(&Sizes::new(old, new));
        // Nothing is in the entries, so they do not have a page.
        setup.upgrade.data[START + 24..].fill(0);
        let page = PAGE as u32;
        let largest = (START - PAGE) as u32;
        for old in [1, page, page + 1, largest - 1, largest] {
            for new in [1, page, page + 1, largest - 1, largest] {
                let count = old.max(new).div_ceil(page);
                setup.forge(&good(old, new), count);
                let table = setup.open().unwrap();
                assert_eq!(
                    (*table.sizes(), table.count()),
                    (Sizes::new(old, new), count)
                );
            }
        }
        let mut reject = |header: Header, count| {
            setup.forge(&header, count);
            assert!(
                matches!(setup.open(), Err(Error::InvalidTable)),
                "{header:?}"
            );
        };
        for size in [
            0,
            largest + 1,
            // Rounding this up to whole pages gives as many as fit.
            largest.next_multiple_of(page),
            largest.next_multiple_of(page) + 1,
            1000 * page,
            // The size of the table overflows to that of a small one.
            1 << 28,
            (1 << 28) + 1,
            1 << 31,
            // Rounding these up overflows.
            u32::MAX - page + 2,
            u32::MAX - 1,
            u32::MAX,
        ] {
            for header in [good(size, 1), good(1, size), good(size, size)] {
                for count in 0..=LARGEST as u32 + 1 {
                    reject(header, count);
                }
            }
        }
        for (at, value) in [(0, 0), (0, 1), (0, 3), (0, 0xff), (1, 0), (1, 2), (1, 0xff)] {
            let mut header = good(1, 1);
            header[at] = value;
            reject(header, 1);
        }
        // What is reserved, in any bit.
        for at in 2..8 {
            for bit in 0..8 {
                let mut header = good(1, 1);
                header[at] = 1 << bit;
                reject(header, 1);
            }
        }
        assert_eq!((setup.primary.changes, setup.upgrade.changes), (0, 0));
    }

    /// The hash of a page that an image does not have is zero, in every bit.
    #[test]
    fn rejects_a_hash_of_a_page_that_is_not_there() {
        let mut setup = Setup::new();
        let page = PAGE as u32;
        for (old, new, missing) in [(1, 3 * page, 0), (3 * page, page, 8)] {
            let header = encode_header(&Sizes::new(old, new));
            setup.upgrade.data[START + 24..].fill(0);
            for index in 1..3 {
                for bit in 0..64 {
                    let at = START + 24 + 16 * index + missing + bit / 8;
                    setup.upgrade.data[at] = 1 << (bit % 8);
                    setup.forge(&header, 3);
                    assert!(matches!(setup.open(), Err(Error::InvalidTable)));
                    setup.upgrade.data[at] = 0;
                    // The other image has that page, with any hash.
                    let other = START + 24 + 16 * index + (8 - missing);
                    setup.upgrade.data[other] = 1;
                    setup.forge(&header, 3);
                    setup.open().unwrap();
                    setup.upgrade.data[other] = 0;
                }
            }
        }
    }
}
