// SPDX-License-Identifier: Apache-2.0

//! Images to install.

use suitboot::digest::{Digest, DigestHasher};

use crate::config::Config;
use crate::rng::Rng;
#[cfg(feature = "front-end-test")]
use crate::trust::TrustAnchor;

/// The page contents that [`random_pages`] can choose from.
const LETTERS: &[u8] = b"abcdefghijklmnopqrstuvwxyzABCDEFGHIJKLMNOPQRSTUVWXYZ";

/// How much of the last page an image has if it ends with a `.`.
pub const FEW: usize = 3;

/// The contents of an image.
///
/// The pages are described as they are in `model/`, by a string with a
/// character for each one. The same letter always stands for the same
/// contents, so it can be used again for a page that is repeated, or in two
/// images for a page that they share. A `-` is a page that is blank, or that has
/// one value throughout if the devices need no erase. If the slots have
/// different erased values, that is blank in the primary slot, and a `_` is
/// blank in the upgrade slot. Otherwise the two are the same.
///
/// The image can end within its last page, and within a write unit. After that page, a
/// `/` leaves it just over half of the page, and a `.` leaves it [`FEW`] bytes.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Image {
    data: Vec<u8>,
    page_size: usize,
    blank: u8,
    /// Where it starts, if that is known in some other way.
    start: Option<u32>,
}

impl Image {
    /// An image. The letters stand for different contents with each `seed`.
    ///
    /// # Panics
    ///
    /// If `pages` has anything but letters, `-` and `_`, and what can come after them.
    pub fn new(config: &Config, seed: u64, pages: &str) -> Self {
        let page_size = config.page_size() as usize;
        let blank = config.blank_value();
        let (pages, cut) = match pages.as_bytes().last() {
            Some(b'/') => (&pages[..pages.len() - 1], page_size - page_size / 2 - FEW),
            Some(b'.') => (&pages[..pages.len() - 1], page_size - FEW),
            _ => (pages, 0),
        };
        let mut data = Vec::with_capacity(pages.len() * page_size);
        for page in pages.bytes() {
            let uniform = match page {
                b'-' => Some(blank),
                b'_' => Some(config.upgrade_blank_value()),
                _ => None,
            };
            if let Some(value) = uniform {
                data.resize(data.len() + page_size, value);
                continue;
            }
            assert!(page.is_ascii_alphabetic(), "bad page in {pages:?}");
            // Each letter has a sequence of its own.
            let mut rng = Rng::new(Rng::new(seed).next_u64() ^ u64::from(page));
            data.extend((0..page_size).map(|_| (rng.next_u64() >> 56) as u8));
        }
        data.truncate(data.len() - cut);
        Image {
            data,
            page_size,
            blank,
            start: None,
        }
    }

    /// Shorten the image to at most `len` bytes, which may leave its last
    /// page incomplete.
    pub fn truncated(mut self, len: u32) -> Self {
        self.data.truncate(len as usize);
        self
    }

    /// Extend the image to a whole number of pages, with blank data.
    pub fn whole_pages(mut self) -> Self {
        let len = self.data.len().next_multiple_of(self.page_size);
        self.data.resize(len, self.blank);
        self
    }

    /// The bytes of the image.
    pub fn data(&self) -> &[u8] {
        &self.data
    }

    /// Where it says that it starts. For an image without metadata this depends on all
    /// of its contents, so it shows which image was accepted.
    pub fn start(&self) -> u32 {
        if let Some(start) = self.start {
            return start;
        }
        let Digest::Sha256(digest) = self.digest();
        u32::from(digest[0]) % self.data.len() as u32
    }

    fn digest(&self) -> Digest {
        let mut hasher = DigestHasher::like(&Digest::Sha256([0; 32]));
        hasher.update(&self.data);
        hasher.finish()
    }

    /// What makes the bootloader accept it.
    #[cfg(feature = "front-end-test")]
    pub fn trust_anchor(&self) -> TrustAnchor {
        TrustAnchor {
            digest: self.digest(),
            size: self.data.len() as u32,
            start: self.start(),
            counter: Ok(0),
        }
    }

    /// An image with this data, which was made in some other way, and starts at `start`.
    pub fn from_data(config: &Config, data: Vec<u8>, start: u32) -> Self {
        Image {
            data,
            start: Some(start),
            ..Image::new(config, 0, "")
        }
    }

    /// The size of the image in bytes.
    pub fn size(&self) -> u32 {
        self.data.len() as u32
    }

    /// How many pages it takes.
    pub fn page_count(&self) -> u32 {
        self.data.len().div_ceil(self.page_size) as u32
    }

    /// The first `count` pages of flash that holds the image. What the image
    /// does not cover is blank.
    pub fn pages(&self, count: usize) -> Vec<Vec<u8>> {
        let mut data = self.data.clone();
        data.resize(count * self.page_size, self.blank);
        data.chunks(self.page_size).map(<[u8]>::to_vec).collect()
    }
}

/// Describe a pair of images with the given number of pages, for
/// [`Image::new`].
///
/// They have some pages that are blank, repeated, or the same in both.
pub fn random_pages(rng: &mut Rng, old: usize, new: usize) -> (String, String) {
    let mut used = Vec::new();
    let mut first = Vec::new();
    let mut second = Vec::new();
    for index in 0..old + new {
        // Where this page would be in the old image, if it is unchanged.
        let unchanged = index.checked_sub(old).and_then(|index| first.get(index));
        let page = match (rng.below(6), unchanged) {
            (0, _) => b"-_"[rng.below(2)],
            (1, _) if !used.is_empty() => used[rng.below(used.len())],
            (2, Some(&page)) => page,
            _ => {
                let page = LETTERS[used.len()];
                used.push(page);
                page
            }
        };
        if index < old {
            first.push(page);
        } else {
            second.push(page);
        }
    }
    let string = |pages: Vec<u8>| pages.into_iter().map(char::from).collect();
    (string(first), string(second))
}
