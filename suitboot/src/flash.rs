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
///   both offset and length. So is a check for erased flash, to the write size.
///   Reads need no alignment.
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

    /// Whether erased flash can be read, which then gives the erased value.
    ///
    /// Only a device with ECC can say that it cannot. Reading any range with an
    /// erased unit in it then fails with [`Error::Ecc`], in both of the read
    /// operations. A unit that the erased value was written to can still be read,
    /// and [`looks_erased`](Self::looks_erased) has to tell the two apart.
    ///
    /// This is true if the device needs no erase, as none of it is ever erased.
    fn can_read_erased(&self) -> bool;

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

    /// Check whether a range looks erased, so that it could be written.
    ///
    /// Both `offset` and `len` are aligned to the write size, and `len` is not
    /// zero. The device has to have an erased value. If it needs no erase, there is
    /// nothing to look for, and this is never called.
    ///
    /// The result is only true if all of the range looks erased. What cannot be
    /// read, and is not erased either, gives false and not [`Error::Ecc`]. Any
    /// error is a failure of the device, and says nothing about the range.
    ///
    /// **This does not show that an erase completed**, or that nothing was written.
    /// The range may be unstable, as for [`read_unstable`](Self::read_unstable).
    /// After an interrupted erase or write, the result can be either, and it can
    /// differ after the next reset. It can also disagree with what a read gives:
    /// something that looks erased may still read as data, and something that does
    /// not may read as the erased value, or fail to.
    ///
    /// If the erased value was written to a unit, and that completed, this may only
    /// be true if [erased flash can be read](Self::can_read_erased).
    ///
    /// This compares the range with the erased value, a few bytes at a time. That
    /// is all that is needed if erased flash can be read, though a device may have a
    /// faster way. If it cannot be read, the driver has to replace this, and until
    /// then it fails with [`Error::Device`].
    fn looks_erased(&self, offset: u32, len: u32) -> Result<bool, Error> {
        let Some(erased) = self.erased_value().filter(|_| self.can_read_erased()) else {
            return Err(Error::Device);
        };
        let mut buf = [0; 32];
        let mut done = 0;
        while done < len {
            let piece = &mut buf[..(len - done).min(32) as usize];
            match self.read_unstable(offset + done, piece) {
                Err(Error::Ecc) => return Ok(false),
                result => result?,
            }
            if piece.iter().any(|&byte| byte != erased) {
                return Ok(false);
            }
            done += piece.len() as u32;
        }
        Ok(true)
    }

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
