// SPDX-License-Identifier: Apache-2.0

//! How much of each slot the trailer takes.
//!
//! This is the only thing that is public about the trailer. Its contents are
//! described in `docs/swap.md`. The rest of the crate also gets the place of
//! the hash table and the marks from here.

use crate::error::Error;
use crate::hash::PAGE_HASH_SIZE;
use crate::layout::Layout;

// All of these have to be the same in c/src/trailer.c and c/src/trailer.h.

/// The start of the hash table: its version, the hash function, some reserved
/// space, and the size of both images.
pub(crate) const TABLE_HEADER_SIZE: u32 = 16;

/// The hash that covers the header and every entry of the table.
pub(crate) const TABLE_HASH_SIZE: u32 = PAGE_HASH_SIZE as u32;

/// What the table has for each page: a hash for each of the two images.
pub(crate) const TABLE_ENTRY_SIZE: u32 = 2 * PAGE_HASH_SIZE as u32;

/// A mark: its state, some reserved space, and a hash.
pub(crate) const MARK_SIZE: u32 = 16;

/// How many pages hold the marks in the paged encoding.
const MARK_PAGES: u32 = 2;

/// How many units hold the marks in the sectored encoding: two for each of
/// requested, started, testing, confirmed, revert, finished and replacing.
const MARK_UNITS: u32 = 7 * 2;

/// The size of the unit that holds a mark in the sectored encoding.
pub(crate) fn sectored_unit_size(layout: &Layout) -> u32 {
    MARK_SIZE.next_multiple_of(layout.upgrade_write_size())
}

/// The size of the hash table for images of `count` pages.
pub(crate) fn table_size(count: u32) -> u32 {
    TABLE_HEADER_SIZE + TABLE_HASH_SIZE + count * TABLE_ENTRY_SIZE
}

/// Find how many pages the largest image can have, including one that it only
/// uses part of.
///
/// `fixed` is the space in the upgrade slot that is needed whatever the size
/// of the image. Each page of the image then needs its own space, and an
/// entry in the table.
///
/// The table takes a whole number of write units or pages, which this can
/// ignore. Everything else does too, so if there is room for the table, there
/// is also room to round it up.
fn largest_count(layout: &Layout, fixed: u64) -> Result<u32, Error> {
    let size = layout.upgrade().size();
    let page_size = layout.page_size();

    // Nothing is known to fit in the slot until this has been checked, so it
    // needs the larger type.
    let one_page = fixed + u64::from(page_size) + u64::from(table_size(1));
    if one_page > u64::from(size) {
        return Err(Error::SlotTooSmall);
    }
    // The slot is larger than a page and an entry, so adding them cannot
    // overflow.
    let left = size - one_page as u32;
    let count = 1 + left / (page_size + TABLE_ENTRY_SIZE);
    Ok(count.min(layout.primary().size() / page_size))
}

/// The space that the trailer takes at the end of one slot.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Trailer {
    pages: u32,
    image_end: Option<u32>,
}

impl Trailer {
    /// The trailer of a slot that has none.
    fn empty() -> Self {
        Trailer {
            pages: 0,
            image_end: None,
        }
    }

    /// A trailer that shares no page with the largest image, which has
    /// `count` pages. The trailer needs `pages`.
    fn separate(layout: &Layout, count: u32, pages: u32) -> Self {
        let page_size = layout.page_size();
        let primary_is_the_limit = count == layout.primary().size() / page_size;
        Trailer {
            // A larger image needs a larger table. If the upgrade slot has
            // some space left, but not enough for both, it counts as part of
            // the trailer, as the image must not use it.
            pages: if primary_is_the_limit {
                pages
            } else {
                layout.upgrade().size() / page_size - 1 - count
            },
            image_end: None,
        }
    }

    /// The number of pages that the trailer takes, which are the last ones in
    /// the slot. This is zero if the slot has no trailer.
    pub fn pages(&self) -> u32 {
        self.pages
    }

