// SPDX-License-Identifier: Apache-2.0

//! What an image is accepted by, and where one starts.
//!
//! Each implementation has types of its own for these, whose fields are
//! private. The tests use the ones here, which are converted.

#[cfg(feature = "front-end-test")]
use suitboot::digest::Digest;
use suitboot::flash::Error;
use suitboot::{boot, front_end};

/// An image to accept.
#[cfg(feature = "front-end-test")]
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TrustAnchor {
    /// The digest of all of it.
    pub digest: Digest,
    /// Its size in bytes.
    pub size: u32,
    /// Where it says that it starts.
    pub start: u32,
    /// Its security counter, or how reading that fails.
    pub counter: Result<u64, Error>,
}

#[cfg(feature = "front-end-test")]
impl TrustAnchor {
    pub(crate) fn to_rust(&self) -> front_end::TrustAnchor {
        let anchor = front_end::TrustAnchor::new(self.digest, self.size, self.start);
        // Otherwise this is what the implementation says that it is.
        match self.counter {
            Ok(0) => anchor,
            Ok(counter) => anchor.with_counter(counter),
            Err(error) => anchor.with_failing_counter(error),
        }
    }
}

/// A public key.
#[cfg(all(feature = "front-end-mcuboot", not(feature = "front-end-test")))]
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TrustAnchor {
    /// The SPKI structure, in DER.
    pub spki: Vec<u8>,
}

#[cfg(all(feature = "front-end-mcuboot", not(feature = "front-end-test")))]
impl TrustAnchor {
    /// # Panics
    ///
    /// If the key is not valid.
    pub(crate) fn to_rust(&self) -> front_end::TrustAnchor {
        front_end::TrustAnchor::from_spki(&self.spki).expect("the key should be valid")
    }
}

/// A public key, and where the images that it signs have their body.
#[cfg(all(
    feature = "front-end-suit",
    not(any(feature = "front-end-test", feature = "front-end-mcuboot"))
))]
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TrustAnchor {
    /// The SPKI structure, in DER.
    pub spki: Vec<u8>,
    /// The size of the header, with its padding.
    pub header_size: u32,
}

#[cfg(all(
    feature = "front-end-suit",
    not(any(feature = "front-end-test", feature = "front-end-mcuboot"))
))]
impl TrustAnchor {
    /// # Panics
    ///
    /// If the key or the size is not valid.
    pub(crate) fn to_rust(&self) -> front_end::TrustAnchor {
        front_end::TrustAnchor::from_spki(&self.spki, self.header_size)
            .expect("the key should be valid")
    }
}

/// There are none without an image format.
#[cfg(not(any(
    feature = "front-end-test",
    feature = "front-end-mcuboot",
    feature = "front-end-suit"
)))]
#[derive(Clone, Debug)]
pub enum TrustAnchor {}

#[cfg(not(any(
    feature = "front-end-test",
    feature = "front-end-mcuboot",
    feature = "front-end-suit"
)))]
impl TrustAnchor {
    pub(crate) fn to_rust(&self) -> front_end::TrustAnchor {
        match *self {}
    }
}

/// Where the bootloader says to start an image.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Start {
    pub(crate) device: usize,
    pub(crate) offset: u32,
    pub(crate) counter_error: Option<Error>,
}

impl Start {
    /// The position of the device in the list of devices.
    pub fn device(&self) -> usize {
        self.device
    }

    /// Where the image starts in that device.
    pub fn offset(&self) -> u32 {
        self.offset
    }

    /// Why the security counter of the device could not be raised. This is always `None`
    /// if the bootloader does not use that.
    pub fn counter_error(&self) -> Option<Error> {
        self.counter_error
    }
}

impl From<boot::Start> for Start {
    fn from(start: boot::Start) -> Self {
        Start {
            device: start.device(),
            offset: start.offset(),
            #[cfg(feature = "rollback-counter")]
            counter_error: start.counter_error(),
            #[cfg(not(feature = "rollback-counter"))]
            counter_error: None,
        }
    }
}
