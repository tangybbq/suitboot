// SPDX-License-Identifier: Apache-2.0

//! What the application does to upgrade itself.
//!
//! These are stubs, and their signatures are provisional.

use crate::error::Error;
use crate::flash::Flash;
use crate::layout::Layout;

/// Ask for the image in the upgrade slot to be installed at the next boot.
///
/// The image starts at the second page of the slot.
pub fn request(_devices: &mut [&mut dyn Flash], _layout: &Layout) -> Result<(), Error> {
    Err(Error::NotImplemented)
}

/// Keep the image that is running, instead of reverting at the next boot.
pub fn confirm(_devices: &mut [&mut dyn Flash], _layout: &Layout) -> Result<(), Error> {
    Err(Error::NotImplemented)
}

/// Clear the upgrade slot, once an upgrade has finished.
pub fn clean_up(_devices: &mut [&mut dyn Flash], _layout: &Layout) -> Result<(), Error> {
    Err(Error::NotImplemented)
}
