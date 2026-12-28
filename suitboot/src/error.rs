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

    /// The buffer is smaller than the minimum.
    BufferTooSmall,

    /// An image is empty, or larger than the slots have room for.
    ImageSize,

    /// The place for the hash table, the marks, or the copy of the end of the old
    /// image is not blank. What was there has to be erased first.
    NotErased,

    /// There is no hash table, or it is not one that this code can use.
    InvalidTable,

    /// A page does not match its hash in the table, so it was not copied, or
    /// the copy is wrong.
    PageMismatch,

    /// An upgrade has been requested and has not finished, so what it needs
    /// cannot be erased or replaced.
    UpgradeInProgress,

    /// An image is not one that can be trusted: it has no valid signature, its
    /// digest is wrong, or it cannot be read.
    NotAuthenticated,

    /// The metadata of an image has a command that is not supported, or that
    /// is not allowed at that point.
    CommandRefused,

    /// The metadata of an image refers to something outside of it.
    ImageBounds,

    /// The crypto library could not calculate something.
    ///
    /// Only the C implementation returns this, as the PSA Crypto API can fail.
    /// The crates that this one uses cannot. It is a failure of the platform,
    /// and says nothing about any image or about what is in flash, so nothing
    /// may be changed because of it.
    Crypto,

    /// The security counter of an image is too low. The image may be authentic, but
    /// it is older than what the rollback protection allows.
    TooOld,
}
