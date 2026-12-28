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
//! - `FrontEnd::size`, which is how much of a slot the image takes, with all
//!   of its metadata. A swap moves this much.
//! - `FrontEnd::commands`, which starts a `Sequence` and gives a `Commands`
//!   to keep the place in it.
//! - `FrontEnd::next`, which gives the next command, or `None` at the end. The
//!   one before it has succeeded by then. It is given the image, wherever that
//!   is now, as a swap moves it. It is also told whether image-match has
//!   succeeded on the current component, and still counts.
//! - `FrontEnd::counter`, which gives the security counter of the image. It is
//!   higher in a newer image that must not be replaced by an older one, and 0 if
//!   the image has none. It is given the image and whether that matches, like
//!   `next`. If it does not match, this fails with `Error::CommandRefused` in
//!   every format, even in one where the signature covers the counter.
//! - `LONGEST_READ`, which is how much it has to read into the buffer in one
//!   piece. The buffer is never smaller than this.
//!
//! A front end may leave the digest of the image to the executor, as long as
//! the signature covers the one that it puts in a command. That decides what
//! `next` may read from the image:
//!
//! - Metadata that the signature covers can be read at any time.
//! - Anything that only the digest of the image covers is not authenticated
//!   until `next` is told that the image matches. Before that, it can only be
//!   used to locate things. A value that needs this, such as a version, can be
//!   read then, and put in a command that comes after the match.

#[cfg(any(
    all(feature = "front-end-test", feature = "front-end-mcuboot"),
    all(feature = "front-end-test", feature = "front-end-suit"),
    all(feature = "front-end-mcuboot", feature = "front-end-suit"),
))]
compile_error!(
    "more than one image format is selected, with a feature that starts with `front-end-`"
);

#[cfg(feature = "front-end-test")]
mod accept_list;
#[cfg(all(feature = "front-end-mcuboot", not(feature = "front-end-test")))]
mod mcuboot;
#[cfg(not(any(
    feature = "front-end-test",
    feature = "front-end-mcuboot",
    feature = "front-end-suit"
)))]
mod none;
#[cfg(all(
    feature = "front-end-suit",
    not(any(feature = "front-end-test", feature = "front-end-mcuboot"))
))]
mod suit;
// The decoder needs no keys, so every build can test it.
#[cfg(all(
    test,
    any(
        not(feature = "front-end-suit"),
        feature = "front-end-test",
        feature = "front-end-mcuboot"
    )
))]
mod suit {
    mod cbor;
    mod metadata;
    mod tests;
}

#[cfg(feature = "front-end-test")]
use accept_list as selected;
#[cfg(all(feature = "front-end-mcuboot", not(feature = "front-end-test")))]
use mcuboot as selected;
#[cfg(not(any(
    feature = "front-end-test",
    feature = "front-end-mcuboot",
    feature = "front-end-suit"
)))]
use none as selected;
#[cfg(all(
    feature = "front-end-suit",
    not(any(feature = "front-end-test", feature = "front-end-mcuboot"))
))]
use suit as selected;

pub use selected::TrustAnchor;
pub(crate) use selected::{FrontEnd, LONGEST_READ};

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
