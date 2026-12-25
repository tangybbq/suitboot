// SPDX-License-Identifier: Apache-2.0

//! What the application does to upgrade itself.
//!
//! For each upgrade, in this order:
//!
//! 1. Call [`clean_up`].
//! 2. Write the new image to the upgrade slot, starting at its second page.
//! 3. Call [`request`], and reset.
//! 4. The new image runs, and calls [`confirm`] once it is satisfied.
//!
//! If power is lost before the request succeeds, start again from the first
//! step, even if everything looks complete. Something that was interrupted can
//! read correctly now and not later, and cleaning up is what makes it stable.
//!
//! None of these authenticates an image.

use crate::buffer::Buffer;
use crate::error::Error;
use crate::flash::Flash;
use crate::layout::Layout;
use crate::marks::{Mark, Marks};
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
/// The end of an image can share a page with what this erases (see
/// [`Trailer::image_end`](crate::trailer::Trailer::image_end)). The images in
/// the upgrade slot are then no longer complete. In a slot like that, this
/// erases every page of the trailer and the first page of the slot, which do
/// not have to be erased again before the new image is written.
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
/// The running image is in the primary slot, and the new one starts at the
/// second page of the upgrade slot. `count` is the number of pages in the
/// larger one.
///
/// [`clean_up`] has to have completed since the last upgrade, or since an
/// earlier request that did not succeed, and the new image has to have been
/// written after it. This fails with [`Error::NotErased`] if it clearly was
/// not, but it cannot tell if it was interrupted. If power is lost at any
/// point before this succeeds, start again from [`clean_up`]. That can erase
/// the end of the new image, which then has to be written again.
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
