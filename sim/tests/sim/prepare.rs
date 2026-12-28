// SPDX-License-Identifier: Apache-2.0

//! What the bootloader does between a request and the first change to an image.
//!
//! `lifetimes` searches whole upgrades, which includes this. These cover what
//! those do not: configurations where the copy and the table take many writes, and
//! what may be wrong when the bootloader starts.

use sim::{Call, Config, Machine, Search, Stats, record};
use simflash::Unstable;
use suitboot::flash::Error;
use suitboot::layout::Slot;
use suitboot::table::Sizes;

use crate::authentication::points_to_prepare;
use crate::damage::refusing;
use crate::hash_swap::Code;
use crate::hash_table::is_sectored;
use crate::part;
use crate::request::System;
use crate::swap::tiny;

upgrade_on_both! {
    resets_do_no_harm_if_there_is_progress,
    a_reset_after_every_write_ends_the_request,
    what_was_not_written_by_the_bootloader_is_refused,
    a_copy_that_is_complete_is_checked,
    only_the_last_piece_is_written_again,
    a_blank_copy_next_to_the_table_is_not_written,
    the_old_image_need_not_be_good,
    the_table_has_the_size_of_each_image,
    what_is_past_the_new_image_does_not_matter,
}

upgrade_on_both_in_parts! {
    a_loss_does_no_harm_wherever_it_is,
    a_long_copy_survives_losses,
}

/// Configurations where the copy shares pages with the table and the marks, and
/// one of them takes several writes, with the pages of images for them.
fn in_pieces() -> [(Config, &'static str, &'static str); 3] {
    [
        (Config::shared_in_pieces(), "a", "b"),
        (Config::tiny_shared(4), "abcd", "efgh"),
        (Config::tiny_shared_pair(4), "abcd", "efgh"),
    ]
}

/// A machine where an upgrade was requested.
fn requested(system: &System, seed: u64) -> Machine {
    let mut machine = Machine::new(&system.config, seed, Unstable::Varying);
    system.load(&mut machine);
    ask(system, &mut machine);
    machine
}

/// Nothing would show later whether a blank piece had been written, so it is left out
/// if erased flash can be read. Otherwise it is written, as `unreadable` tests.
fn a_blank_copy_next_to_the_table_is_not_written(code: Code) {
    for config in [Config::tiny_shared(1), Config::tiny_shared_pair(1)] {
        let [blank, other] = ["_", "a"].map(|old| points(&System::new(code, &config, old, "b")));
        assert!(blank < other, "{blank} and {other} points: {config}");
    }
}

/// Everything that the application does to ask for the new image.
pub fn ask(system: &System, machine: &mut Machine) {
    system.clean_up(machine).unwrap();
    crate::upgrades::download(machine, system.room, &system.new).unwrap();
    system.limit_reads(machine);
    system.request(machine).unwrap();
}

pub fn boot(system: &System, machine: &mut Machine) {
    let result = machine.run(None, |machine| system.boot(machine));
    assert_eq!(result, Ok(Ok(())), "{}", system.config);
}

/// How many points it takes to prepare the swap.
fn points(system: &System) -> u64 {
    points_to_prepare(&mut requested(system, 0), system.old.size(), |devices| {
        let anchors = system.anchors();
        let buffer = &mut vec![0; system.buffer];
        let slots = system.config.slots();
        system
            .code
            .boot(devices, slots, &anchors, buffer)
            .map(|_| ())
    })
}

/// Go on from wherever it is, install the new image, and put the old one back.
fn install_and_revert(system: &System, machine: &mut Machine, what: &str) {
    for image in [&system.new, &system.old] {
        boot(system, machine);
        assert!(system.has(machine, image), "{what}: {}", system.config);
    }
    let slot = system.config.slots().upgrade();
    machine.check_image(slot, 0, &system.new).unwrap();
}

/// Check that a request was given up, that the old image runs, and that the
/// application can then ask again.
fn check_given_up(system: &System, machine: &mut Machine, what: &str) {
    assert!(system.has(machine, &system.old), "{what}");
    let result = machine.run(None, |machine| {
        system.boot(machine)?;
        assert_eq!(machine.board().points(), 0, "{what}: an idle boot wrote");
        Ok(())
    });
    assert_eq!(result, Ok(Ok(())), "{what}");
    ask(system, machine);
    install_and_revert(system, machine, what);
}

