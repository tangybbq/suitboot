// SPDX-License-Identifier: Apache-2.0

//! Tests of the simulated flash, using only its public interface.

// Lists of unstable ranges often have only one, which is what is meant.
#![allow(clippy::single_range_in_vec_init)]

mod common;
mod constraints;
mod no_erase;
mod params;
mod policy;
mod power;
mod shared;
mod unreadable;
mod unstable;
