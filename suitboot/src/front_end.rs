// SPDX-License-Identifier: Apache-2.0

//! The image format, which is selected when this is compiled.
//!
//! A front end finds the metadata of an image and checks its signature, and
//! then gives the commands that the metadata has or stands for. Everything
//! behind it is independent of the format. Each one is a module that has:
//!
//! - `TrustAnchor`, which is what an image is accepted by. For a format with
//!   signatures, this is a public key and its algorithm.
//! - `FrontEnd::open`, which is given the image, wherever its pages are, and
//!   the trust anchors. It fails unless the metadata is authenticated. The
//!   buffer is free for it to use, such as for a signature.
//! - `FrontEnd::content`, which says where the parts of the image are.
//! - `FrontEnd::commands`, which starts a `Sequence` and gives a `Commands`
//!   to keep the place in it.
//! - `FrontEnd::next`, which gives the next command, or `None` at the end. The
//!   one before it has succeeded by then.
//!
//! A front end may leave the digest of the image to the executor, as long as
//! the signature covers the one that it puts in a command. Until that has
//! matched, anything else that the digest covers is not authenticated, and can
//! only be used to locate things. So `next` is given the image if, and only
//! if, it is known to match. A value that needs this, such as a version, can
//! be read then, and put in a command that comes after the match.

#[cfg(feature = "front-end-test")]
mod accept_list;
#[cfg(not(feature = "front-end-test"))]
mod none;

#[cfg(feature = "front-end-test")]
use accept_list as selected;
#[cfg(not(feature = "front-end-test"))]
use none as selected;

pub(crate) use selected::FrontEnd;
pub use selected::TrustAnchor;

/// Where the parts of an image are, as its metadata says. The offsets are in
/// the image, whichever slot it is in.
///
/// Nothing relies on this being right. The executor checks it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Content {
    /// Where the part that the digest covers starts.
    pub(crate) offset: u32,
    /// The size of that part.
    pub(crate) size: u32,
    /// Where to start the image, which has to be in that part.
    pub(crate) start: u32,
}
