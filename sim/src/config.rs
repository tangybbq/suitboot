// SPDX-License-Identifier: Apache-2.0

//! The devices and slots that the tests cover.
//!
//! These are generic. Configurations named after real parts can be added
//! once their figures have been checked.

use std::fmt;
use std::ops::Range;

use simflash::Params;
use suitboot::layout::Slot;

use crate::implementation::{Trailer, Trailers};

const KB: u32 = 1024;

/// The two slots, before anything has validated them.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Slots {
    primary: Slot,
    upgrade: Slot,
}

impl Slots {
    /// A pair of slots.
    pub fn new(primary: Slot, upgrade: Slot) -> Self {
        Slots { primary, upgrade }
    }

    /// The slot that images run from.
    pub fn primary(&self) -> Slot {
        self.primary
    }

    /// The slot that new images are put in.
    pub fn upgrade(&self) -> Slot {
        self.upgrade
    }
}

/// A set of devices, and where the slots are in them.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Config {
    name: String,
    devices: Vec<Params>,
    slots: Slots,
}

impl Config {
    /// A configuration, which need not be a valid one.
    pub fn new(name: impl Into<String>, devices: Vec<Params>, slots: Slots) -> Self {
        Config {
            name: name.into(),
            devices,
            slots,
        }
    }

    /// One device that has only the two slots, given their sizes in pages.
    pub fn single(name: &str, page_size: u32, write_size: u32, primary: u32, upgrade: u32) -> Self {
        let params = Params::new((primary + upgrade) * page_size, page_size, write_size)
            .expect("the parameters should be valid");
        let slots = Slots::new(
            Slot::new(0, 0, primary * page_size),
            Slot::new(0, primary * page_size, upgrade * page_size),
        );
        Self::new(name, vec![params], slots)
    }

    /// Two devices, with one slot filling each.
    pub fn pair(name: &str, primary: Params, upgrade: Params) -> Self {
        let slots = Slots::new(
            Slot::new(0, 0, primary.size()),
            Slot::new(1, 0, upgrade.size()),
        );
        Self::new(name, vec![primary, upgrade], slots)
    }

    /// Sectored flash with tiny pages, so that it is cheap to explore. The
    /// trailer does not get any smaller, so it needs many of them.
    pub fn tiny_sectored() -> Self {
        Self::single("tiny sectored", 32, 8, 4, 14)
    }

    /// Paged flash with tiny pages, so that it is cheap to explore.
    pub fn tiny_paged() -> Self {
        Self::single("tiny paged", 16, 16, 4, 13)
    }

    /// Sectored flash with tiny pages, and the fewest of them that have room
    /// for an image of `count` pages, which is one or two. The last page of the
    /// image is limited, as it shares a page of the upgrade slot with the
    /// trailer.
    pub fn tiny_shared(count: u32) -> Self {
        Self::single("tiny shared", 32, 8, count, count + 9)
    }

    /// The same, but the primary slot has a larger write size, and a different
    /// erased value.
    pub fn tiny_shared_pair(count: u32) -> Self {
        Self::pair(
            "tiny shared, two devices",
            params(count * 32, 32, 16).with_erased_value(0),
            params((count + 9) * 32, 32, 8),
        )
    }

    /// Sectored flash where the images have one page, and the copy of that page
    /// takes several writes before the table in the same sector.
    pub fn shared_in_pieces() -> Self {
        Self::single("shared 1 KB", KB, 8, 1, 2)
    }

    /// Two devices with different erase sizes, which is not supported.
    pub fn mismatched() -> Self {
        Self::pair(
            "two devices, 32 KB and 4 KB",
            params(128 * KB, 32 * KB, 8),
            params(128 * KB, 4 * KB, 1),
        )
    }