    /// Where image data has to end in the earliest of the pages, as an
    /// offset in that page, or `None` if the page cannot hold image data.
    ///
    /// That page is for the last page of the old image, and a new one that is
    /// written to the slot is never in it. But if the new image takes every
    /// page before it, its own last page has to end at the same offset. What comes
    /// after that does not matter.
    pub fn image_end(&self) -> Option<u32> {
        self.image_end
    }
}

/// The space in the upgrade slot that is set aside for the hash table.
///
/// It has room for the table of the largest image. The table is always at its
/// start, so it can be found before the size of the images is known.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct TableSpace {
    offset: u32,
    size: u32,
    own_pages: bool,
}

impl TableSpace {
    /// Where the table starts in the upgrade slot.
    pub(crate) fn offset(&self) -> u32 {
        self.offset
    }

    /// The size of the space, which is in whole pages if it has pages of its
    /// own, and in whole write units if not.
    pub(crate) fn size(&self) -> u32 {
        self.size
    }

    /// Whether it has pages of its own. If not, the marks are in the last of
    /// its pages, and the end of the old image can be in the first.
    pub(crate) fn has_own_pages(&self) -> bool {
        self.own_pages
    }
}

/// The trailers of both slots.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Trailers {
    primary: Trailer,
    upgrade: Trailer,
    largest_count: u32,
    table: TableSpace,
}

impl Trailers {
    /// Find the space that the trailers take in `layout`. They have room for
    /// the largest image that can be swapped, and this fails with
    /// [`Error::SlotTooSmall`] if there is none.
    pub fn new(layout: &Layout) -> Result<Self, Error> {
        // Only the upgrade slot has a trailer, so its device decides on the
        // encoding.
        let paged =
            !layout.upgrade_needs_erase() || layout.upgrade_write_size() == layout.page_size();
        if paged {
            Self::paged(layout)
        } else {
            Self::sectored(layout)
        }
    }

    /// The trailers if the upgrade slot is paged, or needs no erase. The table
    /// and the marks have pages of their own.
    fn paged(layout: &Layout) -> Result<Self, Error> {
        let page_size = layout.page_size();
        if page_size < MARK_SIZE {
            return Err(Error::SlotTooSmall);
        }
        // The swap needs one page more than the image.
        let fixed = u64::from(1 + MARK_PAGES) * u64::from(page_size);
        let count = largest_count(layout, fixed)?;

        let table_pages = table_size(count).div_ceil(page_size);
        let pages = table_pages + MARK_PAGES;
        Ok(Trailers {
            primary: Trailer::empty(),
            upgrade: Trailer::separate(layout, count, pages),
            largest_count: count,
            table: TableSpace {
                offset: layout.upgrade().size() - pages * page_size,
                size: table_pages * page_size,
                own_pages: true,
            },
        })
    }

    /// The trailers if the upgrade slot is sectored. The marks are at the very
    /// end, and the table is just before them. The page that the swap needs
    /// after the image can use the rest of the page where the table starts.
    fn sectored(layout: &Layout) -> Result<Self, Error> {
        let size = layout.upgrade().size();
        let page_size = layout.page_size();
        let write_size = layout.upgrade_write_size();

        // The new image needs whole pages. The page after it, for the end of
        // the old one, needs room for only one write unit.
        let marks = u64::from(MARK_UNITS) * u64::from(sectored_unit_size(layout));
        let count = largest_count(layout, marks + u64::from(write_size))?;

        let table = table_size(count).next_multiple_of(write_size);
        let start = size - marks as u32 - table;
        let page = start / page_size;
        let pages = size / page_size - page;
        // The page after an image of `count` pages has that index.
        let upgrade = if page == count {
            Trailer {
                pages,
                image_end: Some(start % page_size),
            }
        } else {
            Trailer::separate(layout, count, pages)
        };
        Ok(Trailers {
            primary: Trailer::empty(),
            upgrade,
            largest_count: count,
            table: TableSpace {
                offset: start,
                size: table,
                own_pages: false,
            },
        })
    }

