// SPDX-License-Identifier: Apache-2.0

//! Only for tests: images without metadata, and a list of those to accept.
//!
//! Most tests have images of a few tiny pages, with no room for a header or a
//! signature. The trust anchors here are the digests of whole images, so
//! nothing has to be in the images themselves.

#[cfg(test)]
mod tests;

use crate::buffer::Buffer;
use crate::command::{Command, Sequence, Synthesized};
use crate::digest::{Digest, DigestHasher};
use crate::error::Error;
use crate::flash::Flash;
use crate::front_end::Content;
use crate::image::ImageView;

/// Nothing has to be read in one piece.
pub(crate) const LONGEST_READ: u32 = 0;

// A list like this is no way to trust an image, so it must not get into a
// bootloader. Nothing that runs under one of these is a bootloader.
#[cfg(not(any(unix, windows)))]
compile_error!("`front-end-test` is only for tests, and must not be used in a bootloader");

/// An image to accept.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TrustAnchor {
    digest: Digest,
    size: u32,
    start: u32,
    counter: Result<u64, Error>,
}

impl TrustAnchor {
    /// The image that has this digest and size. It says that it starts at
    /// `start`, and its security counter is 0.
    pub fn new(digest: Digest, size: u32, start: u32) -> Self {
        TrustAnchor {
            digest,
            size,
            start,
            counter: Ok(0),
        }
    }

    /// The same image, with this security counter.
    pub fn with_counter(self, counter: u64) -> Self {
        TrustAnchor {
            counter: Ok(counter),
            ..self
        }
    }

    /// The same image, but reading its security counter fails like this, though the
    /// image matches.
    pub fn with_failing_counter(self, error: Error) -> Self {
        TrustAnchor {
            counter: Err(error),
            ..self
        }
    }

    /// Whether this is the image, or what comes first in it.
    fn matches(
        &self,
        devices: &[&mut dyn Flash],
        image: &ImageView<'_>,
        buffer: &mut Buffer<'_>,
    ) -> Result<bool, Error> {
        if self.size > image.size() {
            return Ok(false);
        }
        let mut hasher = DigestHasher::like(&self.digest);
        match image.hash(devices, 0, self.size, &mut hasher, buffer) {
            // Another on the list may be shorter, and not need that part.
            Err(Error::NotAuthenticated) => Ok(false),
            result => result.map(|()| hasher.finish() == self.digest),
        }
    }
}

/// An image that is on the list.
#[derive(Debug)]
pub(crate) struct FrontEnd {
    accepted: TrustAnchor,
}

/// The place in a sequence.
pub(crate) type Commands = Synthesized;

impl FrontEnd {
    pub(crate) fn open(
        devices: &[&mut dyn Flash],
        image: &ImageView<'_>,
        anchors: &[TrustAnchor],
        buffer: &mut Buffer<'_>,
    ) -> Result<Self, Error> {
        for &accepted in anchors {
            if accepted.matches(devices, image, buffer)? {
                return Ok(FrontEnd { accepted });
            }
        }
        Err(Error::NotAuthenticated)
    }

    pub(crate) fn content(&self) -> Content {
        Content {
            offset: 0,
            size: self.accepted.size,
            start: self.accepted.start,
        }
    }

    pub(crate) fn size(&self) -> u32 {
        self.accepted.size
    }

    pub(crate) fn commands(&self, sequence: Sequence) -> Commands {
        Synthesized::new(sequence, self.accepted.digest, self.accepted.size)
    }

    pub(crate) fn next(
        &self,
        commands: &mut Commands,
        devices: &[&mut dyn Flash],
        image: &ImageView<'_>,
        matches: bool,
        _buffer: &mut Buffer<'_>,
    ) -> Result<Option<Command>, Error> {
        // Nothing here depends on these. The unit tests check what they are.
        #[cfg(test)]
        crate::boot::tests::watch(devices, image, matches);
        #[cfg(not(test))]
        let _ = (devices, image, matches);
        Ok(commands.next())
    }

    #[cfg_attr(
        not(any(test, feature = "rollback-comparison", feature = "rollback-counter")),
        expect(dead_code, reason = "only some levels of rollback protection need it")
    )]
    pub(crate) fn counter(
        &self,
        _devices: &[&mut dyn Flash],
        _image: &ImageView<'_>,
        matches: bool,
    ) -> Result<u64, Error> {
        // The list can be trusted, so this is only for the other formats.
        if !matches {
            return Err(Error::CommandRefused);
        }
        self.accepted.counter
    }
}
