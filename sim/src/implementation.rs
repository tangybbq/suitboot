// SPDX-License-Identifier: Apache-2.0

//! What an implementation under test provides.

use suitboot::flash::{Error, Flash};
use suitboot::layout::Layout;
use suitboot::{application, boot, trailer};

use crate::config::Slots;

/// An implementation under test.
///
/// Each operation is given the slots as they are described, and the
/// implementation validates them itself. That way both are tested.
pub trait Implementation {
    /// What to call it in messages.
    fn name(&self) -> &'static str;

    /// Ask how much of each slot the trailer takes. This fails if there is no
    /// room for any image.
    fn trailers(&self, devices: &mut [&mut dyn Flash], slots: &Slots) -> Result<Trailers, Error>;

    /// Run the bootloader.
    fn boot(&self, devices: &mut [&mut dyn Flash], slots: &Slots) -> Result<(), Error>;

    /// Request an upgrade, as the application.
    fn request(&self, devices: &mut [&mut dyn Flash], slots: &Slots) -> Result<(), Error>;

    /// Confirm the running image, as the application.
    fn confirm(&self, devices: &mut [&mut dyn Flash], slots: &Slots) -> Result<(), Error>;

    /// Clean up after an upgrade, as the application.
    fn clean_up(&self, devices: &mut [&mut dyn Flash], slots: &Slots) -> Result<(), Error>;
}

/// The space that the trailer takes in one slot, which is all that the tests
/// may know about it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Trailer {
    /// How many pages it takes, at the end of the slot. This is zero if the
    /// slot has no trailer.
    pub pages: u32,
    /// Where image data has to end in the earliest of those pages, as an
    /// offset in it, if that page can hold any.
    pub image_end: Option<u32>,
}

/// The space that the trailers take in both slots.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Trailers {
    /// The one in the primary slot.
    pub primary: Trailer,
    /// The one in the upgrade slot.
    pub upgrade: Trailer,
}

/// The implementation in Rust.
#[derive(Clone, Copy, Debug)]
pub struct RustCode;

impl RustCode {
    fn layout(devices: &[&mut dyn Flash], slots: &Slots) -> Result<Layout, Error> {
        Layout::new(devices, slots.primary(), slots.upgrade())
    }
}

impl Implementation for RustCode {
    fn name(&self) -> &'static str {
        "Rust"
    }

    fn trailers(&self, devices: &mut [&mut dyn Flash], slots: &Slots) -> Result<Trailers, Error> {
        let trailers = trailer::Trailers::new(&Self::layout(devices, slots)?)?;
        let convert = |trailer: &trailer::Trailer| Trailer {
            pages: trailer.pages(),
            image_end: trailer.image_end(),
        };
        Ok(Trailers {
            primary: convert(trailers.primary()),
            upgrade: convert(trailers.upgrade()),
        })
    }

    fn boot(&self, devices: &mut [&mut dyn Flash], slots: &Slots) -> Result<(), Error> {
        let layout = Self::layout(devices, slots)?;
        boot::boot(devices, &layout)
    }

    fn request(&self, devices: &mut [&mut dyn Flash], slots: &Slots) -> Result<(), Error> {
        let layout = Self::layout(devices, slots)?;
        application::request(devices, &layout)
    }

    fn confirm(&self, devices: &mut [&mut dyn Flash], slots: &Slots) -> Result<(), Error> {
        let layout = Self::layout(devices, slots)?;
        application::confirm(devices, &layout)
    }

    fn clean_up(&self, devices: &mut [&mut dyn Flash], slots: &Slots) -> Result<(), Error> {
        let layout = Self::layout(devices, slots)?;
        application::clean_up(devices, &layout)
    }
}
