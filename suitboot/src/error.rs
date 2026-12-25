// SPDX-License-Identifier: Apache-2.0

//! The error type, which everything in this crate shares.

/// Why an operation failed.
///
/// This is one flat list, so that it corresponds one to one to `enum
/// sb_error` in C. Change both together.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Error {
    /// Power was lost during the operation.
    ///
    /// Only simulated flash returns this. It stands for the code no longer
    /// running, so it must always be passed up to the caller, and never
    /// handled. No flash operation may follow it.
    PowerLoss,

    /// The data could not be corrected by the part's ECC.
    ///
    /// This says that the contents are bad, and not that the device is
    /// faulty. It is an expected result of reading flash that was
    /// interrupted, and recovery treats it like any other wrong contents.
    Ecc,

    /// The device failed in some other way.
    Device,

    /// The operation is a stub.
    NotImplemented,

    /// A slot names a device that does not exist.
    UnknownDevice,

    /// A slot is empty, or is not made up of whole pages.
    SlotAlignment,

    /// A slot goes past the end of its device.
    SlotBounds,

    /// The devices holding the slots differ in erase size.
    EraseSizeMismatch,

    /// The slots overlap.
    SlotOverlap,

    /// The slots are too small for any image, once the trailer and the page
    /// that the swap needs are left out, or a page is too small for a mark.
    SlotTooSmall,
}
