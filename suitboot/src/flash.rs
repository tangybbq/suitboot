// SPDX-License-Identifier: Apache-2.0

//! The interface to a flash device.

/// Why a flash operation failed.
///
/// Breaking one of the constraints described in [`Flash`] is a bug in the
/// caller, and has no error of its own. A device may fail with
/// [`Error::Device`], or panic.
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
}

/// A flash device.
///
/// The erase and write sizes are queried instead of being constants, so
/// that one build can work with different devices as trait objects.
///
/// These constraints apply to every device:
///
/// - The write size divides the erase size, or is equal to it. A part with
///   sectors of varying sizes is presented as uniform, with the size of its
///   largest sector.
/// - Writes are aligned to the write size, and erases to the erase size, in
///   both offset and length. Reads need no alignment.
/// - Every operation is within the device.
/// - A location is erased before it is written. Some devices allow the same
///   data to be written again without an erase, a limited number of times.
///   Different data is never allowed.
///
/// A write or erase that was interrupted leaves its whole range *unstable*.
/// It may read as anything, including the right data, and may read
/// differently after the next reset. It stays unstable until an erase of it
/// completes or, where the device allows it, until an interrupted write is
/// repeated with the same data and completes. After an interrupted erase,
/// only another erase is allowed.
pub trait Flash {
    /// The size of the device in bytes, a multiple of the erase size.
    fn size(&self) -> u32;

    /// The size in bytes of the unit that is erased.
    fn erase_size(&self) -> u32;

    /// The size in bytes of the smallest unit that can be written.
    fn write_size(&self) -> u32;

    /// The value of every byte after an erase.
    fn erased_value(&self) -> u8;

    /// Whether the part has ECC.
    ///
    /// With ECC, a unit that was written with the erased value is not the
    /// same as one that is erased, so blank pages are handled differently.
    fn has_ecc(&self) -> bool;

    /// Read data that the caller claims is stable.
    ///
    /// Use [`read_unstable`](Self::read_unstable) for anything that may have
    /// been interrupted while it was written or erased. If this fails, the
    /// contents of `buf` are unspecified.
    fn read(&self, offset: u32, buf: &mut [u8]) -> Result<(), Error>;

    /// Read data that may have been interrupted while it was written or
    /// erased.
    ///
    /// The caller accepts that the data may be wrong, that it may differ
    /// after the next reset, and that the read may fail with [`Error::Ecc`].
    /// There should be very few uses of this. If it fails, the contents of
    /// `buf` are unspecified.
    fn read_unstable(&self, offset: u32, buf: &mut [u8]) -> Result<(), Error>;

    /// Write `data`, returning once the write has completed.
    ///
    /// Recovery takes the start of one operation as evidence that the one
    /// before it completed, so an implementation must not buffer or reorder
    /// them.
    fn write(&mut self, offset: u32, data: &[u8]) -> Result<(), Error>;

    /// Erase `len` bytes, returning once the erase has completed.
    ///
    /// As with [`write`](Self::write), this must not be buffered or
    /// reordered.
    fn erase(&mut self, offset: u32, len: u32) -> Result<(), Error>;
}