    /// How many pages the largest image has, including one that it only uses
    /// part of.
    pub(crate) fn largest_count(&self) -> u32 {
        self.largest_count
    }

    /// The space for the hash table.
    pub(crate) fn table(&self) -> &TableSpace {
        &self.table
    }

    /// The trailer in the primary slot, which is always empty.
    pub fn primary(&self) -> &Trailer {
        &self.primary
    }

    /// The trailer in the upgrade slot.
    pub fn upgrade(&self) -> &Trailer {
        &self.upgrade
    }
}

/// These check the sizes, which are private to this module. That C gives the
/// same results is tested in `sim`.
#[cfg(test)]
mod tests {
    use super::*;
    use crate::flash::Flash;
    use crate::layout::Slot;

    const KB: u32 = 1024;

    /// A device that only has parameters, so that it can be of any size.
    #[derive(Clone, Copy, Debug)]
    struct Shape {
        size: u32,
        page_size: u32,
        write_size: u32,
        needs_erase: bool,
    }

    impl Flash for Shape {
        fn size(&self) -> u32 {
            self.size
        }

        fn erase_size(&self) -> u32 {
            self.page_size
        }

        fn write_size(&self) -> u32 {
            self.write_size
        }

        fn erased_value(&self) -> Option<u8> {
            self.needs_erase.then_some(0xff)
        }

        fn has_ecc(&self) -> bool {
            false
        }

        fn can_read_erased(&self) -> bool {
            true
        }

        fn read(&self, _offset: u32, _buf: &mut [u8]) -> Result<(), Error> {
            Err(Error::Device)
        }

        fn read_unstable(&self, _offset: u32, _buf: &mut [u8]) -> Result<(), Error> {
            Err(Error::Device)
        }

        fn write(&mut self, _offset: u32, _data: &[u8]) -> Result<(), Error> {
            Err(Error::Device)
        }

        fn erase(&mut self, _offset: u32, _len: u32) -> Result<(), Error> {
            Err(Error::Device)
        }
    }

    /// Two slots, each filling a device of its own.
    #[derive(Clone, Copy, Debug)]
    struct Case {
        primary: Shape,
        upgrade: Shape,
    }

    impl Case {
        /// Slots with the given numbers of pages. The write size and whether
        /// it needs an erase are given for each device.
        fn new(
            page_size: u32,
            pages: (u32, u32),
            primary: (u32, bool),
            upgrade: (u32, bool),
        ) -> Self {
            let shape = |pages, (write_size, needs_erase)| Shape {
                size: pages * page_size,
                page_size,
                write_size,
                needs_erase,
            };
            Case {
                primary: shape(pages.0, primary),
                upgrade: shape(pages.1, upgrade),
            }
        }

        fn trailers(&self) -> Result<Trailers, Error> {
            let (mut primary, mut upgrade) = (self.primary, self.upgrade);
            let devices: [&mut dyn Flash; 2] = [&mut primary, &mut upgrade];
            let layout = Layout::new(
                &devices,
                Slot::new(0, 0, self.primary.size),
                Slot::new(1, 0, self.upgrade.size),
            );
            Trailers::new(&layout.unwrap())
        }

        fn is_paged(&self) -> bool {
            !self.upgrade.needs_erase || self.upgrade.write_size == self.upgrade.page_size
        }

        /// The unit that the size of an image is limited in.
        fn step(&self) -> u64 {
            u64::from(if self.is_paged() {
                self.upgrade.page_size
            } else {
                self.upgrade.write_size
            })
        }

