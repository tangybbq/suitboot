// SPDX-License-Identifier: Apache-2.0

//! Upgrades with signed images of different sizes, where nothing past the end of either
//! can be read. The tests for SUIT have this file too.
//!
//! An image says how long it is, so the machine can check every read against that,
//! including those of the metadata.

use sim::{CCode, Config, Implementation, Machine, Past, Scenario, Search, Stats};
use suitboot::flash::Error;

use crate::system::Code;
use crate::upgrades::Setup;
use crate::{configs, format, watched};

on_both_and_each_config! {
    a_new_image_of_another_size_can_be_kept,
    an_old_image_of_another_size_comes_back,
    an_old_image_that_is_not_good_is_replaced,
}

/// What happens to the new image.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum End {
    Kept,
    Reverted,
    /// There is no old one to go back to, as it is damaged.
    Replaced,
}

/// One upgrade.
struct Case {
    setup: Setup,
    past: Past,
    end: End,
}

impl Case {
    fn new(code: Code, config: &Config, bodies: (usize, usize), past: Past, end: End) -> Self {
        Case {
            setup: Setup::with_bodies(code, config, bodies.0, bodies.1),
            past,
            end,
        }
    }

    /// The new image is there. If it is kept or only copied, nothing after it is written
    /// again, so that has to be stable.
    fn stable_past(&self) -> Past {
        match self.past {
            Past::Expected => Past::Garbage,
            past => past,
        }
    }

    fn load(&self, machine: &mut Machine) {
        let slot = self.setup.system.config.slots().primary();
        self.setup.system.load(machine, self.setup.old.data());
        self.past
            .put_after_old(machine, &self.setup.old, &self.setup.new);
        if self.end == End::Replaced {
            // This is in the body, so the header still says how long the image is.
            machine.corrupt(slot, self.setup.old.start() + 38, 1);
        }
    }

    fn upgrade(&self, machine: &mut Machine) -> Result<(), Error> {
        let system = &self.setup.system;
        system.clean_up(machine)?;
        system.download(machine, self.setup.new.data())?;
        let past = if self.end == End::Replaced {
            self.stable_past()
        } else {
            self.past
        };
        past.put_after_download(machine, system.trailer, &self.setup.old, &self.setup.new);
        machine.limit_reads(system.trailer, self.setup.old.size(), self.setup.new.size());
        system.request(machine)
    }

    fn run(&self, machine: &mut Machine) -> Result<(), Error> {
        let mut was_tested = false;
        for _ in 0..6 {
            let is_new = self.setup.boot(machine)?;
            match (self.end, is_new) {
                (End::Kept, true) => {
                    let past = self.stable_past();
                    past.put_after_new(machine, &self.setup.old, &self.setup.new);
                    self.setup.system.confirm(machine)?;
                    return self.setup.boot(machine).map(|_| ());
                }
                (End::Kept, false) => self.upgrade(machine)?,
                (End::Reverted, true) => {
                    assert!(!was_tested, "the new image was started again");
                    was_tested = true;
                    self.past
                        .put_after_new(machine, &self.setup.old, &self.setup.new);
                    machine.limit_reads_after_test();
                }
                (End::Reverted, false) | (End::Replaced, true) => return Ok(()),
                (End::Replaced, false) => panic!("a damaged image was started"),
            }
        }
        panic!("the upgrade never finished");
    }

    fn check(&self, machine: &Machine) -> Result<(), String> {
        let slots = self.setup.system.config.slots();
        let (primary, upgrade, page) = match self.end {
            End::Kept => (&self.setup.new, &self.setup.old, 1),
            End::Reverted => (&self.setup.old, &self.setup.new, 0),
            End::Replaced => (&self.setup.new, &self.setup.new, 0),
        };
        machine.check_image(slots.primary(), 0, primary)?;
        machine.check_image(slots.upgrade(), page, upgrade)
    }

    fn scenario(&self) -> Scenario<'_> {
        let (old, new) = (self.setup.old.size(), self.setup.new.size());
        Scenario::new(
            format!("{:?}, {old:#x} to {new:#x}, {:?}", self.end, self.past),
            &self.setup.system.config,
            |machine| {
                self.load(machine);
                self.upgrade(machine).unwrap();
            },
            |machine| self.run(machine),
            |machine| self.check(machine),
        )
        .with_unstable_trailer(self.setup.system.trailer)
    }
}

/// Lose power once at every point, in upgrades to a larger image, a smaller one, and one
/// with the same number of pages.
fn test(code: Code, index: usize, end: End) {
    let mut total = Stats::default();
    let config = &configs()[index];
    let unreadable = config.clone().with_unreadable_erased();
    for config in [config.clone().with_ecc(), unreadable.clone()] {
        let page = config.page_size() as usize;
        for (number, bodies) in format::bodies(page).into_iter().enumerate() {
            for (at, past) in Past::ALL.into_iter().enumerate() {
                // Every kind is used in both directions. The signatures take several times
                // as long in C, so it only gets one kind for each pair, and is compared
                // with the Rust.
                let is_left_out = if code.name() == CCode.name() {
                    at != (number + index) % 4 || config != unreadable
                } else {
                    (at + number) % 2 == 1 && number > 1
                };
                if is_left_out {
                    continue;
                }
                total.add(watched::search(code, |code| {
                    let case = Case::new(code, &config, bodies, past, end);
                    let largest = case.setup.system.largest;
                    assert!(case.setup.old.size().max(case.setup.new.size()) <= largest);
                    let result = Search::single_loss(0).exhaustive(&case.scenario(), 0..1);
                    result.unwrap_or_else(|failure| panic!("{failure}"))
                }));
            }
        }
    }
    println!("{total:?}");
    assert!(total.runs > 100);
}

fn a_new_image_of_another_size_can_be_kept(code: Code, index: usize) {
    test(code, index, End::Kept);
}

fn an_old_image_of_another_size_comes_back(code: Code, index: usize) {
    test(code, index, End::Reverted);
}

fn an_old_image_that_is_not_good_is_replaced(code: Code, index: usize) {
    test(code, index, End::Replaced);
}