/// Letters for the pages of the largest images, which have nothing in common.
fn largest(code: Code, config: &Config) -> (String, String) {
    let count = crate::hash_swap::Room::new(code, config).pages(config);
    let letters = "abcdefghijklmnopqrstuvwxyzABCDEFGHIJKLMNOPQRSTUVWXYZ";
    (letters[..count].into(), letters[count..2 * count].into())
}

/// Every configuration, with the largest images. On sectored flash the copy then
/// goes in the page with the table, if it can.
fn a_loss_does_no_harm_wherever_it_is(code: Code, index: usize) {
    let mut configs = Config::all();
    configs.extend([1, 2].map(Config::tiny_shared));
    configs.extend([1, 2].map(Config::tiny_shared_pair));
    configs.extend(in_pieces().map(|(config, ..)| config));
    let mut count = 0;
    for config in part(configs, index) {
        let (old, new) = largest(code, &config);
        let system = System::new(code, &config, &old, &new);
        // The large sectors take many writes, which are all alike, and long to
        // hash. An odd step gets to every point of a write.
        let most = if config.page_size() > 4096 { 25 } else { 400 };
        let points = points(&system);
        let step = (points / most) | 1;
        let last = points.saturating_sub(5)..points;
        for limit in (0..points).step_by(step as usize).chain(last) {
            let mut machine = requested(&system, limit);
            let result = machine.run(Some(limit), |machine| system.boot(machine));
            assert_eq!(result, Ok(Err(Error::PowerLoss)));
            assert!(system.has(&machine, &system.old), "{limit}: {config}");
            install_and_revert(&system, &mut machine, &format!("point {limit}"));
            count += 1;
        }
    }
    println!("{count} points");
}

/// The same configurations as in the next tests, with every sequence of a loss or
/// two and a reset.
fn a_long_copy_survives_losses(code: Code, index: usize) {
    let mut total = Stats::default();
    let work = in_pieces().into_iter().flat_map(|images| {
        [Search::single_loss(1), Search::further_losses(2, 0)]
            .map(|search| (images.clone(), search))
    });
    for ((config, old, new), search) in part(work, index) {
        let system = System::new(code, &config, old, new);
        match search.exhaustive(&system.scenario(), 0..1) {
            Ok(stats) => total.add(stats),
            Err(failure) => panic!("{failure}"),
        }
    }
    println!("{total:?}");
    assert!(total.exhausted > 0);
}

/// A device may only allow a write to be repeated once. If every boot gets one
/// write further than the last, that is enough, even if none of them completes.
fn resets_do_no_harm_if_there_is_progress(code: Code) {
    for (config, old, new) in in_pieces() {
        let system = System::new(code, &config, old, new);
        let writes = points(&system) / 4;
        assert!(writes >= 5, "{config}");
        let mut machine = requested(&system, 0);
        // Each repeats the last write of the one before, and does one more.
        for number in 1..writes - 1 {
            let result = machine.run(Some(7), |machine| system.boot(machine));
            assert_eq!(result, Ok(Err(Error::PowerLoss)), "boot {number}: {config}");
            assert!(system.has(&machine, &system.old));
        }
        install_and_revert(&system, &mut machine, "resets");
    }
}

