// SPDX-License-Identifier: Apache-2.0

//! Whole upgrades that lose power at every point.

use std::cell::RefCell;

use sim::{Machine, Scenario, Search, Stats};
use suitboot::flash::Error;

use crate::lifetime::{End, Lifetime, Step};
use crate::setup::{Setup, configs, image, listed};
use crate::system::Code;
use crate::watched;

on_both_and_each_config! {
    a_refused_upgrade_survives_a_loss,
    accepted_upgrades_survive_a_loss,
}

/// How many seeds decide what interrupted flash reads as.
const SEEDS: u64 = 2;

/// Search the losses. In C, this also checks that the Rust does the same, with the same
/// calls to the flash.
fn search(code: Code, scenario: impl Fn(Code) -> Stats) {
    let stats = watched::search(code, scenario);
    println!("{stats:?}");
    assert!(stats.runs > 50);
}

fn every_loss(scenario: &Scenario<'_>) -> Stats {
    let result = Search::single_loss(1).exhaustive(scenario, 0..SEEDS);
    result.unwrap_or_else(|failure| panic!("{failure}"))
}

/// The application asks for an older image, and then for a newer one. Whatever is
/// interrupted, the older one is never started, and the newer one is installed in the end.
fn a_refused_upgrade_survives_a_loss(code: Code, index: usize) {
    let config = &configs()[index];
    search(code, |code| {
        // The new image of this setup is the older one.
        let mut setup = Setup::new(code, config, [Ok(5), Ok(4)]);
        let newer = image(&setup.system, "ef", 2);
        setup.system.anchors.push(listed(&newer, Ok(6)));
        let (system, setup) = (&setup.system, &setup);
        // Boot, and give whether the newer image runs.
        let boot = |machine: &mut Machine| {
            let start = system.boot(machine)?;
            let is_newer = start == newer.start();
            let expected = if is_newer { &newer } else { &setup.old };
            assert!(setup.is_started(machine, Ok(start), expected), "{start}");
            Ok::<_, Error>(is_newer)
        };
        let scenario = Scenario::new(
            "an older image, and then a newer one",
            config,
            |machine| setup.request(machine),
            |machine| {
                if !boot(machine)? {
                    // The refusal is over, or this would fail.
                    system.upgrade(machine, newer.data())?;
                    assert!(boot(machine)?);
                }
                system.confirm(machine)?;
                assert!(boot(machine)?);
                Ok(())
            },
            |machine| machine.check_image(config.slots().primary(), 0, &newer),
        )
        .with_unstable_trailer(system.trailer);
        every_loss(&scenario)
    });
}

/// The first new image is reverted, which goes back to a lower number. The next one is
/// lower than that image, but higher than the one that is running. An install that was
/// interrupted is resumed, wherever that was.
fn accepted_upgrades_survive_a_loss(code: Code, index: usize) {
    let config = &configs()[index];
    search(code, |code| {
        let setup = Setup::new(code, config, [Ok(5), Ok(7)]);
        let next = image(&setup.system, "ef", 2);
        let mut anchors = setup.system.anchors.clone();
        anchors.push(listed(&next, Ok(6)));
        let lifetime = Lifetime {
            name: "counters 5, 7 and 6".into(),
            code,
            config: config.clone(),
            trailer: setup.system.trailer,
            buffer: setup.system.buffer as usize,
            images: vec![setup.old, setup.new, next],
            anchors,
            steps: vec![
                Step {
                    image: 1,
                    end: End::Reverted,
                },
                Step {
                    image: 2,
                    end: End::Kept,
                },
            ],
            has_limits: false,
            probe: false,
            record: RefCell::new(None),
        };
        every_loss(&lifetime.scenario())
    });
}
