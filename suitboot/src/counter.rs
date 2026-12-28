// SPDX-License-Identifier: Apache-2.0

//! The interface to the security counter of the device.

use crate::error::Error;

/// A counter that can only go up, in storage that the application cannot lower, such as
/// fuses or a secure element.
///
/// The platform provides this. The bootloader calls [`read`](Self::read) and
/// [`highest`](Self::highest) once in each boot, and [`raise`](Self::raise) at most once,
/// after everything else. If an application can write to the storage as well, the caller
/// of the bootloader has to lock it before it starts the image.
pub trait SecurityCounter {
    /// The value of the counter.
    fn read(&mut self) -> Result<u64, Error>;

    /// Raise the counter to `value`, returning once it is stored. That is always higher
    /// than what [`read`](Self::read) gave, and not above [`highest`](Self::highest).
    ///
    /// If power is lost during this, the counter has to read as the old or the new value
    /// after that, and must not change again by itself.
    fn raise(&mut self, value: u64) -> Result<(), Error>;

    /// The largest value that the counter can store. This must never change.
    fn highest(&self) -> u64;
}
