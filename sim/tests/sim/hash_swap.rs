// SPDX-License-Identifier: Apache-2.0

//! The real swap, given a table and a direction.
//!
//! The searches are those that `swap` runs on the swap that only tests the
//! framework. Unlike that one, this writes the table itself, and keeps away
//! from the rest of the trailer.

use std::cell::RefCell;

use sim::{
    Config, Image, Implementation, Machine, Rng, RustCode, Scenario, Search, Stats, random_pages,
};
use simflash::Unstable;
use suitboot::flash::Error;
use suitboot::swap::Direction;

use crate::swap::{image_pairs, tiny};

const DIRECTIONS: [Direction; 2] = [Direction::Install, Direction::Revert];
const ID: u32 = 0x1234_5678;

/// How much room there is in a configuration.
#[derive(Clone, Copy, Debug)]
pub struct Room {
    /// The size of the largest image.
    pub image: u32,
    /// Where the trailer starts in the upgrade slot, after any image data.
    pub trailer: u32,
    /// The size of the smallest buffer.
    pub buffer: u32,
}

impl Room {
    pub fn new(config: &Config) -> Self {
        let mut machine = Machine::new(config, 0, Unstable::Varying);
        let (mut devices, slots) = (machine.devices(), config.slots());
        let trailers = RustCode.trailers(&mut devices, slots).unwrap();
        let trailer = trailers.upgrade;
        Room {
            image: config.largest_image(&trailers),
            trailer: slots.upgrade().size() - trailer.pages * config.page_size()
                + trailer.image_end.unwrap_or(0),
            buffer: RustCode.minimum_buffer(&mut devices, slots).unwrap(),
        }
    }

    /// The number of pages in the largest image.
    pub fn pages(&self, config: &Config) -> usize {
        self.image.div_ceil(config.page_size()) as usize
    }
}

/// What the flash held before the swap.
#[derive(Default)]
struct Before {
    old: Vec<u8>,
    new: Vec<u8>,
    trailer: Vec<u8>,
}

impl Before {
    /// `len` is how much of both images the swap moves.
    fn new(machine: &Machine, room: Room, len: u32) -> Self {
        let slots = *machine.config().slots();
        let page_size = machine.config().page_size();
        Before {
            old: machine.inspect(slots.primary(), 0, len).unwrap(),
            new: machine.inspect(slots.upgrade(), page_size, len).unwrap(),
            trailer: Self::trailer(machine, room),
        }
    }

    fn trailer(machine: &Machine, room: Room) -> Vec<u8> {
        let slot = machine.config().slots().upgrade();
        let len = slot.size() - room.trailer;
        machine.inspect(slot, room.trailer, len).unwrap()
    }

    /// Check that everything is where it should be, including what is in the
    /// pages of an image after its end, and that the trailer has not changed.
    fn check(&self, machine: &Machine, room: Room, direction: Direction) -> Result<(), String> {
        let slots = *machine.config().slots();
        let page_size = machine.config().page_size();
        let (primary, upgrade, start) = match direction {
            Direction::Install => (&self.new, &self.old, 0),
            Direction::Revert => (&self.old, &self.new, page_size),
        };
        let len = primary.len() as u32;
        if machine.inspect(slots.primary(), 0, len).as_ref() != Ok(primary) {
            return Err("wrong contents in the primary slot".into());
        }
        if machine.inspect(slots.upgrade(), start, len).as_ref() != Ok(upgrade) {
            return Err("wrong contents in the upgrade slot".into());
        }
        if Self::trailer(machine, room) != self.trailer {
            return Err("the trailer has changed".into());
        }
        Ok(())
    }
}

/// What varies between the scenarios here.
#[derive(Clone, Debug)]
struct Case {
    direction: Direction,
    /// The pages of each image, as for [`Image::new`].
    old: String,
    new: String,
    /// What the first page of the upgrade slot has before an install.
    spare: char,
    image_seed: u64,
    /// The size of the buffer.
    buffer: usize,
}

impl Case {
    fn new(config: &Config, direction: Direction, old: &str, new: &str) -> Self {
        Case {
            direction,
            old: old.into(),
            new: new.into(),
            spare: 'z',
            image_seed: 1,
            buffer: config.page_size() as usize,
        }
    }

    fn count(&self) -> u32 {
        self.old.len().max(self.new.len()) as u32
    }

