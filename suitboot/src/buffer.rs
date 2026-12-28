// SPDX-License-Identifier: Apache-2.0

//! The memory that pages are copied through.

use crate::error::Error;
use crate::front_end::LONGEST_READ;
use crate::layout::Layout;

/// Smaller pieces than this are slow, so a buffer has at least this, or a page
/// if that is smaller.
const SHORTEST: u32 = 256;

/// The smallest size that is a multiple of both write sizes. In practice it is
/// the larger of them.
fn unit(layout: &Layout) -> u32 {
    let primary = layout.primary_write_size();
    let upgrade = layout.upgrade_write_size();
    let larger = primary.max(upgrade);
    let smaller = primary.min(upgrade);
    // A page is a multiple of both, so this ends there at the latest.
    let mut unit = larger;
    while !unit.is_multiple_of(smaller) {
        unit += larger;
    }
    unit
}

/// A buffer from the caller, which is known to be large enough.
#[derive(Debug)]
pub struct Buffer<'a> {
    /// All that the caller gave.
    data: &'a mut [u8],
    /// How much of it pages are copied through.
    used: usize,
    /// How much of the smallest buffer they would be copied through.
    piece: usize,
}

/// How much is copied at once with the smallest buffer, if nothing else has to
/// fit in it.
fn shortest(layout: &Layout) -> u32 {
    unit(layout).max(SHORTEST.min(layout.page_size()))
}

impl<'a> Buffer<'a> {
    /// The size in bytes of the smallest buffer that can be used with
    /// `layout`. That also depends on the image format, as a signature has to
    /// fit. If the pages are tiny, this can be more than one of them.
    // For some formats, the longest read is zero.
    #[allow(clippy::unnecessary_min_or_max)]
    pub fn minimum_size(layout: &Layout) -> u32 {
        shortest(layout).max(LONGEST_READ)
    }

    /// Copy through as much of `data` as is a multiple of both write sizes, and
    /// at most a page. This fails with [`Error::BufferTooSmall`] if `data` is
    /// smaller than [`minimum_size`](Self::minimum_size).
    pub fn new(layout: &Layout, data: &'a mut [u8]) -> Result<Self, Error> {
        if data.len() < Self::minimum_size(layout) as usize {
            return Err(Error::BufferTooSmall);
        }
        let most = data.len().min(layout.page_size() as usize);
        let unit = unit(layout) as usize;
        Ok(Buffer {
            used: most / unit * unit,
            piece: shortest(layout) as usize / unit * unit,
            data,
        })
    }

    /// The part to copy through, which is a multiple of both write sizes.
    pub(crate) fn data(&mut self) -> &mut [u8] {
        &mut self.data[..self.used]
    }

    /// The size of the pieces to use for something that a later boot may have to
    /// go on with. It is a multiple of both write sizes, no more than
    /// [`data`](Self::data) has, and does not depend on what the caller gave.
    pub(crate) fn piece_size(&self) -> usize {
        self.piece
    }

    /// All of it, for metadata that has to be read in one piece. This is at
    /// least [`LONGEST_READ`] bytes, even if a page is not.
    #[cfg(any(feature = "front-end-mcuboot", feature = "front-end-suit"))]
    pub(crate) fn whole(&mut self) -> &mut [u8] {
        self.data
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::layout::Slot;
    use crate::test_flash::TestFlash;

    /// Check the minimum, and how much is used of buffers of some sizes. Those
    /// that are too small for the image format are left out.
    #[allow(clippy::unnecessary_min_or_max)]
    fn check(page_size: u32, write_sizes: (u32, u32), minimum: u32, used: &[(usize, usize)]) {
        let mut primary = TestFlash::new(page_size, write_sizes.0);
        let mut upgrade = TestFlash::new(page_size, write_sizes.1);
        let slot = |device| Slot::new(device, 0, page_size);
        let layout = Layout::new(&[&mut primary, &mut upgrade], slot(0), slot(1)).unwrap();
        let minimum = minimum.max(LONGEST_READ);
        assert_eq!(Buffer::minimum_size(&layout), minimum);

        // The first is for the smallest buffer without an image format.
        let piece = used[0].1;
        let mut data = [0; 2048];
        let result = Buffer::new(&layout, &mut data[..minimum as usize - 1]);
        assert!(matches!(result, Err(Error::BufferTooSmall)));
        for &(size, expected) in used.iter().filter(|used| used.0 >= minimum as usize) {
            let mut buffer = Buffer::new(&layout, &mut data[..size]).unwrap();
            assert_eq!(buffer.data().len(), expected, "{size}");
            assert_eq!(buffer.piece_size(), piece);
            assert!(piece <= expected);
        }
    }

    #[test]
    fn uses_a_multiple_of_both_write_sizes() {
        let used = [(256, 256), (287, 256), (288, 288), (512, 512), (2000, 512)];
        check(512, (8, 32), 256, &used);
        check(512, (32, 8), 256, &used);
        check(512, (512, 8), 512, &[(512, 512), (1023, 512)]);
        check(32, (8, 1), 32, &[(32, 32), (100, 32)]);
        // Neither of these divides the other.
        check(48, (16, 12), 48, &[(48, 48), (100, 48)]);
        check(768, (256, 384), 768, &[(768, 768)]);
        check(768, (16, 12), 256, &[(256, 240), (768, 768)]);
    }
}
