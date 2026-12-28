// SPDX-License-Identifier: Apache-2.0

//! What a request needs, and what cleaning up leaves for it.

use sim::{Config, Image, Machine, Past, Scenario, Search, Stats, TrustAnchor};
use simflash::Unstable;
use suitboot::flash::Error;
use suitboot::hash::Hasher;

use crate::hash_swap::{Code, Room, WrongRead};
use crate::hash_table::is_sectored;
use crate::swap::tiny;
use crate::upgrades::{anchors, download, most_losses};
use crate::{part, seeds};

upgrade_on_both! {
    a_page_that_is_not_blank_is_not_written,
    a_wrong_read_is_not_requested,
    a_request_can_follow_cleaning_up_directly,
    a_request_that_uses_reserved_space_is_not_followed,
    cleaning_up_erases_the_request_first,
}

upgrade_on_both_in_parts! {
    a_request_can_start_again,
    the_largest_sectors_survive_losses,
    cleaning_up_again_changes_nothing,
}

/// The images to use on one configuration.
pub struct System {
    pub code: Code,
    pub config: Config,
    pub room: Room,
    pub old: Image,
    pub new: Image,
    /// The number of pages in the larger one.
    pub count: u32,
    pub buffer: usize,
    /// What is past the end of each image.
    pub past: Past,
}

impl System {
    pub fn new(code: Code, config: &Config, old: &str, new: &str) -> Self {
        let room = Room::new(code, config);
        let image = |pages| Image::new(config, 1, pages).truncated(room.image);
        let (old, new) = (image(old), image(new));
        System {
            code,
            config: config.clone(),
            room,
            count: old.page_count().max(new.page_count()),
            old,
            new,
            buffer: room.buffer as usize,
            past: Past::Garbage,
        }
    }

    /// Put the old image in the primary slot, with something else after it.
    pub fn load(&self, machine: &mut Machine) {
        machine.load(self.config.slots().primary(), 0, &self.old);
        self.past.put_after_old(machine, &self.old, &self.new);
    }

    pub fn anchors(&self) -> Vec<TrustAnchor> {
        anchors(&[&self.old, &self.new]).0
    }

    /// Put something after the new image that was downloaded, and check that it is not
    /// read. This goes before the request.
    pub fn limit_reads(&self, machine: &mut Machine) {
        let trailer = self.room.trailer;
        self.past
            .put_after_download(machine, trailer, &self.old, &self.new);
        if !anchors(&[&self.old, &self.new]).1 {
            return machine.allow_all_reads();
        }
        // If the old image is not good, the front end for tests looks for each of them.
        let old = if self.has(machine, &self.old) {
            self.old.size()
        } else {
            self.config.slots().primary().size()
        };
        machine.limit_reads(trailer, old, self.new.size());
    }

    pub fn boot(&self, machine: &mut Machine) -> Result<(), Error> {
        let images = [self.old.clone(), self.new.clone()];
        let anchors = self.anchors();
        let buffer = &mut vec![0; self.buffer];
        let slots = self.config.slots();
        let start = self
            .code
            .boot(&mut machine.devices(), slots, &anchors, buffer)?;
        machine.check_start(&start, &images).unwrap();
        Ok(())
    }

    pub fn clean_up(&self, machine: &mut Machine) -> Result<(), Error> {
        let buffer = &mut vec![0; self.buffer];
        let slots = self.config.slots();
        self.code.clean_up(&mut machine.devices(), slots, buffer)
    }

    pub fn request(&self, machine: &mut Machine) -> Result<(), Error> {
        let buffer = &mut vec![0; self.buffer];
        let slots = self.config.slots();
        self.code.request(&mut machine.devices(), slots, buffer)
    }

    pub fn confirm(&self, machine: &mut Machine) -> Result<(), Error> {
        let buffer = &mut vec![0; self.buffer];
        let slots = self.config.slots();
        self.code.confirm(&mut machine.devices(), slots, buffer)
    }

    pub fn has(&self, machine: &Machine, image: &Image) -> bool {
        let slot = self.config.slots().primary();
        machine.check_image(slot, 0, image).is_ok()
    }

    /// Ask for the new image until it is installed. Whatever happens to a
    /// request, the application starts again from cleaning up.
    pub fn scenario(&self) -> Scenario<'_> {
        Scenario::new(
            format!("{} asks for {} pages", self.code.name(), self.count),
            &self.config,
            |machine| self.load(machine),
            |machine| {
                self.boot(machine)?;
                if self.has(machine, &self.new) {
                    return Ok(());
                }
                assert!(self.has(machine, &self.old));
                self.clean_up(machine)?;
                download(machine, self.room, &self.new)?;
                self.limit_reads(machine);
                self.request(machine)?;
                self.boot(machine)
            },
            |machine| {
                let slots = self.config.slots();
                machine.check_image(slots.primary(), 0, &self.new)?;
                machine.check_image(slots.upgrade(), 1, &self.old)
            },
        )
        .with_unstable_trailer(self.room.trailer)
    }
}

