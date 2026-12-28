// SPDX-License-Identifier: Apache-2.0

//! Whole upgrades that lose power at every point, including while the counter is raised.
//!
//! `Lifetime` checks the counter after every boot. It must never be above that of an image
//! that runs, or that a revert may still need, and it has to catch up once an upgrade is
//! over.

use std::cell::{Cell, RefCell};

use sim::{Machine, Scenario, Search, Stats};
use suitboot::flash::Error;

use crate::lifetime::{End, Lifetime, Step};
use crate::setup::{Setup, configs, image, listed};
use crate::system::Code;
use crate::watched;

on_both_and_each_config! {
    upgrades_survive_a_loss,
    refused_upgrades_survive_a_loss,
}

on_both! {
    an_upgrade_survives_two_losses,
}

/// How many seeds decide what interrupted flash reads as.
const SEEDS: u64 = 2;

/// Search the losses. In C, this also checks that the Rust does the same, with the same
/// calls to the flash and the counter.
fn run(code: Code, search: Search, seeds: u64, scenario: impl Fn(Code) -> Stats) {
    let stats = watched::search(code, scenario);
    println!("{search:?}, {seeds} seeds: {stats:?}");
    assert!(stats.runs > 50);
}

fn upgrades(code: Code, index: usize, search: Search, seeds: u64, steps: &[(u64, End)]) {
    let config = &configs()[index];
    run(code, search, seeds, |code| {
        let setup = Setup::new(code, config, [Ok(5), Ok(steps[0].0)]);
        let system = setup.system;
        let mut images = vec![setup.old, setup.new];
        let mut anchors = system.anchors.clone();
        for (&(counter, _), (pages, start)) in steps[1..].iter().zip([("ef", 2), ("gh", 3)]) {
            let next = image(&system, pages, start);
            anchors.push(listed(&next, Ok(counter)));
            images.push(next);
        }
        let lifetime = Lifetime {
            name: format!("counters 5, and then {steps:?}"),
            code,
            config: config.clone(),
            trailer: system.trailer,
            buffer: system.buffer as usize,
            images,
            anchors,
            steps: (steps.iter().zip(1..))
                .map(|(&(_, end), image)| Step { image, end })
                .collect(),
            has_limits: false,
            probe: false,
            counters: (std::iter::once(5))
                .chain(steps.iter().map(|&(counter, _)| counter))
                .collect(),
            record: RefCell::new(None),
        };
        let result = search.exhaustive(&lifetime.scenario(), 0..seeds);
        result.unwrap_or_else(|failure| panic!("{failure}"))
    });
}

/// The first new image is reverted, which must not raise the counter. The next one is lower
/// than that image, but higher than the one that is running. The counter is 0 at first, so
/// the first boot raises it as well.
fn upgrades_survive_a_loss(code: Code, index: usize) {
    let steps = [(7, End::Reverted), (6, End::Kept), (9, End::Kept)];
    upgrades(code, index, Search::single_loss(1), SEEDS, &steps);
}

/// On paged and on sectored flash. A loss while the counter is raised can be the first or
/// the second.
fn an_upgrade_survives_two_losses(code: Code) {
    for index in [0, 1] {
        for end in [End::Kept, End::Reverted] {
            let search = Search::further_losses(2, 0);
            upgrades(code, index, search, 1, &[(7, end)]);
        }
    }
}

/// The application asks for an image that is refused, and then for one that is not.
/// Whatever is interrupted, the first is never started, and the other is installed in the
/// end.
fn refused_upgrades_survive_a_loss(code: Code, index: usize) {
    const HIGHEST: u64 = 6;
    let config = &configs()[index];
    for refused in [4, HIGHEST + 1] {
        run(code, Search::single_loss(1), SEEDS, |code| {
            // The new image of this setup is the one to refuse.
            let mut setup = Setup::new(code, config, [Ok(5), Ok(refused)]);
            let last = image(&setup.system, "ef", 2);
            setup.system.anchors.push(listed(&last, Ok(HIGHEST)));
            let (system, setup) = (&setup.system, &setup);
            // Whether the last image may have been confirmed, so that it can be the only one
            // that is needed.
            let is_confirmed = Cell::new(false);
            // Boot, and give whether the last image runs.
            let boot = |machine: &mut Machine| {
                let start = system.boot(machine);
                let value = machine.counter().sim().inspect();
                assert!(value <= 5 || is_confirmed.get(), "{value}");
                let start = start?;
                let is_last = start == last.start();
                let expected = if is_last { &last } else { &setup.old };
                assert!(setup.is_started(machine, Ok(start), expected), "{start}");
                Ok::<_, Error>(is_last)
            };
            let scenario = Scenario::new(
                format!("one with {refused} is refused, and then one is not"),
                config,
                |machine| {
                    is_confirmed.set(false);
                    let counter = machine.counter().sim();
                    counter.load(5);
                    counter.set_highest(HIGHEST);
                    setup.request(machine);
                },
                |machine| {
                    if !boot(machine)? {
                        // The refusal is over, or this would fail.
                        system.upgrade(machine, last.data())?;
                        assert!(boot(machine)?);
                    }
                    is_confirmed.set(true);
                    system.confirm(machine)?;
                    assert!(boot(machine)?);
                    Ok(())
                },
                |machine| {
                    let value = machine.counter().sim().inspect();
                    if value != HIGHEST {
                        return Err(format!("the counter is {value} in the end"));
                    }
                    machine.check_image(config.slots().primary(), 0, &last)
                },
            )
            .with_unstable_trailer(system.trailer);
            let result = Search::single_loss(1).exhaustive(&scenario, 0..SEEDS);
            result.unwrap_or_else(|failure| panic!("{failure}"))
        });
    }
}