    /// Every valid configuration: each arrangement of devices, with each
    /// combination of erased value and ECC.
    pub fn all() -> Vec<Self> {
        let mut all = Vec::new();
        for config in Self::arrangements() {
            for (erased, ecc) in [(0xff, false), (0xff, true), (0, false), (0, true)] {
                let config = config.clone().with(erased, ecc);
                // Without any erase, only the ECC makes a difference.
                if !all.contains(&config) {
                    all.push(config);
                }
            }
        }
        // The slots need not agree on the erased value either.
        for (name, page_size, pages) in [("tiny ", 32, 13), ("", 4 * KB, 6)] {
            let params = |value| params(pages * page_size, page_size, 8).with_erased_value(value);
            all.push(Self::pair(
                &format!("{name}two devices, erased 0x00 and 0xff"),
                params(0),
                params(0xff),
            ));
        }
        all
    }

    fn arrangements() -> Vec<Self> {
        let mut list = vec![Self::tiny_sectored(), Self::tiny_paged()];
        for (name, page_size, pages) in [("tiny ", 32, 13), ("", 4 * KB, 6)] {
            let size = pages * page_size;
            let erased = params(size, page_size, 8);
            let no_erase =
                Params::without_erase(size, page_size, 4).expect("the parameters should be valid");
            let name = |rest: &str| format!("{name}{rest}");
            list.extend([
                Self::pair(&name("no erase"), no_erase.clone(), no_erase.clone()),
                Self::pair(
                    &name("no erase, then erase"),
                    no_erase.clone(),
                    erased.clone(),
                ),
                Self::pair(&name("erase, then no erase"), erased, no_erase),
            ]);
        }
        for write_size in [1, 2, 4, 8, 16, 32] {
            let name = format!("uniform 4 KB, write {write_size}");
            list.push(Self::single(&name, 4 * KB, write_size, 6, 6));
        }

        // The sectors are 4 of 16 KB, one of 64 KB, and the rest 128 KB.
        let mut sectors = vec![16 * KB; 4];
        sectors.push(64 * KB);
        sectors.extend([128 * KB; 7]);
        let mixed = Params::from_sectors(&sectors, 4).expect("the sectors should be valid");
        list.push(Self::new(
            "mixed sectors up to 128 KB",
            vec![mixed],
            Slots::new(Slot::new(0, 0, 512 * KB), Slot::new(0, 512 * KB, 512 * KB)),
        ));

        for write_size in [8, 32] {
            // The fewest sectors that work, for images of less than one sector,
            // and then of less than two.
            let name = format!("three 128 KB sectors, write {write_size}");
            list.push(Self::single(&name, 128 * KB, write_size, 1, 2));
            let name = format!("five 128 KB sectors, write {write_size}");
            list.push(Self::single(&name, 128 * KB, write_size, 2, 3));
        }

        list.push(Self::pair(
            "two devices, 4 KB",
            params(24 * KB, 4 * KB, 8),
            params(24 * KB, 4 * KB, 1),
        ));
        // The same parts as `mismatched`, with the second one presented as
        // having the larger erase size.
        list.push(Self::pair(
            "two devices, 32 KB and 4 KB as 32 KB",
            params(128 * KB, 32 * KB, 8),
            params(128 * KB, 32 * KB, 1),
        ));
        list.push(Self::pair(
            "two devices, sectored and paged",
            params(24 * KB, 4 * KB, 8),
            params(32 * KB, 4 * KB, 4 * KB),
        ));

        list.push(Self::single("larger primary slot", 4 * KB, 8, 8, 5));
        list.push(Self::single("larger upgrade slot", 4 * KB, 8, 5, 8));
        list.push(Self::single("paged 512", 512, 512, 12, 14));
        list
    }

    /// Set the ECC of every device, and the erased value of those that have
    /// one.
    fn with(mut self, erased: u8, ecc: bool) -> Self {
        for params in &mut self.devices {
            *params = params.clone().with_ecc(ecc);
            if params.erased_value().is_some() {
                *params = params.clone().with_erased_value(erased);
            }
        }
        self
    }

    /// The same, but every device has ECC.
    pub fn with_ecc(mut self) -> Self {
        for params in &mut self.devices {
            *params = params.clone().with_ecc(true);
        }
        self
    }

    /// The same, but erased flash cannot be read, on every device that has to be
    /// erased. These have ECC.
    pub fn with_unreadable_erased(mut self) -> Self {
        for index in 0..self.devices.len() {
            self = self.with_unreadable_erased_on(index);
        }
        self
    }

