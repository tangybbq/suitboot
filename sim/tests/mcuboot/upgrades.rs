// SPDX-License-Identifier: Apache-2.0

//! Whole upgrades with signed images.

use sim::{Config, Machine, Scenario, Search, Stats};
use simflash::Unstable;
use suitboot::flash::Error;

use crate::image::{COUNTER, Content, Key, tlv};
use crate::system::{Code, System, configs};

upgrade_on_both! {
    an_upgrade_can_be_confirmed_or_reverted,
    a_new_image_with_a_bad_signature_is_not_installed,
    an_old_image_without_a_trusted_key_does_not_come_back,
}

on_both_and_each_config! {
    a_confirmed_upgrade_survives_a_loss,
    a_reverted_upgrade_survives_a_loss,
    an_upgrade_survives_further_losses,
}

/// The headers have different sizes, so where the image starts shows which one
/// was accepted.
const OLD_START: u32 = 32;
const NEW_START: u32 = 48;

/// A system with two images, which each have a key.
pub struct Setup {
    pub system: System,
    pub old: Vec<u8>,
    pub new: Vec<u8>,
}

impl Setup {
    pub fn new(code: Code, config: &Config) -> Self {
        // The old image is nearly as large as possible. The signature has 70 to
        // 72 bytes, and there are three more TLV headers and two digests.
        let metadata = OLD_START as usize + 4 + 12 + 64 + 72;
        let largest = System::new(code, config.clone(), Vec::new()).largest as usize;
        Self::with_bodies(code, config, largest - metadata, 70)
    }

    /// The images have this much between the header and the metadata.
    pub fn with_bodies(code: Code, config: &Config, old: usize, new: usize) -> Self {
        let (old_key, new_key) = (Key::new(1), Key::new(2));
        let anchors = vec![old_key.anchor(), new_key.anchor()];
        let system = System::new(code, config.clone(), anchors);
        let mut new = Content::new(2, NEW_START as u16, new);
        new.protected = tlv(COUNTER, &[1, 0, 0, 0]);
        let old = Content::new(1, OLD_START as u16, old);
        Setup {
            system,
            old: old.signed(&old_key),
            new: new.signed(&new_key),
        }
    }

    /// Boot, and check that it starts one of the images, which is all there.
    /// The result is whether it is the new one.
    pub fn boot(&self, machine: &mut Machine) -> Result<bool, Error> {
        let start = self.system.boot(machine)?;
        let is_new = start == NEW_START;
        let image = if is_new { &self.new } else { &self.old };
        assert!(is_new || start == OLD_START);
        assert!(self.system.has(machine, image));
        Ok(is_new)
    }

    /// Request the new image, without a loss.
    pub fn requested(&self, machine: &mut Machine) {
        self.system.load(machine, &self.old);
        self.system.upgrade(machine, &self.new).unwrap();
    }

    fn check(&self, machine: &Machine, is_new: bool) -> Result<(), String> {
        let image = if is_new { &self.new } else { &self.old };
        if !self.system.has(machine, image) {
            return Err("the wrong image is in the primary slot".into());
        }
        Ok(())
    }

    fn scenario<'a>(
        &'a self,
        name: &str,
        setup: impl Fn(&mut Machine) + 'a,
        code: impl Fn(&mut Machine) -> Result<(), Error> + 'a,
        ends_with_new: bool,
    ) -> Scenario<'a> {
        let check = move |machine: &Machine| self.check(machine, ends_with_new);
        Scenario::new(name, &self.system.config, setup, code, check)
            .with_unstable_trailer(self.system.trailer)
    }

    /// The application asks for the new image until it runs, and confirms it.
    fn confirmed(&self) -> Scenario<'_> {
        let code = |machine: &mut Machine| {
            for _ in 0..8 {
                if self.boot(machine)? {
                    self.system.confirm(machine)?;
                    return self.boot(machine).map(|_| ());
                }
                self.system.upgrade(machine, &self.new)?;
            }
            panic!("the upgrade never finished");
        };
        let setup = |machine: &mut Machine| self.system.load(machine, &self.old);
        self.scenario("confirmed", setup, code, true)
    }

    /// The new image runs once, and does nothing.
    fn reverted(&self) -> Scenario<'_> {
        let code = |machine: &mut Machine| {
            for _ in 0..3 {
                self.boot(machine)?;
            }
            Ok(())
        };
        self.scenario("reverted", |machine| self.requested(machine), code, false)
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
        setup.system.load(&mut machine, &setup.old);
        assert!(!boot(&mut machine));
        for _ in 0..2 {
            setup.system.upgrade(&mut machine, &setup.new).unwrap();
            assert!(boot(&mut machine));
            assert!(!boot(&mut machine));
            assert!(!boot(&mut machine));
        }
        setup.system.upgrade(&mut machine, &setup.new).unwrap();
        assert!(boot(&mut machine));
        setup.system.confirm(&mut machine).unwrap();
        assert!(boot(&mut machine));
        assert!(boot(&mut machine));
    }
}

/// Lose power once, at every point.
fn survives_a_loss(code: Code, index: usize, scenario: fn(&Setup) -> Scenario<'_>) {
    let config = &configs()[index];
    let setup = Setup::new(code, config);
    // The image is in several pages, and so is its metadata if they are
    // small enough.
    assert!(setup.old.len() as u32 > 2 * config.page_size());
    match Search::single_loss(0).exhaustive(&scenario(&setup), 0..2) {
        Ok(Stats { runs, .. }) => {
            println!("{runs} runs on {config}");
            assert!(runs > 50);
        }
        Err(failure) => panic!("{failure}"),
    }
}

fn a_confirmed_upgrade_survives_a_loss(code: Code, index: usize) {
    survives_a_loss(code, index, Setup::confirmed);
}

fn a_reverted_upgrade_survives_a_loss(code: Code, index: usize) {
    survives_a_loss(code, index, Setup::reverted);
}

fn an_upgrade_survives_further_losses(code: Code, index: usize) {
    let config = &configs()[index];
    let setup = Setup::new(code, config);
    for scenario in [setup.confirmed(), setup.reverted()] {
        let search = Search::further_losses(2, 1);
        if let Err(failure) = search.sample(&scenario, 0..100) {
            panic!("{failure}");
        }
    }
}

/// Check that the upgrade is over, which is what lets the application clean up.
fn check_finished(system: &System, machine: &mut Machine) {
    assert_eq!(system.clean_up(machine), Ok(()));
}

fn a_new_image_with_a_bad_signature_is_not_installed(code: Code) {
    for config in configs() {
        let mut setup = Setup::new(code, &config);
        // This is the last byte of the signature.
        *setup.new.last_mut().unwrap() ^= 1;
        let scenario = setup.scenario(
            "a bad signature",
            |machine| setup.requested(machine),
            |machine| {
                for _ in 0..2 {
                    assert!(!setup.boot(machine)?);
                }
                Ok(())
            },
            false,
        );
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
