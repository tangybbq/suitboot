// SPDX-License-Identifier: Apache-2.0

//! Flash that holds nothing, which is what the table and the marks need
//! before they are written.

use crate::error::Error;
use crate::flash::Flash;

/// What every byte of blank flash has.
///
/// Memory that needs no erase has no such value, so this gives it one. A table
/// starts with its version and a mark with its state, and neither is ever zero.
fn value(flash: &dyn Flash) -> u8 {
    flash.erased_value().unwrap_or(0)
}

/// Whether data is the same as blank flash.
pub(crate) fn is_value(flash: &dyn Flash, data: &[u8]) -> bool {
    data.iter().all(|&byte| byte == value(flash))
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

/// Whether flash looks blank. What cannot be read is not.
///
/// As with [`check`], this does not show that it is stable.
pub(crate) fn is_blank(
    flash: &dyn Flash,
    offset: u32,
    size: u32,
    buf: &mut [u8],
) -> Result<bool, Error> {
    match check(flash, offset, size, buf) {
        Ok(()) => Ok(true),
        Err(Error::NotErased) => Ok(false),
        Err(error) => Err(error),
    }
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
    let mut done = 0;
    while done < size {
        let len = buf.len().min((size - done) as usize);
        let piece = &mut buf[..len];
        // The caller may be wrong about this being stable.
        flash
            .read_unstable(offset + done, piece)
            .map_err(|error| match error {
                Error::Ecc => Error::NotErased,
                error => error,
            })?;
        if !is_value(flash, piece) {
            return Err(Error::NotErased);
        }
        done += len as u32;
    }
    Ok(())
}
