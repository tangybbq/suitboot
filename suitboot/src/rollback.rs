// SPDX-License-Identifier: Apache-2.0

//! Whether a new image may replace the current one, which depends on the level of
//! rollback protection that is selected when this is compiled.
//!
//! `docs/security.md` describes the levels. Each one is a module that has:
//!
//! - `OldCounter`, which is what has to be known of the image in the primary slot.
//!   `OldCounter::read` is given its front end, and the image itself if that is known
//!   to match.
//! - `Check`, which is made from that and the front end of the new image. Every new swap
//!   has one. `Check::run` is given the new image, once that is known to match, and
//!   fails if the swap must not be done. It is called before anything is written.
//!
//! A revert, a swap that is resumed, and a new image that replaces one that cannot be
//! started have no check.

#[cfg(feature = "rollback-comparison")]
mod comparison;
#[cfg(not(feature = "rollback-comparison"))]
mod none;

#[cfg(feature = "rollback-comparison")]
use comparison as selected;
#[cfg(not(feature = "rollback-comparison"))]
use none as selected;

pub(crate) use selected::{Check, OldCounter};
