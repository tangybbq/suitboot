// SPDX-License-Identifier: Apache-2.0

//! The copies that make up a swap, and those that go with it.

use crate::error::Error;
use crate::flash::Flash;
use crate::hash::PageHash;
use crate::pages::{Image, Page, Pages, Reading, Sizes};
use crate::swap::Direction;
use crate::table::Table;

/// Where an upgrade in this direction copies a page of an image from, and where
/// to. The image has `size` bytes, and must have the page.
pub(crate) fn places(
    pages: &Pages,
    direction: Direction,
    image: Image,
    page: u32,
    size: u32,
) -> (Page, Page) {
    let primary = pages.primary(page, size);
    let upgrade = pages.upgrade(image, page, size);
    if image == direction.target() {
        (upgrade, primary)
    } else {
        (primary, upgrade)
    }
}

/// Pages of one image to copy whatever is in their place, in order. They are not
/// part of a swap, and what is there shows nothing about one.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Copies {
    direction: Direction,
    image: Image,
    size: u32,
    /// The first page, and the one after the last.
    first: u32,
    end: u32,
}

impl Copies {
    /// What an install copies that overwrites neither image, as it goes past the
    /// end of the image that is there. This is done before the table is written.
    ///
    /// Only the last of these can go in the page that has the trailer.
    pub(crate) fn in_advance(pages: &Pages, sizes: &Sizes) -> Self {
        let Counts { old, new } = Counts::new(pages, sizes);
        let (image, first, end) = if new <= old {
            (Image::Old, new - 1, old)
        } else {
            (Image::New, old, new)
        };
        Copies {
            direction: Direction::Install,
            image,
            size: sizes.of(image),
            first,
            end,
        }
    }

    /// The end of a longer old image. The new one may have written over it in its
    /// test boot, so a revert copies it again, once the swap is done.
    pub(crate) fn to_repair(pages: &Pages, sizes: &Sizes) -> Self {
        let Counts { old, new } = Counts::new(pages, sizes);
        Copies {
            direction: Direction::Revert,
            image: Image::Old,
            size: sizes.of(Image::Old),
            first: new.min(old),
            end: old,
        }
    }

    /// All of a new image with this size, if there is no old one to keep.
    pub(crate) fn of_new(pages: &Pages, size: u32) -> Self {
        Copies {
            direction: Direction::Install,
            image: Image::New,
            size,
            first: 0,
            end: pages.count(size),
        }
    }

    /// The image that they are pages of.
    pub(crate) fn image(&self) -> Image {
        self.image
    }

    /// Which pages of the image they are.
    pub(crate) fn range(&self) -> core::ops::Range<u32> {
        self.first..self.end
    }

    /// Where one of them is copied from, and where to.
    pub(crate) fn places(&self, pages: &Pages, page: u32) -> (Page, Page) {
        places(pages, self.direction, self.image, page, self.size)
    }
}

/// The number of pages in each image, which decides what a swap copies.
#[derive(Clone, Copy, Debug)]
struct Counts {
    old: u32,
    new: u32,
}

impl Counts {
    fn new(pages: &Pages, sizes: &Sizes) -> Self {
        Counts {
            old: pages.count(sizes.of(Image::Old)),
            new: pages.count(sizes.of(Image::New)),
        }
    }

    /// How many pairs of copies there are. An install only has them for the pages
    /// that both images have.
    fn pairs(&self, direction: Direction) -> u32 {
        match direction {
            Direction::Install => self.old.min(self.new),
            Direction::Revert => self.new,
        }
    }

    /// The position of the copy that moves a page of an image, or `None` if the
    /// swap does not copy that page. This counts the copies that are left out.
    fn position_of(&self, direction: Direction, image: Image, page: u32) -> Option<u32> {
        // The destination has to have a page of the other image already.
        self.replaced(direction, image, page)?;
        let pair = match direction {
            Direction::Install => self.pairs(direction) - 1 - page,
            Direction::Revert => page,
        };
        // Each pair first moves one image out of the way of the other.
        Some(2 * pair + u32::from(image == direction.target()))
    }

    /// Which copy has this position: the image, and its page.
    fn at(&self, direction: Direction, position: u32) -> (Image, u32) {
        let image = if position.is_multiple_of(2) {
            direction.target().other()
        } else {
            direction.target()
        };
        let page = match direction {
            Direction::Install => self.pairs(direction) - 1 - position / 2,
            Direction::Revert => position / 2,
        };
        (image, page)
    }

    /// The page of the other image that a copy of this one overwrites, or `None`
    /// if there is none. The swap then does not make the copy.
    fn replaced(&self, direction: Direction, image: Image, page: u32) -> Option<u32> {
        let replaced = if image == direction.target() {
            // Both are in the same place in the primary slot.
            page
        } else {
            // The upgrade slot has the old image one page further.
            match image {
                Image::Old => page + 1,
                Image::New => page.checked_sub(1)?,
            }
        };
        let (count, other) = match image {
            Image::Old => (self.old, self.new),
            Image::New => (self.new, self.old),
        };
        (page < count && replaced < other).then_some(replaced)
    }
}

