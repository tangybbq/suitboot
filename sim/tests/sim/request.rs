// SPDX-License-Identifier: Apache-2.0

//! The copy of the last page of the old image that a request makes, and what
//! cleaning up leaves for it.
//!
//! The bootloader never writes that page. It relies on the request to show that
//! the copy is complete.

use sim::{Config, Image, Machine, Scenario, Search, Stats};
use simflash::Unstable;
use suitboot::flash::Error;

use crate::hash_swap::{Code, Room, WrongRead};
use crate::hash_table::is_sectored;
use crate::swap::tiny;
use crate::upgrades::{download, most_losses};
use crate::{part, seeds};

on_both! {
    a_page_that_is_not_blank_is_not_written,
    a_wrong_read_is_not_requested,
    a_request_can_follow_cleaning_up_directly,
}

on_both_in_parts! {
    a_request_can_start_again,
    the_largest_sectors_survive_losses,
    cleaning_up_again_changes_nothing,
}

/// The images to use on one configuration.
struct System {
    code: Code,
    config: Config,
    room: Room,
    old: Image,
    new: Image,
    /// The number of pages in the larger one.
    count: u32,
    buffer: usize,
}

impl System {
    fn new(code: Code, config: &Config, old: &str, new: &str) -> Self {
        let room = Room::new(code, config);
        let image = |pages| Image::new(config, 1, pages).truncated(room.image);
        System {
            code,
            config: config.clone(),
            room,
            old: image(old),
            new: image(new),
            count: old.len().max(new.len()) as u32,
            buffer: room.buffer as usize,
        }
    }

    /// Put the old image in the primary slot, with something else after it if
    /// it does not use all of its last page.
    fn load(&self, machine: &mut Machine) {
        let slot = self.config.slots().primary();
        machine.load_bytes(slot, 0, &vec![0x3c; slot.size() as usize]);
        machine.load(slot, 0, &self.old);
    }

    fn boot(&self, machine: &mut Machine) -> Result<(), Error> {
        let images = [self.old.clone(), self.new.clone()];
        let anchors = images.each_ref().map(Image::trust_anchor);
        let buffer = &mut vec![0; self.buffer];
        let slots = self.config.slots();
        let start = self
            .code
            .boot(&mut machine.devices(), slots, &anchors, buffer)?;
        if let Some(start) = start {
            machine.check_start(&start, &images).unwrap();
        }
        Ok(())
    }

    fn clean_up(&self, machine: &mut Machine) -> Result<(), Error> {
        let buffer = &mut vec![0; self.buffer];
        let slots = self.config.slots();
        self.code.clean_up(&mut machine.devices(), slots, buffer)
    }

    fn request(&self, machine: &mut Machine) -> Result<(), Error> {
        let buffer = &mut vec![0; self.buffer];
        let slots = self.config.slots();
        self.code
            .request(&mut machine.devices(), slots, self.count, buffer)
    }

    fn confirm(&self, machine: &mut Machine) -> Result<(), Error> {
        let buffer = &mut vec![0; self.buffer];
        let slots = self.config.slots();
        self.code.confirm(&mut machine.devices(), slots, buffer)
    }

    fn has(&self, machine: &Machine, image: &Image) -> bool {
        let slot = self.config.slots().primary();
        machine.check_image(slot, 0, image).is_ok()
    }

    /// Check that the last page of the old image has its copy, and that
    /// everything before the trailer is stable.
    fn check_copy(&self, machine: &Machine) {
        let (page_size, slots) = (self.config.page_size(), self.config.slots());
        let start = self.count * page_size;
        let len = page_size.min(self.room.trailer - start);
        let copy = machine.inspect(slots.upgrade(), start, len);
        let page = machine.inspect(slots.primary(), start - page_size, len);
        assert!(page.is_ok() && copy == page, "wrong copy: {}", self.config);
        machine
            .check_stable_in(slots.upgrade(), 0..self.room.trailer)
            .unwrap();
    }

    /// Ask for the new image until it is installed. Whatever happens to a
    /// request, the application starts again from cleaning up.
    fn scenario(&self) -> Scenario<'_> {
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
                self.request(machine)?;
                self.check_copy(machine);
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

/// Wherever a request is interrupted, including in the copy, the application
/// can start again. Once one succeeds, the copy is there and stable.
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

/// The part of the last two pages that has to be blank, if there is one, is
/// checked before anything is written. This is the place of the copy, and the
/// end of a new image that is too long.
fn a_page_that_is_not_blank_is_not_written(code: Code) {
    for count in [1, 2] {
        for config in [Config::tiny_shared(count), Config::tiny_shared_pair(count)] {
            let images = [("a", "b"), ("ab", "cd")][count as usize - 1];
            let system = System::new(code, &config, images.0, images.1);
            let mut machine = Machine::new(&config, 1, Unstable::Varying);
            system.load(&mut machine);
            system.clean_up(&mut machine).unwrap();
            download(&mut machine, system.room, &system.new).unwrap();
            let slot = config.slots().upgrade();
            assert_ne!(system.room.trailer % config.page_size(), 0);
            for offset in system.room.image..system.room.trailer {
                machine.corrupt(slot, offset, 1 << (offset % 8));
                let result = machine.run(None, |machine| system.request(machine));
                assert_eq!(result, Ok(Err(Error::NotErased)), "{offset}: {config}");
                assert_eq!(machine.board().points(), 0);
                machine.corrupt(slot, offset, 1 << (offset % 8));
            }
            let result = machine.run(None, |machine| system.request(machine));
            assert_eq!(result, Ok(Ok(())), "{config}");
            system.check_copy(&machine);
        }
    }
}

/// Whichever read goes wrong, a request either fails, or the copy is right and
/// both images are the ones that are there.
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
                code.request(devices, config.slots(), 1, buffer)
            });
            match result {
                Ok(()) => {
                    system.check_copy(&machine);
                    for image in [&system.new, &system.old] {
                        let result = machine.run(None, |machine| system.boot(machine));
                        assert_eq!(result, Ok(Ok(())), "read {number}: {config}");
                        assert!(system.has(&machine, image), "read {number}: {config}");
                    }
                }
                Err(Error::PageMismatch | Error::InvalidTable | Error::NotErased) => failures += 1,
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
/// asks for whatever is in the slot, which on sectored flash starts with
/// "closed". That never counts as a mark for the new table, so the image that
/// was running is there again once the upgrade is over.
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
                    for _ in 0..again {
                        system.clean_up(machine)?;
                    }
                    system.request(machine)?;
                    // It is under way, so "closed" did not count.
                    assert_eq!(system.clean_up(machine), Err(Error::UpgradeInProgress));
                    Ok(())
                });
                assert_eq!(result, Ok(Ok(())), "{limit}: {config}");
                for _ in 0..2 {
                    let result = machine.run(None, |machine| system.boot(machine));
                    assert_eq!(result, Ok(Ok(())), "{limit}: {config}");
                }
                assert!(system.has(&machine, &system.new), "{limit}: {config}");
                closed += usize::from(is_sectored(&config));
            }
        }
    }
    assert!(closed > 0);
}
