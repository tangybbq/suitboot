// SPDX-License-Identifier: Apache-2.0

//! What the application does to upgrade itself.
//!
//! For each upgrade, in this order:
//!
//! 1. Call [`clean_up`].
//! 2. Write the new image to the upgrade slot, at its start.
//! 3. Call [`request`], and reset.
//! 4. The new image runs, and calls [`confirm`] once it is satisfied.
//!
//! If power is lost before the request succeeds, start again from the first
//! step, even if everything looks complete. Something that was interrupted can
//! read correctly now and not later, and cleaning up is what makes it stable.
//!
//! None of these authenticates an image.

use crate::blank;
use crate::buffer::Buffer;
use crate::error::Error;
use crate::flash::Flash;
use crate::layout::Layout;
use crate::marks::{Mark, Marks};
use crate::pages::Pages;
use crate::swap::save_last_page;
use crate::table;
use crate::upgrade::Upgrade;

/// Erase what the last upgrade left, to prepare the upgrade slot for another
/// image.
///
/// This has to come before every new image, even if the slot was never used.
/// If it is interrupted, call it again.
///
/// It is allowed once an upgrade has finished, and if one was never requested
/// or the request was not completed. Otherwise it fails with
/// [`Error::UpgradeInProgress`], and changes nothing.
///
/// If the table and the marks share a page, this can also replace the first
/// page of the slot, to show that the upgrade is over while they are erased.
/// An image that was there is then no longer complete. The new one is written
/// over that, so it has to come after this, and its pages have to be erased
/// first.
pub fn clean_up(
    devices: &mut [&mut dyn Flash],
    layout: &Layout,
    buffer: &mut Buffer<'_>,
) -> Result<(), Error> {
    match Upgrade::open(devices, layout, buffer) {
        Ok(upgrade) if upgrade.is_under_way() => return Err(Error::UpgradeInProgress),
        Ok(upgrade) => upgrade.close(devices, buffer)?,
        Err(Error::InvalidTable) => (),
        Err(error) => return Err(error),
    }
    Marks::new(layout)?.erase_all(devices, buffer)
}

/// Ask for the image in the upgrade slot to be installed at the next boot.
///
/// The running image is in the primary slot, and the new one is at the start
/// of the upgrade slot. `count` is the number of pages in the larger one.
///
/// If `count` is every page before the trailer, the last of them can only be
/// used up to [`Trailer::image_end`](crate::trailer::Trailer::image_end). The
/// rest of it has to be erased, even if the new image is shorter and does not
/// reach that page. This fails with [`Error::NotErased`] if it is not.
///
/// This first copies the last page of the old image to the page after those of
/// the new one, where the swap would put it. It fails with
/// [`Error::PageMismatch`] if that page reads differently while it is copied.
///
/// [`clean_up`] has to have completed since the last upgrade, or since an
/// earlier request that did not succeed, and the new image has to have been
/// written after it. This fails with [`Error::NotErased`] if it clearly was
/// not, but it cannot tell if it was interrupted. If power is lost at any
/// point before this succeeds, start again from [`clean_up`].
///
/// If an upgrade is already under way, this fails with
/// [`Error::UpgradeInProgress`]. It changes nothing in either case, or if it
/// fails with [`Error::PageCount`].
pub fn request(
    devices: &mut [&mut dyn Flash],
    layout: &Layout,
    count: u32,
    buffer: &mut Buffer<'_>,
) -> Result<(), Error> {
    match Upgrade::open(devices, layout, buffer) {
        Ok(upgrade) if upgrade.is_under_way() => return Err(Error::UpgradeInProgress),
        Ok(_) | Err(Error::InvalidTable) => (),
        Err(error) => return Err(error),
    }
    Marks::new(layout)?.check_erased(devices, buffer)?;

    let pages = Pages::from_layout(devices, layout)?;
    if count == 0 || count > pages.largest_count() {
        return Err(Error::PageCount);
    }
    let rest = pages.rest_of_last(count);
    let flash = &*devices[rest.device()];
    blank::check(flash, rest.offset(), rest.len(), buffer.data())?;

    // The request shows that this is complete, so it has to come first.
    save_last_page(devices, &pages, count, buffer)?;
    table::write(devices, layout, count, buffer)?;
    // This also checks what was written, before it is used.
    let upgrade = Upgrade::open(devices, layout, buffer)?;
    upgrade.write(devices, Mark::Requested, buffer)
}

/// Keep the image that is running, instead of reverting at the next boot.
///
/// If there is nothing to confirm, this succeeds and changes nothing, so an
/// application can call it on every boot. It has to be called in the same boot
/// as [`boot`](crate::boot::boot), after that has succeeded.
pub fn confirm(
    devices: &mut [&mut dyn Flash],
    layout: &Layout,
    buffer: &mut Buffer<'_>,
) -> Result<(), Error> {
    let upgrade = match Upgrade::open(devices, layout, buffer) {
        Err(Error::InvalidTable) => return Ok(()),
        result => result?,
    };
    if upgrade.is_over() || !upgrade.has(Mark::Testing) {
        return Ok(());
    }
    upgrade.write(devices, Mark::Confirmed, buffer)?;
    upgrade.write(devices, Mark::Finished, buffer)
}
