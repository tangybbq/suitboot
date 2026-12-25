// SPDX-License-Identifier: Apache-2.0

//! The framework, tested with a swap that is known to be right, and with one
//! that is known to be wrong.

use std::collections::HashSet;

use sim::{
    Config, Image, Implementation, Rng, RustCode, Scenario, Search, Stats, WithinPage,
    random_pages, through_c,
};

use crate::part;
use crate::test_swap::{Direction, Table, TestSwap};

const DIRECTIONS: [Direction; 2] = [Direction::Install, Direction::Revert];

/// What varies between the scenarios here.
#[derive(Clone, Debug)]
struct Case {
    direction: Direction,
    /// The pages of each image, as for [`Image::new`].
    old: String,
    new: String,
    /// What the first page of the upgrade slot has before an install, which
    /// the design does not control.
    spare: char,
    /// The most that an image can have, in bytes.
    len: u32,
    image_seed: u64,
    redo: bool,
    through_c: bool,
}

impl Case {
    fn new(direction: Direction, old: &str, new: &str) -> Self {
        Case {
            direction,
            old: old.into(),
            new: new.into(),
            spare: 'z',
            len: u32::MAX,
            image_seed: 1,
            redo: true,
            through_c: false,
        }
    }

    fn scenario(&self, config: &Config) -> Scenario<'static> {
        let slots = *config.slots();
        let (primary, upgrade) = (slots.primary(), slots.upgrade());
        let count = self.old.len().max(self.new.len());
        let image = |pages: &str| {
            let image = Image::new(config, self.image_seed, pages).truncated(self.len);
            // This swap copies whole pages, and ignores the trailer.
            image.whole_pages()
        };
        let (old, new) = (image(&self.old), image(&self.new));

        // Pages after the end of the shorter image are blank.
        let padded = |pages: &str| format!("{pages:-<count$}");
        let whole_old = image(&padded(&self.old));
        let whole_new = image(&padded(&self.new));
        let last_new = Image::new(config, self.image_seed, &padded(&self.new)[count - 1..]);
        let last_len = self
            .len
            .saturating_sub((count as u32 - 1) * config.page_size());
        let last_new = last_new.truncated(last_len).whole_pages();
        let spare = Image::new(config, self.image_seed, &self.spare.to_string());

        let table = Table::new(&old.pages(count), &new.pages(count));
        let swap = TestSwap::new(self.direction, &table, &slots, config.page_size());
        let swap = if self.redo { swap } else { swap.without_redo() };
        let direction = self.direction;
        let use_c = self.through_c;
        Scenario::new(
            format!("{self:?}"),
            config,
            move |machine| match direction {
                Direction::Install => {
                    machine.load(primary, 0, &whole_old);
                    machine.load(upgrade, 0, &spare);
                    machine.load(upgrade, 1, &whole_new);
                }
                Direction::Revert => {
                    machine.load(primary, 0, &whole_new);
                    machine.load(upgrade, 0, &whole_old);
                    machine.load(upgrade, count as u32, &last_new);
                }
            },
            move |machine| {
                let mut devices = machine.devices();
                if use_c {
                    through_c(&mut devices, |devices| swap.run(devices))
                } else {
                    swap.run(&mut devices)
                }
            },
            move |machine| match direction {
                Direction::Install => {
                    machine.check_image(primary, 0, &new)?;
                    machine.check_image(upgrade, 0, &old)
                }
                Direction::Revert => {
                    machine.check_image(primary, 0, &old)?;
                    machine.check_image(upgrade, 1, &new)
                }
            },
        )
    }
}

/// Every pair of images with `count` pages, as for [`Image::new`]. Those that
/// only differ in the names of the pages are left out, as in
/// `model/swap_model.py`.
pub fn image_pairs(count: u32) -> Vec<(String, String)> {
    let contents: &[u8] = if count == 2 { b"abcd-" } else { b"ab-" };
    let kinds = contents.len();
    let mut seen = HashSet::new();
    let mut pairs = Vec::new();
    for number in 0..kinds.pow(2 * count) {
        let mut names = Vec::new();
        let pages: String = (0..2 * count)
            .map(|digit| match contents[number / kinds.pow(digit) % kinds] {
                b'-' => '-',
                page => {
                    let index = names.iter().position(|&name| name == page);
                    let index = index.unwrap_or_else(|| {
                        names.push(page);
                        names.len() - 1
                    });
                    char::from(b'a' + index as u8)
                }
            })
            .collect();
        if !seen.insert(pages.clone()) {
            continue;
        }
        let (old, new) = pages.split_at(count as usize);
        pairs.push((old.into(), new.into()));
    }
    pairs
}

/// Every case with `count` pages in both images.
fn cases(count: u32) -> Vec<Case> {
    let mut cases = Vec::new();
    for (old, new) in image_pairs(count) {
        for spare in ['a', 'z', '-'] {
            let mut case = Case::new(Direction::Install, &old, &new);
            case.spare = spare;
            cases.push(case);
        }
        cases.push(Case::new(Direction::Revert, &old, &new));
    }
    cases
}

/// Configurations that are cheap enough for an exhaustive search.
pub fn tiny() -> Vec<Config> {
    Config::all()
        .into_iter()
        .filter(|config| config.page_size() <= 32)
        .collect()
}

in_parts! {
    two_pages_survive_any_single_loss,
    one_page_survives_further_losses,
    two_pages_survive_further_losses,
    every_configuration_survives_a_single_loss,
    every_configuration_survives_further_losses,
}