    /// The same, but only on one device.
    pub fn with_unreadable_erased_on(mut self, device: usize) -> Self {
        let params = &mut self.devices[device];
        if params.erased_value().is_some() {
            *params = params.clone().with_unreadable_erased();
        }
        self
    }

    /// The parameters of each device.
    pub fn devices(&self) -> &[Params] {
        &self.devices
    }

    /// Where the slots are.
    pub fn slots(&self) -> &Slots {
        &self.slots
    }

    /// The device that the primary slot is in.
    fn primary_device(&self) -> &Params {
        &self.devices[self.slots.primary.device()]
    }

    /// The erase size of the slots, which must be the same for both.
    pub fn page_size(&self) -> u32 {
        self.primary_device().erase_size()
    }

    /// Whether the trailer shares its pages with other data.
    pub fn is_sectored(&self) -> bool {
        let device = &self.devices[self.slots.upgrade.device()];
        device.erased_value().is_some() && device.write_size() < device.erase_size()
    }

    /// What to fill the blank pages of an image with: the erased value of the
    /// primary slot, or else of the upgrade slot. If neither is erased, no page
    /// is special, and any value will do.
    pub fn blank_value(&self) -> u8 {
        let upgrade_device = &self.devices[self.slots.upgrade.device()];
        self.primary_device()
            .erased_value()
            .or(upgrade_device.erased_value())
            .unwrap_or(0xa5)
    }

    /// The same for the upgrade slot, which only differs if the slots have
    /// different erased values.
    pub fn upgrade_blank_value(&self) -> u8 {
        self.devices[self.slots.upgrade.device()]
            .erased_value()
            .unwrap_or(self.blank_value())
    }

    /// Where a swap is prepared in the pages that also have the marks, as a range of
    /// the device of the upgrade slot. `trailer` is where the trailer starts in the
    /// slot. This is empty if the marks have pages of their own.
    pub fn preparation_space(&self, trailer: u32) -> Range<u32> {
        let slot = self.slots.upgrade;
        let device = &self.devices[slot.device()];
        let page_size = self.page_size();
        if device.erased_value().is_none() || device.write_size() == page_size {
            return 0..0;
        }
        // There are two units for each of the seven marks, at the very end.
        let marks = 14 * 16u32.next_multiple_of(device.write_size());
        let start = trailer - trailer % page_size;
        slot.offset() + start..slot.offset() + slot.size() - marks
    }

    /// The size in bytes of the largest image that can be swapped, or zero if
    /// there is no room for one.
    pub fn largest_image(&self, trailers: &Trailers) -> u32 {
        let page_size = self.page_size();
        let room = |slot: Slot, trailer: Trailer| {
            let pages = (slot.size() / page_size).saturating_sub(trailer.pages);
            pages * page_size + trailer.image_end.unwrap_or(0)
        };
        let primary = room(self.slots.primary, trailers.primary);
        // The swap needs a page after the new image, for the end of the old one.
        let upgrade = room(self.slots.upgrade, trailers.upgrade).saturating_sub(page_size);
        primary.min(upgrade)
    }
}

fn params(size: u32, erase_size: u32, write_size: u32) -> Params {
    Params::new(size, erase_size, write_size).expect("the parameters should be valid")
}

impl fmt::Display for Config {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}", self.name)?;
        for (index, device) in self.devices.iter().enumerate() {
            write!(
                f,
                "; device {index}: size {:#x}, erase {}, write {}, erased value {:x?}{}, {}ECC, \
                 rewrite limit {:?}",
                device.size(),
                device.erase_size(),
                device.write_size(),
                device.erased_value(),
                if device.can_read_erased() {
                    ""
                } else {
                    " that cannot be read"
                },
                if device.has_ecc() { "" } else { "no " },
                device.rewrite_limit(),
            )?;
        }
        for (name, slot) in [
            ("primary", self.slots.primary),
            ("upgrade", self.slots.upgrade),
        ] {
            write!(
                f,
                "; {name}: device {}, offset {:#x}, size {:#x}",
                slot.device(),
                slot.offset(),
                slot.size()
            )?;
        }
        Ok(())
    }
}