        /// The size of the trailer for an image of `len` bytes, by adding up
        /// everything in it.
        fn trailer_size(&self, len: u64) -> u64 {
            let page_size = u64::from(self.upgrade.page_size);
            let write_size = u64::from(self.upgrade.write_size);
            let table = 16 + 8 + len.div_ceil(page_size) * (8 + 8);
            if self.is_paged() {
                table.next_multiple_of(page_size) + 2 * page_size
            } else {
                table.next_multiple_of(write_size) + 7 * 2 * 16u64.next_multiple_of(write_size)
            }
        }

        /// Whether an image of `len` bytes can be swapped.
        fn fits(&self, len: u64) -> bool {
            let page_size = u64::from(self.upgrade.page_size);
            let mark_fits = !self.is_paged() || page_size >= 16;
            let image = if self.is_paged() {
                len.next_multiple_of(page_size)
            } else {
                len
            };
            mark_fits
                && len <= u64::from(self.primary.size)
                && page_size + image + self.trailer_size(len) <= u64::from(self.upgrade.size)
        }

        /// The largest image that the query allows, worked out in the same
        /// way as `sim` does.
        fn largest_image(&self, trailers: &Trailers) -> u64 {
            let page_size = u64::from(self.upgrade.page_size);
            let trailer = trailers.upgrade();
            let end = u64::from(self.upgrade.size) - u64::from(trailer.pages()) * page_size
                + u64::from(trailer.image_end().unwrap_or(0));
            (end - page_size).min(u64::from(self.primary.size))
        }

        /// Check everything about the result, and return the largest image,
        /// which is zero if there is none.
        fn check(&self) -> u64 {
            let step = self.step();
            let trailers = match self.trailers() {
                Ok(trailers) => trailers,
                Err(error) => {
                    assert_eq!(error, Error::SlotTooSmall, "{self:?}");
                    assert!(!self.fits(step), "{self:?}");
                    return 0;
                }
            };
            assert_eq!(*trailers.primary(), Trailer::empty(), "{self:?}");

            let largest = self.largest_image(&trailers);
            assert!(largest > 0, "{self:?}");
            assert!(self.fits(largest), "{self:?}: {trailers:?}");
            assert!(!self.fits(largest + step), "{self:?}: {trailers:?}");
            let page_size = u64::from(self.upgrade.page_size);
            assert!(!self.fits(largest + page_size), "{self:?}: {trailers:?}");

            // The table has the space between the image and the marks.
            let table = trailers.table();
            let count = trailers.largest_count();
            assert_eq!(u64::from(count), largest.div_ceil(page_size), "{self:?}");
            assert!(table.size() >= table_size(count), "{self:?}: {trailers:?}");
            let mark = if self.is_paged() {
                2 * page_size
            } else {
                14 * 16u64.next_multiple_of(u64::from(self.upgrade.write_size))
            };
            let end = u64::from(table.offset()) + u64::from(table.size());
            assert_eq!(end + mark, u64::from(self.upgrade.size), "{self:?}");
            assert!(u64::from(table.offset()) >= page_size + largest, "{self:?}");
            assert!(u64::from(table.offset()).is_multiple_of(step), "{self:?}");
            assert_eq!(table.has_own_pages(), self.is_paged());

            // The trailer fits in what it takes. If the primary slot is the
            // limit, it also takes no more pages than it needs. If not, that
            // was checked above, as there would be room for a larger image.
            let trailer = trailers.upgrade();
            let taken = u64::from(trailer.pages()) * page_size;
            let needed = self.trailer_size(largest);
            assert!(taken - u64::from(trailer.image_end().unwrap_or(0)) >= needed);
            if largest == u64::from(self.primary.size) {
                assert!(taken - needed < page_size, "{self:?}: {trailers:?}");
            }
            if let Some(end) = trailer.image_end() {
                assert!(!self.is_paged());
                assert!(end > 0 && end < self.upgrade.page_size);
                assert!(end.is_multiple_of(self.upgrade.write_size));
            }
            largest
        }
    }

