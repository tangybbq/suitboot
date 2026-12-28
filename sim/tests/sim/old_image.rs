// SPDX-License-Identifier: Apache-2.0

//! Upgrades from an old image that is not good, or that is good but has something
//! unreadable after it.
//!
//! There is nothing to keep of an image that could not be started, and a new one
//! may be the only way to repair the device.

use sim::{Config, Image, Machine, Scenario, Search, Stats};
use simflash::Unstable;
use suitboot::flash::Error;

use crate::damage::refusing;
use crate::hash_swap::{Code, Room, WrongRead};
use crate::hash_table::is_sectored;
use crate::part;
use crate::prepare::{ask, boot};
use crate::request::System;
use crate::swap::tiny;

upgrade_on_both! {
    a_good_image_that_cannot_be_copied_is_kept,
    a_wrong_read_does_not_lose_the_old_image,
    a_repair_with_the_same_image_is_complete,
    a_replace_that_repairs_the_old_image_goes_on,
    an_image_can_go_bad_after_the_table_was_made,
    a_mark_that_cannot_be_finished_costs_nothing_else,
    one_unit_is_enough_to_replace,
    finished_can_come_back,
    one_unit_of_finished_needs_a_whole_copy,
    a_finished_replace_is_not_started_again,
    cleaning_up_after_a_replace_can_be_interrupted,
    a_wrong_read_does_not_end_a_replace,
    a_new_image_that_cannot_be_copied_changes_nothing,
}

upgrade_on_both_in_parts! {
    the_new_image_replaces_it,
    a_loss_does_no_harm_wherever_it_is,
    every_loss_and_reset_can_be_recovered_from,
    further_losses_can_be_recovered_from,
    an_unstable_old_image_does_no_harm,
}

/// What is wrong in the primary slot.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Problem {
    /// The image is not one to accept.
    Unknown,
    /// There is no image.
    Blank,
    /// One bit of this page is wrong.
    Bit(u32),
    /// The first unit of this page has bad ECC.
    Page(u32),
    /// Every page has bad ECC.
    EveryPage,
}

/// An upgrade from something that cannot be started.
struct Case {
    system: System,
    problem: Problem,
}

impl Case {
    fn new(code: Code, config: &Config, old: &str, new: &str, problem: Problem) -> Self {
        let system = System::new(code, config, old, new);
        Case { system, problem }
    }

    fn what(&self) -> String {
        let System { old, new, .. } = &self.system;
        let (old, new) = (old.data().len(), new.data().len());
        format!(
            "{:?}, {old:#x} to {new:#x}: {}",
            self.problem, self.system.config
        )
    }

    /// Prepare the primary slot.
    fn load(&self, machine: &mut Machine) {
        let (system, config) = (&self.system, &self.system.config);
        let slot = config.slots().primary();
        let page_size = config.page_size();
        system.load(machine);
        match self.problem {
            Problem::Unknown => {
                let len = system.old.data().len() as u32;
                let other = Image::new(config, 2, "yzx").truncated(len);
                machine.load(slot, 0, &other);
            }
            Problem::Blank => {
                machine.load_bytes(slot, 0, &vec![config.blank_value(); slot.size() as usize]);
            }
            Problem::Bit(page) => machine.corrupt(slot, page * page_size + 3, 1),
            Problem::Page(page) => machine.damage(slot, page * page_size),
            Problem::EveryPage => {
                (0..slot.size() / page_size).for_each(|page| machine.damage(slot, page * page_size))
            }
        }
    }

    fn requested(&self, seed: u64) -> Machine {
        let mut machine = Machine::new(&self.system.config, seed, Unstable::Varying);
        self.load(&mut machine);
        ask(&self.system, &mut machine);
        machine
    }

    fn scenario(&self) -> Scenario<'_> {
        Scenario::new(
            self.what(),
            &self.system.config,
            |machine| {
                self.load(machine);
                ask(&self.system, machine);
            },
            |machine| self.system.boot(machine),
            |machine| check(&self.system, machine),
        )
        .with_unstable_trailer(self.system.room.trailer)
    }
}

/// Check that the new image is in both slots, as it was only copied.
fn check(system: &System, machine: &Machine) -> Result<(), String> {
    let slots = system.config.slots();
    machine.check_image(slots.primary(), 0, &system.new)?;
    machine.check_image(slots.upgrade(), 0, &system.new)
}

