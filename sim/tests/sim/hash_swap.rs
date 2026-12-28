// SPDX-License-Identifier: Apache-2.0

//! The real swap, given a table and a direction.
//!
//! The searches are those that `swap` runs on the swap that only tests the
//! framework. Unlike that one, this writes the table itself, and keeps away
//! from the rest of the trailer.

use std::cell::{Cell, RefCell};

use sim::{
    Config, Image, Implementation, Machine, Past, Rng, Scenario, Search, Stats, random_pages,
};
use simflash::Unstable;
use suitboot::flash::{Error, Flash};
use suitboot::layout::Slot;
use suitboot::swap::Direction;
use suitboot::table::Sizes;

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
    the_rest_of_the_last_page_is_blank,
}

on_both_in_parts! {
    two_pages_survive_any_single_loss,
    two_pages_survive_further_losses,
    one_page_survives_further_losses,
    images_of_different_sizes_survive_a_single_loss,
    images_of_different_sizes_survive_further_losses,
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

/// The sizes of two images.
pub fn sizes(old: &Image, new: &Image) -> Sizes {
    Sizes::new(old.size(), new.size())
}

/// Make the copies that overwrite neither image. This is part of preparing a swap,
/// which relies on it.
pub fn copy_in_advance(machine: &mut Machine, room: Room, old: &Image, new: &Image) {
    let slots = *machine.config().slots();
    let page_size = machine.config().page_size();
    let trailer = room.trailer;
    let mut copy = |slot: Slot, page: u32, image: &Image, from: u32| {
        let start = page * page_size;
        let rest = &image.data()[(from * page_size) as usize..];
        let mut data = rest[..rest.len().min(page_size as usize)].to_vec();
        let params = machine.config().devices()[slot.device()].clone();
        let end = if slot == slots.primary() {
            start + page_size
        } else {
            trailer.min(start + page_size)
        };
        let blank = params.erased_value().unwrap_or(0);
        data.resize(
            data.len().next_multiple_of(params.write_size() as usize),
            blank,
        );
        let rest = start + data.len() as u32..end;
        if params.erased_value().is_some() {
            machine.load_erased(slot, rest);
        } else {
            machine.load_bytes(slot, rest.start, &vec![blank; rest.len()]);
        }
        machine.load_bytes(slot, start, &data);
        machine.allow_either_image(slot, page);
    };
    let (old_pages, new_pages) = (old.page_count(), new.page_count());
    for page in new_pages - 1..old_pages {
        copy(slots.upgrade(), page + 1, old, page);
    }
    for page in old_pages..new_pages {
        copy(slots.primary(), page, new, page);
    }
}

/// What the flash held before the swap.
#[derive(Default)]
struct Before {
    images: Option<[Image; 2]>,
    trailer: Vec<u8>,
}

impl Before {
    fn new(machine: &Machine, room: Room, old: Image, new: Image) -> Self {
        Before {
            images: Some([old, new]),
            trailer: Self::trailer(machine, room),
        }
    }

    fn trailer(machine: &Machine, room: Room) -> Vec<u8> {
        let slot = machine.config().slots().upgrade();
        let unit = machine.config().devices()[slot.device()].write_size();
        // Some of it is erased, which may not be readable.
        (room.trailer..slot.size())
            .step_by(unit as usize)
            .flat_map(|at| machine.inspect(slot, at, unit).unwrap_or_default())
            .collect()
    }

    /// Check that everything is where it should be, and that the trailer has not
    /// changed.
    fn check(&self, machine: &Machine, room: Room, direction: Direction) -> Result<(), String> {
        let slots = machine.config().slots();
        let [old, new] = self.images.as_ref().unwrap();
        // The old image goes one page further in the upgrade slot.
        let (primary, upgrade, page) = match direction {
            Direction::Install => (new, old, 1),
            Direction::Revert => (old, new, 0),
        };
        machine.check_image(slots.primary(), 0, primary)?;
        machine.check_image(slots.upgrade(), page, upgrade)?;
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
    /// What is past the end of both images.
    past: Past,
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
            past: Past::Bad,
        }
    }

    /// The old image, and the new one.
    fn images(&self, config: &Config, room: Room) -> [Image; 2] {
        [&self.old, &self.new]
            .map(|pages| Image::new(config, self.image_seed, pages).truncated(room.image))
    }

    /// Prepare the flash. For a revert, this includes a whole install.
    fn setup(&self, machine: &mut Machine, room: Room) -> Before {
        let config = machine.config().clone();
        let slots = config.slots();
        let [old, new] = self.images(&config, room);
        machine.load(slots.primary(), 0, &old);
        machine.load(slots.upgrade(), 0, &new);
        self.past.put_after_both(machine, room.trailer, &old, &new);
        machine.limit_reads(room.trailer, old.size(), new.size());
        copy_in_advance(machine, room, &old, &new);

        let mut buffer = vec![0; self.buffer];
        self.code
            .write_table(
                &mut machine.devices(),
                slots,
                sizes(&old, &new),
                &mut buffer,
            )
            .unwrap();
        if self.direction == Direction::Revert {
            self.code
                .swap(
                    &mut machine.devices(),
                    slots,
                    Direction::Install,
                    &mut buffer,
                )
                .unwrap();
            self.past.put_after_new(machine, &old, &new);
            machine.limit_reads_after_test();
        }
        Before::new(machine, room, old, new)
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
        for (number, (old, new)) in pairs.into_iter().enumerate() {
            for direction in DIRECTIONS {
                let mut case = Case::new(code, config, direction, &old, &new);
                case.past = Past::ALL[number % 4];
                case.run(config, room, &mut total, |scenario| {
                    search.exhaustive(scenario, 0..seeds(code, seed_count))
                });
            }
        }
    }
    println!("{count} pages, {search:?}: {total:?}");
}