    /// Check a result that was worked out by hand.
    fn assert_case(case: Case, pages: u32, image_end: Option<u32>, largest: u32) {
        let trailers = case.trailers().unwrap();
        let expected = Trailer { pages, image_end };
        assert_eq!(*trailers.upgrade(), expected, "{case:?}");
        assert_eq!(case.check(), u64::from(largest), "{case:?}");
    }

    #[test]
    fn sectored() {
        let case = |page_size, pages, write_size| {
            let device = (write_size, true);
            Case::new(page_size, pages, device, device)
        };
        let sector = 128 * KB;
        // The marks take 14 * 16 bytes, and the table 24 + 16 for one page of
        // image.
        for write_size in [1, 8] {
            let end = sector - 224 - 40;
            assert_case(case(sector, (1, 2), write_size), 1, Some(end), end);
        }
        // Here the marks take 14 * 32, and the table is rounded up to 64.
        let end = sector - 448 - 64;
        assert_case(case(sector, (1, 2), 32), 1, Some(end), end);
        // The table for two pages takes 24 + 32, which is also rounded to 64.
        let end = sector - 224 - 56;
        assert_case(case(sector, (2, 3), 8), 1, Some(end), sector + end);
        let end = sector - 448 - 64;
        assert_case(case(sector, (2, 3), 32), 1, Some(end), sector + end);

        // The primary slot is the limit. Two pages are not used at all, and
        // then none, but the trailer still does not share a page.
        assert_case(case(4096, (4, 8), 8), 1, None, 4 * 4096);
        assert_case(case(4096, (4, 6), 8), 1, None, 4 * 4096);

        // The table takes several pages: 24 + 16 * 1000 bytes, and 224 for the
        // marks, are 3 pages and 3960 bytes.
        assert_case(case(4096, (1000, 1004), 8), 4, Some(136), 999 * 4096 + 136);
    }

    #[test]
    fn a_trailer_can_start_on_a_page_boundary() {
        // With write units of 8 bytes, the marks take 224 bytes and the table
        // for 5 pages 104, which are 41 pages.
        let case = |pages| Case::new(8, pages, (4, true), (4, true));
        assert_case(case((5, 47)), 41, None, 5 * 8);
        // It is the same if the primary slot is not the limit.
        assert_case(case((9, 47)), 41, None, 5 * 8);
        // Another page of image needs 16 more bytes of table, and at least 4
        // of image. Until there is room for that, the space is left over.
        assert_case(case((9, 48)), 42, None, 5 * 8);
        assert_case(case((9, 49)), 43, None, 5 * 8);
        assert_case(case((9, 50)), 43, None, 6 * 8);
        // It is not part of the trailer if the primary slot is the limit.
        assert_case(case((5, 49)), 41, None, 5 * 8);
    }

    #[test]
    fn paged() {
        let case = |pages| Case::new(512, pages, (512, true), (512, true));
        // The table has room for 30 pages in its first page.
        assert_case(case((30, 34)), 3, None, 30 * 512);
        assert_case(case((31, 36)), 4, None, 31 * 512);
        // The page that is left over has no room for both.
        assert_case(case((31, 35)), 4, None, 30 * 512);
        // Either slot can be the limit.
        assert_case(case((12, 14)), 3, None, 10 * 512);
        assert_case(case((10, 100)), 3, None, 10 * 512);
        // 24 + 16 * 200 bytes are 7 pages.
        assert_case(case((200, 210)), 9, None, 200 * 512);
        assert_case(case((201, 210)), 9, None, 200 * 512);
    }

    #[test]
    fn no_erase_is_paged_for_any_write_size() {
        for write_size in [1, 4, 32, 4 * KB] {
            let device = (write_size, false);
            let case = |pages| Case::new(4 * KB, pages, device, device);
            assert_case(case((6, 6)), 3, None, 2 * 4 * KB);
            assert_case(case((2, 9)), 3, None, 2 * 4 * KB);
            assert_eq!(case((6, 4)).trailers(), Err(Error::SlotTooSmall));
        }
    }

