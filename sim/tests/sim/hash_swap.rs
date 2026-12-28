// SPDX-License-Identifier: Apache-2.0

//! The real swap, given a table and a direction.
//!
//! The searches are those that `swap` runs on the swap that only tests the
//! framework. Unlike that one, this writes the table itself, and keeps away
//! from the rest of the trailer.

use std::cell::{Cell, RefCell};

use sim::{Config, Image, Implementation, Machine, Rng, Scenario, Search, Stats, random_pages};
use simflash::Unstable;
use suitboot::flash::{Error, Flash};
use suitboot::swap::Direction;

use crate::swap::{image_pairs, tiny};
use crate::{part, seeds};

const DIRECTIONS: [Direction; 2] = [Direction::Install, Direction::Revert];

/// The implementation that is tested.
pub type Code = &'static dyn Implementation;

on_both! {
    the_last_page_of_the_shared_configurations_is_limited,
    one_page_survives_any_single_loss,
    three_pages_survive_any_single_loss,
    a_page_in_pieces_survives_losses,
    a_limited_page_can_start_like_a_whole_one,
    buffers_can_be_of_any_size_from_the_minimum,
    a_bad_source_does_no_damage,
    a_wrong_read_is_not_copied,
    only_some_blank_pages_are_not_written,
}

on_both_in_parts! {
    two_pages_survive_any_single_loss,
    two_pages_survive_further_losses,
    one_page_survives_further_losses,
    every_configuration_survives_a_single_loss,
    every_configuration_survives_further_losses,
}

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
    pub fn new(code: Code, config: &Config) -> Self {
        let mut machine = Machine::new(config, 0, Unstable::Varying);
        let (mut devices, slots) = (machine.devices(), config.slots());
        let trailers = code.trailers(&mut devices, slots).unwrap();
        let trailer = trailers.upgrade;
        Room {
            image: config.largest_image(&trailers),
            trailer: slots.upgrade().size() - trailer.pages * config.page_size()
                + trailer.image_end.unwrap_or(0),
            buffer: code.minimum_buffer(&mut devices, slots).unwrap(),
        }
    }

    /// The number of pages in the largest image.
    pub fn pages(&self, config: &Config) -> usize {
        self.image.div_ceil(config.page_size()) as usize
    }
}

