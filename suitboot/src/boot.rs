// SPDX-License-Identifier: Apache-2.0

//! What the bootloader does.

use crate::buffer::Buffer;
use crate::error::Error;
use crate::flash::Flash;
use crate::layout::Layout;
use crate::marks::Mark;
use crate::swap::{Direction, swap};
use crate::upgrade::Upgrade;

/// Install, resume, finish or revert an upgrade, as the table and the marks
/// in the upgrade slot say. `docs/swap.md` describes the decision.
///
/// **This does not authenticate anything, and does not start an image.** The
/// table and the marks can be forged, so success says nothing about whether
/// the image in the primary slot can be trusted. Until this crate can
/// authenticate it, the caller must not start it.
///
/// If this succeeds, there is nothing more to do in this boot, and nothing in
/// the primary slot is left unstable. If there was an upgrade, the slot has a
/// whole image: the new one if it is to be tested or was confirmed, or the old
/// one if it was reverted. An image that is being tested is reverted by the
/// next call, unless [`confirm`](crate::application::confirm) comes first. If
/// there was no upgrade, nothing was changed, and this has not looked at what
/// the slot has.
///
/// If this fails, the primary slot may have parts of both images. With
/// [`Error::PageMismatch`], a page is not what the table says. Everything is
/// then left as it is, and later calls normally fail in the same way.
pub fn boot(
    devices: &mut [&mut dyn Flash],
    layout: &Layout,
    buffer: &mut Buffer<'_>,
) -> Result<(), Error> {
    let upgrade = match Upgrade::open(devices, layout, buffer) {
        Err(Error::InvalidTable) => return Ok(()),
        result => result?,
    };

    if upgrade.has(Mark::Closed) {
        // "Finished" may be partly erased, so leave it alone.
        return Ok(());
    }
    if upgrade.has(Mark::Finished) {
        return upgrade.complete(devices, Mark::Finished, buffer);
    }
    if upgrade.has(Mark::Revert) || (upgrade.has(Mark::Testing) && !upgrade.has(Mark::Confirmed)) {
        upgrade.write(devices, Mark::Revert, buffer)?;
        swap(devices, upgrade.table(), Direction::Revert, buffer)?;
        return upgrade.write(devices, Mark::Finished, buffer);
    }
    if upgrade.has(Mark::Confirmed) {
        upgrade.complete(devices, Mark::Confirmed, buffer)?;
        return upgrade.write(devices, Mark::Finished, buffer);
    }
    if upgrade.has(Mark::Started) || upgrade.has(Mark::Requested) {
        upgrade.write(devices, Mark::Started, buffer)?;
        swap(devices, upgrade.table(), Direction::Install, buffer)?;
        return upgrade.write(devices, Mark::Testing, buffer);
    }
    // The request was not completed.
    Ok(())
}
