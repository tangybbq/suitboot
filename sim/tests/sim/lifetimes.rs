// SPDX-License-Identifier: Apache-2.0

//! Several upgrades in a row, with power lost anywhere in them.
//!
//! `lifetime` has the application, and what counts as wrong.

use std::cell::{Cell, RefCell};

use sim::{Config, Image, Machine, Rng, Scenario, Search, Stats, random_pages};
use suitboot::flash::Error;

use crate::hash_swap::{Code, Room};
use crate::hash_table::is_sectored;
use crate::lifetime::{End, Lifetime, Step, check_marks};
use crate::swap::tiny;
use crate::upgrades::{anchors, download, most_losses};
use crate::{part, seeds};

upgrade_on_both_in_parts! {
    one_page_survives_any_single_loss,
    two_pages_survive_any_single_loss,
    one_page_survives_further_losses,
    two_pages_survive_further_losses,
    one_upgrade_survives_any_single_loss,
    one_upgrade_survives_further_losses,
    one_upgrade_survives_three_losses,
    many_ways_to_be_interrupted,
    a_mark_can_go_bad_later,
    a_revert_lasts,
    a_confirmation_lasts,
    every_configuration_survives_a_single_loss,
    every_configuration_survives_further_losses,
}

/// The images of a lifetime, and what it does with them. `text` has the pages of each
/// new image, after a `+` if it is confirmed and a `!` if it is reverted.
fn lifetime(code: Code, config: &Config, first: &str, text: &str, image_seed: u64) -> Lifetime {
    let room = Room::new(code, config);
    // Every image, once.
    let mut names = vec![first];
    let mut steps = Vec::new();
    for step in text.split_whitespace() {
        let name = &step[1..];
        let image = names.iter().position(|it| *it == name);
        let image = image.unwrap_or_else(|| {
            names.push(name);
            names.len() - 1
        });
        let end = if step.starts_with('+') {
            End::Kept
        } else {
            End::Reverted
        };
        steps.push(Step { image, end });
    }

    // Images without metadata do not say how long they are. If one is the start
    // of another, what follows it in a slot can make it look like the other. A
    // letter then stands for something else in each size.
    let has_prefix = has_prefix(&names);
    let image = |pages: &&str| {
        let salt = if has_prefix {
            (pages.len() as u64) << 32
        } else {
            0
        };
        Image::new(config, image_seed ^ salt, pages).truncated(room.image)
    };
    let images: Vec<_> = names.iter().map(image).collect();
    // A blank image can still be the start of another. The first that
    // matches is used, and says how much there is to move.
    let (anchors, is_distinct) = anchors(&images.iter().collect::<Vec<_>>());
    Lifetime {
        name: format!("from {first:?}, {text:?}, image seed {image_seed}"),
        code,
        config: config.clone(),
        trailer: room.trailer,
        buffer: room.buffer as usize,
        images,
        anchors,
        steps,
        has_limits: is_distinct,
        probe: false,
        record: RefCell::new(None),
    }
}

/// Whether one of these is the start of another.
fn has_prefix(names: &[&str]) -> bool {
    let names: Vec<_> = names.iter().map(|name| name.replace('_', "-")).collect();
    names.iter().any(|name| {
        let mut others = names.iter().filter(|other| other.len() != name.len());
        others.any(|other| other.starts_with(name.as_str()))
    })
}

/// The images of several upgrades: the first one, and then the [steps](lifetime).
pub type Images = (&'static str, &'static str);

/// Images of one page. These confirm, start again with the marks of that,
/// revert, and ask for the same upgrade again. The
/// others have pages that are blank or do not change.
const ONE_PAGE: [Images; 3] = [("a", "+b !c +c"), ("a", "!a +- !b"), ("-", "+a !-")];

/// The same with up to two pages, so that the images can differ in size and
/// have pages that are repeated or move.
const TWO_PAGES: [Images; 3] = [
    ("ab", "+cd !ef +ef"),
    ("ab", "!bc +b !c-"),
    ("a", "+-a !aa +c"),
];