/// After a replace, the upgrade is over and is never reverted. The application can
/// then do an upgrade as usual.
pub fn check_over(system: &System, machine: &mut Machine, what: &str) {
    check(system, machine).unwrap_or_else(|error| panic!("{what}: {error}"));
    boot(system, machine);
    check(system, machine).unwrap_or_else(|error| panic!("{what}: {error}"));

    let next = System {
        code: system.code,
        config: system.config.clone(),
        old: system.new.clone(),
        new: system.old.clone(),
        ..*system
    };
    ask(&next, machine);
    let slot = system.config.slots().primary();
    let len = system
        .room
        .image
        .min(next.count * system.config.page_size());
    if machine.inspect(slot, 0, len).is_err() {
        // What comes after the image was not replaced, and still has bad ECC.
        boot(&next, machine);
        assert!(next.has(machine, &next.old), "{what}");
        return;
    }
    for image in [&next.new, &next.old] {
        boot(&next, machine);
        assert!(next.has(machine, image), "{what}");
    }
}

/// The tiny configurations, and those where the copy shares a page with the table.
fn configs() -> Vec<Config> {
    let mut configs = tiny();
    for count in [1, 2] {
        for config in [Config::tiny_shared(count), Config::tiny_shared_pair(count)] {
            configs.extend([config.clone(), config.with_ecc()]);
        }
    }
    configs
}

fn has_ecc(config: &Config) -> bool {
    config.devices()[config.slots().primary().device()].has_ecc()
}

fn fits(code: Code, config: &Config, old: &str, new: &str) -> bool {
    old.len().max(new.len()) <= Room::new(code, config).pages(config)
}

const IMAGES: [(&str, &str); 7] = [
    ("a", "b"),
    ("a", "a"),
    ("ab", "cd"),
    ("a", "cd"),
    ("ab", "c"),
    // These share a page, or are the same.
    ("ab", "cb"),
    ("ab", "ab"),
];

/// Every problem that there can be with these images.
fn cases(code: Code, config: &Config) -> Vec<Case> {
    let mut cases = Vec::new();
    for (old, new) in IMAGES {
        if !fits(code, config, old, new) {
            continue;
        }
        let pages = 0..old.len() as u32;
        let mut problems = vec![Problem::Unknown, Problem::Blank];
        problems.extend(pages.clone().map(Problem::Bit));
        if has_ecc(config) {
            problems.push(Problem::EveryPage);
            problems.extend(pages.map(Problem::Page));
        }
        let case = |problem| Case::new(code, config, old, new, problem);
        cases.extend(problems.into_iter().map(case));
    }
    cases
}

fn the_new_image_replaces_it(code: Code, index: usize) {
    let mut configs = configs();
    configs.extend(Config::all().into_iter().filter(|it| it.page_size() > 32));
    let mut count = 0;
    for config in part(configs, index) {
        for case in cases(code, &config) {
            let mut machine = case.requested(1);
            boot(&case.system, &mut machine);
            // It is over at once.
            boot(&case.system, &mut machine);
            assert_eq!(machine.board().points(), 0, "{}", case.what());
            check_over(&case.system, &mut machine, &case.what());
            count += 1;
        }
    }
    println!("{count} were replaced");
}

/// Lose power once at every point, and then do everything else.
fn a_loss_does_no_harm_wherever_it_is(code: Code, index: usize) {
    let mut count = 0;
    for config in part(configs(), index) {
        for case in cases(code, &config) {
            for limit in 0.. {
                let mut machine = case.requested(limit);
                let result = machine.run(Some(limit), |machine| case.system.boot(machine));
                if result == Ok(Ok(())) {
                    break;
                }
                assert_eq!(result, Ok(Err(Error::PowerLoss)));
                boot(&case.system, &mut machine);
                let what = format!("point {limit}: {}", case.what());
                check_over(&case.system, &mut machine, &what);
                count += 1;
            }
        }
    }
    println!("{count} points");
}

fn search(code: Code, index: usize, searches: impl Fn(&Config) -> Search) {
    let mut total = Stats::default();
    for config in part(configs(), index) {
        for case in cases(code, &config) {
            match searches(&config).exhaustive(&case.scenario(), 0..2) {
                Ok(stats) => total.add(stats),
                Err(failure) => panic!("{failure}"),
            }
        }
    }
    println!("{total:?}");
    assert_eq!(total.exhausted, 0);
}