    /// Prepare the flash. What the images do not cover is left as it was. For
    /// a revert, this includes a whole install.
    fn setup(&self, machine: &mut Machine, room: Room) -> Before {
        let config = machine.config().clone();
        let slots = config.slots();
        let image = |pages: &str| Image::new(&config, self.image_seed, pages).truncated(room.image);
        machine.load(slots.primary(), 0, &image(&self.old));
        machine.load(slots.upgrade(), 0, &image(&self.spare.to_string()));
        machine.load(slots.upgrade(), 1, &image(&self.new));

        let mut buffer = vec![0; self.buffer];
        RustCode
            .write_table(&mut machine.devices(), slots, ID, self.count(), &mut buffer)
            .unwrap();
        let len = room.image.min(self.count() * config.page_size());
        let before = Before::new(machine, room, len);
        if self.direction == Direction::Revert {
            RustCode
                .swap(
                    &mut machine.devices(),
                    slots,
                    Direction::Install,
                    &mut buffer,
                )
                .unwrap();
        }
        before
    }

    fn swap(&self, machine: &mut Machine) -> Result<(), Error> {
        let slots = *machine.config().slots();
        let mut buffer = vec![0; self.buffer];
        RustCode.swap(&mut machine.devices(), &slots, self.direction, &mut buffer)
    }

    fn scenario<'a>(
        &'a self,
        config: &Config,
        room: Room,
        before: &'a RefCell<Before>,
    ) -> Scenario<'a> {
        Scenario::new(
            format!("{self:?}"),
            config,
            move |machine| {
                before.replace(self.setup(machine, room));
            },
            move |machine| self.swap(machine),
            move |machine| before.borrow().check(machine, room, self.direction),
        )
    }

    /// Run a search, and add up what it did. No loss may be adjusted, as the
    /// swap never writes a unit twice without an erase.
    fn run(
        &self,
        config: &Config,
        room: Room,
        total: &mut Stats,
        search: impl Fn(&Scenario<'_>) -> Result<Stats, Box<sim::Failure>>,
    ) {
        let before = RefCell::default();
        match search(&self.scenario(config, room, &before)) {
            Ok(stats) => total.add(stats),
            Err(failure) => panic!("{failure}"),
        }
        assert_eq!(total.adjusted, 0);
    }
}

/// The tiny configurations, including those where the last page of the image is
/// limited for images of `count` pages.
fn configs(count: u32) -> Vec<Config> {
    let mut configs = tiny();
    configs.extend([Config::tiny_shared(count), Config::tiny_shared_pair(count)]);
    configs
}

/// Run a search on every pair of images with `count` pages.
fn exhaustive(configs: &[Config], count: u32, search: Search, seeds: u64) {
    let mut total = Stats::default();
    for config in configs {
        let room = Room::new(config);
        let mut pairs = image_pairs(count);
        if config.blank_value() != config.upgrade_blank_value() {
            // Pages that are blank in the other slot.
            let other = |pages: &str| pages.replace('-', "_");
            let more: Vec<_> = pairs
                .iter()
                .filter(|(old, new)| old.contains('-') || new.contains('-'))
                .map(|(old, new)| (other(old), other(new)))
                .collect();
            pairs.extend(more);
        }
        for (old, new) in pairs {
            for direction in DIRECTIONS {
                let mut case = Case::new(config, direction, &old, &new);
                // The spare page does not matter to a revert. That it can look
                // like the first copy does matter to an install.
                let spares: &[char] = match direction {
                    Direction::Install => &['a', 'z'],
                    Direction::Revert => &['z'],
                };
                for &spare in spares {
                    case.spare = spare;
                    case.run(config, room, &mut total, |scenario| {
                        search.exhaustive(scenario, 0..seeds)
                    });
                }
            }
        }
    }
    println!("{count} pages, {search:?}: {total:?}");
}

#[test]
fn the_last_page_of_the_shared_configurations_is_limited() {
    for (count, end) in [(1, 24), (2, 8)] {
        for config in [Config::tiny_shared(count), Config::tiny_shared_pair(count)] {
            let room = Room::new(&config);
            assert_eq!(room.image, (count - 1) * 32 + end, "{config}");
            assert_eq!(room.trailer, count * 32 + end, "{config}");
        }
    }
}

#[test]
fn one_page_survives_any_single_loss() {
    exhaustive(&configs(1), 1, Search::single_loss(3), 2);
}

