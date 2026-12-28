// SPDX-License-Identifier: Apache-2.0

//! Whole upgrades with signed images. The tests for SUIT have this file too, and
//! `format` has what differs.

use std::cell::RefCell;

use sim::{Config, Image, Implementation as _, Machine, RustCode, Scenario, Search, Stats};
use simflash::Unstable;
use suitboot::flash::Error;

use crate::configs;
use crate::format::{self, STARTS};
use crate::lifetime::{End, Lifetime, Step};
use crate::system::{Code, System};
use crate::watched;

upgrade_on_both! {
    an_upgrade_can_be_confirmed_or_reverted,
    a_new_image_that_is_not_accepted_is_not_installed,
    an_old_image_without_a_trusted_key_does_not_come_back,
}

on_both_and_each_config! {
    a_confirmed_upgrade_survives_a_loss,
    a_reverted_upgrade_survives_a_loss,
    upgrades_survive_more_interruptions,
}

/// A system with two images, which each have a key and start in a different place, and
/// another one that can follow them.
pub struct Setup {
    pub system: System,
    pub old: Image,
    pub new: Image,
    pub next: Image,
}

/// Upgrades to do, as the position of each image and what becomes of it.
pub type Steps<'a> = &'a [(usize, End)];

/// The new image is kept, and the next one replaces it.
const CONFIRMED: Steps<'_> = &[(1, End::Kept), (2, End::Kept)];
/// The new image is reverted, and the next one replaces the old one.
const REVERTED: Steps<'_> = &[(1, End::Reverted), (2, End::Kept)];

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
        let image = |seed, key: usize, len| {
            Image::from_data(config, format::image(seed, key, len), STARTS[key])
        };
        Setup {
            system: System::new(code, config.clone(), format::anchors()),
            old: image(1, 0, old),
            new: image(2, 1, new),
            next: image(3, 0, new + config.page_size() as usize / 2),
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

fn an_upgrade_can_be_confirmed_or_reverted(code: Code) {
    for config in configs() {
        let setup = Setup::new(code, &config);
        let mut machine = Machine::new(&config, 1, Unstable::Varying);
        let boot = |machine: &mut Machine| {
            let mut is_new = None;
            let result = machine.run(None, |machine| {
                is_new = Some(setup.boot(machine)?);
                Ok(())
            });
            assert_eq!(result, Ok(Ok(())), "{config}");
            is_new.unwrap()
        };
        setup.system.load(&mut machine, setup.old.data());
        assert!(!boot(&mut machine));
        for _ in 0..2 {
            (setup.system)
                .upgrade(&mut machine, setup.new.data())
                .unwrap();
            assert!(boot(&mut machine));
            assert!(!boot(&mut machine));
            assert!(!boot(&mut machine));
        }
        (setup.system)
            .upgrade(&mut machine, setup.new.data())
            .unwrap();
        assert!(boot(&mut machine));
        setup.system.confirm(&mut machine).unwrap();
        assert!(boot(&mut machine));
        assert!(boot(&mut machine));
    }
}

/// How many seeds to search, out of the `count` that Rust gets. Checking a signature takes
/// several times as long in C, and `watched` shows that both do the same.
fn seeds(code: Code, count: u64) -> std::ops::Range<u64> {
    let is_rust = code.name() == RustCode.name();
    0..if is_rust { count } else { count.div_ceil(3) }
}

/// Lose power once, at every point.
fn survives_a_loss(code: Code, index: usize, steps: Steps<'_>) {
    let config = &configs()[index];
    let setup = Setup::new(code, config);
    // The image is in several pages, and so is its metadata if they are
    // small enough.
    assert!(setup.old.size() > 2 * config.page_size());
    let stats = setup.search(steps, |scenario| {
        let result = Search::single_loss(0).exhaustive(scenario, seeds(code, 2));
        result.unwrap_or_else(|failure| panic!("{failure}"))
    });
    println!("{stats:?} on {config}");
    assert!(stats.runs > 50);
}

fn a_confirmed_upgrade_survives_a_loss(code: Code, index: usize) {
    survives_a_loss(code, index, CONFIRMED);
}

fn a_reverted_upgrade_survives_a_loss(code: Code, index: usize) {
    survives_a_loss(code, index, REVERTED);
}

/// A sample of one loss with resets, where interrupted flash keeps changing, and of two
/// losses with a reset, where it does not. All combinations would be far too many.
fn upgrades_survive_more_interruptions(code: Code, index: usize) {
    let config = &configs()[index];
    let setup = Setup::new(code, config);
    for steps in [CONFIRMED, REVERTED] {
        for search in [Search::single_loss(2), Search::further_losses(2, 1)] {
            let stats = setup.search(steps, |scenario| {
                let result = search.sample(scenario, seeds(code, 150));
                result.unwrap_or_else(|failure| panic!("{failure}"))
            });
            println!("{search:?}: {stats:?}");
        }
    }
}

/// Check that the upgrade is over, which is what lets the application clean up.
fn check_finished(system: &System, machine: &mut Machine) {
    assert_eq!(system.clean_up(machine), Ok(()));
}

fn a_new_image_that_is_not_accepted_is_not_installed(code: Code) {
    for config in configs() {
        let mut setup = Setup::new(code, &config);
        // This is in the metadata.
        let mut data = setup.new.data().to_vec();
        *data.last_mut().unwrap() ^= 1;
        setup.new = Image::from_data(&config, data, setup.new.start());
        let scenario = Scenario::new(
            "a bad signature",
            &config,
            |machine| setup.requested(machine),
            |machine| {
                for _ in 0..2 {
                    assert!(!setup.boot(machine)?);
                }
                Ok(())
            },
            |_| Ok(()),
        )
        .with_unstable_trailer(setup.system.trailer);
        if let Err(failure) = Search::single_loss(1).exhaustive(&scenario, 0..2) {
            panic!("{failure}");
        }

        let mut machine = Machine::new(&config, 1, Unstable::Varying);
        setup.requested(&mut machine);
        // Until then, the request keeps it from doing so.
        let early = setup.system.clean_up(&mut machine);
        assert_eq!(early, Err(Error::UpgradeInProgress));
        assert_eq!(setup.boot(&mut machine), Ok(false));
        check_finished(&setup.system, &mut machine);
    }
}

/// The new bootloader no longer has the key of the old image.
fn an_old_image_without_a_trusted_key_does_not_come_back(code: Code) {
    for config in configs() {
        let mut setup = Setup::new(code, &config);
        let mut machine = Machine::new(&config, 1, Unstable::Varying);
        setup.requested(&mut machine);
        assert_eq!(setup.boot(&mut machine), Ok(true));
        setup.system.anchors.remove(0);
        for _ in 0..2 {
            // This would be the revert.
            assert_eq!(setup.boot(&mut machine), Ok(true), "{config}");
        }
        check_finished(&setup.system, &mut machine);

        // With neither key, nothing is started.
        setup.system.anchors.clear();
        assert_eq!(setup.boot(&mut machine), Err(Error::NotAuthenticated));
    }
}
