// SPDX-License-Identifier: Apache-2.0

//! The digest of a whole image, as its metadata gives it.
//!
//! This is separate from the hash of the pages. Which function to use comes
//! from the metadata, so a build can have more than one, each with a feature.
//! To add one, add its feature to the check below, and a variant to [`Digest`]
//! and [`DigestHasher`].

#[cfg(feature = "digest-sha256")]
use sha2::{Digest as _, Sha256};

#[cfg(not(any(feature = "digest-sha256")))]
compile_error!("no image digest is selected: enable at least one, such as `digest-sha256`");

/// A digest, and which function it is from.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Digest {
    /// SHA-256.
    #[cfg(feature = "digest-sha256")]
    Sha256([u8; 32]),
}

impl Digest {
    /// The bytes of the digest, whichever function it is from.
    #[cfg(any(feature = "front-end-mcuboot", feature = "front-end-suit"))]
    pub(crate) fn as_bytes(&self) -> &[u8] {
        match self {
            #[cfg(feature = "digest-sha256")]
            Digest::Sha256(bytes) => bytes,
        }
    }
}

/// The calculation of one digest.
#[derive(Clone, Debug)]
pub enum DigestHasher {
    /// SHA-256.
    #[cfg(feature = "digest-sha256")]
    Sha256(Sha256),
}

impl DigestHasher {
    /// Start a digest with the same function as another one.
    pub fn like(digest: &Digest) -> Self {
        match digest {
            #[cfg(feature = "digest-sha256")]
            Digest::Sha256(_) => DigestHasher::Sha256(Sha256::new()),
        }
    }

    /// Add some data.
    pub fn update(&mut self, data: &[u8]) {
        match self {
            #[cfg(feature = "digest-sha256")]
            DigestHasher::Sha256(sha256) => sha256.update(data),
        }
    }

    /// The digest of all of the data.
    pub fn finish(self) -> Digest {
        match self {
            #[cfg(feature = "digest-sha256")]
            DigestHasher::Sha256(sha256) => Digest::Sha256(sha256.finalize().into()),
        }
    }
}

#[cfg(all(test, feature = "digest-sha256"))]
mod tests {
    use super::*;

    /// The example that NIST gives for SHA-256.
    #[test]
    fn known_answer() {
        let mut hasher = DigestHasher::like(&Digest::Sha256([0; 32]));
        hasher.update(b"a");
        hasher.update(b"bc");
        let expected = [
            0xba, 0x78, 0x16, 0xbf, 0x8f, 0x01, 0xcf, 0xea, 0x41, 0x41, 0x40, 0xde, 0x5d, 0xae,
            0x22, 0x23, 0xb0, 0x03, 0x61, 0xa3, 0x96, 0x17, 0x7a, 0x9c, 0xb4, 0x10, 0xff, 0x61,
            0xf2, 0x00, 0x15, 0xad,
        ];
        assert_eq!(hasher.finish(), Digest::Sha256(expected));
    }
}
