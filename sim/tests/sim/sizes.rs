// SPDX-License-Identifier: Apache-2.0

//! Whole upgrades between images of different sizes, in both directions.
//!
//! Nothing past the end of either image may be read, as it can have bad ECC, or be
//! erased where that cannot be read. The machine checks every read against the sizes, so
//! that does not depend on what is there. What is there is chosen from the sizes as well,
//! and never from what the code says that it copies. A page that the code forgets would
//! otherwise not be noticed.

use std::cell::Cell;

use sim::{Config, Machine, Past, Scenario, Search, Stats};
use simflash::Unstable;
use suitboot::flash::Error;

use crate::hash_swap::{Code, Room};
use crate::prepare::ask;
use crate::request::System;
use crate::swap::tiny;
use crate::upgrades::download;
use crate::{part, seeds, unreadable};

upgrade_on_both_in_parts! {
    a_new_image_can_be_kept,
    an_old_image_comes_back,
    an_old_image_that_is_not_good_is_replaced,
    an_old_image_comes_back_after_further_losses,
}

/// Which image is larger, by whole pages or by part of one, or neither. Some fill their
/// last page, or have only a few bytes of it.
const IMAGES: [(&str, &str); 15] = [
    ("a/", "b."),
    ("a", "b/"),
    ("a.", "b"),
    ("a", "bc"),
    ("ab", "c"),
    ("ab/", "c/"),
    ("a/", "bc."),
    ("ab.", "cd/"),
    ("ab", "cd."),
    ("ab/", "cd/"),
    // The first copy of the install leaves what looks like the end of the old image, so it
    // does not show that the install has started.
    ("ab/", "cb"),
    ("abc", "d"),
    ("abc.", "de/"),
    ("a", "bcd"),
    ("a.", "bcd/"),
];

/// Every kind of flash: with ECC or without, with each erased value or none, and some
/// where erased flash cannot be read. In some, the copy of the last page of the old image
/// shares a page with the table.
fn configs() -> Vec<Config> {
    let mut configs = tiny();
    for count in [1, 2] {
        let shared = [Config::tiny_shared(count), Config::tiny_shared_pair(count)];
        configs.extend(shared.map(Config::with_ecc));
        configs.extend(unreadable::limited(count));
    }
    configs.extend(unreadable::configs());
    configs
}

/// Every system to test, each with every kind of contents past the images.
fn systems(code: Code, index: usize) -> impl Iterator<Item = System> {
    let work = configs().into_iter().flat_map(move |config| {
        let room = Room::new(code, &config);
        let largest = room.pages(&config) as u32;
        let system = move |(old, new)| System::new(code, &config, old, new);
        let fits = move |system: &System| system.count <= largest;
        IMAGES.map(system).into_iter().filter(fits)
    });
    part(work, index).flat_map(|system| {
        Past::ALL.map(|past| System {
            past,
            config: system.config.clone(),
            old: system.old.clone(),
            new: system.new.clone(),
            ..system
        })
    })
}

fn name(system: &System, what: &str) -> String {
    let (old, new) = (system.old.size(), system.new.size());
    let past = system.past;
    format!(
        "{what} in {}, {old:#x} to {new:#x}, {past:?}",
        system.code.name()
    )
}

/// Boot until the old image is back. While the new one runs, it writes past its end.
fn revert(
    system: &System,
    machine: &mut Machine,
    past: Past,
    installs: &Cell<u64>,
) -> Result<(), Error> {
    for _ in 0..6 {
        system.boot(machine)?;
        if !system.has(machine, &system.new) {
            assert!(system.has(machine, &system.old), "the old image is broken");
            return Ok(());
        }
        installs.set(installs.get() + 1);
        past.put_after_new(machine, &system.old, &system.new);
        machine.limit_reads_after_test();
    }
    panic!("the old image never came back");
}

/// Confirm the new image, once it is there. A loss before that lets the old one come
/// back, which then asks again.
fn keep(system: &System, machine: &mut Machine, installs: &Cell<u64>) -> Result<(), Error> {
    // Nothing is written there again, so it has to be stable.
    let past = match system.past {
        Past::Expected => Past::Garbage,
        past => past,
    };
    for _ in 0..6 {
        system.boot(machine)?;
        if system.has(machine, &system.new) {
            installs.set(installs.get() + 1);
            past.put_after_new(machine, &system.old, &system.new);
            system.confirm(machine)?;
            return system.boot(machine);
        }
        assert!(system.has(machine, &system.old), "the old image is broken");
        system.clean_up(machine)?;
        download(machine, system.room, &system.new)?;
        system.limit_reads(machine);
        system.request(machine)?;
    }
    panic!("the new image was not kept");
}