/// Fewer upgrades, for searches that go further. Each cleans up after both a
/// revert and a confirmation, or has only one upgrade.
const SHORT: [Images; 2] = [("a", "+b"), ("a", "!b +b !c")];

/// How many seeds [`many_ways_to_be_interrupted`] tries for each search.
const SAMPLES: u64 = 3000;

/// Every tiny configuration, with those that have a limited page for images of
/// `count` pages.
fn configs(count: u32) -> Vec<Config> {
    let mut configs = tiny();
    configs.extend([Config::tiny_shared(count), Config::tiny_shared_pair(count)]);
    configs
}

/// Search every combination of configurations, images and seeds that is in one
/// part of the work.
pub fn exhaustive(
    code: Code,
    configs: &[Config],
    images: &[Images],
    search: Search,
    count: u64,
    index: usize,
) {
    let mut total = Stats::default();
    let work = configs.iter().flat_map(|config| {
        images
            .iter()
            .flat_map(move |images| (0..count).map(move |seed| (config, images, seed)))
    });
    for (config, (first, text), seed) in part(work, index) {
        let lifetime = lifetime(code, config, first, text, 1);
        match search.exhaustive(&lifetime.scenario(), seed..seed + 1) {
            Ok(stats) => total.add(stats),
            Err(failure) => panic!("{failure}"),
        }
    }
    println!("{search:?}: {total:?}");
}

fn one_page_survives_any_single_loss(code: Code, index: usize) {
    let search = Search::single_loss(1);
    exhaustive(code, &configs(1), &ONE_PAGE, search, seeds(code, 3), index);
}

fn two_pages_survive_any_single_loss(code: Code, index: usize) {
    let search = Search::single_loss(1);
    exhaustive(code, &configs(2), &TWO_PAGES, search, 1, index);
}

/// More resets let interrupted flash change more often.
fn one_upgrade_survives_any_single_loss(code: Code, index: usize) {
    let search = Search::single_loss(2);
    exhaustive(code, &configs(1), &SHORT[..1], search, 1, index);
}

fn one_page_survives_further_losses(code: Code, index: usize) {
    let search = Search::further_losses(2, 0);
    exhaustive(code, &configs(1), &ONE_PAGE, search, 1, index);
}

fn two_pages_survive_further_losses(code: Code, index: usize) {
    let search = Search::further_losses(2, 0);
    exhaustive(code, &configs(2), &TWO_PAGES[..2], search, 1, index);
}

fn one_upgrade_survives_further_losses(code: Code, index: usize) {
    let search = Search::further_losses(2, 1);
    exhaustive(code, &configs(1), &SHORT[..1], search, 1, index);
}

/// `docs/swap.md` only promises this if the upgrade slot is not sectored.
fn one_upgrade_survives_three_losses(code: Code, index: usize) {
    let mut configs = configs(1);
    configs.retain(|config| !is_sectored(config));
    let search = Search::further_losses(3, 0);
    exhaustive(code, &configs, &SHORT[..1], search, 1, index);
}

/// An interrupted erase can leave any of the table and the marks intact, so
/// this tries many seeds. An exhaustive search has the same few at every point.
fn many_ways_to_be_interrupted(code: Code, index: usize) {
    sample_images(code, &configs(1), &SHORT, seeds(code, SAMPLES), index);
}

/// Sample every combination of configurations and images that is in one part of the
/// work, with `count` seeds for each search.
pub fn sample_images(code: Code, configs: &[Config], images: &[Images], count: u64, index: usize) {
    let mut total = Stats::default();
    let work = configs
        .iter()
        .flat_map(|config| images.iter().map(move |images| (config, images)));
    for (config, (first, text)) in part(work, index) {
        let lifetime = lifetime(code, config, first, text, 1);
        let most = most_losses(config);
        for search in [Search::single_loss(2), Search::further_losses(most, 2)] {
            match search.sample(&lifetime.scenario(), 0..count) {
                Ok(stats) => total.add(stats),
                Err(failure) => panic!("{failure}"),
            }
        }
    }
    println!("{total:?}");
}

