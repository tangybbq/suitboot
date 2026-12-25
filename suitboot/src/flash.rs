// SPDX-License-Identifier: Apache-2.0

//! The interface to a flash device.

pub use crate::error::Error;

/// A flash device.
///
/// The erase and write sizes are queried instead of being constants, so
/// that one build can work with different devices as trait objects.
///
/// These constraints apply to every device. Breaking one is a bug in the
/// caller, and has no error of its own. A device may fail with
/// [`Error::Device`], or panic.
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
/// Some memory, such as MRAM and RRAM, needs no erase, which is shown by
/// [`erased_value`](Self::erased_value). Its erase size is only the unit that
/// it is managed in. The last constraint does not apply: any data can be
/// written over any other, any number of times.
///
/// A write or erase that was interrupted leaves its whole range *unstable*.
/// It may read as anything, including the right data, and may read
/// differently after the next reset. It stays unstable until an erase of it
/// completes or, where the device allows it, until an interrupted write is
/// repeated with the same data and completes. After an interrupted erase,
/// only another erase is allowed. On memory that needs no erase, any write that
/// completes makes its range stable, and an erase does not.
pub trait Flash {
    /// The size of the device in bytes, a multiple of the erase size.
    fn size(&self) -> u32;

    /// The size in bytes of the unit that is erased.
    fn erase_size(&self) -> u32;

    /// The size in bytes of the smallest unit that can be written.
    fn write_size(&self) -> u32;

    /// The value of every byte after an erase, or `None` if the device needs
    /// no erase. In that case, erasing it does nothing, and there is no such
    /// thing as a blank page.
    fn erased_value(&self) -> Option<u8>;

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

    /// Erase `len` bytes, returning once the erase has completed. This does
    /// nothing if the device needs no erase, but has the same constraints.
    ///
    /// As with [`write`](Self::write), this must not be buffered or
    /// reordered.
    fn erase(&mut self, offset: u32, len: u32) -> Result<(), Error>;
}