fn every_loss_and_reset_can_be_recovered_from(code: Code, index: usize) {
    search(code, index, |_| Search::single_loss(1));
}

fn further_losses_can_be_recovered_from(code: Code, index: usize) {
    search(code, index, |_| Search::further_losses(2, 0));
}

/// Where a mark is in the upgrade slot, if it has one page or two units.
fn place_of(system: &System, mark: u32) -> (u32, u32) {
    let config = &system.config;
    let (size, page_size) = (config.slots().upgrade().size(), config.page_size());
    if is_sectored(config) {
        let device = &config.devices()[config.slots().upgrade().device()];
        let unit = 16u32.next_multiple_of(device.write_size());
        (size - 2 * (8 - mark) * unit, 2 * unit)
    } else {
        // "Started" is on the first page of the two, and "requested" on the other.
        (size - if mark == 1 { 1 } else { 2 } * page_size, page_size)
    }
}

/// Whether anything is in the place of a mark, after cleaning up.
fn has_begun(system: &System, machine: &Machine, mark: u32) -> bool {
    let slot = system.config.slots().upgrade();
    let (offset, len) = place_of(system, mark);
    let has_erase = system.config.devices()[slot.device()]
        .erased_value()
        .is_some();
    let blank = if has_erase {
        system.config.upgrade_blank_value()
    } else {
        0
    };
    machine.inspect(slot, offset, len) != Ok(vec![blank; len as usize])
}

/// Boot, and lose power after this many points.
fn cut(system: &System, machine: &mut Machine, limit: u64) {
    let result = machine.run(Some(limit), |machine| system.boot(machine));
    assert_eq!(
        result,
        Ok(Err(Error::PowerLoss)),
        "{limit}: {}",
        system.config
    );
}

/// Boot without a loss, which has to start something.
fn boot_to_the_end(system: &System, machine: &mut Machine, what: &str) {
    let result = machine.run(None, |machine| system.boot(machine));
    assert_eq!(result, Ok(Ok(())), "{what}");
}

/// How many points a boot takes from here. This does not change the machine that
/// is given, but makes another one in the same way.
fn points(system: &System, mut machine: Machine) -> u64 {
    boot(system, &mut machine);
    machine.board().points()
}

/// Whether a reset counts as a second loss, as `docs/swap.md` explains.
///
/// The first write of "replacing" was interrupted, and the next boot is reset after
/// it erases the other mark page. Either page could be the unstable one, and nothing
/// shows which, so there may then be no mark at all.
fn is_between_marks(config: &Config, limit: u64, reset: u64) -> bool {
    let device = &config.devices()[config.slots().upgrade().device()];
    let has_erase = device.erased_value().is_some();
    // That write is the second operation, after the erase of the page.
    has_erase && !is_sectored(config) && (4..7).contains(&limit) && reset == 3
}

/// Lose power at every point of a replace, and then at every clean reset of the
/// boot after it.
fn lose_and_reset(case: &Case) {
    for limit in 0..points(&case.system, case.requested(0)) {
        for reset in (3..).step_by(4) {
            if is_between_marks(&case.system.config, limit, reset) {
                continue;
            }
            // The seed decides what the interrupted flash reads as in each boot.
            let mut machine = case.requested(limit + reset);
            cut(&case.system, &mut machine, limit);
            let system = &case.system;
            let result = machine.run(Some(reset), |machine| system.boot(machine));
            let what = format!("{limit}, {reset}: {}", case.what());
            boot_to_the_end(system, &mut machine, &what);
            check_over(system, &mut machine, &what);
            let slot = system.config.slots().primary();
            machine.check_stable_in(slot, 0..slot.size()).unwrap();
            if result == Ok(Ok(())) {
                break;
            }
        }
    }
}

/// The new image is the old one, to repair it. Once the bad page is copied, it can
/// all read as it should, though that page is not stable.
fn a_repair_with_the_same_image_is_complete(code: Code) {
    for config in configs() {
        for page in [0, 1] {
            if fits(code, &config, "ab", "ab") {
                lose_and_reset(&Case::new(code, &config, "ab", "ab", Problem::Bit(page)));
            }
        }
    }
}

