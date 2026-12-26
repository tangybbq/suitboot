// SPDX-License-Identifier: Apache-2.0

//! Tests of the front end for the MCUboot image format, with images that are
//! signed here.
//!
//! Only one image format can be built at a time, and nearly all of the tests
//! are in `sim`, with the one that has no signatures. To run these:
//!
//! ```text
//! cargo test -p sim --no-default-features --features front-end-mcuboot
//! ```

mod image;
mod system;
mod tampering;
mod upgrades;
