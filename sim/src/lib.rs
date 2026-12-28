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
mod past;
mod record;
mod rng;
mod search;
mod trace;
mod trust;

pub use config::{Config, Slots};
pub use ffi::{
    CCode, CryptoFailure, crypto_has_failed, internals, page_hash_in_c, page_hashes_equal_in_c,
    through_c, with_crypto_failure,
};
pub use image::{FEW, Image, random_pages};
pub use implementation::{Implementation, RustCode, Trailer, Trailers};
pub use machine::Machine;
pub use past::Past;
#[cfg(feature = "rollback-counter")]
pub use record::record_with_counter;
pub use record::{Call, Calls, Fault, record};
pub use rng::Rng;
pub use search::{Failure, Scenario, Search, Stats, Step, WithinPage};
pub use trace::Counter;
pub use trust::{Start, TrustAnchor};
