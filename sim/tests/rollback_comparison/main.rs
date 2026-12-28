// SPDX-License-Identifier: Apache-2.0

//! Tests of the level of rollback protection that compares a new image with the current
//! one. They run on both implementations, with images that have no metadata. The list of
//! those to accept has their security counters. To run these:
//!
//! ```text
//! cargo test -p sim --features rollback-comparison --test rollback_comparison
//! ```

// The tests for the signed formats share these.
#[macro_use]
#[path = "../mcuboot/macros.rs"]
mod macros;
#[path = "../sim/lifetime.rs"]
mod lifetime;
#[allow(dead_code)]
#[path = "../mcuboot/system.rs"]
mod system;
#[path = "../mcuboot/watched.rs"]
mod watched;

mod losses;
mod setup;
mod upgrades;
