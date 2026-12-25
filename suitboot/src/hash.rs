// SPDX-License-Identifier: Apache-2.0

//! The hash of the pages of an image, and of the table that lists them.
//!
//! The function is chosen when this is compiled, by a feature. To add one,
//! add its feature to the two checks below, a number for it to
//! [`HASH_FUNCTION`], and its state to [`Hasher`].

#[cfg(feature = "hash-sha256")]
use sha2::{Digest, Sha256};

/// How many functions are selected. Add the feature of each new one.
const SELECTED: u32 = cfg!(feature = "hash-sha256") as u32;

#[cfg(not(any(feature = "hash-sha256")))]
compile_error!("no page hash is selected: enable one feature, such as `hash-sha256`");

const _: () = assert!(
    SELECTED <= 1,
    "more than one page hash is selected: enable only one of the `hash-` features"
);

/// The size of a hash in bytes. The result of the function is cut to this.
pub const PAGE_HASH_SIZE: usize = 8;

/// The number that stands for the function in the header of the table. The
/// application and the bootloader have to use the same one.
#[cfg(feature = "hash-sha256")]
pub const HASH_FUNCTION: u8 = 1;

/// A hash.
pub type PageHash = [u8; PAGE_HASH_SIZE];

/// The calculation of one hash.
#[derive(Clone, Debug, Default)]
pub struct Hasher {
    #[cfg(feature = "hash-sha256")]
    sha256: Sha256,
}

impl Hasher {
    /// Start a hash.
    pub fn new() -> Self {
        Self::default()
    }

    /// Add some data.
    pub fn update(&mut self, data: &[u8]) {
        #[cfg(feature = "hash-sha256")]
        self.sha256.update(data);
    }

    /// The hash of all of the data.
    pub fn finish(self) -> PageHash {
        #[cfg(feature = "hash-sha256")]
        let whole = self.sha256.finalize();

        let mut hash = [0; PAGE_HASH_SIZE];
        hash.copy_from_slice(&whole[..PAGE_HASH_SIZE]);
        hash
    }
}

#[cfg(all(test, feature = "hash-sha256"))]
mod tests {
    use super::*;

    /// The examples that NIST gives for SHA-256, cut to the first 8 bytes.
    #[test]
    fn known_answers() {
        let hash = |data: &[u8]| {
            let mut hasher = Hasher::new();
            hasher.update(data);
            hasher.finish()
        };
        assert_eq!(hash(b""), 0xe3b0_c442_98fc_1c14_u64.to_be_bytes());
        assert_eq!(hash(b"abc"), 0xba78_16bf_8f01_cfea_u64.to_be_bytes());
        let long = b"abcdbcdecdefdefgefghfghighijhijkijkljklmklmnlmnomnopnopq";
        assert_eq!(hash(long), 0x248d_6a61_d206_38b8_u64.to_be_bytes());

        let mut hasher = Hasher::new();
        for _ in 0..1000 {
            hasher.update(&[b'a'; 1000]);
        }
        assert_eq!(hasher.finish(), 0xcdc7_6e5c_9914_fb92_u64.to_be_bytes());
    }
}
