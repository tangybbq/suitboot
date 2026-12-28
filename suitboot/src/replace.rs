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
use crate::operations::Copies;
use crate::pages::{Pages, Reading};
use crate::swap::{hash_unstable, replace_page};
use crate::upgrade::Upgrade;

/// Check that every page of the new image can be copied, before anything is
/// written. The image has `size` bytes, and authenticating it may not have read
/// them all. This fails with [`Error::PageMismatch`] if one cannot be read.
pub(crate) fn check(
    devices: &[&mut dyn Flash],
    pages: &Pages,
    size: u32,
    buffer: &mut Buffer<'_>,
) -> Result<(), Error> {
    let copies = Copies::of_new(pages, size);
    for page in copies.range() {
        let (source, _) = copies.places(pages, page);
        hash_unstable(devices, &source, buffer)?.ok_or(Error::PageMismatch)?;
    }
    Ok(())
}

/// Copy every page, up to the end of the image, whatever the primary slot has. The
/// new image has `size` bytes. This fails with [`Error::PageMismatch`] if they do
/// not then read the same. "Finished" has to be next.
pub(crate) fn run(
    devices: &mut [&mut dyn Flash],
    pages: &Pages,
    upgrade: &Upgrade,
    size: u32,
    buffer: &mut Buffer<'_>,
) -> Result<(), Error> {
    // What is there of "finished" may have been interrupted, and have read as blank
    // in an earlier boot. That boot then made the copy again, and may have been
    // reset before the end. So it only counts if the copy is there as well.
    if upgrade.has_begun_to_finish(devices, buffer)? && is_copied(devices, pages, size, buffer)? {
        return Ok(());
    }
    upgrade.write_replacing(devices, buffer)?;
    let copies = Copies::of_new(pages, size);
    for page in copies.range() {
        let (source, dest) = copies.places(pages, page);
        let contents = source.contents(devices, Reading::Unstable, buffer.data())?;
        replace_page(devices, pages, (&source, &dest), &contents, buffer)?;
    }
    if !is_copied(devices, pages, size, buffer)? {
        return Err(Error::PageMismatch);
    }
    Ok(())
}

/// Whether every page of the primary slot reads the same as that of the new image.
fn is_copied(
    devices: &[&mut dyn Flash],
    pages: &Pages,
    size: u32,
    buffer: &mut Buffer<'_>,
) -> Result<bool, Error> {
    let copies = Copies::of_new(pages, size);
    for page in copies.range() {
        let (source, dest) = copies.places(pages, page);
        let expected = hash_unstable(devices, &source, buffer)?;
        if expected.is_none() || expected != hash_unstable(devices, &dest, buffer)? {
            return Ok(false);
        }
    }
    Ok(true)
}