/// Run a search on every case with `count` pages, or on those that are in one
/// part of the work. `hash_swap` searches further, with the real swap. No loss
/// may be adjusted, as the test swap never writes a unit twice.
fn exhaustive(count: u32, search: Search, seeds: u64, index: Option<usize>) {
    let mut total = Stats::default();
    for config in tiny() {
        let whole = count * config.page_size();
        // If the last page is half full, its second half can be the same in
        // both images.
        for len in [whole, whole - config.page_size() / 2] {
            let mut cases = cases(count);
            if let Some(index) = index {
                cases = part(cases, index).collect();
            }
            for mut case in cases {
                case.len = len;
                let scenario = case.scenario(&config);
                match search.exhaustive(&scenario, 0..seeds) {
                    Ok(stats) => total.add(stats),
                    Err(failure) => panic!("{failure}"),
                }
            }
        }
    }
    println!("{count} pages, {search:?}: {total:?}");
    assert_eq!(total.adjusted, 0);
}

#[test]
fn one_page_survives_any_single_loss() {
    exhaustive(1, Search::single_loss(3), 1, None);
}

fn two_pages_survive_any_single_loss(index: usize) {
    exhaustive(2, Search::single_loss(1), 1, Some(index));
}

fn one_page_survives_further_losses(index: usize) {
    exhaustive(1, Search::further_losses(2, 1), 1, Some(index));
}

fn two_pages_survive_further_losses(index: usize) {
    exhaustive(2, Search::further_losses(2, 0), 1, Some(index));
}

/// Sample these configurations, with random images up to the largest that fits.
/// Each has the number that its seeds start from.
fn sample<'a>(
    configs: impl Iterator<Item = (usize, &'a Config)>,
    search: Search,
    walks: u64,
    use_c: bool,
) {
    let mut total = Stats::default();
    for (index, config) in configs {
        let mut machine = sim::Machine::new(config, 0, simflash::Unstable::Varying);
        let trailers = RustCode
            .trailers(&mut machine.devices(), config.slots())
            .unwrap();
        let len = config.largest_image(&trailers);
        let most = len.div_ceil(config.page_size()) as usize;
        for direction in DIRECTIONS {
            for walk in 0..walks {
                let seed = index as u64 * 1000 + walk;
                let mut rng = Rng::new(seed);
                // One image is the largest possible, and the other may not
                // be.
                let other = 1 + rng.below(most);
                let (old, new) = if rng.below(2) == 0 {
                    random_pages(&mut rng, most, other)
                } else {
                    random_pages(&mut rng, other, most)
                };
                let mut case = Case::new(direction, &old, &new);
                case.len = len;
                case.image_seed = seed;
                case.through_c = use_c;
                let scenario = case.scenario(config);
                match search.sample(&scenario, seed..seed + 1) {
                    Ok(stats) => total.add(stats),
                    Err(failure) => panic!("{failure}"),
                }
            }
        }
    }
    println!("samples, {search:?}: {total:?}");
    assert_eq!(total.adjusted, 0);
}

fn every_configuration_survives_a_single_loss(index: usize) {
    sample(
        part(Config::all().iter().enumerate(), index),
        Search::single_loss(3),
        20,
        false,
    );
}

fn every_configuration_survives_further_losses(index: usize) {
    sample(
        part(Config::all().iter().enumerate(), index),
        Search::further_losses(4, 2),
        20,
        false,
    );
}

#[test]
fn every_configuration_works_through_c() {
    sample(
        Config::all().iter().enumerate(),
        Search::single_loss(1),
        3,
        true,
    );
}

/// Without the redo step, one loss has to be enough to fail, on every
/// configuration and in both directions.
#[test]
fn a_swap_without_redo_fails() {
    for config in Config::all() {
        for direction in DIRECTIONS {
            let mut case = Case::new(direction, "a", "b");
            case.redo = false;
            let scenario = case.scenario(&config);
            let search = Search::single_loss(0);
            let failure = search.exhaustive(&scenario, 0..1).unwrap_err();
            assert_eq!(failure.steps().len(), 1, "{failure}");

            // It can be repeated from what the failure reports.
            let again = search
                .replay(&scenario, failure.seed(), failure.steps())
                .unwrap_err();
            assert_eq!(again.to_string(), failure.to_string());
        }
    }
}

/// A limit of the design, and not a fault in the test swap.
///
/// One loss can leave the page to be overwritten next unstable, but still
/// reading correctly. Recovery then redoes the copy before it, which erases
/// the only other copy of that data. If the system resets before the copy is
/// written, the page may no longer read correctly. `docs/swap.md` and the
/// model count that reset as a second loss, though it damages nothing.
///
/// It does not apply to memory that needs no erase. Writing the same data
/// again does not go through a state where that data is missing.
#[test]
fn a_reset_within_a_page_counts_as_a_loss() {
    let search = Search::single_loss(1);
    for config in tiny() {
        let erases = config
            .devices()
            .iter()
            .any(|params| params.erased_value().is_some());
        for direction in DIRECTIONS {
            let scenario = Case::new(direction, "ab", "cd").scenario(&config);
            if let Err(failure) = search.exhaustive(&scenario, 0..20) {
                panic!("{failure}");
            }
            let clean = search.with_within_page(WithinPage::Clean);
            match clean.exhaustive(&scenario, 0..20) {
                Ok(_) => assert!(!erases, "{config} should fail"),
                Err(failure) => {
                    assert!(erases, "{failure}");
                    assert!(failure.reason().contains("lost its source"), "{failure}");
                    assert_eq!(failure.steps().len(), 2, "{failure}");
                }
            }
        }
    }
}