/// Without that progress, the device refuses the write in the end, or does it
/// wrongly. That must not leave a request that can neither go on nor be cleaned
/// up.
fn a_reset_after_every_write_ends_the_request(code: Code) {
    let mut configs = tiny();
    configs.extend(in_pieces().map(|(config, ..)| config));
    let mut given_up = 0;
    for config in configs {
        let (old, new) = largest(code, &config);
        let system = System::new(code, &config, &old, &new);
        let points = points(&system);
        // Whether the device notices depends on the seed.
        for (seed, first) in [0, 1].into_iter().flat_map(|seed| {
            let first = (3..points).step_by(4);
            first.map(move |first| (seed, first))
        }) {
            let what = format!("reset at {first}, seed {seed}: {config}");
            let mut machine = requested(&system, seed);
            machine.set_expendable(config.preparation_space(system.room.trailer));
            let result = machine.run(Some(first), |machine| system.boot(machine));
            assert_eq!(result, Ok(Err(Error::PowerLoss)), "{what}");
            // The next one repeats that write and no more, and the one after it
            // tries to.
            let mut is_over = false;
            for _ in 0..3 {
                let result = machine.run(Some(3), |machine| system.boot(machine));
                assert_eq!(result, Ok(Err(Error::PowerLoss)), "{what}");
                is_over |= machine.exhausted() > 0;
            }
            boot(&system, &mut machine);
            if is_over {
                assert!(is_sectored(&config), "{what}");
                check_given_up(&system, &mut machine, &what);
                given_up += 1;
            } else {
                assert!(system.has(&machine, &system.new), "{what}");
            }
        }
    }
    println!("{given_up} were given up");
    assert!(given_up > 0);
}

/// Something else in the pages that are shared with the marks, after a request
/// that found them blank. It cannot be erased without losing the marks. The old
/// image starts, and the application can clean up, wherever it is.
///
/// If it is where the first write goes, the bootloader takes it for a write that
/// was interrupted. A real device refuses to write over it, or does that wrongly.
fn what_was_not_written_by_the_bootloader_is_refused(code: Code) {
    let mut configs = tiny();
    configs.retain(is_sectored);
    configs.extend(in_pieces().map(|(config, ..)| config));
    let work = configs.into_iter().flat_map(|config| {
        // The table of small images leaves some of its space unused. An old image that ends
        // early does the same in the page of the copy.
        let (old, new) = largest(code, &config);
        [
            (format!("{old}."), new.clone()),
            (old, new),
            ("a".into(), "b".into()),
        ]
        .map(|images| (config.clone(), images))
    });
    for (config, (old, new)) in work {
        let system = System::new(code, &config, &old, &new);
        let slot = config.slots().upgrade();
        let device = &config.devices()[slot.device()];
        let write_size = device.write_size();
        let erased = device.erased_value().unwrap();

        // There can be a gap before the table, which is never looked at.
        let trailer = system.room.trailer;
        let space = config.preparation_space(trailer);
        let end = space.end - slot.offset();
        let mut machine = requested(&system, 1);
        boot(&system, &mut machine);
        let found = machine.inspect(slot, trailer, end - trailer).unwrap();
        let table = trailer + found.iter().position(|&byte| byte != erased).unwrap() as u32;

        // A copy that does not go in the page with the table has one of its own.
        let copy = system.count * config.page_size()..trailer;
        let copy = if copy.end - copy.start < config.page_size() {
            copy
        } else {
            0..0
        };
        for offset in copy.chain(table..end).step_by(write_size as usize) {
            for other in [0x5a, !erased] {
                let what = format!("{other:#x} at {offset:#x}: {config}");
                let mut machine = requested(&system, 1);
                let mut unit = vec![erased; write_size as usize];
                unit[write_size as usize - 1] = other;
                machine.load_bytes(slot, offset, &unit);
                // What is there looks as if the copies were made, so they are read. A
                // device that refuses a write also reads what is there first.
                machine.allow_all_reads();
                let result = machine.run(None, |machine| {
                    refusing(machine, |devices| {
                        let anchors = system.anchors();
                        let buffer = &mut vec![0; system.buffer];
                        code.boot(devices, config.slots(), &anchors, buffer)
                            .map(|_| ())
                    })
                });
                assert_eq!(result, Ok(Ok(())), "{what}");
                check_given_up(&system, &mut machine, &what);
            }
        }
    }
}

