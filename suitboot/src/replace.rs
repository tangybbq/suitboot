// SPDX-License-Identifier: Apache-2.0

//! Copies the new image to the primary slot, when there is no old one to keep.
//!
//! An image that cannot be started is of no use to go back to, and may have pages
//! that cannot even be read. So nothing of the primary slot is saved, and this
//! needs no table. The new image stays where it is, at the start of the upgrade
//! slot, so this can always start again from the beginning.
//!
//! "Replacing" shows that it has to. What is in the primary slot cannot: it may
//! read like the new image before all of it is stable, or even like the old one, if
//! a page that was bad has the same contents in both.

use crate::buffer::Buffer;
use crate::error::Error;
use crate::flash::Flash;
use crate::operations::places;
use crate::pages::{Image, Page, Pages, Reading};
use crate::swap::{Direction, copy_contents, hash_unstable};
use crate::upgrade::Upgrade;

/// Where a page of the new image is copied from, and where to.
fn copy_of(pages: &Pages, index: u32) -> (Page, Page) {
    places(pages, Direction::Install, Image::New, index)
}

/// Check that every page of the new image can be copied, before anything is
/// written. The last page can go on after what was authenticated. This fails with
/// [`Error::PageMismatch`] if one cannot be read.
pub(crate) fn check(
    devices: &[&mut dyn Flash],
    pages: &Pages,
    count: u32,
    buffer: &mut Buffer<'_>,
) -> Result<(), Error> {
    for index in 0..count {
        let (source, _) = copy_of(pages, index);
        hash_unstable(devices, pages, &source, buffer)?.ok_or(Error::PageMismatch)?;
    }
    Ok(())
}

/// Copy every page, whatever the primary slot has. The new image has `count`
/// pages. This fails with [`Error::PageMismatch`] if they do not then read the
/// same. "Finished" has to be next.
pub(crate) fn run(
    devices: &mut [&mut dyn Flash],
    pages: &Pages,
    upgrade: &Upgrade,
    count: u32,
    buffer: &mut Buffer<'_>,
) -> Result<(), Error> {
    // What is there of "finished" may have been interrupted, and have read as blank
    // in an earlier boot. That boot then made the copy again, and may have been
    // reset before the end. So it only counts if the copy is there as well.
    if upgrade.has_begun_to_finish(devices, buffer)? && is_copied(devices, pages, count, buffer)? {
        return Ok(());
    }
    upgrade.write_replacing(devices, buffer)?;
    for index in 0..count {
        let (source, dest) = copy_of(pages, index);
        let contents = pages.contents(devices, &source, Reading::Unstable, buffer.data())?;
        devices[dest.device()].erase(dest.offset(), pages.page_size())?;
        copy_contents(devices, pages, (&source, &dest), &contents, buffer)?;
    }
    if !is_copied(devices, pages, count, buffer)? {
        return Err(Error::PageMismatch);
    }
    Ok(())
}

/// Whether every page of the primary slot reads the same as that of the new image.
fn is_copied(
    devices: &[&mut dyn Flash],
    pages: &Pages,
    count: u32,
    buffer: &mut Buffer<'_>,
) -> Result<bool, Error> {
    for index in 0..count {
        let (source, dest) = copy_of(pages, index);
        let expected = hash_unstable(devices, pages, &source, buffer)?;
        if expected.is_none() || expected != hash_unstable(devices, pages, &dest, buffer)? {
            return Ok(false);
        }
    }
    Ok(true)
}