/// The new image has the same contents as the bad page of the old one. Once that is
/// copied, the old image can read as good.
fn a_replace_that_repairs_the_old_image_goes_on(code: Code) {
    for config in configs() {
        for (new, page) in [("cb", 1), ("ac", 0)] {
            if fits(code, &config, "ab", new) {
                lose_and_reset(&Case::new(code, &config, "ab", new, Problem::Bit(page)));
            }
        }
    }
}

/// A boot prepares a swap, and is reset at some point before the first change to the
/// primary slot. The old image then goes bad, which leaves a table that is good.
fn an_image_can_go_bad_after_the_table_was_made(code: Code) {
    let mut count = 0;
    for config in configs() {
        for (old, new) in IMAGES
            .into_iter()
            .filter(|(old, new)| fits(code, &config, old, new))
        {
            for page in 0..old.len() as u32 {
                let case = Case::new(code, &config, old, new, Problem::Bit(page));
                let system = &case.system;
                let slot = config.slots().primary();
                let prepared = |first: u64, seed| {
                    let mut machine = Machine::new(&config, seed, Unstable::Varying);
                    system.load(&mut machine);
                    ask(system, &mut machine);
                    cut(system, &mut machine, first);
                    machine
                };
                for first in (3..).step_by(4) {
                    let mut machine = prepared(first, 0);
                    if has_begun(system, &machine, 2) {
                        // The table is used from here on, whatever happens.
                        break;
                    }
                    machine.corrupt(slot, page * config.page_size() + 3, 1);
                    for limit in 0..points(system, machine) {
                        let mut machine = prepared(first, limit);
                        machine.corrupt(slot, page * config.page_size() + 3, 1);
                        cut(system, &mut machine, limit);
                        let what = format!("{first}, {limit}, page {page}: {}", case.what());
                        // It can also go on as a swap, as the copy of the old image's
                        // last page is good. That is then reverted, or not.
                        for _ in 0..3 {
                            boot(system, &mut machine);
                            machine.check_stable_in(slot, 0..slot.size()).expect(&what);
                        }
                        count += 1;
                    }
                }
            }
        }
    }
    println!("{count} points");
}

/// On sectored flash, the device may refuse to complete "finished". The copy is not
/// made again on every boot then, and the image still starts.
fn a_mark_that_cannot_be_finished_costs_nothing_else(code: Code) {
    const FINISHED: u32 = 6;
    let mut count = 0;
    for config in configs().into_iter().filter(is_sectored) {
        for seed in [0, 1] {
            let case = Case::new(code, &config, "a", "b", Problem::Unknown);
            let (system, slot) = (&case.system, config.slots().upgrade());
            let (offset, len) = place_of(system, FINISHED);
            let last = points(system, case.requested(seed));
            let mut machine = case.requested(seed);
            // It gets as far as the first unit, and then no device allows it.
            cut(system, &mut machine, last - 7);
            machine.load_bytes(slot, offset, &vec![0x5a; len as usize]);
            for _ in 0..3 {
                let result = machine.run(None, |machine| {
                    refusing(machine, |devices| {
                        let anchors = [system.old.trust_anchor(), system.new.trust_anchor()];
                        let buffer = &mut vec![0; system.buffer];
                        code.boot(devices, config.slots(), &anchors, buffer)
                            .map(|_| ())
                    })
                });
                assert_eq!(result, Ok(Ok(())), "{config}");
                assert_eq!(machine.board().points(), 0, "{config}");
                check(system, &machine).unwrap();
                count += 1;
            }
        }
    }
    println!("{count} boots");
}

/// The device allows no more writes to one unit of "replacing", as it was interrupted
/// twice. The other is enough.
fn one_unit_is_enough_to_replace(code: Code) {
    const REPLACING: u32 = 7;
    let mut exhausted = 0;
    for config in configs().into_iter().filter(is_sectored) {
        for seed in 0..4 {
            let case = Case::new(code, &config, "a", "b", Problem::Unknown);
            let system = &case.system;
            let start = config.slots().upgrade().offset() + place_of(system, REPLACING).0;
            for limits in [[0, 0], [1, 1], [2, 2], [1, 2], [2, 1]] {
                let mut machine = case.requested(seed);
                machine.set_expendable(start..start + place_of(system, REPLACING).1);
                for limit in limits {
                    cut(system, &mut machine, limit);
                }
                boot(system, &mut machine);
                let what = format!("{limits:?}, seed {seed}: {config}");
                check(system, &machine).expect(&what);
                exhausted += machine.exhausted();
                machine.set_expendable(0..0);
                check_over(system, &mut machine, &what);
            }
        }
    }
    println!("{exhausted} writes were not allowed");
    assert!(exhausted > 0);
}