/// Once the table was begun, the copies in pages of their own count as complete, and are
/// not made again. If one is damaged, the request is given up while the old image is whole.
fn a_copy_that_is_complete_is_checked(code: Code) {
    let mut count = 0;
    for config in [Config::tiny_sectored(), Config::tiny_shared(4)] {
        let system = System::new(code, &config, "abc", "d");
        let slot = config.slots().upgrade();
        let points = points(&system);
        // The last of these are writes of the table and of "started".
        for limit in points - 12..points {
            for page in 1..=3 {
                let mut machine = requested(&system, limit);
                let result = machine.run(Some(limit), |machine| system.boot(machine));
                assert_eq!(result, Ok(Err(Error::PowerLoss)));
                machine.corrupt(slot, page * config.page_size() + 5, 1);
                boot(&system, &mut machine);
                let what = format!("page {page} after point {limit}: {config}");
                check_given_up(&system, &mut machine, &what);
                count += 1;
            }
        }
    }
    println!("{count} cases");
}

/// What can be wrong with the old image.
#[derive(Clone, Copy, Debug)]
enum Problem {
    /// Nothing says that it can be trusted.
    Unknown,
    /// There is none.
    Blank,
    /// It has a wrong bit.
    Damaged,
}

/// The sizes that the table has, from its header.
fn table_sizes(system: &System, machine: &Machine) -> Sizes {
    let slot = system.config.slots().upgrade();
    let start = system.room.trailer;
    let device = &system.config.devices()[slot.device()];
    // It may not start in the first unit. The marks after it can be unreadable.
    let table = (start..slot.size())
        .step_by(device.write_size() as usize)
        .find(|&at| {
            let unit = machine.inspect(slot, at, device.write_size()).unwrap();
            unit.iter().any(|&byte| Some(byte) != device.erased_value())
        });
    let field = |offset| {
        let bytes = machine.inspect(slot, table.unwrap() + offset, 4).unwrap();
        u32::from_le_bytes(bytes.try_into().unwrap())
    };
    Sizes::new(field(8), field(12))
}

/// The new image is installed whatever is in the primary slot. If that cannot be
/// started, it is not kept, and nothing else in the upgrade slot changes. The old
/// image is the largest there can be. `old_image` has more tests of this.
fn the_old_image_need_not_be_good(code: Code) {
    let mut configs = tiny();
    configs.extend([Config::tiny_shared(2), Config::tiny_shared_pair(2)]);
    configs.push(Config::shared_in_pieces());
    for config in configs {
        let (old, _) = largest(code, &config);
        let system = System::new(code, &config, &old, "Z");
        let slots = config.slots();
        for problem in [Problem::Unknown, Problem::Blank, Problem::Damaged] {
            let what = format!("{problem:?}: {config}");
            let mut machine = Machine::new(&config, 1, Unstable::Varying);
            match problem {
                Problem::Unknown => system.load(&mut machine),
                Problem::Blank => (),
                Problem::Damaged => {
                    system.load(&mut machine);
                    machine.corrupt(slots.primary(), 3, 1);
                }
            }
            ask(&system, &mut machine);
            let upgrade = machine.inspect(slots.upgrade(), 0, system.room.trailer);
            let images = [system.new.clone()];
            let anchors = match problem {
                Problem::Unknown => vec![system.new.trust_anchor()],
                _ => system.anchors(),
            };
            // The old one is not accepted, so it does not come back.
            for _ in 0..2 {
                let result = machine.run(None, |machine| {
                    let buffer = &mut vec![0; system.buffer];
                    let start = code.boot(&mut machine.devices(), slots, &anchors, buffer)?;
                    machine.check_start(&start, &images).unwrap();
                    Ok(())
                });
                assert_eq!(result, Ok(Ok(())), "{what}");
            }
            let after = machine.inspect(slots.upgrade(), 0, system.room.trailer);
            assert!(after == upgrade, "{what}");
        }
    }
}

/// Each image says how large it is, and the table has that. It includes pages that are
/// blank, or that do not change.
fn the_table_has_the_size_of_each_image(code: Code) {
    let mut configs = tiny();
    configs.extend([Config::tiny_shared(3), Config::tiny_shared_pair(3)]);
    for config in configs {
        for (old, new) in [
            ("a", "b"),
            ("a", "bcd"),
            ("abc", "d"),
            ("ab", "cb"),
            ("ab-", "cd"),
            ("ab", "c--"),
            ("a-c", "a-d"),
            ("ab/", "c."),
            ("a/", "bcd."),
            ("ab.", "cd/"),
        ] {
            let system = System::new(code, &config, old, new);
            if system.count > system.room.pages(&config) as u32 {
                continue;
            }
            let mut machine = requested(&system, 1);
            boot(&system, &mut machine);
            let what = format!("{old} and {new}: {config}");
            assert!(system.has(&machine, &system.new), "{what}");
            let sizes = Sizes::new(system.old.size(), system.new.size());
            assert_eq!(table_sizes(&system, &machine), sizes, "{what}");
            boot(&system, &mut machine);
            assert!(system.has(&machine, &system.old), "{what}");
        }
    }
}