fn test(code: Code, index: usize, is_kept: bool, search: Search, count: u64) {
    let mut total = Stats::default();
    let installs = Cell::new(0);
    for system in systems(code, index) {
        let scenario = Scenario::new(
            name(&system, if is_kept { "confirm" } else { "revert" }),
            &system.config,
            |machine| {
                system.load(machine);
                ask(&system, machine);
            },
            |machine| {
                if is_kept {
                    keep(&system, machine, &installs)
                } else {
                    revert(&system, machine, system.past, &installs)
                }
            },
            |machine| {
                let slots = system.config.slots();
                let (primary, upgrade, page) = if is_kept {
                    (&system.new, &system.old, 1)
                } else {
                    (&system.old, &system.new, 0)
                };
                machine.check_image(slots.primary(), 0, primary)?;
                machine.check_image(slots.upgrade(), page, upgrade)
            },
        )
        .with_unstable_trailer(system.room.trailer);
        match search.exhaustive(&scenario, 0..count) {
            Ok(stats) => total.add(stats),
            Err(failure) => panic!("{failure}"),
        }
    }
    println!("{total:?}, {} installs", installs.get());
    assert!(installs.get() > 0);
}

fn a_new_image_can_be_kept(code: Code, index: usize) {
    test(code, index, true, Search::single_loss(0), 1);
}

fn an_old_image_comes_back(code: Code, index: usize) {
    test(code, index, false, Search::single_loss(0), seeds(code, 2));
}

fn an_old_image_comes_back_after_further_losses(code: Code, index: usize) {
    let mut total = Stats::default();
    for (number, mut system) in systems(code, index).enumerate() {
        let past = system.past;
        if past == Past::Expected {
            // If the request is given up, nothing is written after the old image.
            system.past = Past::Garbage;
        }
        let scenario = Scenario::new(
            name(&system, "revert"),
            &system.config,
            |machine| {
                system.load(machine);
                ask(&system, machine);
            },
            |machine| revert(&system, machine, past, &Cell::new(0)),
            |machine| machine.check_image(system.config.slots().primary(), 0, &system.old),
        )
        .with_unstable_trailer(system.room.trailer);
        let seed = number as u64 * 100;
        match Search::further_losses(2, 1).sample(&scenario, seed..seed + seeds(code, 20)) {
            Ok(stats) => total.add(stats),
            Err(failure) => panic!("{failure}"),
        }
    }
    println!("{total:?}");
}

/// Only the new image is copied, so what the old one has past its end stays.
fn an_old_image_that_is_not_good_is_replaced(code: Code, index: usize) {
    let mut total = Stats::default();
    for mut system in systems(code, index) {
        let after_old = system.past;
        if system.past == Past::Expected {
            // Nothing is written there in the upgrade slot.
            system.past = Past::Garbage;
        }
        let slots = *system.config.slots();
        let scenario = Scenario::new(
            name(&system, "replace"),
            &system.config,
            |machine| {
                system.load(machine);
                after_old.put_after_old(machine, &system.old, &system.new);
                machine.corrupt(slots.primary(), 1, 1);
                ask(&system, machine);
            },
            |machine| system.boot(machine),
            |machine| {
                machine.check_image(slots.primary(), 0, &system.new)?;
                machine.check_image(slots.upgrade(), 0, &system.new)
            },
        )
        .with_unstable_trailer(system.room.trailer);
        match Search::single_loss(0).exhaustive(&scenario, 0..1) {
            Ok(stats) => total.add(stats),
            Err(failure) => panic!("{failure}"),
        }
    }
    println!("{total:?}");
    assert!(total.runs > 0);
}

/// The check of what is read does not depend on what is there.
#[test]
fn a_read_past_an_image_is_reported() {
    let config = Config::tiny_sectored();
    let system = System::new(&sim::RustCode, &config, "a/", "b/");
    for (slot, size) in [
        (config.slots().primary(), system.old.size()),
        (config.slots().upgrade(), system.new.size()),
    ] {
        for (len, is_good) in [(size, true), (size + 1, false)] {
            let mut machine = Machine::new(&config, 1, Unstable::Varying);
            system.load(&mut machine);
            machine.load(config.slots().upgrade(), 0, &system.new);
            machine.limit_reads(system.room.trailer, system.old.size(), system.new.size());
            let result = machine.run(None, |machine| {
                let flash = &*machine.devices()[slot.device()];
                flash.read_unstable(slot.offset(), &mut vec![0; len as usize])
            });
            assert_eq!(result == Ok(Ok(())), is_good, "{result:?}");
            // It is reported again when the machine is dropped.
            let dropped = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| drop(machine)));
            assert_eq!(dropped.is_ok(), is_good);
        }
    }
}
