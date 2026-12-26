// SPDX-License-Identifier: Apache-2.0

//! What an implementation under test provides.

use std::fmt;

use suitboot::boot::{self, Start};
use suitboot::buffer::Buffer;
use suitboot::flash::{Error, Flash};
use suitboot::front_end::TrustAnchor;
use suitboot::layout::Layout;
use suitboot::swap::{self, Direction};
use suitboot::table::{self, Table};
#[cfg(feature = "front-end-test")]
use suitboot::unchecked;
use suitboot::{application, trailer};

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

    /// The size of the smallest buffer that the operations below that take one
    /// can use.
    fn minimum_buffer(&self, devices: &mut [&mut dyn Flash], slots: &Slots) -> Result<u32, Error>;

    /// Write the hash table for the images in the slots, where the larger one
    /// has `count` pages, as the application.
    ///
    /// If the earliest page of the trailer can hold image data, or a page of
    /// it holds more than the table, the pages of the trailer have to be
    /// erased first. As the tests cannot tell, they always do that.
    fn write_table(
        &self,
        devices: &mut [&mut dyn Flash],
        slots: &Slots,
        count: u32,
        buffer: &mut [u8],
    ) -> Result<(), Error>;

    /// Check the hash table, as the bootloader, and give its number of pages.
    fn check_table(
        &self,
        devices: &mut [&mut dyn Flash],
        slots: &Slots,
        buffer: &mut [u8],
    ) -> Result<u32, Error>;

    /// Check the hash table, and then start or resume a swap, as the
    /// bootloader.
    fn swap(
        &self,
        devices: &mut [&mut dyn Flash],
        slots: &Slots,
        direction: Direction,
        buffer: &mut [u8],
    ) -> Result<(), Error>;

    /// Whether it authenticates images. If not, it does what the marks ask for
    /// whatever the images are, and cannot say what to start.
    fn authenticates(&self) -> bool;

    /// Run the bootloader. If it [authenticates](Self::authenticates) images,
    /// this accepts those in `accepted`, and gives where to start the one in
    /// the primary slot.
    fn boot(
        &self,
        devices: &mut [&mut dyn Flash],
        slots: &Slots,
        accepted: &[TrustAnchor],
        buffer: &mut [u8],
    ) -> Result<Option<Start>, Error>;

    /// Request an upgrade, as the application, where the larger image has
    /// `count` pages. `clean_up` has to have completed before the new image was
    /// written.
    fn request(
        &self,
        devices: &mut [&mut dyn Flash],
        slots: &Slots,
        count: u32,
        buffer: &mut [u8],
    ) -> Result<(), Error>;

    /// Confirm the running image, as the application.
    fn confirm(
        &self,
        devices: &mut [&mut dyn Flash],
        slots: &Slots,
        buffer: &mut [u8],
    ) -> Result<(), Error>;

    /// Prepare for a new image, as the application. This erases every page of
    /// the trailer if the earliest can hold image data.
    fn clean_up(
        &self,
        devices: &mut [&mut dyn Flash],
        slots: &Slots,
        buffer: &mut [u8],
    ) -> Result<(), Error>;
}

/// This is only the name, for the report of a failure.
impl fmt::Debug for dyn Implementation {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.name())
    }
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