#[test]
fn two_pages_survive_any_single_loss() {
    exhaustive(&configs(2), 2, Search::single_loss(2), 1);
}

#[test]
fn one_page_survives_further_losses() {
    exhaustive(&configs(1), 1, Search::further_losses(3, 1), 1);
}

#[test]
fn two_pages_survive_further_losses() {
    exhaustive(&configs(2), 2, Search::further_losses(2, 0), 2);
}

#[test]
fn three_pages_survive_any_single_loss() {
    exhaustive(&tiny(), 3, Search::single_loss(0), 1);
}

/// The tiny pages are written in one piece, as no buffer is smaller. Here a
/// page takes two, and the second is shorter if the page is limited.
#[test]
fn a_page_in_pieces_survives_losses() {
    let mut total = Stats::default();
    for (config, limited) in [
        (Config::single("half a page, limited", 512, 8, 1, 2), true),
        (Config::single("half a page", 512, 8, 1, 3), false),
    ] {
        let room = Room::new(&config);
        assert_eq!(room.image < 512, limited, "{config}");
        assert_eq!(room.buffer, 256);
        for direction in DIRECTIONS {
            let mut case = Case::new(&config, direction, "a", "b");
            case.buffer = room.buffer as usize;
            for search in [Search::single_loss(1), Search::further_losses(2, 1)] {
                case.run(&config, room, &mut total, |scenario| {
                    search.exhaustive(scenario, 0..4)
                });
            }
        }
    }
    println!("in pieces: {total:?}");
}

/// Sample every configuration, with random images up to the largest that
/// fits, and buffers of random sizes.
fn sample(search: Search, walks: u64) {
    let mut total = Stats::default();
    let mut configs = Config::all();
    for count in [1, 2] {
        configs.extend([Config::tiny_shared(count), Config::tiny_shared_pair(count)]);
    }
    for (index, config) in configs.iter().enumerate() {
        let room = Room::new(config);
        let most = room.pages(config);
        for direction in DIRECTIONS {
            for walk in 0..walks {
                let seed = index as u64 * 1000 + walk;
                let mut rng = Rng::new(seed);
                // One image has the most pages, and the other may not.
                let other = 1 + rng.below(most);
                let (old, new) = if rng.below(2) == 0 {
                    random_pages(&mut rng, most, other)
                } else {
                    random_pages(&mut rng, other, most)
                };
                let mut case = Case::new(config, direction, &old, &new);
                case.image_seed = seed;
                let (least, page) = (room.buffer as usize, config.page_size() as usize);
                case.buffer = match rng.below(3) {
                    0 => least,
                    1 => page,
                    _ => least + rng.below(page),
                };
                case.run(config, room, &mut total, |scenario| {
                    search.sample(scenario, seed..seed + 1)
                });
            }
        }
    }
    println!("samples, {search:?}: {total:?}");
}

#[test]
fn every_configuration_survives_a_single_loss() {
    sample(Search::single_loss(3), 20);
}

#[test]
fn every_configuration_survives_further_losses() {
    sample(Search::further_losses(4, 2), 20);
}

/// The last page of the old image is copied over a page of the new one that
/// starts with the same data. Only what comes after the limit shows whether
/// the copy has happened, or that it would change nothing.
///
/// A swap that hashes no more than the image takes this copy to be done before
/// it is. It then does not redo the one before it, which may be unstable.
#[test]
fn a_limited_page_can_start_like_a_whole_one() {
    let mut total = Stats::default();
    for config in [Config::tiny_shared(2), Config::tiny_shared_pair(2)] {
        let room = Room::new(&config);
        for (old, new) in [("ab", "bc"), ("a_", "_c"), ("a-", "-c")] {
            for direction in DIRECTIONS {
                let case = Case::new(&config, direction, old, new);
                case.run(&config, room, &mut total, |scenario| {
                    Search::single_loss(1).exhaustive(scenario, 0..5)
                });
            }
        }
    }
}

