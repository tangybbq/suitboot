// SPDX-License-Identifier: Apache-2.0

//! The parameters of a simulated device.

use std::fmt;

/// The parameters of a simulated device, which are always valid together.
///
/// A device is *paged* if it writes a whole erase unit at a time, and
/// *sectored* if it can write less.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Params {
    size: u32,
    erase_size: u32,
    write_size: u32,
    erased_value: u8,
    ecc: bool,
    rewrite_limit: u32,
}

impl Params {
    /// A device with uniform sectors or pages.
    ///
    /// It has an erased value of `0xff` and no ECC. The rewrite limit is one
    /// if the device is sectored, and zero if it is paged. Real limits are
    /// rarely documented and cannot be tested, so these are what the design
    /// assumes.
    pub fn new(size: u32, erase_size: u32, write_size: u32) -> Result<Self, ParamsError> {
        if size == 0 || erase_size == 0 || write_size == 0 {
            return Err(ParamsError::Zero);
        }
        if !erase_size.is_multiple_of(write_size) {
            return Err(ParamsError::WriteSize);
        }
        if !size.is_multiple_of(erase_size) {
            return Err(ParamsError::Size);
        }
        Ok(Params {
            size,
            erase_size,
            write_size,
            erased_value: 0xff,
            ecc: false,
            rewrite_limit: if write_size == erase_size { 0 } else { 1 },
        })
    }

    /// A device whose sectors vary in size, given in order.
    ///
    /// It is presented as uniform, with the size of the largest sector as
    /// its erase size. That needs every multiple of this size to be a
    /// boundary between sectors, as erasing one unit would otherwise erase
    /// part of the next. The other parameters are as for [`Params::new`].
    pub fn from_sectors(sectors: &[u32], write_size: u32) -> Result<Self, ParamsError> {
        if write_size == 0 || sectors.is_empty() || sectors.contains(&0) {
            return Err(ParamsError::Zero);
        }
        if sectors.iter().any(|size| !size.is_multiple_of(write_size)) {
            return Err(ParamsError::WriteSize);
        }
        let largest = sectors.iter().copied().max().unwrap_or(0);

        // How much of the current erase unit the sectors so far have filled.
        let mut filled = 0;
        let mut size: u32 = 0;
        for &sector in sectors {
            if sector > largest - filled {
                return Err(ParamsError::Sectors);
            }
            filled = (filled + sector) % largest;
            size = size.checked_add(sector).ok_or(ParamsError::TooLarge)?;
        }
        if filled != 0 {
            return Err(ParamsError::Sectors);
        }
        Self::new(size, largest, write_size)
    }

    /// Change the value of erased bytes.
    pub fn with_erased_value(mut self, value: u8) -> Self {
        self.erased_value = value;
        self
    }

    /// Change whether the device has ECC. If it does, an interrupted write
    /// unit may fail to read.
    pub fn with_ecc(mut self, ecc: bool) -> Self {
        self.ecc = ecc;
        self
    }

    /// Change how many times a write unit may be written again, with the
    /// same data, after its first write following an erase.
    pub fn with_rewrite_limit(mut self, limit: u32) -> Self {
        self.rewrite_limit = limit;
        self
    }

    /// The size of the device in bytes.
    pub fn size(&self) -> u32 {
        self.size
    }

    /// The size in bytes of the unit that is erased.
    pub fn erase_size(&self) -> u32 {
        self.erase_size
    }

    /// The size in bytes of the unit that is written.
    pub fn write_size(&self) -> u32 {
        self.write_size
    }

    /// The value of erased bytes.
    pub fn erased_value(&self) -> u8 {
        self.erased_value
    }

    /// Whether the device has ECC.
    pub fn has_ecc(&self) -> bool {
        self.ecc
    }

    /// How many times a write unit may be written again without an erase.
    pub fn rewrite_limit(&self) -> u32 {
        self.rewrite_limit
    }
}

/// Why a set of parameters does not describe a device.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ParamsError {
    /// A size is zero, or there are no sectors.
    Zero,
    /// The write size does not divide the erase size, or that of a sector.
    WriteSize,
    /// The size is not a multiple of the erase size.
    Size,
    /// The sectors do not fit into units of the size of the largest one.
    Sectors,
    /// The size does not fit in 32 bits.
    TooLarge,
}

impl fmt::Display for ParamsError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            ParamsError::Zero => "a size is zero, or there are no sectors",
            ParamsError::WriteSize => "the write size does not divide the erase size",
            ParamsError::Size => "the size is not a multiple of the erase size",
            ParamsError::Sectors => "the sectors cannot be presented as uniform",
            ParamsError::TooLarge => "the size does not fit in 32 bits",
        })
    }
}

impl std::error::Error for ParamsError {}