/// "Finished" is interrupted, and may read as there in one boot and not in the next.
/// If a boot makes the copy again, and is reset, that must not end the upgrade.
fn finished_can_come_back(code: Code) {
    for config in configs() {
        for (old, new) in [("a", "b"), ("ab", "cd")] {
            if !fits(code, &config, old, new) {
                continue;
            }
            let case = Case::new(code, &config, old, new, Problem::Unknown);
            let (system, slot) = (&case.system, config.slots().primary());
            let last = points(system, case.requested(0));
            for limit in last.saturating_sub(16)..last {
                for (first, seed) in (3..last)
                    .step_by(4)
                    .flat_map(|it| (0..4).map(move |s| (it, s)))
                {
                    let mut machine = case.requested(seed * 1000 + first);
                    cut(system, &mut machine, limit);
                    let what = format!("{limit}, {first}, seed {seed}: {}", case.what());
                    // A reset at every point, and then after each write once more.
                    for reset in [first, 3] {
                        let result = machine.run(Some(reset), |machine| system.boot(machine));
                        let is_expected = matches!(result, Ok(Ok(()) | Err(Error::PowerLoss)));
                        assert!(is_expected, "{result:?}, {what}");
                    }
                    boot_to_the_end(system, &mut machine, &what);
                    check(system, &machine).expect(&what);
                    machine.check_stable_in(slot, 0..slot.size()).expect(&what);
                    check_over(system, &mut machine, &what);
                }
            }
        }
    }
}

/// One unit of "finished" is there, but the copy was made again after that, and was
/// reset once the last page was erased. What is left reads as the old image, or as
/// nothing. Either way the new one has to be copied.
fn one_unit_of_finished_needs_a_whole_copy(code: Code) {
    let mut count = 0;
    for config in configs().into_iter().filter(is_sectored) {
        for (old, new) in [("a-", "ab"), ("cd", "ab")] {
            if !fits(code, &config, old, new) {
                continue;
            }
            let case = Case::new(code, &config, old, new, Problem::Bit(0));
            let (system, slot) = (&case.system, config.slots().primary());
            let mut machine = case.requested(1);
            // The last operation writes the second unit.
            cut(system, &mut machine, points(system, case.requested(1)) - 5);
            check(system, &machine).unwrap();
            let page_size = config.page_size();
            let blank = vec![config.blank_value(); page_size as usize];
            machine.load_bytes(slot, page_size, &blank);
            assert_eq!(system.has(&machine, &system.old), old == "a-", "{config}");
            boot(system, &mut machine);
            check_over(system, &mut machine, &format!("{old} to {new}: {config}"));
            count += 1;
        }
    }
    assert!(count > 0);
}

/// Once all of "finished" is there, what is in the upgrade slot no longer matters,
/// even if it is another image that is good.
fn a_finished_replace_is_not_started_again(code: Code) {
    for config in configs() {
        let case = Case::new(code, &config, "a", "b", Problem::Bit(0));
        let system = &case.system;
        let mut machine = case.requested(1);
        boot(system, &mut machine);
        machine.load(config.slots().upgrade(), 0, &system.old);
        boot(system, &mut machine);
        assert_eq!(machine.board().points(), 0, "{config}");
        assert!(system.has(&machine, &system.new), "{config}");
    }
}

/// Lose power at every point of cleaning up. The marks that are left can be any of
/// them, and the new image is no longer whole in the upgrade slot.
fn cleaning_up_after_a_replace_can_be_interrupted(code: Code) {
    for config in configs() {
        let case = Case::new(code, &config, "a", "b", Problem::Bit(0));
        let system = &case.system;
        for seed in 0..32 {
            for limit in 0.. {
                let mut machine = case.requested(seed);
                boot(system, &mut machine);
                let result = machine.run(Some(limit), |machine| system.clean_up(machine));
                let what = format!("{limit}, seed {seed}: {config}");
                for _ in 0..2 {
                    boot_to_the_end(system, &mut machine, &what);
                    assert!(system.has(&machine, &system.new), "{what}");
                }
                if result == Ok(Ok(())) {
                    break;
                }
                let result = machine.run(None, |machine| system.clean_up(machine));
                assert_eq!(result, Ok(Ok(())), "{what}");
                boot_to_the_end(system, &mut machine, &what);
                assert!(system.has(&machine, &system.new), "{what}");
            }
        }
    }
}