/// A copy of the last page of an image leaves the rest of that page blank, for the device
/// that it is on. Memory that needs no erase is overwritten there.
fn the_rest_of_the_last_page_is_blank(code: Code) {
    let mut configs = configs(2);
    configs.extend(
        Config::all()
            .into_iter()
            .map(Config::with_unreadable_erased),
    );
    for config in configs {
        let room = Room::new(code, &config);
        let page_size = config.page_size();
        let slots = config.slots();
        for (old, new) in [("a.", "b/"), ("ab.", "cd."), ("ab/", "cd.")] {
            if old.len() > room.pages(&config).min(2) + 1 {
                continue;
            }
            for direction in DIRECTIONS {
                let mut case = Case::new(code, &config, direction, old, new);
                case.past = Past::Garbage;
                let [old, new] = case.images(&config, room);
                let mut machine = Machine::new(&config, 1, Unstable::Varying);
                case.setup(&mut machine, room);
                case.swap(&mut machine).unwrap();
                let copied = match direction {
                    Direction::Install => vec![(slots.primary(), 0, new.size())],
                    // Page 0 of the new image never moves.
                    Direction::Revert if new.page_count() == 1 => {
                        vec![(slots.primary(), 0, old.size())]
                    }
                    Direction::Revert => vec![
                        (slots.primary(), 0, old.size()),
                        (slots.upgrade(), 0, new.size()),
                    ],
                };
                for (slot, start, size) in copied {
                    let params = &config.devices()[slot.device()];
                    let (unit, blank) = (params.write_size(), params.erased_value().unwrap_or(0));
                    let mut at = start + size;
                    let mut end = at.next_multiple_of(page_size);
                    if slot == slots.upgrade() {
                        end = end.min(room.trailer);
                    }
                    while at < end {
                        let len = (at + 1).next_multiple_of(unit).min(end) - at;
                        let is_blank = match machine.inspect(slot, at, len) {
                            Ok(data) => data.iter().all(|&byte| byte == blank),
                            Err(_) => machine.inspect_erased(slot, at, len),
                        };
                        assert!(is_blank, "{at:#x}, {case:?}: {config}");
                        at += len;
                    }
                }
            }
        }
    }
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

/// Images that differ in size by whole pages, or by part of one, or that are equal but
/// do not fill their last page. In some, one image is the start of the other.
const DIFFERENT_SIZES: [(&str, &str); 18] = [
    ("a", "b/"),
    ("a/", "b"),
    ("a.", "b."),
    ("a", "bc"),
    ("ab", "c"),
    ("a/", "bc."),
    ("ab.", "c/"),
    ("ab/", "cd"),
    ("ab", "cd."),
    ("ab/", "cd/"),
    ("abc", "d"),
    ("abc/", "de"),
    ("a", "bcd."),
    ("ab/", "cde"),
    ("ab-", "c"),
    ("a", "b--"),
    ("abc", "a"),
    ("a/", "abc"),
];

fn different_sizes(code: Code, search: Search, index: usize) {
    let mut configs = configs(2);
    configs.extend(crate::unreadable::configs());
    configs.extend(crate::unreadable::limited(2));
    let mut total = Stats::default();
    let work = configs
        .iter()
        .flat_map(|config| DIFFERENT_SIZES.map(|images| (config, images)))
        .flat_map(|work| Past::ALL.map(|past| (work, past)));
    for (((config, (old, new)), past), direction) in
        part(work, index).flat_map(|work| DIRECTIONS.map(|direction| (work, direction)))
    {
        let room = Room::new(code, config);
        let mut case = Case::new(code, config, direction, old, new);
        case.past = past;
        let fits = |pages: &str| Image::new(config, 1, pages).size() <= room.image;
        if !fits(old) || !fits(new) {
            continue;
        }
        case.run(config, room, &mut total, |scenario| {
            search.exhaustive(scenario, 0..seeds(code, 2))
        });
    }
    println!("{search:?}: {total:?}");
    assert!(total.runs > 0);
}

/// Nothing past the end of either image can be relied on, or read.
fn images_of_different_sizes_survive_a_single_loss(code: Code, index: usize) {
    different_sizes(code, Search::single_loss(1), index);
}

fn images_of_different_sizes_survive_further_losses(code: Code, index: usize) {
    different_sizes(code, Search::further_losses(2, 0), index);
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
                let end = |pages: String, rng: &mut Rng| pages + ["", "/", "."][rng.below(3)];
                let (old, new) = (end(old, &mut rng), end(new, &mut rng));
                let mut case = Case::new(code, config, direction, &old, &new);
                case.image_seed = seed;
                case.past = Past::ALL[rng.below(4)];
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

/// A page can start with all of a shorter one that it replaces, or that replaces it.
/// Only the length then shows that they are different. The new image can also be the
/// start of the old one, or the other way round.
///
/// If such a copy were left out, or if it were taken to be done before it is, the end of
/// the longer page would be lost. The copy before it may be unstable, and would not be
/// done again.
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
            // The same page, with another length in each image.
            ("ab", "ab/"),
            ("ab.", "ab"),
            ("a/", "ca"),
            ("ca", "a/"),
            ("b", "ab/"),
            ("ab/", "b"),
        ] {
            for direction in DIRECTIONS {
                let mut case = Case::new(code, &config, direction, old, new);
                case.past = Past::Expected;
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
                    let sizes = Sizes::new(1, 1);
                    let result = code.write_table(devices, slots, sizes, buffer);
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
///
/// This only has the pages that no copy replaces. If one that is to be replaced is
/// damaged, that looks as if the swap had got further. `authentication` has those, as
/// the bootloader compares every page with the table before it resumes a swap.
fn a_bad_source_does_no_damage(code: Code) {
    let mut configs = Config::all();
    configs.extend(crate::unreadable::configs());
    let work = configs.iter().flat_map(|config| {
        [
            ("ab", "cd"),
            ("ab", "c"),
            ("a", "bc"),
            ("ab/", "cd."),
            ("a", "b"),
        ]
        .map(|images| (config, images))
    });
    let mut count = 0;
    for (config, (old, new)) in work {
        let room = Room::new(code, config);
        if old.len().max(new.len()) > room.pages(config) {
            continue;
        }
        let slots = config.slots();
        let page_size = config.page_size();
        for direction in DIRECTIONS {
            let case = Case::new(code, config, direction, old, new);
            let [old, new] = case.images(config, room).map(|image| image.page_count());
            let (primary, upgrade) = (slots.primary(), slots.upgrade());
            // The source and the destination of each copy.
            let copies: Vec<_> = match direction {
                Direction::Install => vec![((upgrade, 0), (primary, 0))],
                Direction::Revert => (new - 1..old)
                    .map(|i| ((upgrade, i + 1), (primary, i)))
                    .chain((old < new).then_some(((primary, old), (upgrade, old))))
                    .collect(),
            };
            for ((slot, page), (dest_slot, dest_page)) in copies {
                let mut machine = Machine::new(config, 1, Unstable::Varying);
                case.setup(&mut machine, room);
                machine.corrupt(slot, page * page_size, 0x10);
                let unit = config.devices()[dest_slot.device()].write_size();
                let dest = |machine: &Machine| -> Vec<_> {
                    let start = dest_page * page_size;
                    (start..start + page_size)
                        .step_by(unit as usize)
                        .map(|at| machine.inspect(dest_slot, at, unit))
                        .collect()
                };
                let before = dest(&machine);
                let result = machine.run(None, |machine| case.swap(machine));
                assert_eq!(result, Ok(Err(Error::PageMismatch)), "{case:?}, {config}");
                assert_eq!(dest(&machine), before, "{case:?}, {config}");
                count += 1;
            }
        }
    }
    assert!(count > 100, "{count}");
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
///
/// Before the first change, a wrong read can also make it look as if the swap had got
/// further. `authentication` and `old_image` have that for the bootloader, which compares
/// every page with the table as well.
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
                    Ok(()) if wrong.before_change().is_some_and(|reads| number < reads) => (),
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