/// Copy the last page of the old image to the end of the upgrade slot, for
/// images of `count` pages. This is part of preparing a swap, which relies on it.
pub fn save_last_page(machine: &mut Machine, room: Room, count: u32) {
    let slots = *machine.config().slots();
    let page_size = machine.config().page_size();
    let len = page_size.min(room.trailer - count * page_size);
    let start = (count - 1) * page_size;
    let page = machine.inspect(slots.primary(), start, len).unwrap();
    machine.load_bytes(slots.upgrade(), count * page_size, &page);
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
        Before {
            old: machine.inspect(slots.primary(), 0, len).unwrap(),
            new: machine.inspect(slots.upgrade(), 0, len).unwrap(),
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
            Direction::Install => (&self.new, &self.old, page_size),
            Direction::Revert => (&self.old, &self.new, 0),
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
    code: Code,
    direction: Direction,
    /// The pages of each image, as for [`Image::new`].
    old: String,
    new: String,
    image_seed: u64,
    /// The size of the buffer.
    buffer: usize,
}

impl Case {
    fn new(code: Code, config: &Config, direction: Direction, old: &str, new: &str) -> Self {
        Case {
            code,
            direction,
            old: old.into(),
            new: new.into(),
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
        machine.load(slots.upgrade(), 0, &image(&self.new));
        save_last_page(machine, room, self.count());

        let mut buffer = vec![0; self.buffer];
        self.code
            .write_table(&mut machine.devices(), slots, self.count(), &mut buffer)
            .unwrap();
        let len = room.image.min(self.count() * config.page_size());
        let before = Before::new(machine, room, len);
        if self.direction == Direction::Revert {
            self.code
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
        self.code
            .swap(&mut machine.devices(), &slots, self.direction, &mut buffer)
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

/// Run a search on every pair of images with `count` pages, or on those that
/// are in one part of the work.
fn exhaustive(
    code: Code,
    configs: &[Config],
    count: u32,
    search: Search,
    seed_count: u64,
    index: Option<usize>,
) {
    let mut total = Stats::default();
    for config in configs {
        let room = Room::new(code, config);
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
        if let Some(index) = index {
            pairs = part(pairs, index).collect();
        }
        for (old, new) in pairs {
            for direction in DIRECTIONS {
                let case = Case::new(code, config, direction, &old, &new);
                case.run(config, room, &mut total, |scenario| {
                    search.exhaustive(scenario, 0..seeds(code, seed_count))
                });
            }
        }
    }
    println!("{count} pages, {search:?}: {total:?}");
}

fn the_last_page_of_the_shared_configurations_is_limited(code: Code) {
    for (count, end) in [(1, 24), (2, 8)] {
        for config in [Config::tiny_shared(count), Config::tiny_shared_pair(count)] {
            let room = Room::new(code, &config);
            assert_eq!(room.image, (count - 1) * 32 + end, "{config}");
            assert_eq!(room.trailer, count * 32 + end, "{config}");
        }
    }
}

fn one_page_survives_any_single_loss(code: Code) {
    exhaustive(code, &configs(1), 1, Search::single_loss(3), 2, None);
}

fn two_pages_survive_any_single_loss(code: Code, index: usize) {
    exhaustive(code, &configs(2), 2, Search::single_loss(2), 1, Some(index));
}

fn one_page_survives_further_losses(code: Code, index: usize) {
    exhaustive(
        code,
        &configs(1),
        1,
        Search::further_losses(3, 1),
        1,
        Some(index),
    );
}

fn two_pages_survive_further_losses(code: Code, index: usize) {
    exhaustive(
        code,
        &configs(2),
        2,
        Search::further_losses(2, 0),
        2,
        Some(index),
    );
}

fn three_pages_survive_any_single_loss(code: Code) {
    exhaustive(code, &tiny(), 3, Search::single_loss(0), 1, None);
}

/// The tiny pages are written in one piece, as no buffer is smaller. Here a
/// page takes two, and the second is shorter if the page is limited.
fn a_page_in_pieces_survives_losses(code: Code) {
    let mut total = Stats::default();
    for (config, limited) in [
        (Config::single("half a page, limited", 512, 8, 1, 2), true),
        (Config::single("half a page", 512, 8, 1, 3), false),
    ] {
        let room = Room::new(code, &config);
        assert_eq!(room.image < 512, limited, "{config}");
        assert_eq!(room.buffer, 256);
        for direction in DIRECTIONS {
            let mut case = Case::new(code, &config, direction, "a", "b");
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
/// fits, and buffers of random sizes. This does one part of the work.
///
/// Most of the time goes on hashing large pages. They only differ in how many
/// pieces they take, so they get fewer samples.
fn sample(code: Code, search: Search, index: usize) {
    let mut total = Stats::default();
    let mut configs = Config::all();
    for count in [1, 2] {
        configs.extend([Config::tiny_shared(count), Config::tiny_shared_pair(count)]);
    }
    for (number, config) in part(configs.iter().enumerate(), index) {
        let room = Room::new(code, config);
        let most = room.pages(config);
        let walks = if config.page_size() > 4096 { 5 } else { 20 };
        let walks = seeds(code, walks);
        for direction in DIRECTIONS {
            for walk in 0..walks {
                let seed = number as u64 * 1000 + walk;
                let mut rng = Rng::new(seed);
                // One image has the most pages, and the other may not.
                let other = 1 + rng.below(most);
                let (old, new) = if rng.below(2) == 0 {
                    random_pages(&mut rng, most, other)
                } else {
                    random_pages(&mut rng, other, most)
                };
                let mut case = Case::new(code, config, direction, &old, &new);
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

fn every_configuration_survives_a_single_loss(code: Code, index: usize) {
    sample(code, Search::single_loss(3), index);
}

fn every_configuration_survives_further_losses(code: Code, index: usize) {
    sample(code, Search::further_losses(4, 2), index);
}

/// A whole page of the old image is copied over the last page of the new one,
/// which starts with the same data and is blank after the limit. A revert does
/// the opposite. Only what comes after the limit shows whether the copy has
/// happened, or that it would change nothing.
///
/// A swap that hashes no more than the image takes this copy to be done before
/// it is. It then does not redo the one before it, which may be unstable.
fn a_limited_page_can_start_like_a_whole_one(code: Code) {
    let mut total = Stats::default();
    for config in [Config::tiny_shared(2), Config::tiny_shared_pair(2)] {
        let room = Room::new(code, &config);
        for (old, new) in [
            ("ab", "ca"),
            ("_b", "c_"),
            ("-b", "c-"),
            // Here it is the last page of the old image, and the first of the
            // new one.
            ("ab", "bc"),
            ("a_", "_c"),
            ("a-", "-c"),
        ] {
            for direction in DIRECTIONS {
                let case = Case::new(code, &config, direction, old, new);
                case.run(&config, room, &mut total, |scenario| {
                    Search::single_loss(1).exhaustive(scenario, 0..5)
                });
            }
        }
    }
}

/// Buffers of every kind of size work, and one that is too small is reported
/// before anything is changed.
fn buffers_can_be_of_any_size_from_the_minimum(code: Code) {
    let mut total = Stats::default();
    for config in Config::all() {
        let room = Room::new(code, &config);
        let slots = config.slots();
        let page = config.page_size() as usize;
        let least = room.buffer as usize;
        let write_size = config.devices().iter().map(|device| device.write_size());
        assert_eq!(
            room.buffer,
            write_size.max().unwrap().max(256.min(page as u32))
        );

        for direction in DIRECTIONS {
            let mut case = Case::new(code, &config, direction, "a", "b");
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
                    let result = code.write_table(devices, slots, 1, buffer);
                    assert_eq!(result, Err(Error::BufferTooSmall));
                    let result = code.check_table(devices, slots, buffer);
                    assert_eq!(result, Err(Error::BufferTooSmall));
                    code.swap(devices, slots, direction, buffer)
                });
                assert_eq!(result, Ok(Err(Error::BufferTooSmall)), "{config}");
                assert_eq!(machine.board().points(), 0, "{config}");
            }
        }
    }
}

/// A page that does not match the table is not copied, and what it would have
/// replaced is left alone.
fn a_bad_source_does_no_damage(code: Code) {
    for config in Config::all() {
        let room = Room::new(code, &config);
        let slots = config.slots();
        let page_size = config.page_size();
        for direction in DIRECTIONS {
            let count = room.pages(&config).min(2) as u32;
            let case = Case::new(
                code,
                &config,
                direction,
                &"ab"[..count as usize],
                &"cd"[..count as usize],
            );
            // What each copy has as its source and its destination. The first
            // one is left out.
            let (primary, upgrade) = (slots.primary(), slots.upgrade());
            let copies: Vec<_> = match direction {
                Direction::Install => (0..count)
                    .rev()
                    .flat_map(|i| {
                        [
                            ((primary, i), (upgrade, i + 1)),
                            ((upgrade, i), (primary, i)),
                        ]
                    })
                    .skip(1)
                    .collect(),
                Direction::Revert => (0..count)
                    .flat_map(|i| {
                        [
                            ((primary, i), (upgrade, i)),
                            ((upgrade, i + 1), (primary, i)),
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

/// Which read goes wrong, on any device, as the simulated flash never reads
/// differently within one boot.
pub struct WrongRead {
    /// How many reads are left before it, or `None` once it has happened.
    good_reads: Cell<Option<u32>>,
    /// Whether it fails, instead of giving the wrong data.
    fails: bool,
    /// How many reads there were.
    reads: Cell<u32>,
    /// How many of them came before anything was changed, once something is.
    before_change: Cell<Option<u32>>,
}

impl WrongRead {
    /// It comes after a number of good ones.
    pub fn new(good_reads: u32, fails: bool) -> Self {
        WrongRead {
            good_reads: Cell::new(Some(good_reads)),
            fails,
            reads: Cell::new(0),
            before_change: Cell::new(None),
        }
    }

    /// Whether there were enough reads for it to happen.
    pub fn has_happened(&self) -> bool {
        self.good_reads.get().is_none()
    }

    /// How many reads there were before anything was changed, or `None` if
    /// nothing was.
    pub fn before_change(&self) -> Option<u32> {
        self.before_change.get()
    }

    /// Run a boot in which it can happen.
    pub fn run(
        &self,
        machine: &mut Machine,
        code: impl FnOnce(&mut [&mut dyn Flash]) -> Result<(), Error>,
    ) -> Result<(), Error> {
        let result = machine.run(None, |machine| {
            let mut fickle: Vec<_> = machine
                .devices()
                .into_iter()
                .map(|flash| Fickle { flash, wrong: self })
                .collect();
            let mut devices: Vec<_> = fickle
                .iter_mut()
                .map(|flash| flash as &mut dyn Flash)
                .collect();
            code(&mut devices)
        });
        result.unwrap()
    }

    /// Count a read, and make it go wrong if it is the one.
    fn after(&self, buf: &mut [u8]) -> Result<(), Error> {
        self.reads.set(self.reads.get() + 1);
        let left = self.good_reads.get();
        self.good_reads
            .set(left.and_then(|left| left.checked_sub(1)));
        if left != Some(0) {
            return Ok(());
        }
        if self.fails {
            return Err(Error::Ecc);
        }
        buf[0] ^= 1;
        Ok(())
    }
}

impl Fickle<'_> {
    fn change(&self) {
        let WrongRead {
            reads,
            before_change,
            ..
        } = self.wrong;
        before_change.set(before_change.get().or(Some(reads.get())));
    }
}

/// A device that is affected by a wrong read.
struct Fickle<'a> {
    flash: &'a mut dyn Flash,
    wrong: &'a WrongRead,
}

impl Flash for Fickle<'_> {
    fn size(&self) -> u32 {
        self.flash.size()
    }

    fn erase_size(&self) -> u32 {
        self.flash.erase_size()
    }

    fn write_size(&self) -> u32 {
        self.flash.write_size()
    }

    fn erased_value(&self) -> Option<u8> {
        self.flash.erased_value()
    }

    fn has_ecc(&self) -> bool {
        self.flash.has_ecc()
    }

    fn can_read_erased(&self) -> bool {
        self.flash.can_read_erased()
    }

    fn read(&self, offset: u32, buf: &mut [u8]) -> Result<(), Error> {
        self.flash.read(offset, buf)?;
        self.wrong.after(buf)
    }

    fn read_unstable(&self, offset: u32, buf: &mut [u8]) -> Result<(), Error> {
        self.flash.read_unstable(offset, buf)?;
        self.wrong.after(buf)
    }

    fn write(&mut self, offset: u32, data: &[u8]) -> Result<(), Error> {
        self.change();
        self.flash.write(offset, data)
    }

    fn erase(&mut self, offset: u32, len: u32) -> Result<(), Error> {
        self.change();
        self.flash.erase(offset, len)
    }
}

/// Whichever read goes wrong, a swap either fails or gives the right result.
/// If it is one that is copied, only the hash of the copy can show it.
fn a_wrong_read_is_not_copied(code: Code) {
    for config in [
        Config::tiny_sectored(),
        Config::tiny_shared_pair(2),
        Config::single("half a page", 512, 8, 2, 4),
    ] {
        let room = Room::new(code, &config);
        for (direction, fails) in DIRECTIONS.map(|d| [(d, false), (d, true)]).concat() {
            let mut case = Case::new(code, &config, direction, "ab", "cd");
            case.buffer = room.buffer as usize;
            let mut failures = 0;
            for number in 0.. {
                let mut machine = Machine::new(&config, 1, Unstable::Varying);
                let before = case.setup(&mut machine, room);
                let wrong = WrongRead::new(number, fails);
                let result = wrong.run(&mut machine, |devices| {
                    let buffer = &mut vec![0; case.buffer];
                    code.swap(devices, config.slots(), direction, buffer)
                });
                match result {
                    Ok(()) => before.check(&machine, room, direction).unwrap(),
                    Err(Error::PageMismatch | Error::InvalidTable) => failures += 1,
                    Err(error) => panic!("{error:?} from read {number}"),
                }
                if !wrong.has_happened() {
                    // It finished before the wrong read.
                    break;
                }
            }
            // The least that is read twice to copy it is three pages.
            assert!(failures >= 6, "{failures}");
        }
    }
}

/// A blank page is only erased, unless its device has ECC or needs no erase.
/// It has to be blank in the slot that it is copied to.
///
/// With ECC, the contents do not show the difference, so this counts the
/// operations.
fn only_some_blank_pages_are_not_written(code: Code) {
    let mut skipped = 0;
    for config in Config::all() {
        let room = Room::new(code, &config);
        let points = |new| {
            let case = Case::new(code, &config, Direction::Install, "a", new);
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