/// Whatever is reserved in a mark has to be zero, even if its hash matches.
fn a_request_that_uses_reserved_space_is_not_followed(code: Code) {
    for config in tiny() {
        let system = System::new(code, &config, "a", "b");
        let slot = config.slots().upgrade();
        let write_size = config.devices()[slot.device()].write_size();
        // The two units of the first mark, or the page that it is on.
        let (offset, unit, copies) = if is_sectored(&config) {
            let unit = 16u32.next_multiple_of(write_size);
            (slot.size() - 14 * unit, unit, 2)
        } else {
            (slot.size() - config.page_size(), config.page_size(), 1)
        };
        for at in (1..8).chain(16..unit as usize) {
            for value in [0, 1, 0x80] {
                let mut machine = Machine::new(&config, 1, Unstable::Varying);
                system.load(&mut machine);
                system.clean_up(&mut machine).unwrap();
                download(&mut machine, system.room, &system.new).unwrap();
                system.request(&mut machine).unwrap();
                let mut mark = machine.inspect(slot, offset, unit).unwrap();
                assert_eq!(mark[0], 1, "{config}");
                mark[at] = value;
                let mut hasher = Hasher::new();
                hasher.update(&mark[..8]);
                hasher.update(&mark[16..]);
                mark[8..16].copy_from_slice(&hasher.finish());
                for copy in 0..copies {
                    machine.load_bytes(slot, offset + copy * unit, &mark);
                }
                system.boot(&mut machine).unwrap();
                let expected = if value == 0 { &system.new } else { &system.old };
                assert!(
                    system.has(&machine, expected),
                    "{value:#x} at {at}: {config}"
                );
            }
        }
    }
}

/// The tiny configurations, and those where images of `count` pages share a
/// page with the table and the marks.
fn configs(count: u32) -> Vec<Config> {
    let mut configs = tiny();
    configs.extend([Config::tiny_shared(count), Config::tiny_shared_pair(count)]);
    configs
}

/// Images where the last page of the old one is blank in either slot, or is the
/// same as others, or where they differ in size.
const ONE_PAGE: [(&str, &str); 4] = [("a", "b"), ("-", "a"), ("_", "a"), ("a", "-")];
const TWO_PAGES: [(&str, &str); 7] = [
    ("ab", "cd"),
    ("a-", "bc"),
    ("a_", "_c"),
    ("aa", "ba"),
    ("ab", "bb"),
    ("ab", "c"),
    ("a", "bc"),
];

/// Wherever a request is interrupted, the application can start again. Once one
/// succeeds, the bootloader goes on with it.
fn a_request_can_start_again(code: Code, index: usize) {
    let mut total = Stats::default();
    let work = [(1, &ONE_PAGE[..]), (2, &TWO_PAGES)]
        .into_iter()
        .flat_map(|(count, images)| {
            configs(count)
                .into_iter()
                .flat_map(move |config| images.iter().map(move |images| (config.clone(), images)))
        });
    for (config, (old, new)) in part(work, index) {
        let system = System::new(code, &config, old, new);
        for search in [Search::single_loss(1), Search::further_losses(2, 0)] {
            match search.exhaustive(&system.scenario(), 0..seeds(code, 2)) {
                Ok(stats) => total.add(stats),
                Err(failure) => panic!("{failure}"),
            }
        }
    }
    println!("{total:?}");
}

/// The same with sectors of 128 KB, where the copy shares one with the table
/// and the marks. These are only sampled, as hashing them takes long.
fn the_largest_sectors_survive_losses(code: Code, index: usize) {
    let mut total = Stats::default();
    let mut configs = Config::all();
    configs.retain(|config| {
        let slots = config.slots();
        config.page_size() == 128 * 1024
            && slots.primary().size() + slots.upgrade().size() <= 5 * 128 * 1024
    });
    assert_eq!(configs.len(), 16);
    let work = configs.iter().flat_map(|config| {
        let images = if config.slots().primary().size() == config.page_size() {
            &ONE_PAGE[..]
        } else {
            &TWO_PAGES
        };
        images.iter().map(move |images| (config, images))
    });
    for (number, (config, (old, new))) in part(work.enumerate(), index) {
        let mut system = System::new(code, config, old, new);
        assert_ne!(system.room.trailer % config.page_size(), 0, "{config}");
        // Larger pieces leave fewer points to search.
        system.buffer = config.page_size() as usize / 2;
        let scenario = system.scenario();
        let seed = number as u64 * 100;
        let single = Search::single_loss(1);
        let further = Search::further_losses(most_losses(config), 1);
        for (search, count) in [(single, 12), (further, 8)] {
            match search.sample(&scenario, seed..seed + seeds(code, count)) {
                Ok(stats) => total.add(stats),
                Err(failure) => panic!("{failure}"),
            }
        }
    }
    println!("{total:?}");
}