/// One wrong read can stop a replace, or make it copy something wrong, but the next
/// boot then does it again.
fn a_wrong_read_does_not_end_a_replace(code: Code) {
    let mut count = 0;
    for config in configs() {
        for (old, new) in [("a", "b"), ("ab", "cd")] {
            if !fits(code, &config, old, new) {
                continue;
            }
            let case = Case::new(code, &config, old, new, Problem::Unknown);
            let system = &case.system;
            let anchors = [&system.old, &system.new].map(Image::trust_anchor);
            for fails in [false, true] {
                for number in 0.. {
                    let mut machine = case.requested(1);
                    let wrong = WrongRead::new(number, fails);
                    let _ = wrong.run(&mut machine, |devices| {
                        let buffer = &mut vec![0; system.buffer];
                        code.boot(devices, config.slots(), &anchors, buffer)
                            .map(|_| ())
                    });
                    if !wrong.has_happened() {
                        break;
                    }
                    let what = format!("read {number}, {fails}: {}", case.what());
                    boot_to_the_end(system, &mut machine, &what);
                    check(system, &machine).expect(&what);
                    count += 1;
                }
            }
        }
    }
    println!("{count} wrong reads");
}

/// The new image is good, but something after it in its last page cannot be read.
/// That is found before anything changes.
fn a_new_image_that_cannot_be_copied_changes_nothing(code: Code) {
    let mut count = 0;
    for config in configs().into_iter().filter(has_ecc) {
        let slot = config.slots().upgrade();
        let write_size = config.devices()[slot.device()].write_size();
        if write_size == config.page_size() {
            continue;
        }
        let mut case = Case::new(code, &config, "a", "b", Problem::Unknown);
        case.system.new = case.system.new.truncated(1);
        let system = &case.system;
        let mut machine = case.requested(1);
        machine.damage(slot, write_size);
        let result = machine.run(None, |machine| system.boot(machine));
        assert_eq!(result, Ok(Err(Error::NotAuthenticated)), "{config}");
        assert_eq!(machine.board().points(), 0, "{config}");
        count += 1;
    }
    assert!(count > 0);
}

/// Power was lost while the old image was being erased or written, before the
/// request. It can look good in one boot and not in the next.
fn an_unstable_old_image_does_no_harm(code: Code, index: usize) {
    let mut total = Stats::default();
    for config in part(configs(), index) {
        for (old, new) in IMAGES
            .into_iter()
            .filter(|(old, new)| fits(code, &config, old, new))
        {
            if old == new {
                // A page that does not change is never written, so it stays unstable if
                // the image is good.
                continue;
            }
            let system = System::new(code, &config, old, new);
            for (is_erase, point) in [true, false]
                .into_iter()
                .flat_map(|is_erase| (0..3).map(move |point| (is_erase, point)))
            {
                let scenario = Scenario::new(
                    format!("erase {is_erase}, point {point}, {old} to {new}"),
                    &config,
                    |machine| {
                        system.load(machine);
                        interrupt_primary(&config, machine, is_erase, point);
                        let result = machine.run(None, |machine| {
                            ask(&system, machine);
                            Ok(())
                        });
                        assert_eq!(result, Ok(Ok(())));
                    },
                    |machine| {
                        system.boot(machine)?;
                        if system.has(machine, &system.new) {
                            return Ok(());
                        }
                        system.clean_up(machine)?;
                        crate::upgrades::download(machine, system.room, &system.new)?;
                        system.request(machine)?;
                        system.boot(machine)
                    },
                    |machine| machine.check_image(config.slots().primary(), 0, &system.new),
                )
                .with_unstable_trailer(system.room.trailer);
                for search in [Search::single_loss(0), Search::further_losses(1, 1)] {
                    match search.exhaustive(&scenario, 0..2) {
                        Ok(stats) => total.add(stats),
                        Err(failure) => panic!("{failure}"),
                    }
                }
            }
        }
    }
    println!("{total:?}");
}

