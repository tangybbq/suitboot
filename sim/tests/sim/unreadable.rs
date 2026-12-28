// SPDX-License-Identifier: Apache-2.0

//! Whole upgrades on devices where erased flash cannot be read.
//!
//! What follows an image is often erased, so nothing past the end of one can be read.
//! `sizes` has more tests of that.

use std::slice;

use sim::{Config, Machine, Scenario, Search, Stats};
use simflash::{Params, Unstable};
use suitboot::flash::Error;

use crate::hash_swap::Code;
use crate::lifetimes::{self, Images};
use crate::old_image::check_over;
use crate::part;
use crate::prepare::{ask, boot};
use crate::request::System;
use crate::seeds;
use crate::upgrades::download;

upgrade_on_both! {
    what_is_not_erased_is_not_requested,
}

upgrade_on_both_in_parts! {
    one_page_survives_any_single_loss,
    two_pages_survive_any_single_loss,
    one_page_survives_further_losses,
    many_ways_to_be_interrupted,
    a_copy_next_to_the_table_survives_losses,
    a_primary_slot_that_cannot_be_read_is_replaced,
}

/// Every kind of table and mark, both erased values, and devices where only one of
/// the slots cannot be read. The images can have up to two pages.
pub fn configs() -> Vec<Config> {
    let erased = |value| {
        Params::new(13 * 32, 32, 8)
            .unwrap()
            .with_erased_value(value)
    };
    let no_erase = || Params::without_erase(13 * 32, 32, 4).unwrap();
    let pair = |primary, upgrade| Config::pair("tiny pair", primary, upgrade);
    vec![
        Config::tiny_sectored().with_unreadable_erased(),
        Config::tiny_paged().with_unreadable_erased(),
        pair(erased(0), erased(0xff)).with_unreadable_erased(),
        pair(erased(0xff), erased(0xff)).with_unreadable_erased_on(0),
        pair(erased(0xff), erased(0xff)).with_unreadable_erased_on(1),
        pair(erased(0xff), no_erase()).with_unreadable_erased(),
        pair(no_erase(), erased(0xff)).with_unreadable_erased(),
    ]
}

/// The same, where the largest image has `count` pages and the last is limited.
pub fn limited(count: u32) -> [Config; 3] {
    [
        Config::tiny_shared(count).with_unreadable_erased(),
        Config::tiny_shared_pair(count).with_unreadable_erased(),
        Config::tiny_shared_pair(count).with_unreadable_erased_on(1),
    ]
}

/// Images of one page, some of them blank. See `lifetimes`.
const ONE_PAGE: [Images; 4] = [
    ("a", "+b !c +c"),
    ("a", "!a +- !b"),
    ("-", "+a !_"),
    ("a/", "!b +c."),
];

/// Images of up to two pages, some of them blank, repeated or moved. They can differ in
/// size, and need not fill their last page.
const TWO_PAGES: [Images; 5] = [
    ("ab", "+cd !ef"),
    ("a-", "!-a +_b"),
    ("aa", "+ba !--"),
    ("ab", "+c !de/"),
    ("a/", "!bc +de."),
];

fn one_page_survives_any_single_loss(code: Code, index: usize) {
    let search = Search::single_loss(1);
    lifetimes::exhaustive(code, &configs(), &ONE_PAGE, search, seeds(code, 2), index);
}

fn two_pages_survive_any_single_loss(code: Code, index: usize) {
    let search = Search::single_loss(1);
    lifetimes::exhaustive(code, &configs(), &TWO_PAGES, search, 1, index);
}

fn one_page_survives_further_losses(code: Code, index: usize) {
    let search = Search::further_losses(2, 0);
    lifetimes::exhaustive(code, &configs(), &ONE_PAGE[..2], search, 1, index);
}

/// The check and the read of the same flash can disagree in many ways.
///
/// There are fewer seeds than for other devices, as seed 561 goes further than
/// `docs/swap.md` promises, and also fails if erased flash can be read. The erase of
/// the marks is interrupted, and then a reset comes between the erase and the write of
/// "closed". The marks then change, as every boot that finds the upgrade over ends the
/// assumption, though cleaning up is not done.
fn many_ways_to_be_interrupted(code: Code, index: usize) {
    let configs = configs();
    lifetimes::sample_images(code, &configs, &[("a", "!b +-")], seeds(code, 500), index);
}