/// The part of a page before the trailer that it shares has to be blank, and is checked
/// before anything is written. This is where the bootloader can put a copy of the last
/// page of the old image. It is checked whatever the size of the images.
///
/// What is past the end of the new image, in the pages before that, can be anything.
fn a_page_that_is_not_blank_is_not_written(code: Code) {
    for count in [1, 2] {
        // The second of these for two pages does not reach the last one.
        let images = [&[("a", "b")][..], &[("ab", "cd"), ("a", "c")]][count as usize - 1];
        let configs = [Config::tiny_shared(count), Config::tiny_shared_pair(count)];
        for (config, images) in configs
            .iter()
            .flat_map(|config| images.iter().map(move |images| (config.clone(), images)))
        {
            let system = System::new(code, &config, images.0, images.1);
            let mut machine = Machine::new(&config, 1, Unstable::Varying);
            system.load(&mut machine);
            system.clean_up(&mut machine).unwrap();
            download(&mut machine, system.room, &system.new).unwrap();
            let slot = config.slots().upgrade();
            assert_ne!(system.room.trailer % config.page_size(), 0);
            let start = count * config.page_size();
            for offset in system.new.size()..system.room.trailer {
                machine.corrupt(slot, offset, 1 << (offset % 8));
                if offset < start {
                    continue;
                }
                let result = machine.run(None, |machine| system.request(machine));
                assert_eq!(result, Ok(Err(Error::NotErased)), "{offset}: {config}");
                assert_eq!(machine.board().points(), 0);
                machine.corrupt(slot, offset, 1 << (offset % 8));
            }
            let result = machine.run(None, |machine| system.request(machine));
            assert_eq!(result, Ok(Ok(())), "{config}");
            let result = machine.run(None, |machine| system.boot(machine));
            assert_eq!(result, Ok(Ok(())), "{config}");
            assert!(system.has(&machine, &system.new));
        }
    }
}

/// Whichever read goes wrong, a request either fails, or the upgrade works.
fn a_wrong_read_is_not_requested(code: Code) {
    let mut failures = 0;
    for config in configs(1) {
        let system = System::new(code, &config, "a", "b");
        for number in 0.. {
            let mut machine = Machine::new(&config, 1, Unstable::Varying);
            system.load(&mut machine);
            system.clean_up(&mut machine).unwrap();
            download(&mut machine, system.room, &system.new).unwrap();
            let wrong = WrongRead::new(number, false);
            let result = wrong.run(&mut machine, |devices| {
                let buffer = &mut vec![0; system.buffer];
                code.request(devices, config.slots(), buffer)
            });
            match result {
                Ok(()) => {
                    for image in [&system.new, &system.old] {
                        let result = machine.run(None, |machine| system.boot(machine));
                        assert_eq!(result, Ok(Ok(())), "read {number}: {config}");
                        assert!(system.has(&machine, image), "read {number}: {config}");
                    }
                }
                Err(Error::NotErased) => failures += 1,
                Err(error) => panic!("{error:?} from read {number}"),
            }
            if !wrong.has_happened() {
                break;
            }
        }
    }
    assert!(failures > 0);
}

/// An upgrade that was confirmed, so the new image is the one that is running.
fn confirmed(system: &System, machine: &mut Machine) {
    system.load(machine);
    system.clean_up(machine).unwrap();
    download(machine, system.room, &system.new).unwrap();
    system.request(machine).unwrap();
    system.boot(machine).unwrap();
    system.confirm(machine).unwrap();
    assert!(system.has(machine, &system.new));
}

/// "Closed" stays in the first page. Cleaning up can be interrupted anywhere,
/// and repeated, and what is left never starts anything.
fn cleaning_up_again_changes_nothing(code: Code, index: usize) {
    let mut total = Stats::default();
    for config in part(configs(1), index) {
        let system = System::new(code, &config, "a", "b");
        let scenario = Scenario::new(
            "clean up twice",
            &config,
            |machine| confirmed(&system, machine),
            |machine| {
                for _ in 0..2 {
                    system.boot(machine)?;
                    assert!(system.has(machine, &system.new));
                    system.clean_up(machine)?;
                }
                let points = machine.board().points();
                system.boot(machine)?;
                assert_eq!(machine.board().points(), points, "an idle boot wrote");
                Ok(())
            },
            |machine| machine.check_image(config.slots().primary(), 0, &system.new),
        )
        .with_unstable_trailer(system.room.trailer);
        for search in [Search::single_loss(1), Search::further_losses(2, 1)] {
            match search.exhaustive(&scenario, 0..seeds(code, 4)) {
                Ok(stats) => total.add(stats),
                Err(failure) => panic!("{failure}"),
            }
        }
    }
    println!("{total:?}");
}

