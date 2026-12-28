// SPDX-License-Identifier: Apache-2.0

//! Tests of the level of rollback protection that has a security counter in the device.
//! They run on both implementations, with images that have no metadata. The list of those
//! to accept has their security counters. To run these:
//!
//! ```text
//! cargo test -p sim --features rollback-counter --test rollback_counter
//! ```

// The tests for the signed formats and for the comparison share these.
#[macro_use]
#[path = "../mcuboot/macros.rs"]
mod macros;
#[path = "../sim/lifetime.rs"]
mod lifetime;
#[path = "../rollback_comparison/setup.rs"]
mod setup;
#[allow(dead_code)]
#[path = "../mcuboot/system.rs"]
mod system;
#[path = "../mcuboot/watched.rs"]
mod watched;

mod checks;
mod losses;
mod upgrades;
