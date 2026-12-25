// SPDX-License-Identifier: Apache-2.0

//! What the bootloader does.

use crate::error::Error;
use crate::flash::Flash;
use crate::layout::Layout;

/// Start, resume or revert an upgrade as needed, leaving the image to run in
/// the primary slot.
///
/// This is a stub, and its signature is provisional.
pub fn boot(_devices: &mut [&mut dyn Flash], _layout: &Layout) -> Result<(), Error> {
    Err(Error::NotImplemented)
}