    #[test]
    fn the_upgrade_device_decides_the_encoding() {
        let sectored = (8, true);
        let paged = (4 * KB, true);
        let no_erase = (8, false);
        for primary in [sectored, paged, no_erase] {
            let case = |upgrade| Case::new(4 * KB, (6, 6), primary, upgrade);
            // 224 for the marks, and 24 + 16 * 5 for the table.
            let end = 4 * KB - 328;
            assert_case(case(sectored), 1, Some(end), 4 * 4 * KB + end);
            assert_case(case(paged), 3, None, 2 * 4 * KB);
            assert_case(case(no_erase), 3, None, 2 * 4 * KB);
        }
    }

    #[test]
    fn slots_can_be_too_small() {
        let too_small = |page_size, pages, device| {
            let case = Case::new(page_size, (4, pages), device, device);
            assert_eq!(case.check(), 0, "{case:?}");
        };
        // There is no room for the page that the swap needs.
        too_small(128 * KB, 1, (8, true));
        too_small(4 * KB, 4, (4 * KB, true));
        // The marks do not fit.
        too_small(4 * KB, 2, (2 * KB, true));
        // The swap needs 16 bytes here, the marks 224, the table 40, and the
        // image at least 8, which is 18 pages.
        too_small(16, 17, (8, true));
        let device = (8, true);
        assert_case(Case::new(16, (4, 18), device, device), 17, Some(8), 8);
        // A mark does not fit in a page, however many there are.
        too_small(8, 1000, (8, true));
        too_small(8, 1000, (1, false));
    }

    /// Compare with a search for the largest image, over many small slots.
    #[test]
    fn agrees_with_a_search() {
        let mut results = [0; 4];
        for page_size in [2u32, 3, 8, 12, 16, 24, 32, 64, 128] {
            for write_size in (1..=page_size).filter(|&size| page_size.is_multiple_of(size)) {
                for needs_erase in [false, true] {
                    for primary in [1, 2, 3, 5, 8, 13, 40] {
                        for upgrade in 1..60 {
                            // The kind of primary device makes no difference.
                            let primary_device = (page_size, upgrade % 2 == 0);
                            let case = Case::new(
                                page_size,
                                (primary, upgrade),
                                primary_device,
                                (write_size, needs_erase),
                            );
                            let lengths = (0..=u64::from(case.primary.size))
                                .step_by(case.step() as usize)
                                .skip(1);
                            let expected = lengths.filter(|&len| case.fits(len)).max();
                            assert_eq!(case.check(), expected.unwrap_or(0), "{case:?}");
                            let result = match case.trailers() {
                                Err(_) => 0,
                                Ok(trailers) if trailers.upgrade().image_end().is_some() => 1,
                                Ok(_) if expected == Some(u64::from(case.primary.size)) => 2,
                                Ok(_) => 3,
                            };
                            results[result] += 1;
                        }
                    }
                }
            }
        }
        assert!(results.iter().all(|&count| count > 100), "{results:?}");
    }

    /// The largest sizes do not overflow.
    #[test]
    fn works_up_to_the_largest_size() {
        for page_size in [
            1,
            2,
            16,
            48,
            4 * KB,
            1 << 28,
            1 << 30,
            1 << 31,
            u32::MAX - 15,
            u32::MAX,
        ] {
            let most = u32::MAX / page_size;
            for write_size in [1, 16, page_size / 2, page_size] {
                if write_size == 0 || !page_size.is_multiple_of(write_size) {
                    continue;
                }
                for needs_erase in [false, true] {
                    for primary in [1, most / 2, most] {
                        for upgrade in [1, 2, 3, 4, 14, 15, most - 1, most] {
                            if primary == 0 || upgrade == 0 || upgrade > most {
                                continue;
                            }
                            let device = (write_size, needs_erase);
                            Case::new(page_size, (primary, upgrade), device, device).check();
                        }
                    }
                }
            }
        }
    }
}
