// SPDX-License-Identifier: Apache-2.0

//! The test framework for suitboot.
//!
//! One set of tests drives both implementations, through
//! [`Implementation`]. They run on a [`Machine`], which is a set of simulated
//! devices described by a [`Config`]. A [`Search`] runs a [`Scenario`] over
//! and over, losing power at different points.
//!
//! What the tests know about the trailer is limited to [`Trailers`].

mod config;
mod ffi;
mod image;
mod implementation;
mod machine;
mod rng;
mod search;
mod trace;

pub use config::{Config, Slots};
pub use ffi::{CCode, page_hash_in_c, page_hashes_equal_in_c, through_c, with_hash_failure};
pub use image::{Image, random_pages};
#[cfg(feature = "front-end-test")]
pub use implementation::UncheckedRustCode;
pub use implementation::{Implementation, RustCode, Trailer, Trailers};
pub use machine::Machine;
pub use rng::Rng;
pub use search::{Failure, Scenario, Search, Stats, Step, WithinPage};