/// The parts of the implementation in Rust that there are in C as well, to
/// compare the two. Only the bootloader differs, which does not authenticate
/// anything.
#[cfg(feature = "front-end-test")]
#[derive(Clone, Copy, Debug)]
pub struct UncheckedRustCode;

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

    fn minimum_buffer(&self, devices: &mut [&mut dyn Flash], slots: &Slots) -> Result<u32, Error> {
        Ok(Buffer::minimum_size(&Self::layout(devices, slots)?))
    }

    fn write_table(
        &self,
        devices: &mut [&mut dyn Flash],
        slots: &Slots,
        count: u32,
        buffer: &mut [u8],
    ) -> Result<(), Error> {
        let layout = Self::layout(devices, slots)?;
        let mut buffer = Buffer::new(&layout, buffer)?;
        table::write(devices, &layout, count, &mut buffer)
    }

    fn check_table(
        &self,
        devices: &mut [&mut dyn Flash],
        slots: &Slots,
        buffer: &mut [u8],
    ) -> Result<u32, Error> {
        let layout = Self::layout(devices, slots)?;
        let mut buffer = Buffer::new(&layout, buffer)?;
        let table = Table::open(devices, &layout, &mut buffer)?;
        Ok(table.count())
    }

    fn swap(
        &self,
        devices: &mut [&mut dyn Flash],
        slots: &Slots,
        direction: Direction,
        buffer: &mut [u8],
    ) -> Result<(), Error> {
        let layout = Self::layout(devices, slots)?;
        let mut buffer = Buffer::new(&layout, buffer)?;
        let table = Table::open(devices, &layout, &mut buffer)?;
        swap::swap(devices, &table, direction, &mut buffer)
    }

    fn authenticates(&self) -> bool {
        true
    }

    fn boot(
        &self,
        devices: &mut [&mut dyn Flash],
        slots: &Slots,
        accepted: &[TrustAnchor],
        buffer: &mut [u8],
    ) -> Result<Option<Start>, Error> {
        let layout = Self::layout(devices, slots)?;
        let mut buffer = Buffer::new(&layout, buffer)?;
        boot::boot(devices, &layout, accepted, &mut buffer).map(Some)
    }

    fn request(
        &self,
        devices: &mut [&mut dyn Flash],
        slots: &Slots,
        count: u32,
        buffer: &mut [u8],
    ) -> Result<(), Error> {
        let layout = Self::layout(devices, slots)?;
        let mut buffer = Buffer::new(&layout, buffer)?;
        application::request(devices, &layout, count, &mut buffer)
    }

    fn confirm(
        &self,
        devices: &mut [&mut dyn Flash],
        slots: &Slots,
        buffer: &mut [u8],
    ) -> Result<(), Error> {
        let layout = Self::layout(devices, slots)?;
        let mut buffer = Buffer::new(&layout, buffer)?;
        application::confirm(devices, &layout, &mut buffer)
    }

    fn clean_up(
        &self,
        devices: &mut [&mut dyn Flash],
        slots: &Slots,
        buffer: &mut [u8],
    ) -> Result<(), Error> {
        let layout = Self::layout(devices, slots)?;
        let mut buffer = Buffer::new(&layout, buffer)?;
        application::clean_up(devices, &layout, &mut buffer)
    }
}

#[cfg(feature = "front-end-test")]
impl Implementation for UncheckedRustCode {
    fn name(&self) -> &'static str {
        "unchecked Rust"
    }

    fn authenticates(&self) -> bool {
        false
    }

    fn boot(
        &self,
        devices: &mut [&mut dyn Flash],
        slots: &Slots,
        _accepted: &[TrustAnchor],
        buffer: &mut [u8],
    ) -> Result<Option<Start>, Error> {
        let layout = RustCode::layout(devices, slots)?;
        let mut buffer = Buffer::new(&layout, buffer)?;
        unchecked::boot(devices, &layout, &mut buffer).map(|()| None)
    }

    // Everything else is the same.

    fn trailers(&self, devices: &mut [&mut dyn Flash], slots: &Slots) -> Result<Trailers, Error> {
        RustCode.trailers(devices, slots)
    }

    fn minimum_buffer(&self, devices: &mut [&mut dyn Flash], slots: &Slots) -> Result<u32, Error> {
        RustCode.minimum_buffer(devices, slots)
    }

    fn write_table(
        &self,
        devices: &mut [&mut dyn Flash],
        slots: &Slots,
        count: u32,
        buffer: &mut [u8],
    ) -> Result<(), Error> {
        RustCode.write_table(devices, slots, count, buffer)
    }

    fn check_table(
        &self,
        devices: &mut [&mut dyn Flash],
        slots: &Slots,
        buffer: &mut [u8],
    ) -> Result<u32, Error> {
        RustCode.check_table(devices, slots, buffer)
    }

    fn swap(
        &self,
        devices: &mut [&mut dyn Flash],
        slots: &Slots,
        direction: Direction,
        buffer: &mut [u8],
    ) -> Result<(), Error> {
        RustCode.swap(devices, slots, direction, buffer)
    }

    fn request(
        &self,
        devices: &mut [&mut dyn Flash],
        slots: &Slots,
        count: u32,
        buffer: &mut [u8],
    ) -> Result<(), Error> {
        RustCode.request(devices, slots, count, buffer)
    }

    fn confirm(
        &self,
        devices: &mut [&mut dyn Flash],
        slots: &Slots,
        buffer: &mut [u8],
    ) -> Result<(), Error> {
        RustCode.confirm(devices, slots, buffer)
    }

    fn clean_up(
        &self,
        devices: &mut [&mut dyn Flash],
        slots: &Slots,
        buffer: &mut [u8],
    ) -> Result<(), Error> {
        RustCode.clean_up(devices, slots, buffer)
    }
}
