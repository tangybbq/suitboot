// SPDX-License-Identifier: Apache-2.0

//! The image format for SUIT: an envelope with a manifest, after the body.
//!
//! So far this only has what reads the envelope and the manifest. Nothing uses
//! that yet, so it is only compiled for the tests. Everything is read from the
//! image, a few bytes at a time, and only offsets are kept.

mod cbor;
mod metadata;
#[cfg(test)]
mod tests;