/// Buffers of every kind of size work, and one that is too small is reported
/// before anything is changed.
#[test]
fn buffers_can_be_of_any_size_from_the_minimum() {
    let mut total = Stats::default();
    for config in Config::all() {
        let room = Room::new(&config);
        let slots = config.slots();
        let page = config.page_size() as usize;
        let least = room.buffer as usize;
        let write_size = config.devices().iter().map(|device| device.write_size());
        assert_eq!(
            room.buffer,
            write_size.max().unwrap().max(256.min(page as u32))
        );

        for direction in DIRECTIONS {
            let mut case = Case::new(&config, direction, "a", "b");
            for buffer in [
                least,
                least + 1,
                page.max(least + 3) - 1,
                page,
                page + 1,
                2 * page,
            ] {
                case.buffer = buffer;
                case.run(&config, room, &mut total, |scenario| {
                    Search::single_loss(1).sample(scenario, 0..1)
                });
            }

            let mut machine = Machine::new(&config, 1, Unstable::Varying);
            case.setup(&mut machine, room);
            for buffer in [0, least - 1] {
                let buffer = &mut vec![0; buffer];
                let result = machine.run(None, |machine| {
                    let devices = &mut machine.devices();
                    let result = RustCode.write_table(devices, slots, ID, 1, buffer);
                    assert_eq!(result, Err(Error::BufferTooSmall));
                    let result = RustCode.check_table(devices, slots, buffer);
                    assert_eq!(result, Err(Error::BufferTooSmall));
                    RustCode.swap(devices, slots, direction, buffer)
                });
                assert_eq!(result, Ok(Err(Error::BufferTooSmall)), "{config}");
                assert_eq!(machine.board().points(), 0, "{config}");
            }
        }
    }
}

/// A page that does not match the table is not copied, and what it would have
/// replaced is left alone.
#[test]
fn a_bad_source_does_no_damage() {
    for config in Config::all() {
        let room = Room::new(&config);
        let slots = config.slots();
        let page_size = config.page_size();
        for direction in DIRECTIONS {
            let count = room.pages(&config).min(2) as u32;
            let case = Case::new(
                &config,
                direction,
                &"ab"[..count as usize],
                &"cd"[..count as usize],
            );
            // What each copy has as its source and its destination.
            let (primary, upgrade) = (slots.primary(), slots.upgrade());
            let copies: Vec<_> = match direction {
                Direction::Install => (0..count)
                    .flat_map(|i| {
                        [
                            ((primary, i), (upgrade, i)),
                            ((upgrade, i + 1), (primary, i)),
                        ]
                    })
                    .collect(),
                Direction::Revert => (0..count)
                    .rev()
                    .flat_map(|i| {
                        [
                            ((primary, i), (upgrade, i + 1)),
                            ((upgrade, i), (primary, i)),
                        ]
                    })
                    .skip(1)
                    .collect(),
            };
            for ((slot, page), (dest_slot, dest_page)) in copies {
                let mut machine = Machine::new(&config, 1, Unstable::Varying);
                case.setup(&mut machine, room);
                machine.corrupt(slot, page * page_size, 0x10);
                // The page is compared up to where the trailer would start.
                let len = room.image.min(page_size);
                let dest = |machine: &Machine| {
                    machine
                        .inspect(dest_slot, dest_page * page_size, len)
                        .unwrap()
                };
                let before = dest(&machine);
                let result = machine.run(None, |machine| case.swap(machine));
                assert_eq!(result, Ok(Err(Error::PageMismatch)), "{case:?}, {config}");
                assert_eq!(dest(&machine), before, "{case:?}, {config}");
            }
        }
    }
}

/// A blank page is only erased, unless its device has ECC or needs no erase.
/// It has to be blank in the slot that it is copied to.
///
/// With ECC, the contents do not show the difference, so this counts the
/// operations.
#[test]
fn only_some_blank_pages_are_not_written() {
    let mut skipped = 0;
    for config in Config::all() {
        let room = Room::new(&config);
        let points = |new| {
            let case = Case::new(&config, Direction::Install, "a", new);
            let mut machine = Machine::new(&config, 1, Unstable::Varying);
            case.setup(&mut machine, room);
            assert_eq!(machine.run(None, |machine| case.swap(machine)), Ok(Ok(())));
            machine.board().points()
        };
        let params = &config.devices()[config.slots().primary().device()];
        let skips = params.erased_value().is_some() && !params.has_ecc();
        // The page is written in one piece, with four points.
        let written = points("b");
        assert_eq!(points("-"), written - if skips { 4 } else { 0 }, "{config}");
        if config.blank_value() != config.upgrade_blank_value() {
            assert_eq!(points("_"), written, "{config}");
        }
        skipped += usize::from(skips);
    }
    assert!(skipped > 0 && skipped < Config::all().len());
}
