// SPDX-License-Identifier: Apache-2.0

//! Only for tests: the bootloader without authentication, which is all that
//! there is in C so far.
//!
//! The decision, the marks and the swap are the same ones that
//! [`boot`](crate::boot::boot) uses, so the tests can compare them with C. This
//! goes away once C authenticates images as well.

use crate::buffer::Buffer;
use crate::error::Error;
use crate::flash::Flash;
use crate::layout::Layout;
use crate::marks::Mark;
use crate::swap::{Direction, swap};
use crate::upgrade::{Task, Upgrade};

/// Do what the table and the marks ask for, whatever the images are.
///
/// This gives nothing to start. If it fails with [`Error::PageMismatch`], the
/// primary slot may have parts of both images.
pub fn boot(
    devices: &mut [&mut dyn Flash],
    layout: &Layout,
    buffer: &mut Buffer<'_>,
) -> Result<(), Error> {
    let upgrade = match Upgrade::open(devices, layout, buffer) {
        Err(Error::InvalidTable) => return Ok(()),
        result => result?,
    };
    let Task::Swap(direction) = upgrade.task() else {
        return upgrade.settle(devices, buffer);
    };
    let (before, after) = match direction {
        Direction::Install => (Mark::Started, Mark::Testing),
        Direction::Revert => (Mark::Revert, Mark::Finished),
    };
    upgrade.write(devices, before, buffer)?;
    swap(devices, upgrade.table(), direction, buffer)?;
    upgrade.write(devices, after, buffer)
}
