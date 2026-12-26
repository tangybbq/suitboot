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
//! None of these authenticates an image, or reads the one in the primary slot. An
//! application may not be able to.

use crate::blank;
use crate::buffer::Buffer;
use crate::error::Error;
use crate::flash::Flash;
use crate::layout::Layout;
use crate::marks::Mark;
use crate::operations::first_copy;
use crate::pages::Pages;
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
    let upgrade = Upgrade::open(devices, layout, buffer)?;
    if upgrade.is_under_way() {
        return Err(Error::UpgradeInProgress);
    }
    // The bootloader did this, unless the device failed.
    upgrade.settle(devices, buffer)?;
    upgrade.close(devices, buffer)?;
    upgrade.erase_all(devices, buffer)
}

/// Ask for the image in the upgrade slot to be installed at the next boot.
///
/// The new image is at the start of the upgrade slot. The bootloader finds out
/// from the image itself how large it is, and refuses it if it does not fit.
///
/// If the largest image shares a page with the trailer, the last page that a new
/// image can use is only usable up to
/// [`Trailer::image_end`](crate::trailer::Trailer::image_end). The rest of it has
/// to be erased, even if the new image is shorter and does not reach that page.
/// This fails with [`Error::NotErased`] if it is not.
///
/// [`clean_up`] has to have completed since the last upgrade, or since an
/// earlier request that did not succeed, and the new image has to have been
/// written after it. This fails with [`Error::NotErased`] if it clearly was
/// not, but it cannot tell if it was interrupted. If power is lost at any
/// point before this succeeds, start again from [`clean_up`].
///
/// If an upgrade is already under way, this fails with
/// [`Error::UpgradeInProgress`]. It changes nothing in either case.
pub fn request(
    devices: &mut [&mut dyn Flash],
    layout: &Layout,
    buffer: &mut Buffer<'_>,
) -> Result<(), Error> {
    let upgrade = Upgrade::open(devices, layout, buffer)?;
    if upgrade.is_under_way() {
        return Err(Error::UpgradeInProgress);
    }
    upgrade.check_erased(devices, buffer)?;

    // The bootloader needs what the largest images could use of the pages before
    // that to be blank as well.
    let pages = Pages::from_layout(devices, layout)?;
    let (_, copy) = first_copy(&pages, pages.largest_count());
    if pages.is_shared(&copy) {
        for page in [copy, pages.rest_of_last(pages.largest_count())] {
            let flash = &*devices[page.device()];
            blank::check(flash, page.offset(), page.len(), buffer.data())?;
        }
    }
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
    let upgrade = Upgrade::open(devices, layout, buffer)?;
    if upgrade.is_over() || !upgrade.has(Mark::Testing) {
        return Ok(());
    }
    upgrade.write(devices, Mark::Confirmed, buffer)?;
    upgrade.write(devices, Mark::Finished, buffer)
}