/// Where the copy shares a page with the table, some of it can be blank. That is
/// written as well, as the copy is read when the swap is reverted, and after a loss.
fn a_copy_next_to_the_table_survives_losses(code: Code, index: usize) {
    const ONE: [Images; 3] = [("a", "!b"), ("-", "!a"), ("_", "+-")];
    const TWO: [Images; 4] = [("a-", "!bc"), ("a_", "+_c"), ("a", "!bc"), ("ab", "!c/")];
    for (config, images) in [(1, &ONE[..]), (2, &TWO)]
        .into_iter()
        .flat_map(|(count, images)| limited(count).map(|config| (config, images)))
    {
        for search in [Search::single_loss(1), Search::further_losses(2, 0)] {
            let count = seeds(code, 2);
            lifetimes::exhaustive(code, slice::from_ref(&config), images, search, count, index);
        }
    }
}

/// Everything that a request needs to be blank has to look erased. One unit that
/// does not is enough, even if it reads as the erased value.
fn what_is_not_erased_is_not_requested(code: Code) {
    for config in limited(1).into_iter().chain(limited(2)) {
        let pages = config.slots().primary().size() / config.page_size();
        let system = System::new(code, &config, &"ab"[..pages as usize], "c");
        let slot = config.slots().upgrade();
        let write_size = config.devices()[slot.device()].write_size();
        let erased = config.upgrade_blank_value();
        let shared = system.room.trailer - system.room.trailer % config.page_size();
        for offset in (shared..system.room.trailer).step_by(write_size as usize) {
            for is_bad in [false, true] {
                let mut machine = Machine::new(&config, 1, Unstable::Varying);
                system.load(&mut machine);
                system.clean_up(&mut machine).unwrap();
                download(&mut machine, system.room, &system.new).unwrap();
                system.limit_reads(&mut machine);
                machine.load_bytes(slot, offset, &vec![erased; write_size as usize]);
                if is_bad {
                    machine.damage(slot, offset);
                }
                let result = machine.run(None, |machine| system.request(machine));
                assert_eq!(result, Ok(Err(Error::NotErased)), "{offset}: {config}");
                assert_eq!(machine.board().points(), 0);
            }
        }
    }
}

/// What the primary slot has instead of an image.
#[derive(Clone, Copy, Debug)]
enum Problem {
    /// It is all erased.
    Erased,
    /// The last page of the old image is erased, and so is what follows it.
    PartlyErased,
    /// A range from the middle of the first page has bad ECC.
    Unreadable,
}

/// There may be nothing to read in the primary slot. The new image is copied there,
/// wherever power is lost.
fn a_primary_slot_that_cannot_be_read_is_replaced(code: Code, index: usize) {
    let mut total = Stats::default();
    let work = configs().into_iter().flat_map(|config| {
        [("a", "b"), ("ab", "cd"), ("ab", "-b")].map(move |images| (config.clone(), images))
    });
    for (config, (old, new)) in part(work, index) {
        let slot = config.slots().primary();
        let params = &config.devices()[slot.device()];
        if params.can_read_erased() {
            continue;
        }
        let system = System::new(code, &config, old, new);
        let page_size = config.page_size();
        for problem in [Problem::Erased, Problem::PartlyErased, Problem::Unreadable] {
            let set_up = |machine: &mut Machine| {
                system.load(machine);
                let half = (page_size / 2).next_multiple_of(params.write_size());
                match problem {
                    Problem::Erased => machine.load_erased(slot, 0..slot.size()),
                    Problem::PartlyErased => {
                        machine.load_erased(slot, (system.count - 1) * page_size..slot.size());
                    }
                    Problem::Unreadable => {
                        machine.damage_range(slot, half % page_size..slot.size());
                    }
                }
                ask(&system, machine);
            };
            let what = format!("{problem:?}, {old} to {new}: {config}");
            let mut machine = Machine::new(&config, 1, Unstable::Varying);
            set_up(&mut machine);
            boot(&system, &mut machine);
            check_over(&system, &mut machine, &what);

            let is_replaced = |machine: &Machine| {
                machine.check_stable_in(slot, 0..slot.size())?;
                machine.check_image(slot, 0, &system.new)?;
                machine.check_image(config.slots().upgrade(), 0, &system.new)
            };
            let run = |machine: &mut Machine| system.boot(machine);
            let scenario = Scenario::new(what, &config, set_up, run, is_replaced)
                .with_unstable_trailer(system.room.trailer);
            for search in [Search::single_loss(1), Search::further_losses(2, 0)] {
                match search.exhaustive(&scenario, 0..seeds(code, 4)) {
                    Ok(stats) => total.add(stats),
                    Err(failure) => panic!("{failure}"),
                }
            }
        }
    }
    println!("{total:?}");
}
