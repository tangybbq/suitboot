// SPDX-License-Identifier: Apache-2.0

//! A system with signed images, and the upgrades to do on it. The tests for SUIT have this
//! file too, and `format` has what differs.

use std::cell::RefCell;

use sim::{Config, Image, Machine, Scenario, Stats};
use suitboot::flash::Error;

use crate::format::{self, STARTS};
use crate::lifetime::{End, Lifetime, Step};
use crate::system::{Code, System};
use crate::watched;

/// A system with two images, which each have a key and start in a different place, and
/// another one that can follow them.
pub struct Setup {
    pub system: System,
    pub old: Image,
    pub new: Image,
    pub next: Image,
    /// The security counters of these.
    #[cfg(feature = "rollback-counter")]
    pub counters: [u64; 3],
}

/// Upgrades to do, as the position of each image and what becomes of it.
pub type Steps<'a> = &'a [(usize, End)];

impl Setup {
    pub fn new(code: Code, config: &Config) -> Self {
        // The old image is as large as possible.
        let largest = System::new(code, config.clone(), Vec::new()).largest as usize;
        let mut bodies = (1..largest).rev();
        let old = bodies.find(|&len| format::image(1, 0, len).len() <= largest);
        Self::with_bodies(code, config, old.unwrap(), 70)
    }

    /// The images have this much between the header and the metadata.
    pub fn with_bodies(code: Code, config: &Config, old: usize, new: usize) -> Self {
        let next = new + config.page_size() as usize / 2;
        let images = [
            format::image(1, 0, old),
            format::image(2, 1, new),
            format::image(3, 0, next),
        ];
        Self::with_images(code, config, images)
    }

    /// The images are these, which have the first key, the second, and the first again.
    fn with_images(code: Code, config: &Config, images: [Vec<u8>; 3]) -> Self {
        let [old, new, next] = images;
        let image = |key: usize, data| Image::from_data(config, data, STARTS[key]);
        Setup {
            system: System::new(code, config.clone(), format::anchors()),
            old: image(0, old),
            new: image(1, new),
            next: image(0, next),
            #[cfg(feature = "rollback-counter")]
            counters: [0; 3],
        }
    }

    /// The images have these security counters.
    #[cfg(any(feature = "rollback-comparison", feature = "rollback-counter"))]
    pub fn with_counters(code: Code, config: &Config, counters: [u8; 3]) -> Self {
        let [old, new, next] = counters;
        let images = [
            format::counted(1, 0, 75, old),
            format::counted(2, 1, 60, new),
            format::counted(3, 0, 90, next),
        ];
        Setup {
            #[cfg(feature = "rollback-counter")]
            counters: counters.map(u64::from),
            ..Self::with_images(code, config, images)
        }
    }

    /// Boot, and check that it starts one of the images, which is all there.
    /// The result is whether it is the new one.
    pub fn boot(&self, machine: &mut Machine) -> Result<bool, Error> {
        let start = self.system.boot(machine)?;
        let is_new = start == self.new.start();
        let image = if is_new { &self.new } else { &self.old };
        assert_eq!(start, image.start());
        assert!(self.system.has(machine, image.data()));
        Ok(is_new)
    }

    /// Request the new image, without a loss.
    pub fn requested(&self, machine: &mut Machine) {
        self.system.load(machine, self.old.data());
        self.system.upgrade(machine, self.new.data()).unwrap();
    }

    /// Everything that a system does for these upgrades.
    pub fn lifetime(&self, code: Code, steps: Steps<'_>) -> Lifetime {
        let images = [&self.old, &self.new, &self.next].map(Image::clone);
        let sizes = images.each_ref().map(Image::size);
        Lifetime {
            name: format!("{steps:?}, sizes {sizes:?}"),
            code,
            config: self.system.config.clone(),
            trailer: self.system.trailer,
            buffer: self.system.buffer as usize,
            images: images.into(),
            anchors: self.system.anchors.clone(),
            steps: (steps.iter())
                .map(|&(image, end)| Step { image, end })
                .collect(),
            // An image says how long it is.
            has_limits: true,
            probe: true,
            #[cfg(feature = "rollback-counter")]
            counters: self.counters.to_vec(),
            record: RefCell::new(None),
        }
    }

    /// Search the losses in these upgrades. In C, this also checks that the Rust does the
    /// same, with the same calls to the flash.
    pub fn search(&self, steps: Steps<'_>, search: impl Fn(&Scenario<'_>) -> Stats) -> Stats {
        watched::search(self.system.code, |code| {
            search(&self.lifetime(code, steps).scenario())
        })
    }
}