/// Lose power while the first page of the primary slot is erased or written.
fn interrupt_primary(config: &Config, machine: &mut Machine, is_erase: bool, point: u64) {
    let slot = config.slots().primary();
    let page_size = config.page_size();
    let data = machine.inspect(slot, 0, page_size).unwrap();
    let has_erase = config.devices()[slot.device()].erased_value().is_some();
    let is_erase = is_erase && has_erase;
    let limit = point + if is_erase || !has_erase { 0 } else { 4 };
    let result = machine.run(Some(limit), |machine| {
        let flash = &mut machine.devices()[slot.device()];
        flash.erase(slot.offset(), page_size)?;
        flash.write(slot.offset(), &data)
    });
    assert_eq!(result, Ok(Err(Error::PowerLoss)));
}

/// One wrong read can make the old image look bad, but that takes two in a row.
fn a_wrong_read_does_not_lose_the_old_image(code: Code) {
    let (mut kept, mut installed) = (0, 0);
    for config in configs() {
        for (old, new) in [("a", "b"), ("ab", "cd"), ("a", "bc")] {
            if !fits(code, &config, old, new) {
                continue;
            }
            let system = System::new(code, &config, old, new);
            let slots = config.slots();
            let anchors = [&system.old, &system.new].map(Image::trust_anchor);
            for fails in [false, true] {
                for number in 0.. {
                    let mut machine = Machine::new(&config, 1, Unstable::Varying);
                    system.load(&mut machine);
                    ask(&system, &mut machine);
                    let wrong = WrongRead::new(number, fails);
                    // It can stop anywhere, and the next boot goes on from there.
                    let _ = wrong.run(&mut machine, |devices| {
                        let buffer = &mut vec![0; system.buffer];
                        code.boot(devices, slots, &anchors, buffer).map(|_| ())
                    });
                    if !wrong.has_happened() {
                        break;
                    }
                    let what = format!("read {number}, {fails}, {old} to {new}: {config}");
                    if !system.has(&machine, &system.new) && !system.has(&machine, &system.old) {
                        boot(&system, &mut machine);
                    }
                    if system.has(&machine, &system.new) {
                        machine
                            .check_image(slots.upgrade(), 1, &system.old)
                            .expect(&what);
                        installed += 1;
                    } else {
                        assert!(system.has(&machine, &system.old), "{what}");
                        kept += 1;
                    }
                }
            }
        }
    }
    println!("{kept} kept, {installed} installed");
    assert!(kept > 0 && installed > 0);
}

/// Something after the end of a good old image cannot be read, but a swap would
/// copy it. The request is refused. The old image starts, and is left alone.
fn a_good_image_that_cannot_be_copied_is_kept(code: Code) {
    let mut count = 0;
    for config in configs().into_iter().filter(has_ecc) {
        let (slot, page_size) = (config.slots().primary(), config.page_size());
        let write_size = config.devices()[slot.device()].write_size();
        // The length of the old image, and where the bad unit is.
        for (new, len, bad) in [
            ("b", 1, write_size),
            ("bc", 1, page_size - write_size),
            ("bc", page_size, page_size),
            ("bc", page_size + 1, page_size + write_size),
        ] {
            let mut system = System::new(code, &config, "aa", new);
            system.old = system.old.truncated(len);
            if !fits(code, &config, "a", new) || len < bad / page_size * page_size {
                continue;
            }
            let end = system.room.image.min((new.len() as u32) * page_size);
            if bad >= end || bad < len {
                continue;
            }
            let mut machine = Machine::new(&config, 1, Unstable::Varying);
            system.load(&mut machine);
            machine.damage(slot, bad);
            let what = format!("{len:#x} to {new}, bad at {bad:#x}: {config}");
            for _ in 0..2 {
                ask(&system, &mut machine);
                boot(&system, &mut machine);
                assert!(system.has(&machine, &system.old), "{what}");
                // The request is over, so nothing is tried again.
                boot(&system, &mut machine);
                assert_eq!(machine.board().points(), 0, "{what}");
                count += 1;
            }
        }
    }
    println!("{count} were kept");
    assert!(count > 0);
}
