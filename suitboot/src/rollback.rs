// SPDX-License-Identifier: Apache-2.0

//! Whether an image may be started, or put in the primary slot, which depends on the
//! level of rollback protection that is selected when this is compiled.
//!
//! `docs/security.md` describes the levels. Each one is a module that has:
//!
//! - The entry point of the bootloader, which is `boot` or `boot_with_counter`. They
//!   differ, so a caller that is made for another level does not compile.
//! - `Limits`, which is what the device allows. `Limits::check_start` is given the image
//!   in the primary slot each time that it was authenticated, and gives its
//!   `ImageCounter`. It fails if that image must not be started.
//! - `OldCounter`, which is what else has to be known of the image in the primary slot
//!   for a new swap.
//! - `Check`, which says whether an image may be put in the primary slot. Everything that
//!   can do that has one, and there is a constructor for each. `Check::run` is given the
//!   image, once that is known to match. It is called before anything is written.

#[cfg(all(feature = "rollback-comparison", feature = "rollback-counter"))]
compile_error!(
    "more than one level of rollback protection is selected, with a feature that starts with \
     `rollback-`"
);

#[cfg(all(feature = "rollback-comparison", not(feature = "rollback-counter")))]
mod comparison;
#[cfg(feature = "rollback-counter")]
mod counter;
#[cfg(not(any(feature = "rollback-comparison", feature = "rollback-counter")))]
mod none;
#[cfg(not(feature = "rollback-counter"))]
mod without_counter;

#[cfg(all(feature = "rollback-comparison", not(feature = "rollback-counter")))]
use comparison as selected;
#[cfg(feature = "rollback-counter")]
use counter as selected;
#[cfg(not(any(feature = "rollback-comparison", feature = "rollback-counter")))]
use none as selected;

#[cfg(any(not(feature = "rollback-counter"), test))]
pub use selected::boot;
#[cfg(feature = "rollback-counter")]
pub use selected::boot_with_counter;
pub(crate) use selected::{Check, ImageCounter, Limits, OldCounter};