/// A mark that was interrupted can be seen on one boot and not on another. It
/// takes two pages to be interrupted between them, and many seeds. C gets them
/// all as well, as the first ten do not show whether a revert that has begun
/// takes precedence over a confirmation.
fn a_mark_can_go_bad_later(code: Code, index: usize) {
    let search = Search::single_loss(1);
    exhaustive(code, &configs(2), &[("aa", "+bb")], search, 40, index);
}

/// An upgrade that has been tested, and what happens to it next.
fn after_the_test(
    code: Code,
    machine: &mut Machine,
    room: Room,
    next: impl FnOnce(&mut Machine, &mut [u8]),
) {
    let config = machine.config().clone();
    let image = |page| Image::new(&config, 1, page).truncated(room.image);
    let buffer = &mut vec![0; room.buffer as usize];
    let slots = config.slots();
    machine.load(slots.primary(), 0, &image("a"));
    code.clean_up(&mut machine.devices(), slots, buffer)
        .unwrap();
    download(machine, room, &image("b")).unwrap();
    code.request(&mut machine.devices(), slots, buffer).unwrap();
    let anchors = ["a", "b"].map(|page| image(page).trust_anchor());
    code.boot(&mut machine.devices(), slots, &anchors, buffer)
        .unwrap();
    next(machine, buffer);
}

/// Boot, and check that the primary slot has this image.
fn boot_to(code: Code, machine: &mut Machine, room: Room, page: &str) -> Result<(), Error> {
    let config = machine.config().clone();
    let slots = config.slots();
    let buffer = &mut vec![0; room.buffer as usize];
    let images = ["a", "b"].map(|page| Image::new(&config, 1, page).truncated(room.image));
    let anchors = images.each_ref().map(Image::trust_anchor);
    check_marks(machine, room.buffer as usize);
    let start = code.boot(&mut machine.devices(), slots, &anchors, buffer)?;
    machine.check_start(&start, &images).unwrap();
    let size = slots.primary().size();
    machine.check_stable_in(slots.primary(), 0..size).unwrap();
    let image = Image::new(&config, 1, page).truncated(room.image);
    let found = machine.inspect(slots.primary(), 0, image.data().len() as u32);
    assert_eq!(found.as_deref(), Ok(image.data()));
    Ok(())
}

/// Search these with enough seeds for an erase to be interrupted in many ways.
fn search_ends(code: Code, name: &str, index: usize, run: impl Fn(&Config, Room, Search) -> Stats) {
    let mut total = Stats::default();
    for config in part(configs(1), index) {
        let room = Room::new(code, &config);
        for search in [Search::single_loss(1), Search::further_losses(2, 0)] {
            total.add(run(&config, room, search));
        }
    }
    println!("{name}: {total:?}");
}

/// Let whatever is unstable read differently, the first time that the upgrade is
/// found to be over. What is interrupted after that belongs to cleaning up, and is
/// still held.
fn end_once(machine: &Machine, ended: &Cell<bool>) {
    if !ended.replace(true) {
        machine.board().upgrade_finished();
    }
}

/// Wherever a revert and the cleaning up after it are interrupted, the old
/// image is there from then on.
fn a_revert_lasts(code: Code, index: usize) {
    search_ends(code, "reverted", index, |config, room, search| {
        let ended = Cell::new(false);
        let scenario = Scenario::new(
            "revert, and clean up",
            config,
            |machine: &mut Machine| {
                ended.set(false);
                after_the_test(code, machine, room, |_, _| ());
            },
            |machine: &mut Machine| {
                boot_to(code, machine, room, "a")?;
                end_once(machine, &ended);
                let buffer = &mut vec![0; room.buffer as usize];
                code.clean_up(&mut machine.devices(), config.slots(), buffer)?;
                boot_to(code, machine, room, "a")?;
                // This replaces "closed", which may have been interrupted.
                let image = Image::new(config, 1, "c").truncated(room.image);
                download(machine, room, &image)?;
                boot_to(code, machine, room, "a")
            },
            |_| Ok(()),
        )
        .with_unstable_trailer(room.trailer);
        search
            .exhaustive(&scenario, 0..seeds(code, 24))
            .unwrap_or_else(|failure| panic!("{failure}"))
    });
}

