// SPDX-License-Identifier: Apache-2.0

//! Whole upgrades, driven the way that a system would drive them.
//!
//! The application here only knows what a real one would: which image is
//! running. `lifetimes` also checks each step against what is allowed.

use sim::{Config, Image, Machine, Rng, Scenario, Search, TrustAnchor, random_pages};
use simflash::Unstable;
use suitboot::flash::Error;

use crate::hash_swap::{Code, Room};
use crate::hash_table::is_sectored;
use crate::lifetime;
use crate::prepare::ask;
use crate::request::System;
use crate::swap::tiny;
use crate::{part, seeds};

upgrade_on_both! {
    a_lower_counter_is_still_installed,
}

upgrade_on_both_in_parts! {
    an_upgrade_can_be_confirmed,
    an_upgrade_can_be_reverted,
    an_upgrade_can_follow_another,
}

/// The images in one test, and what is needed to use them.
struct Setup {
    code: Code,
    room: Room,
    first: Image,
    second: Image,
    third: Image,
}

impl Setup {
    /// Random images. The first is the largest that fits, and the third takes as many
    /// pages.
    fn new(config: &Config, code: Code, seed: u64) -> Self {
        let room = Room::new(code, config);
        let len = room.image;
        let most = room.pages(config);
        let mut rng = Rng::new(seed);
        let other = 1 + rng.below(most);
        // Some of the images do not fill their last page.
        let ends = [0; 2].map(|_| ["", "/", "."][rng.below(3)]);
        let image = |seed, pages: &str| Image::new(config, seed, pages).truncated(len);
        // An image is recognized by its contents, so the old one must not
        // look like the new one.
        let (pages, first, second) = loop {
            let (first, second) = random_pages(&mut rng, most, other);
            let images = (image(seed, &first), image(seed, &(second + ends[0])));
            if !images.0.data().starts_with(images.1.data()) {
                break (first, images.0, images.1);
            }
        };
        Setup {
            code,
            room,
            first,
            second,
            // For the same reason, this starts with a page of its own.
            third: image(seed + 1, &format!("Z{}{}", &pages[1..], ends[1])),
        }
    }
}

/// What makes the bootloader accept these images, and whether it can then tell them
/// apart without reading past the end of one.
///
/// The front end for tests only knows an image by its size and digest, and tries each in
/// turn. If the shortest comes first, it finds what is there before it reads any further.
/// That does not work if one image is the start of another. The longest then has to come
/// first, and reads what follows the other.
pub fn anchors(images: &[&Image]) -> (Vec<TrustAnchor>, bool) {
    let mut images = images.to_vec();
    images.sort_by_key(|image| image.size());
    let is_start = |(index, image): (usize, &&Image)| {
        images[index..]
            .iter()
            .any(|other| other.size() > image.size() && other.data().starts_with(image.data()))
    };
    let is_distinct = !images.iter().enumerate().any(is_start);
    if !is_distinct {
        images.reverse();
    }
    (
        images.into_iter().map(Image::trust_anchor).collect(),
        is_distinct,
    )
}

/// Without rollback protection, nothing depends on the counters. That is so even if they
/// cannot be read.
fn a_lower_counter_is_still_installed(code: Code) {
    for config in tiny() {
        for counters in [[Ok(5), Ok(4)], [Err(Error::NotAuthenticated); 2]] {
            let system = System::new(code, &config, "a", "b");
            let anchors = [(&system.old, counters[0]), (&system.new, counters[1])];
            let anchors = anchors.map(|(image, counter)| TrustAnchor {
                counter,
                ..image.trust_anchor()
            });
            let mut machine = Machine::new(&config, 1, Unstable::Varying);
            system.load(&mut machine);
            ask(&system, &mut machine);
            let buffer = &mut vec![0; system.buffer];
            let start = code.boot(&mut machine.devices(), config.slots(), &anchors, buffer);
            assert!(start.is_ok(), "{config}");
            assert!(system.has(&machine, &system.new), "{config}");
        }
    }
}

/// Write an image to the upgrade slot, as the application would when it
/// downloads one after cleaning up.
pub fn download(machine: &mut Machine, room: Room, image: &Image) -> Result<(), Error> {
    lifetime::download(machine, room.trailer, image)
}

impl Setup {
    fn load(&self, machine: &mut Machine) {
        let slot = machine.config().slots().primary();
        machine.load(slot, 0, &self.first);
    }

    fn is_running(&self, machine: &Machine, image: &Image) -> bool {
        let slot = machine.config().slots().primary();
        machine.check_image(slot, 0, image).is_ok()
    }

    fn boot(&self, machine: &mut Machine) -> Result<(), Error> {
        let slots = *machine.config().slots();
        let mut buffer = vec![0; self.room.buffer as usize];
        let accepted = [&self.first, &self.second, &self.third];
        let (anchors, _) = anchors(&accepted);
        let start = self
            .code
            .boot(&mut machine.devices(), &slots, &anchors, &mut buffer)?;
        machine
            .check_start(&start, &accepted.map(Image::clone))
            .unwrap();
        Ok(())
    }

    fn confirm(&self, machine: &mut Machine) -> Result<(), Error> {
        let slots = *machine.config().slots();
        let mut buffer = vec![0; self.room.buffer as usize];
        self.code
            .confirm(&mut machine.devices(), &slots, &mut buffer)
    }

