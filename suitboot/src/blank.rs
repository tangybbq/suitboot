// SPDX-License-Identifier: Apache-2.0

//! Flash that holds nothing, which is what the table and the marks need
//! before they are written.

use crate::error::Error;
use crate::flash::Flash;

/// What every byte of blank flash has.
///
/// Memory that needs no erase has no such value, so this gives it one. A table
/// starts with its version and a mark with its state, and neither is ever zero.
///
/// It is also what a write is padded with, where an image or the table ends within
/// a write unit.
pub(crate) fn value(flash: &dyn Flash) -> u8 {
    flash.erased_value().unwrap_or(0)
}

/// Make whole pages blank, whatever they hold.
///
/// `buf` has to be a multiple of the write size.
pub(crate) fn wipe(
    flash: &mut dyn Flash,
    offset: u32,
    size: u32,
    buf: &mut [u8],
) -> Result<(), Error> {
    if flash.erased_value().is_some() {
        return flash.erase(offset, size);
    }
    // An erase would do nothing, and leave what is there.
    buf.fill(value(flash));
    let mut done = 0;
    while done < size {
        let len = buf.len().min((size - done) as usize);
        flash.write(offset + done, &buf[..len])?;
        done += len as u32;
    }
    Ok(())
}

/// Whether data for a space that was blank is left out, and not written.
///
/// Nothing would show later whether it had been written. That does not apply if
/// erased flash cannot be read. The data then has to be written to be read again,
/// and the check for erased flash shows that it was.
pub(crate) fn is_left_out(flash: &dyn Flash, data: &[u8]) -> bool {
    flash.can_read_erased() && data.iter().all(|&byte| byte == value(flash))
}

/// Whether flash looks blank. What cannot be read is not, unless it is erased.
///
/// The range is in whole write units. As with [`check`], this does not show that
/// it is stable.
pub(crate) fn is_blank(
    flash: &dyn Flash,
    offset: u32,
    size: u32,
    buf: &mut [u8],
) -> Result<bool, Error> {
    if size == 0 {
        return Ok(true);
    }
    if flash.erased_value().is_some() {
        // A read may fail for flash that is erased, so it cannot show this.
        return flash.looks_erased(offset, size);
    }
    let mut done = 0;
    while done < size {
        let len = buf.len().min((size - done) as usize);
        let piece = &mut buf[..len];
        // The caller may be wrong about this being stable.
        match flash.read_unstable(offset + done, piece) {
            Err(Error::Ecc) => return Ok(false),
            result => result?,
        }
        if piece.iter().any(|&byte| byte != value(flash)) {
            return Ok(false);
        }
        done += len as u32;
    }
    Ok(true)
}

/// Check that flash looks blank, and fail with [`Error::NotErased`] if not.
///
/// This does not show that it is stable, as an erase may have been
/// interrupted.
pub(crate) fn check(
    flash: &dyn Flash,
    offset: u32,
    size: u32,
    buf: &mut [u8],
) -> Result<(), Error> {
    if is_blank(flash, offset, size, buf)? {
        Ok(())
    } else {
        Err(Error::NotErased)
    }
}