/// One copy of a swap. It overwrites a page of the other image.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Operation {
    /// Where it is among the copies, counting those that are left out.
    position: u32,
    source: Page,
    dest: Page,
    contents: PageHash,
    replaced: Page,
    before: PageHash,
}

impl Operation {
    /// Where to copy from.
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

    /// The destination, only as far as what it holds before the copy goes. The
    /// rest of it may not be readable.
    pub(crate) fn replaced(&self) -> &Page {
        &self.replaced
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
/// Everything else is still where it is to be copied from. That includes the
/// page of a copy that may be incomplete.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Progress {
    direction: Direction,
    sizes: Sizes,
    /// The position of that copy, counting those that are left out.
    position: u32,
}

impl Progress {
    /// The first operation that is left, or `None` if there are none.
    pub(crate) fn new(table: &Table, direction: Direction, first: Option<&Operation>) -> Self {
        let sizes = *table.sizes();
        let end = 2 * Counts::new(table.pages(), &sizes).pairs(direction);
        Progress {
            direction,
            sizes,
            position: first.map_or(end, |operation| operation.position),
        }
    }

    /// The size of one of the images.
    pub(crate) fn size(&self, image: Image) -> u32 {
        self.sizes.of(image)
    }

    /// Where a page of an image is, and what is known about it. The image must
    /// have the page.
    ///
    /// What the swap has moved is stable, as the copy after each of those pages
    /// has started. The rest have yet to be copied, or copied again. They may
    /// be unstable, for the same reason as the sources of those copies.
    ///
    /// Some pages are not moved by the swap, and are in both slots. Which one is
    /// used matters:
    ///
    /// - For an install, it is the copy that was made in advance. The other one is
    ///   what the swap overwrites first, or the new image may have written over it
    ///   already, if "testing" was lost.
    /// - For a revert, it is the one in the upgrade slot, which the application
    ///   leaves alone. The end of a longer old image is repaired from there.
    pub(crate) fn place(&self, pages: &Pages, image: Image, page: u32) -> (Page, Reading) {
        let size = self.sizes.of(image);
        let (source, dest) = places(pages, self.direction, image, page, size);
        let counts = Counts::new(pages, &self.sizes);
        match counts.position_of(self.direction, image, page) {
            Some(position) if position >= self.position => (source, Reading::Unstable),
            Some(_) => (dest, Reading::Stable),
            None if self.direction == Direction::Revert => {
                (pages.upgrade(image, page, size), Reading::Stable)
            }
            None => (dest, Reading::Stable),
        }
    }
}

/// The list of operations in one direction, as `docs/swap.md` gives it.
///
/// It depends only on the table, so it comes out the same on every boot. It
/// is not stored: each operation is worked out when it is asked for.
#[derive(Clone, Copy, Debug)]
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
            next: 0,
        }
    }

    /// The next operation, or `None` if there are no more.
    ///
    /// An install works from the last page that both images have to the first. Each
    /// pair of copies moves a page of the old image out of the way, and then the
    /// same page of the new image into its place. A revert undoes this, starting
    /// from the first page.
    pub(crate) fn next(&mut self, devices: &[&mut dyn Flash]) -> Result<Option<Operation>, Error> {
        let counts = Counts::new(self.table.pages(), self.table.sizes());
        while self.next < 2 * counts.pairs(self.direction) {
            let position = self.next;
            self.next += 1;
            let (image, page) = counts.at(self.direction, position);
            let Some(replaced) = counts.replaced(self.direction, image, page) else {
                continue;
            };
            let operation = self.operation(devices, position, (image, page), replaced)?;
            // This would only take time and wear. A hash covers no more than the
            // image has there, so these also differ if only the lengths do.
            if operation.before != operation.contents {
                return Ok(Some(operation));
            }
        }
        Ok(None)
    }

    fn operation(
        &self,
        devices: &[&mut dyn Flash],
        position: u32,
        (image, page): (Image, u32),
        replaced: u32,
    ) -> Result<Operation, Error> {
        let (pages, sizes) = (self.table.pages(), self.table.sizes());
        let other = image.other();
        let other_size = sizes.of(other);
        let (source, dest) = places(pages, self.direction, image, page, sizes.of(image));
        Ok(Operation {
            position,
            source,
            dest,
            contents: self.table.hash(devices, image, page)?,
            replaced: if image == self.direction.target() {
                pages.primary(replaced, other_size)
            } else {
                pages.upgrade(other, replaced, other_size)
            },
            before: self.table.hash(devices, other, replaced)?,
        })
    }
}