/// Nothing requires an image to be written after cleaning up. A request then
/// asks for whatever is in the slot. On sectored flash that starts with "closed",
/// so there is nothing to do, and the application can still clean up. Whatever
/// happens, the image that was running is there again in the end.
fn a_request_can_follow_cleaning_up_directly(code: Code) {
    let mut closed = 0;
    for config in configs(1) {
        let system = System::new(code, &config, "a", "b");
        let mut machine = Machine::new(&config, 1, Unstable::Varying);
        confirmed(&system, &mut machine);
        let result = machine.run(None, |machine| system.clean_up(machine));
        assert_eq!(result, Ok(Ok(())));
        let points = machine.board().points();
        for limit in 0..=points {
            for again in 1..=2 {
                let mut machine = Machine::new(&config, limit, Unstable::Varying);
                confirmed(&system, &mut machine);
                let _ = machine.run(Some(limit), |machine| system.clean_up(machine));
                let result = machine.run(None, |machine| {
                    // An interrupted "finished" may be gone, and this writes it.
                    system.boot(machine)?;
                    for _ in 0..again {
                        system.clean_up(machine)?;
                    }
                    system.request(machine)?;
                    Ok(())
                });
                assert_eq!(result, Ok(Ok(())), "{limit}: {config}");
                for _ in 0..2 {
                    let result = machine.run(None, |machine| system.boot(machine));
                    assert_eq!(result, Ok(Ok(())), "{limit}: {config}");
                }
                assert!(system.has(&machine, &system.new), "{limit}: {config}");
                let result = machine.run(None, |machine| system.clean_up(machine));
                assert_eq!(result, Ok(Ok(())), "{limit}: {config}");
                closed += usize::from(is_sectored(&config));
            }
        }
    }
    assert!(closed > 0);
}

/// What an interrupted "requested" could still count for goes after it. If the
/// upgrade is over, one mark that says so goes last. A search does not show this,
/// as it takes several mistakes to need it.
fn cleaning_up_erases_the_request_first(code: Code) {
    for config in configs(1) {
        let system = System::new(code, &config, "a", "b");
        let slot = config.slots().upgrade();
        let page_size = config.page_size();
        let size = slot.size();
        // The marks and the table can share all of their pages, or have several.
        let order = |is_over: bool| {
            let table = (
                system.room.trailer - system.room.trailer % page_size,
                "table",
            );
            if is_sectored(&config) {
                let marks = size - 14 * 16;
                return vec![(marks - marks % page_size, "marks"), table];
            }
            let (a, b) = ((size - 2 * page_size, "A"), (size - page_size, "B"));
            if is_over {
                vec![b, table, a]
            } else {
                vec![b, a, table]
            }
        };
        for is_over in [true, false] {
            let start = |machine: &mut Machine| {
                confirmed(&system, machine);
                if !is_over {
                    // Leave something on every page, but nothing that is valid.
                    machine.load_bytes(
                        slot,
                        system.room.trailer,
                        &vec![0x5a; (size - system.room.trailer) as usize],
                    );
                }
            };
            let mut erased = Vec::new();
            for limit in (3..).step_by(4) {
                let mut machine = Machine::new(&config, 0, Unstable::Varying);
                start(&mut machine);
                let result = machine.run(Some(limit), |machine| system.clean_up(machine));
                for (offset, what) in order(is_over) {
                    let page = machine.inspect(slot, offset, page_size).unwrap();
                    let is_blank = page
                        .iter()
                        .all(|&byte| byte == config.upgrade_blank_value());
                    // Without an erase, blank is some other value throughout.
                    let is_uniform = page.iter().all(|&byte| byte == page[0]) && page[0] != 0x5a;
                    if !(is_blank || is_uniform) {
                        // A mark can be written again before it goes.
                        erased.retain(|&other| other != what);
                    } else if !erased.contains(&what) {
                        erased.push(what);
                    }
                }
                if result == Ok(Ok(())) {
                    break;
                }
            }
            let mut expected: Vec<_> = order(is_over).iter().map(|part| part.1).collect();
            if order(is_over)[0].0 == order(is_over).last().unwrap().0 {
                // They are in one page.
                assert_eq!(erased.len(), expected.len());
                continue;
            }
            expected.dedup();
            assert_eq!(erased, expected, "{is_over}: {config}");
        }
    }
}
