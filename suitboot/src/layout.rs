// SPDX-License-Identifier: Apache-2.0

//! Where the two slots are.

use crate::error::Error;
use crate::flash::Flash;

/// A range of one device that holds an image and, in the upgrade slot, a
/// trailer.
///
/// This is only a description. A [`Layout`] checks it against the devices.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Slot {
    device: usize,
    offset: u32,
    size: u32,
}

impl Slot {
    /// The `size` bytes at `offset` in a device, which is given by its
    /// position in the list of devices.
    pub fn new(device: usize, offset: u32, size: u32) -> Self {
        Slot {
            device,
            offset,
            size,
        }
    }

    /// The position of the device in the list of devices.
    pub fn device(&self) -> usize {
        self.device
    }

    /// Where the slot starts in its device.
    pub fn offset(&self) -> u32 {
        self.offset
    }

    /// The size of the slot in bytes.
    pub fn size(&self) -> u32 {
        self.size
    }

    /// Check the slot against the devices, and return the one it is in.
    fn check<'a>(&self, devices: &'a [&mut dyn Flash]) -> Result<&'a dyn Flash, Error> {
        let device = devices.get(self.device).ok_or(Error::UnknownDevice)?;
        let page_size = device.erase_size();
        if self.size == 0
            || !self.offset.is_multiple_of(page_size)
            || !self.size.is_multiple_of(page_size)
        {
            return Err(Error::SlotAlignment);
        }
        // Written so that it cannot overflow.
        if self.offset > device.size() || self.size > device.size() - self.offset {
            return Err(Error::SlotBounds);
        }
        Ok(&**device)
    }

    fn overlaps(&self, other: &Slot) -> bool {
        // The ends are within the devices, so they cannot overflow.
        self.device == other.device
            && self.offset < other.offset + other.size
            && other.offset < self.offset + self.size
    }
}

/// The primary and upgrade slots, which are always valid together.
///
/// Both slots are within their devices, are made up of whole pages of the
/// same size, and do not overlap. The slots may differ in size, and the
/// devices in write size.
///
/// This records what it needs to know about the devices, so it has to be
/// used with the same list of devices that it was created from.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Layout {
    primary: Slot,
    upgrade: Slot,
    page_size: u32,
    primary_write_size: u32,
    upgrade_write_size: u32,
    upgrade_needs_erase: bool,
}

impl Layout {
    /// Check two slots against the devices that hold them.
    pub fn new(devices: &[&mut dyn Flash], primary: Slot, upgrade: Slot) -> Result<Self, Error> {
        let primary_device = primary.check(devices)?;
        let upgrade_device = upgrade.check(devices)?;
        if primary_device.erase_size() != upgrade_device.erase_size() {
            return Err(Error::EraseSizeMismatch);
        }
        if primary.overlaps(&upgrade) {
            return Err(Error::SlotOverlap);
        }
        Ok(Layout {
            primary,
            upgrade,
            page_size: primary_device.erase_size(),
            primary_write_size: primary_device.write_size(),
            upgrade_write_size: upgrade_device.write_size(),
            upgrade_needs_erase: upgrade_device.erased_value().is_some(),
        })
    }

    /// The slot that images run from.
    pub fn primary(&self) -> &Slot {
        &self.primary
    }

    /// The slot that new images are put in.
    pub fn upgrade(&self) -> &Slot {
        &self.upgrade
    }

    /// The size in bytes of the unit that is erased and copied.
    pub fn page_size(&self) -> u32 {
        self.page_size
    }

    /// The write size of the device with the primary slot.
    pub fn primary_write_size(&self) -> u32 {
        self.primary_write_size
    }

    /// The write size of the device with the upgrade slot.
    pub fn upgrade_write_size(&self) -> u32 {
        self.upgrade_write_size
    }

    /// Whether the device with the upgrade slot needs to be erased.
    pub fn upgrade_needs_erase(&self) -> bool {
        self.upgrade_needs_erase
    }
}