/// Once the application has recorded that it wants to keep the image, it is
/// there from then on, even if nothing else was recorded.
fn a_confirmation_lasts(code: Code, index: usize) {
    search_ends(code, "confirmed", index, |config, room, search| {
        let ended = Cell::new(false);
        let scenario = Scenario::new(
            "boot after confirming",
            config,
            |machine: &mut Machine| {
                ended.set(false);
                after_the_test(code, machine, room, |machine, buffer| {
                    // This writes "confirmed" and then "finished", which is on both
                    // pages if the marks have pages of their own. Each takes as
                    // long. Find how long, and stop after the first.
                    let marks = if is_sectored(config) { 2 } else { 3 };
                    let slots = config.slots();
                    let slot = slots.upgrade();
                    let before = machine.inspect(slot, 0, slot.size()).unwrap();
                    let mut confirm = |machine: &mut Machine, limit| {
                        machine
                            .run(limit, |machine| {
                                code.confirm(&mut machine.devices(), slots, buffer)
                            })
                            .unwrap()
                    };
                    confirm(machine, None).unwrap();
                    let points = machine.board().points();
                    machine.load_bytes(slot, 0, &before);
                    let result = confirm(machine, Some(points / marks - 1));
                    assert_eq!(result, Err(Error::PowerLoss));
                    machine.check_stable().unwrap();
                });
            },
            |machine: &mut Machine| {
                boot_to(code, machine, room, "b")?;
                end_once(machine, &ended);
                boot_to(code, machine, room, "b")?;
                let buffer = &mut vec![0; room.buffer as usize];
                code.clean_up(&mut machine.devices(), config.slots(), buffer)?;
                boot_to(code, machine, room, "b")?;
                // This replaces "closed", which may have been interrupted.
                let image = Image::new(config, 1, "c").truncated(room.image);
                download(machine, room, &image)?;
                boot_to(code, machine, room, "b")
            },
            |_| Ok(()),
        )
        .with_unstable_trailer(room.trailer);
        search
            .exhaustive(&scenario, 0..seeds(code, 24))
            .unwrap_or_else(|failure| panic!("{failure}"))
    });
}

/// Sample every configuration, with random images of random sizes.
fn sample(code: Code, search: impl Fn(&Config) -> Search, index: usize) {
    let mut total = Stats::default();
    for (number, config) in part(Config::all().iter().enumerate(), index) {
        let most = Room::new(code, config).pages(config);
        let walks = if config.page_size() > 4096 { 2 } else { 10 };
        let walks = seeds(code, walks);
        for walk in 0..walks {
            let seed = number as u64 * 1000 + walk;
            let mut rng = Rng::new(seed);
            // If a blank image is the start of another, a copy that is made in advance can
            // turn one into the other. An image with metadata says how long it is.
            let mut lifetime = loop {
                let mut size = || 1 + rng.below(most);
                let sizes = [size(), size(), size(), size()];
                let (first, second) = random_pages(&mut rng, sizes[0], sizes[1]);
                let (third, fourth) = random_pages(&mut rng, sizes[2], sizes[3]);
                let [second, third, fourth] =
                    [second, third, fourth].map(|pages| pages + ["", "/", "."][rng.below(3)]);
                let text = format!("!{second} +{second} +{third} !{fourth}");
                let lifetime = lifetime(code, config, &first, &text, seed);
                if lifetime.has_limits {
                    break lifetime;
                }
            };
            lifetime.probe = true;
            lifetime.buffer += rng.below(config.page_size() as usize);
            match search(config).sample(&lifetime.scenario(), seed..seed + 3) {
                Ok(stats) => total.add(stats),
                Err(failure) => panic!("{failure}"),
            }
        }
    }
    println!("samples: {total:?}");
}

fn every_configuration_survives_a_single_loss(code: Code, index: usize) {
    sample(code, |_| Search::single_loss(3), index);
}

fn every_configuration_survives_further_losses(code: Code, index: usize) {
    sample(
        code,
        |config| Search::further_losses(most_losses(config), 2),
        index,
    );
}