/// The largest images cannot use all of their last page. What is in the rest of that
/// page, or in any other page after a shorter image, is not looked at.
fn what_is_past_the_new_image_does_not_matter(code: Code) {
    for config in [Config::tiny_shared(2), Config::tiny_shared_pair(2)] {
        let slot: Slot = config.slots().upgrade();
        let write_size = config.devices()[slot.device()].write_size();
        for (old, new) in [("ab", "c"), ("ab", "cd"), ("a", "c"), ("ab.", "c/")] {
            let system = System::new(code, &config, old, new);
            let rest = system.new.size()..2 * config.page_size();
            assert!(!rest.is_empty());
            let start = rest.start.next_multiple_of(write_size);
            for offset in (start..rest.end).step_by(write_size as usize) {
                let what = format!("{old} and {new}, {offset:#x}: {config}");
                let mut machine = requested(&system, 1);
                machine.load_erased(slot, start..rest.end);
                machine.load_bytes(slot, offset, &vec![0x5a; write_size as usize]);
                install_and_revert(&system, &mut machine, &what);
            }
        }
    }
}

/// A device may not allow a write to be repeated often, so only the last piece is.
/// Once "started" has begun, that is no longer in the copy or the table.
fn only_the_last_piece_is_written_again(code: Code) {
    let (mut again, mut started) = (0, 0);
    let mut configs = tiny();
    configs.retain(is_sectored);
    configs.extend(in_pieces().map(|(config, ..)| config));
    for config in configs {
        let (old, new) = largest(code, &config);
        let system = System::new(code, &config, &old, &new);
        let slot = config.slots().upgrade();
        let space = config.preparation_space(system.room.trailer);
        let erased = config.upgrade_blank_value();
        let end = space.end - slot.offset();
        let marks = |machine: &Machine| machine.inspect(slot, end, slot.size() - end);
        for limit in 1..points(&system) {
            let mut machine = requested(&system, 1);
            let before = marks(&machine);
            let result = machine.run(Some(limit), |machine| system.boot(machine));
            assert_eq!(result, Ok(Err(Error::PowerLoss)));
            let has_started = marks(&machine) != before;
            // What cannot be read has something in it.
            let write_size = config.devices()[slot.device()].write_size();
            let used: Vec<_> = (0..slot.size())
                .step_by(write_size as usize)
                .filter(|&at| {
                    let unit = machine.inspect(slot, at, write_size);
                    !unit.is_ok_and(|unit| unit.iter().all(|&byte| byte == erased))
                })
                .collect();

            let mut repeated = Vec::new();
            let result = machine.run(None, |machine| {
                let anchors = system.anchors();
                let buffer = &mut vec![0; system.buffer];
                let (result, calls) = record(machine.devices(), None, |devices| {
                    code.boot(devices, config.slots(), &anchors, buffer)
                        .map(|_| ())
                });
                for (call, _) in calls {
                    let Call::Write(device, offset, data) = call else {
                        continue;
                    };
                    if device != slot.device() || !space.contains(&offset) {
                        continue;
                    }
                    let start = offset - slot.offset();
                    let written = start..start + data.len() as u32;
                    if used.iter().any(|at| written.contains(at)) {
                        repeated.push(offset);
                    }
                }
                result
            });
            assert_eq!(result, Ok(Ok(())), "{limit}: {config}");
            let most = usize::from(!has_started);
            assert!(repeated.len() <= most, "{limit}: {repeated:x?}: {config}");
            again += repeated.len();
            started += usize::from(has_started);
        }
    }
    assert!(again > 0 && started > 0);
}