    /// Everything that the application does to ask for an image.
    fn upgrade(&self, machine: &mut Machine, image: &Image) -> Result<(), Error> {
        let slots = *machine.config().slots();
        let mut buffer = vec![0; self.room.buffer as usize];
        self.code
            .clean_up(&mut machine.devices(), &slots, &mut buffer)?;
        download(machine, self.room, image)?;
        let images = [&self.first, &self.second, &self.third];
        let running = images.into_iter().find(|it| self.is_running(machine, it));
        if anchors(&images).1 {
            machine.limit_reads(self.room.trailer, running.unwrap().size(), image.size());
        }
        self.code
            .request(&mut machine.devices(), &slots, &mut buffer)
    }

    /// Boot, and run whatever image is in the primary slot, until `run` says
    /// that there is nothing left to do.
    ///
    /// A loss can make the bootloader revert an image before it is confirmed.
    /// The old one then has to ask again, so this can take a few boots.
    fn operate(
        &self,
        machine: &mut Machine,
        run: impl Fn(&mut Machine) -> Result<bool, Error>,
    ) -> Result<(), Error> {
        for _ in 0..8 {
            self.boot(machine)?;
            if run(machine)? {
                // Leave the state as it is once the bootloader is satisfied.
                return self.boot(machine);
            }
        }
        panic!("the upgrade never finished");
    }
}

fn install_and_confirm<'a>(config: &Config, setup: &'a Setup, name: String) -> Scenario<'a> {
    let slots = *config.slots();
    let Setup { first, second, .. } = setup;
    Scenario::new(
        name,
        config,
        |machine| setup.load(machine),
        |machine| {
            setup.operate(machine, |machine| {
                if setup.is_running(machine, second) {
                    setup.confirm(machine)?;
                    return Ok(true);
                }
                setup.upgrade(machine, second)?;
                Ok(false)
            })
        },
        move |machine| {
            machine.check_image(slots.primary(), 0, second)?;
            machine.check_image(slots.upgrade(), 1, first)
        },
    )
}

fn install_and_revert<'a>(config: &Config, setup: &'a Setup, name: String) -> Scenario<'a> {
    let slots = *config.slots();
    let Setup { first, second, .. } = setup;
    Scenario::new(
        name,
        config,
        |machine| {
            setup.load(machine);
            // Losses here are covered by the other scenarios. Once this is
            // done, nothing asks for the image again.
            setup
                .upgrade(machine, second)
                .expect("the request should succeed");
        },
        |machine| {
            // The new image runs after the first of these, and does nothing.
            for _ in 0..3 {
                setup.boot(machine)?;
            }
            Ok(())
        },
        move |machine| {
            machine.check_image(slots.primary(), 0, first)?;
            // It is back where it was written.
            machine.check_image(slots.upgrade(), 0, second)
        },
    )
}

fn second_upgrade<'a>(config: &Config, setup: &'a Setup, name: String) -> Scenario<'a> {
    let slots = *config.slots();
    let Setup { second, third, .. } = setup;
    Scenario::new(
        name,
        config,
        |machine| setup.load(machine),
        |machine| {
            setup.operate(machine, |machine| {
                if setup.is_running(machine, third) {
                    setup.confirm(machine)?;
                    return Ok(true);
                }
                if setup.is_running(machine, second) {
                    setup.confirm(machine)?;
                    setup.upgrade(machine, third)?;
                } else {
                    setup.upgrade(machine, second)?;
                }
                Ok(false)
            })
        },
        move |machine| {
            machine.check_image(slots.primary(), 0, third)?;
            machine.check_image(slots.upgrade(), 1, second)
        },
    )
}

type Upgrade = for<'a> fn(&Config, &'a Setup, String) -> Scenario<'a>;

/// The most losses that `docs/swap.md` promises to survive, or that are worth
/// trying if there is no limit.
pub fn most_losses(config: &Config) -> u32 {
    if is_sectored(config) { 2 } else { 4 }
}

/// Run an upgrade on every configuration: without a loss, and then with a
/// sample of losses.
fn test(what: &str, upgrade: Upgrade, code: Code, index: usize) {
    for (number, config) in part(Config::all().iter().enumerate(), index) {
        let seed = number as u64 * 1000;
        let setup = Setup::new(config, code, seed);
        let name = format!("{what} in {}, image seed {seed}", code.name());
        let scenario = upgrade(config, &setup, name).with_unstable_trailer(setup.room.trailer);
        for search in [
            Search::single_loss(2),
            Search::further_losses(most_losses(config), 2),
        ] {
            if let Err(failure) = search.sample(&scenario, seed..seed + seeds(code, 10)) {
                panic!("{failure}");
            }
        }
    }
}

fn an_upgrade_can_be_confirmed(code: Code, index: usize) {
    test("install_and_confirm", install_and_confirm, code, index);
}

fn an_upgrade_can_be_reverted(code: Code, index: usize) {
    test("install_and_revert", install_and_revert, code, index);
}

fn an_upgrade_can_follow_another(code: Code, index: usize) {
    test("second_upgrade", second_upgrade, code, index);
}
