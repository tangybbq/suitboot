// SPDX-License-Identifier: Apache-2.0

//! Tests of the level of rollback protection that compares a new image with the current
//! one. They run on both implementations, with images that have no metadata. The list of
//! those to accept has their security counters. To run these:
//!
//! ```text
//! cargo test -p sim --features rollback-comparison --test rollback_comparison
//! ```

// The tests for the signed formats share these.
#[macro_use]
#[path = "../mcuboot/macros.rs"]
mod macros;
#[path = "../sim/lifetime.rs"]
mod lifetime;
#[allow(dead_code)]
#[path = "../mcuboot/system.rs"]
mod system;
#[path = "../mcuboot/watched.rs"]
mod watched;

mod losses;
mod upgrades;

use sim::{Config, Image, Machine, TrustAnchor};
use simflash::Unstable;
use suitboot::flash::Error;

use system::{Code, System};

/// A security counter, or how reading that fails.
type Counter = Result<u64, Error>;

/// One of each kind of flash. The pages are tiny, so that these are cheap to explore.
fn configs() -> [Config; system::CONFIGS] {
    let find = |name: &str| {
        let is_it = |config: &Config| config.to_string().starts_with(name);
        Config::all().into_iter().find(is_it).unwrap()
    };
    [
        Config::tiny_paged(),
        Config::tiny_sectored(),
        find("tiny no erase;"),
        // This has ECC.
        Config::tiny_sectored().with_unreadable_erased(),
        // The copy that is made in advance shares a page with the marks.
        Config::tiny_shared(2),
    ]
}

/// An image that is accepted, and has this counter.
fn listed(image: &Image, counter: Counter) -> TrustAnchor {
    TrustAnchor {
        counter,
        ..image.trust_anchor()
    }
}

/// A system with an old image and a new one.
struct Setup {
    system: System,
    old: Image,
    new: Image,
}

impl Setup {
    fn new(code: Code, config: &Config, [old, new]: [Counter; 2]) -> Self {
        let mut system = System::new(code, config.clone(), Vec::new());
        let [old_image, new_image] =
            [("ab", 0), ("cd", 1)].map(|(pages, start)| image(&system, pages, start));
        system.anchors = vec![listed(&old_image, old), listed(&new_image, new)];
        Setup {
            system,
            old: old_image,
            new: new_image,
        }
    }

    /// The old image runs, and the new one was requested.
    fn requested(&self) -> Machine {
        let mut machine = Machine::new(&self.system.config, 1, Unstable::Varying);
        self.request(&mut machine);
        machine
    }

    fn request(&self, machine: &mut Machine) {
        self.system.load(machine, self.old.data());
        self.system.upgrade(machine, self.new.data()).unwrap();
    }

    /// Whether the primary slot has this image, and it is the one to start.
    fn is_started(&self, machine: &Machine, start: Result<u32, Error>, image: &Image) -> bool {
        start == Ok(image.start()) && self.system.has(machine, image.data())
    }
}

/// An image that starts at `start`, which shows which one was accepted.
fn image(system: &System, pages: &str, start: u32) -> Image {
    let image = Image::new(&system.config, 1, pages).truncated(system.largest);
    Image::from_data(&system.config, image.data().to_vec(), start)
}
