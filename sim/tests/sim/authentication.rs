// SPDX-License-Identifier: Apache-2.0

//! What is started, and what is done to the slots, when an image is not
//! accepted or something has been tampered with. `docs/security.md` has what
//! is expected.
//!
//! The images here have two pages where there is room, so that a swap can have
//! pages of both in each slot.

use std::cell::Cell;

use sim::{Call, Config, Image, Machine, Scenario, Search, Start, Stats, record};
use simflash::Unstable;
use suitboot::flash::{Error, Flash};
use suitboot::layout::Slot;

use crate::damage::{Action, Snapshot, Snapshots, refusing};
use crate::hash_swap::{Code, Room, WrongRead, copy_in_advance};
use crate::hash_table::is_sectored;
use crate::part;
use crate::swap::tiny;
use crate::upgrades::{anchors, download};

upgrade_on_both_in_parts! {
    a_new_image_that_is_not_accepted_is_not_installed,
    an_old_image_that_is_not_accepted_does_not_come_back,
    a_refused_swap_is_not_undone,
    a_forged_trailer_starts_nothing_else,
    a_damaged_image_is_not_started,
    any_call_to_the_flash_can_fail,
}

upgrade_on_both! {
    an_interrupted_primary_slot_is_read_as_unstable,
    a_wrong_entry_in_the_table_is_found_before_the_swap,
    a_damaged_copy_of_the_last_page_stops_the_install,
    a_refused_image_does_not_change_the_primary_slot,
    a_damaged_page_is_not_put_back_from_its_copy,
    a_wrong_read_during_the_swap_does_not_end_the_request,
    an_image_that_is_longer_than_the_table_is_not_installed,
    a_table_with_other_sizes_does_no_harm,
    a_damaged_copy_of_a_longer_old_image_stops_the_revert,
    nothing_is_written_if_nothing_is_accepted,
    a_mark_that_cannot_be_written_does_not_stop_a_good_image,
}

/// Boot, and count the points before the first change to the old image, which has `old`
/// bytes. Until then, the bootloader only prepares the swap. It can write after that image.
pub fn points_to_prepare(
    machine: &mut Machine,
    old: u32,
    boot: impl FnOnce(&mut [&mut dyn Flash]) -> Result<(), Error>,
) -> u64 {
    let config = machine.config().clone();
    let slot = config.slots().primary();
    let mut points = 0;
    let result = machine.run(None, |machine| {
        let (result, calls) = record(machine.devices(), None, boot);
        for (call, _) in calls {
            let (device, offset, is_erase) = match call {
                Call::Write(device, offset, _) => (device, offset, false),
                Call::Erase(device, offset, _) => (device, offset, true),
                _ => continue,
            };
            let range = slot.offset()..slot.offset() + old;
            if device == slot.device() && range.contains(&offset) {
                break;
            }
            // Without an erase, one does nothing.
            let needs_erase = config.devices()[device].erased_value().is_some();
            points += if is_erase && !needs_erase { 0 } else { 4 };
        }
        result
    });
    assert_eq!(result, Ok(Ok(())));
    points
}

/// The tiny configurations, and those that have a limited page for images of
/// two pages.
fn configs() -> Vec<Config> {
    let mut configs = tiny();
    configs.extend([Config::tiny_shared(2), Config::tiny_shared_pair(2)]);
    configs
}

/// A configuration, and which images are accepted on it.
struct System {
    code: Code,
    config: Config,
    room: Room,
    accepted: Vec<Image>,
}

impl System {
    fn new(code: Code, config: &Config, accepted: &[&str]) -> Self {
        let room = Room::new(code, config);
        let mut system = System {
            code,
            config: config.clone(),
            room,
            accepted: Vec::new(),
        };
        system.accept(accepted);
        system
    }

    /// Replace what is accepted.
    fn accept(&mut self, accepted: &[&str]) {
        self.accepted = accepted.iter().map(|pages| self.image(pages)).collect();
    }

    fn image(&self, pages: &str) -> Image {
        Image::new(&self.config, 1, pages).truncated(self.room.image)
    }

    fn buffer(&self) -> Vec<u8> {
        vec![0; self.room.buffer as usize]
    }

    fn boot_on(&self, devices: &mut [&mut dyn Flash]) -> Result<Start, Error> {
        let accepted: Vec<_> = self.accepted.iter().collect();
        let (anchors, _) = anchors(&accepted);
        let slots = self.config.slots();
        self.code.boot(devices, slots, &anchors, &mut self.buffer())
    }

    /// Boot, and check that what is to be started is accepted.
    fn boot(&self, machine: &mut Machine) -> Result<(), Error> {
        let start = self.boot_on(&mut machine.devices())?;
        machine.check_start(&start, &self.accepted).unwrap();
        Ok(())
    }

    /// Start a new boot without a loss, and do the same.
    fn run(&self, machine: &mut Machine) -> Result<(), Error> {
        machine.run(None, |machine| self.boot(machine)).unwrap()
    }

    fn clean_up(&self, machine: &mut Machine) -> Result<(), Error> {
        let slots = self.config.slots();
        self.code
            .clean_up(&mut machine.devices(), slots, &mut self.buffer())
    }

    fn request(&self, machine: &mut Machine) -> Result<(), Error> {
        let slots = self.config.slots();
        self.code
            .request(&mut machine.devices(), slots, &mut self.buffer())
    }

    /// Ask for one image to replace another, and stop the bootloader once it has
    /// written "started", before the first page of an image changes. Both have to
    /// be accepted.
    fn prepared(&self, old: &str, new: &str) -> Machine {
        let requested = || {
            let mut machine = Machine::new(&self.config, 1, Unstable::Varying);
            self.load(&mut machine, old);
            self.upgrade(&mut machine, new).unwrap();
            machine
        };
        let limit = points_to_prepare(&mut requested(), self.image(old).size(), |devices| {
            self.boot_on(devices).map(|_| ())
        });
        let mut machine = requested();
        let result = machine.run(Some(limit - 1), |machine| self.boot(machine));
        assert_eq!(result, Ok(Err(Error::PowerLoss)), "{}", self.config);
        assert!(self.has(&machine, old) && machine.check_stable().is_ok());
        machine
    }

    fn confirm(&self, machine: &mut Machine) -> Result<(), Error> {
        let slots = self.config.slots();
        self.code
            .confirm(&mut machine.devices(), slots, &mut self.buffer())
    }

    /// Everything that the application does to ask for an image.
    fn upgrade(&self, machine: &mut Machine, pages: &str) -> Result<(), Error> {
        self.clean_up(machine)?;
        download(machine, self.room, &self.image(pages))?;
        self.request(machine)
    }

    fn load(&self, machine: &mut Machine, pages: &str) {
        machine.load(self.config.slots().primary(), 0, &self.image(pages));
    }

    /// Whether the primary slot has this image.
    fn has(&self, machine: &Machine, pages: &str) -> bool {
        let slot = self.config.slots().primary();
        machine.check_image(slot, 0, &self.image(pages)).is_ok()
    }

    /// Everything in both slots that is not in the trailer.
    fn pages(&self, machine: &Machine) -> [Result<Vec<u8>, Error>; 2] {
        let slots = self.config.slots();
        [
            machine.inspect(slots.primary(), 0, slots.primary().size()),
            machine.inspect(slots.upgrade(), 0, self.room.trailer),
        ]
    }
}

/// Search a scenario with one loss, and with two.
fn search(scenario: &Scenario<'_>, seeds: u64, total: &mut Stats) {
    for search in [Search::single_loss(1), Search::further_losses(2, 0)] {
        match search.exhaustive(scenario, 0..seeds) {
            Ok(stats) => total.add(stats),
            Err(failure) => panic!("{failure}"),
        }
    }
}

/// The old image is started, no page is written, and the application can go on
/// to install a good image.
fn a_new_image_that_is_not_accepted_is_not_installed(code: Code, index: usize) {
    let mut total = Stats::default();
    for config in part(configs(), index) {
        let system = System::new(code, &config, &["ab", "ef"]);
        let scenario = Scenario::new(
            "a bad image, and then a good one",
            &config,
            |machine| {
                system.load(machine, "ab");
                system.upgrade(machine, "cd").unwrap();
            },
            |machine| {
                let slot = config.slots().upgrade();
                let bad = system.image("cd");
                for _ in 0..8 {
                    let is_bad = machine.check_image(slot, 0, &bad).is_ok();
                    let before = system.pages(machine);
                    system.boot(machine)?;
                    if system.has(machine, "ef") {
                        system.confirm(machine)?;
                        return system.boot(machine);
                    }
                    assert!(system.has(machine, "ab"));
                    assert!(!is_bad || system.pages(machine) == before);
                    // This is refused unless the bad request has finished.
                    system.upgrade(machine, "ef")?;
                }
                panic!("the upgrade never finished");
            },
            |machine| {
                machine.check_image(config.slots().primary(), 0, &system.image("ef"))?;
                machine.check_image(config.slots().upgrade(), 1, &system.image("ab"))
            },
        )
        .with_unstable_trailer(system.room.trailer);
        search(&scenario, 1, &mut total);
    }
    println!("{total:?}");
}

/// If the old image is not accepted when it is to be put back, the new one is
/// kept, and no page is written.
fn an_old_image_that_is_not_accepted_does_not_come_back(code: Code, index: usize) {
    let mut total = Stats::default();
    for config in part(configs(), index) {
        let both = System::new(code, &config, &["ab", "cd"]);
        let system = System::new(code, &config, &["cd"]);
        let scenario = Scenario::new(
            "a revert to a bad image",
            &config,
            |machine| {
                both.load(machine, "ab");
                both.upgrade(machine, "cd").unwrap();
                both.run(machine).unwrap();
                assert!(both.has(machine, "cd"));
            },
            |machine| {
                for _ in 0..2 {
                    let before = system.pages(machine);
                    system.boot(machine)?;
                    assert!(system.has(machine, "cd"));
                    assert!(system.pages(machine) == before);
                }
                system.clean_up(machine)?;
                system.boot(machine)
            },
            |machine| machine.check_image(config.slots().primary(), 0, &system.image("cd")),
        )
        .with_unstable_trailer(system.room.trailer);
        search(&scenario, 4, &mut total);
    }
    println!("{total:?}");
}

/// Boot a few times, and check that nothing is started and nothing is written,
/// including marks.
fn check_nothing_is_done(system: &System, machine: &mut Machine, what: &str) {
    let config = &system.config;
    for _ in 0..3 {
        let result = system.run(machine);
        assert_eq!(result, Err(Error::NotAuthenticated), "{what}: {config}");
        assert_eq!(machine.board().points(), 0, "{what}: {config}");
    }
}

/// If a swap has begun, and the image that it was for is no longer accepted,
/// the other one is not put back, even though it could be. This starts from
/// each operation of an install and of a revert. If the image is accepted
/// again, the swap goes on.
fn a_refused_swap_is_not_undone(code: Code, index: usize) {
    let mut refused = [0; 2];
    for config in part(configs(), index) {
        let snapshots = Snapshots::with_images(code, &config, "ab", "cd");
        let mut machine = Machine::new(&config, 1, Unstable::Varying);
        // The first two boots are installs, and the third is a revert.
        let cases = [(0, "cd", "ab"), (2, "ab", "cd")];
        for (refused, (nth, wanted, other)) in refused.iter_mut().zip(cases) {
            let mut system = System::new(code, &config, &[other]);
            for snapshot in snapshots.during(Action::Boot, nth) {
                snapshots.restore(&mut machine, snapshot);
                if system.has(&machine, other) {
                    // It has not begun, so that is started.
                    continue;
                }
                // After the last copy, only the mark for it is missing.
                let is_last = system.has(&machine, wanted);
                check_nothing_is_done(&system, &mut machine, &snapshot.name);
                *refused += 1;

                system.accept(&[wanted]);
                assert_eq!(system.run(&mut machine), Ok(()), "{}", snapshot.name);
                assert!(system.has(&machine, wanted));
                system.accept(&[other]);
                if is_last {
                    break;
                }
            }
        }
    }
    println!("{refused:?} refused");
    assert!(refused.iter().all(|&count| count > 0));
}

/// A swap is interrupted at any point, and then the image that it was for is no
/// longer accepted. If the loss was in the first copy, the primary slot can
/// still look complete, and the image in it is started. It may be unstable, so
/// it has to be read as that. The simulator reports it otherwise.
fn an_interrupted_primary_slot_is_read_as_unstable(code: Code) {
    let mut unstable = [0; 2];
    for config in configs() {
        let snapshots = Snapshots::with_images(code, &config, "ab", "cd");
        let primary = config.slots().primary();
        // The first two boots are installs, and the third is a revert.
        for (unstable, (nth, other)) in unstable.iter_mut().zip([(0, "ab"), (2, "cd")]) {
            let mut system = System::new(code, &config, &["ab", "cd"]);
            let requested = &snapshots.during(Action::Boot, nth)[0];
            for limit in 0.. {
                let mut is_done = false;
                for (seed, mode) in (1..5)
                    .flat_map(|seed| [Unstable::Varying, Unstable::Held].map(|mode| (seed, mode)))
                {
                    let mut machine = Machine::new(&config, seed, mode);
                    snapshots.restore(&mut machine, requested);
                    system.accept(&["ab", "cd"]);
                    let result = machine.run(Some(limit), |machine| system.boot(machine));
                    is_done = result == Ok(Ok(()));
                    if is_done {
                        break;
                    }
                    assert_eq!(result, Ok(Err(Error::PowerLoss)));

                    system.accept(&[other]);
                    match system.run(&mut machine) {
                        Ok(()) => {
                            assert!(system.has(&machine, other));
                            let stable = machine.check_stable_in(primary, 0..primary.size());
                            *unstable += usize::from(stable.is_err());
                        }
                        Err(error) => assert_eq!(error, Error::NotAuthenticated),
                    }
                }
                if is_done {
                    break;
                }
            }
        }
    }
    println!("{unstable:?} started from an unstable primary slot");
    assert!(unstable.iter().all(|&count| count > 0));
}

/// Boot from a state that someone made, a few times. Nothing may be started
/// that is not accepted, and something has to be if the primary slot had it at
/// first.
fn boot_forged(system: &System, machine: &mut Machine, what: impl Fn() -> String) -> bool {
    let is_whole = |image: &Image| {
        let slot = system.config.slots().primary();
        machine.check_image(slot, 0, image).is_ok()
    };
    let is_good = system.accepted.iter().any(is_whole);
    for _ in 0..3 {
        // This checks what is started.
        let result = machine.run(None, |machine| {
            let start = refusing(machine, |devices| system.boot_on(devices))?;
            machine.check_start(&start, &system.accepted).unwrap();
            Ok(())
        });
        match result.unwrap() {
            Ok(()) => (),
            Err(Error::NotAuthenticated) => {
                assert!(!is_good, "nothing was started: {}", what());
                return false;
            }
            Err(error) => panic!("{error:?}: {}", what()),
        }
    }
    true
}

/// A trailer saved at any point of one upgrade, over the images from any other
/// point, where only some of them are accepted.
fn a_forged_trailer_starts_nothing_else(code: Code, index: usize) {
    let (mut started, mut nothing) = (0, 0);
    let accepted: [&[&str]; 3] = [&["ab"], &["cd"], &["ab", "cd"]];
    let work = configs()
        .into_iter()
        .flat_map(|config| accepted.map(|accepted| (config.clone(), accepted)));
    for (config, accepted) in part(work, index) {
        let system = System::new(code, &config, accepted);
        let snapshots = Snapshots::with_images(code, &config, "ab", "cd");
        let trailer = system.room.trailer as usize;
        let mut machine = Machine::new(&config, 1, Unstable::Varying);
        for snapshot in &snapshots.list {
            for other in &snapshots.list {
                for first_page in [false, true] {
                    let mut upgrade = snapshot.upgrade.clone();
                    upgrade[trailer..].copy_from_slice(&other.upgrade[trailer..]);
                    if first_page {
                        let page = config.page_size() as usize;
                        upgrade[..page].copy_from_slice(&other.upgrade[..page]);
                    }
                    let forged = Snapshot {
                        name: format!("{} on {}: {config}", other.name, snapshot.name),
                        primary: snapshot.primary.clone(),
                        upgrade,
                        ..*snapshot
                    };
                    snapshots.restore(&mut machine, &forged);
                    let only_good = accepted.len() == 1 && system.has(&machine, accepted[0]);
                    if boot_forged(&system, &mut machine, || forged.name.clone()) {
                        started += 1;
                    } else {
                        nothing += 1;
                    }
                    // If there is no other image that can be started, the one
                    // that can has to stay.
                    assert!(!only_good || system.has(&machine, accepted[0]));
                }
            }
        }
    }
    println!("{started} started, {nothing} did not");
    assert!(started > 0 && nothing > 0);
}

/// One byte of either slot is changed at any point of an upgrade, other than in
/// the trailer, which `damage` covers.
fn a_damaged_image_is_not_started(code: Code, index: usize) {
    let (mut started, mut nothing) = (0, 0);
    for config in part(configs(), index) {
        let system = System::new(code, &config, &["ab", "cd"]);
        let snapshots = Snapshots::with_images(code, &config, "ab", "cd");
        let mut machine = Machine::new(&config, 1, Unstable::Varying);
        let (primary, upgrade) = (config.slots().primary(), config.slots().upgrade());
        let ends = [(primary, system.room.image), (upgrade, system.room.trailer)];
        for (slot, end) in ends {
            for offset in 0..end {
                for (number, snapshot) in snapshots.list.iter().enumerate() {
                    snapshots.restore(&mut machine, snapshot);
                    let bits = 1 << ((number as u32 + offset) % 8);
                    machine.corrupt(slot, offset, bits);
                    let what = || format!("{}, {slot:?}, byte {offset}: {config}", snapshot.name);
                    if boot_forged(&system, &mut machine, what) {
                        started += 1;
                    } else {
                        nothing += 1;
                    }
                }
            }
        }
    }
    println!("{started} started, {nothing} did not");
    assert!(started > 0 && nothing > 0);
}

/// The images are good, but the table has something else for one page. It is
/// found before anything is written, wherever the page is.
fn a_wrong_entry_in_the_table_is_found_before_the_swap(code: Code) {
    let mut count = 0;
    for config in Config::all() {
        let most = Room::new(code, &config).pages(&config).min(4);
        let (old, new) = (&"abcd"[..most], &"efgh"[..most]);
        let slots = config.slots();
        for (slot, is_old, pages) in [(slots.primary(), true, old), (slots.upgrade(), false, new)] {
            for page in 0..most {
                let mut wrong = pages.to_string();
                wrong.replace_range(page..page + 1, "x");
                let images = if is_old { [&wrong, new] } else { [old, &wrong] };
                let mut system = System::new(code, &config, &images);
                let mut machine = system.prepared(images[0], images[1]);
                system.accept(&[old, new]);
                // Now that the table has been written, this is the good image.
                machine.load(slot, 0, &system.image(pages));
                let images = [old, new].map(|pages| system.image(pages));
                copy_in_advance(&mut machine, system.room, &images[0], &images[1]);

                let before = system.pages(&machine);
                for _ in 0..2 {
                    assert_eq!(system.run(&mut machine), Ok(()));
                    assert!(system.has(&machine, old), "{wrong}: {config}");
                    assert!(system.pages(&machine) == before, "{wrong}: {config}");
                }
                system.clean_up(&mut machine).unwrap();
                count += 1;
            }
        }
    }
    assert!(count > 0);
}

/// A device that counts the changes to the primary slot.
struct Watched<'a> {
    flash: &'a mut dyn Flash,
    device: usize,
    primary: Slot,
    changes: &'a Cell<usize>,
}

impl Watched<'_> {
    fn change(&self, offset: u32) {
        let start = self.primary.offset();
        if self.device == self.primary.device()
            && (start..start + self.primary.size()).contains(&offset)
        {
            self.changes.set(self.changes.get() + 1);
        }
    }
}

impl Flash for Watched<'_> {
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
        self.flash.read(offset, buf)
    }

    fn read_unstable(&self, offset: u32, buf: &mut [u8]) -> Result<(), Error> {
        self.flash.read_unstable(offset, buf)
    }

    fn looks_erased(&self, offset: u32, len: u32) -> Result<bool, Error> {
        self.flash.looks_erased(offset, len)
    }

    fn write(&mut self, offset: u32, data: &[u8]) -> Result<(), Error> {
        self.change(offset);
        self.flash.write(offset, data)
    }

    fn erase(&mut self, offset: u32, len: u32) -> Result<(), Error> {
        self.change(offset);
        self.flash.erase(offset, len)
    }
}

/// Boot, check what is started, and count the changes to the primary slot.
/// Writing the same data again would not show in what it holds.
fn changes_to_primary(system: &System, machine: &mut Machine) -> usize {
    let changes = Cell::new(0);
    let result = machine.run(None, |machine| {
        let mut watched: Vec<_> = machine
            .devices()
            .into_iter()
            .enumerate()
            .map(|(device, flash)| Watched {
                flash,
                device,
                primary: system.config.slots().primary(),
                changes: &changes,
            })
            .collect();
        let mut devices: Vec<_> = watched
            .iter_mut()
            .map(|flash| flash as &mut dyn Flash)
            .collect();
        let start = system.boot_on(&mut devices);
        drop(devices);
        drop(watched);
        machine.check_start(&start?, &system.accepted).unwrap();
        Ok(())
    });
    assert_eq!(result, Ok(Ok(())), "{}", system.config);
    changes.get()
}

/// The install replaces the last page of the old image first, and a revert
/// needs the copy that was made before it. If that was damaged since, nothing in
/// the primary slot is written, and the old image starts.
fn a_damaged_copy_of_the_last_page_stops_the_install(code: Code) {
    for config in configs() {
        let system = System::new(code, &config, &["ab", "cd"]);
        let page_size = config.page_size();
        let end = system.room.trailer.min(3 * page_size);
        for offset in 2 * page_size..end {
            let mut machine = system.prepared("ab", "cd");
            machine.corrupt(config.slots().upgrade(), offset, 1 << (offset % 8));
            for _ in 0..2 {
                let changes = changes_to_primary(&system, &mut machine);
                assert_eq!(changes, 0, "byte {offset}: {config}");
                assert!(system.has(&machine, "ab"), "byte {offset}: {config}");
            }
            system.clean_up(&mut machine).unwrap();
        }
    }
}

/// A revert repairs the end of a longer old image from the copy in the upgrade slot. If
/// that is damaged, it is found before anything in the primary slot is written, though
/// the page there may look right.
fn a_damaged_copy_of_a_longer_old_image_stops_the_revert(code: Code) {
    let mut configs = configs();
    configs.push(Config::tiny_sectored().with_unreadable_erased());
    for config in configs {
        for (old, new) in [("ab", "c"), ("ab/", "c."), ("abc", "d")] {
            let system = System::new(code, &config, &[old, new]);
            let old_size = system.image(old).size();
            if old.len() == 3 && !old.ends_with('/') && system.room.pages(&config) < 3 {
                continue;
            }
            let page_size = config.page_size();
            // The old image goes one page further in the upgrade slot.
            for offset in page_size..old_size {
                let mut machine = Machine::new(&config, 1, Unstable::Varying);
                system.load(&mut machine, old);
                system.upgrade(&mut machine, new).unwrap();
                assert_eq!(system.run(&mut machine), Ok(()));
                assert!(system.has(&machine, new));
                let at = page_size + offset;
                machine.corrupt(config.slots().upgrade(), at, 1 << (offset % 8));
                for _ in 0..2 {
                    let changes = changes_to_primary(&system, &mut machine);
                    assert_eq!(changes, 0, "byte {offset} of {old}: {config}");
                    assert!(system.has(&machine, new), "byte {offset}: {config}");
                }
                system.clean_up(&mut machine).unwrap();
            }
        }
    }
}

/// If the new image is refused before the install has begun, the primary slot
/// is good. Nothing in it is written, not even with what it already holds.
fn a_refused_image_does_not_change_the_primary_slot(code: Code) {
    for config in configs() {
        for (old, new) in [("ab", "cd"), ("ab", "cb"), ("a-", "cd"), ("ab", "ad")] {
            let system = System::new(code, &config, &[old]);
            let mut machine = Machine::new(&config, 1, Unstable::Varying);
            system.load(&mut machine, old);
            system.upgrade(&mut machine, new).unwrap();
            for _ in 0..2 {
                assert_eq!(changes_to_primary(&system, &mut machine), 0, "{config}");
                assert!(system.has(&machine, old));
            }
            system.clean_up(&mut machine).unwrap();
        }
    }
}

/// The page that a swap replaces first has a good copy in the upgrade slot. If
/// it is damaged in the primary slot, and the image to install or to go back
/// to is refused, that copy is not used to repair it.
fn a_damaged_page_is_not_put_back_from_its_copy(code: Code) {
    for config in configs() {
        let primary = config.slots().primary();
        let mut system = System::new(code, &config, &["ab", "cd"]);
        let mut machine = system.prepared("ab", "cd");
        system.accept(&["ab"]);
        machine.corrupt(primary, config.page_size(), 1);
        check_nothing_is_done(&system, &mut machine, "install");

        let mut machine = Machine::new(&config, 1, Unstable::Varying);
        let mut system = System::new(code, &config, &["ab", "cd"]);
        system.load(&mut machine, "ab");
        system.upgrade(&mut machine, "cd").unwrap();
        assert_eq!(system.run(&mut machine), Ok(()));
        assert!(system.has(&machine, "cd"));
        system.accept(&["cd"]);
        machine.corrupt(primary, 0, 1);
        check_nothing_is_done(&system, &mut machine, "revert");
    }
}

/// Once something has been written, a page that reads differently from when it
/// was checked is only a failure of this boot. The next one goes on with the
/// request, instead of giving it up. The exception is a wrong read that got into
/// the copy or the table, if those cannot be written again.
fn a_wrong_read_during_the_swap_does_not_end_the_request(code: Code) {
    let (mut resumed, mut given_up) = (0, 0);
    for config in configs() {
        let system = System::new(code, &config, &["ab", "cd"]);
        let requested = || {
            let mut machine = Machine::new(&config, 1, Unstable::Varying);
            system.load(&mut machine, "ab");
            system.upgrade(&mut machine, "cd").unwrap();
            machine
        };
        let boot = |wrong: &WrongRead, machine: &mut Machine| {
            wrong.run(machine, |devices| system.boot_on(devices).map(|_| ()))
        };
        let clean = WrongRead::new(u32::MAX, false);
        boot(&clean, &mut requested()).unwrap();
        for number in clean.before_change().unwrap().. {
            let mut machine = requested();
            let wrong = WrongRead::new(number, false);
            // This may start the old image, the new one, or nothing.
            let _ = boot(&wrong, &mut machine);
            if !wrong.has_happened() {
                break;
            }
            // If it was all installed, it may already count as tested.
            if system.has(&machine, "cd") {
                continue;
            }
            let was_old = system.has(&machine, "ab");
            assert_eq!(system.run(&mut machine), Ok(()));
            if system.has(&machine, "cd") {
                resumed += 1;
                continue;
            }
            // What was written wrongly next to the marks cannot be written again
            // without an erase, and that would lose the request. It must be given
            // up before either image changes.
            assert!(is_sectored(&config), "read {number}: {config}");
            assert!(was_old && system.has(&machine, "ab"));
            system.clean_up(&mut machine).unwrap();
            given_up += 1;
        }
    }
    assert!(0 < given_up && given_up < resumed, "{given_up}, {resumed}");
}

/// The table has fewer pages than the image, so the rest would not be moved. The
/// bootloader never makes one like that, so it was forged.
fn an_image_that_is_longer_than_the_table_is_not_installed(code: Code) {
    for config in configs() {
        let system = System::new(code, &config, &["ab", "cd"]);
        let slots = config.slots();
        // Only the table is used from this one.
        let short = System::new(code, &config, &["a", "c"]).prepared("a", "c");
        let write_size = config.devices()[slots.upgrade().device()].write_size();
        let len = (24u32 + 16).next_multiple_of(write_size);
        let table = short.inspect(slots.upgrade(), system.room.trailer, len);

        let mut machine = system.prepared("ab", "cd");
        machine.load_bytes(slots.upgrade(), system.room.trailer, &table.unwrap());
        let before = system.pages(&machine);
        assert_eq!(system.run(&mut machine), Ok(()));
        assert!(system.has(&machine, "ab"));
        assert!(system.pages(&machine) == before);
        system.clean_up(&mut machine).unwrap();
    }
}

/// The table is valid, but one size in it is not that of the image, or the two are
/// exchanged. The hashes in it are of what is there, up to those sizes. If the new image
/// is not as long as it says, that is not installed. If it is the old one, that does not
/// come back.
fn a_table_with_other_sizes_does_no_harm(code: Code) {
    let (mut refused, mut kept) = (0, 0);
    for config in configs() {
        let slots = config.slots();
        for (old, new) in [("ab/", "c/"), ("a/", "bc/"), ("ab", "cd/"), ("a/", "b.")] {
            let system = System::new(code, &config, &[old, new]);
            let [old_size, new_size] = [old, new].map(|pages| system.image(pages).size());
            let page = config.page_size();
            let forged = [
                (new_size, old_size),
                (old_size - 1, new_size),
                (old_size + 1, new_size),
                (old_size, new_size - 1),
                (old_size, new_size + 1),
                (old_size + page, new_size),
                (old_size, new_size + page),
                (1, 1),
                (system.room.image, system.room.image),
            ];
            for (forged_old, forged_new) in forged {
                if forged_old.max(forged_new) > system.room.image {
                    continue;
                }
                let what = format!("{old} to {new}, {forged_old:#x}, {forged_new:#x}: {config}");
                let mut machine = system.prepared(old, new);
                machine.allow_all_reads();
                // Make it with the pages as they are, before "started" goes back.
                let trailer = system.room.trailer;
                let good =
                    machine.inspect(slots.upgrade(), trailer, slots.upgrade().size() - trailer);
                let good = good.unwrap();
                let mut other = Machine::new(&config, 1, Unstable::Varying);
                for slot in [slots.primary(), slots.upgrade()] {
                    let end = if slot == slots.upgrade() {
                        trailer
                    } else {
                        slot.size()
                    };
                    other.load_bytes(slot, 0, &machine.inspect(slot, 0, end).unwrap());
                }
                let before = other
                    .inspect(slots.upgrade(), trailer, good.len() as u32)
                    .unwrap();
                let sizes = suitboot::table::Sizes::new(forged_old, forged_new);
                code.write_table(&mut other.devices(), slots, sizes, &mut system.buffer())
                    .unwrap();
                let table = other
                    .inspect(slots.upgrade(), trailer, good.len() as u32)
                    .unwrap();
                let len = crate::hash_table::table_len(&before, &table);
                let unit = config.devices()[slots.upgrade().device()].write_size() as usize;
                let len = len.next_multiple_of(unit);
                machine.load_bytes(slots.upgrade(), trailer, &table[..len]);

                let pages = system.pages(&machine);
                assert_eq!(system.run(&mut machine), Ok(()), "{what}");
                if forged_new != new_size {
                    assert!(system.has(&machine, old), "{what}");
                    assert!(system.pages(&machine) == pages, "{what}");
                    refused += 1;
                }
                for _ in 0..2 {
                    assert_eq!(system.run(&mut machine), Ok(()), "{what}");
                }
                if system.has(&machine, new) {
                    // The old image cannot come back, as the table has another size.
                    kept += 1;
                }
                system.clean_up(&mut machine).unwrap();
            }
        }
    }
    println!("{refused} refused, {kept} kept");
    assert!(refused > 0 && kept > 0);
}

/// If neither image is accepted, nothing is started and nothing is written.
fn nothing_is_written_if_nothing_is_accepted(code: Code) {
    for config in configs() {
        let snapshots = Snapshots::with_images(code, &config, "ab", "cd");
        let system = System::new(code, &config, &["ef"]);
        let mut machine = Machine::new(&config, 1, Unstable::Varying);
        for snapshot in &snapshots.list {
            snapshots.restore(&mut machine, snapshot);
            // Marks that were already decided on may still be completed.
            let before = system.pages(&machine);
            assert_eq!(system.run(&mut machine), Err(Error::NotAuthenticated));
            assert!(system.pages(&machine) == before, "{}", snapshot.name);
        }
        for snapshot in snapshots.during(Action::Boot, 0) {
            snapshots.restore(&mut machine, snapshot);
            assert_eq!(system.run(&mut machine), Err(Error::NotAuthenticated));
            assert_eq!(machine.board().points(), 0, "{}", snapshot.name);
        }
    }
}

/// Which calls to the flash fail, without doing anything.
#[derive(Clone, Copy)]
enum Fault {
    /// Only this one, counting from zero, and how. Bad ECC does not apply to a
    /// change.
    Call(usize, Error),
    /// Every one that would change something.
    Changes,
}

/// A device where some calls fail.
struct Faulty<'a> {
    flash: &'a mut dyn Flash,
    fault: Fault,
    calls: &'a Cell<usize>,
}

impl Faulty<'_> {
    fn call(&self, is_change: bool) -> Result<(), Error> {
        let number = self.calls.get();
        self.calls.set(number + 1);
        match self.fault {
            Fault::Call(call, error) if number == call && !(is_change && error == Error::Ecc) => {
                Err(error)
            }
            Fault::Changes if is_change => Err(Error::Device),
            _ => Ok(()),
        }
    }
}

impl Flash for Faulty<'_> {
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
        self.call(false)?;
        self.flash.read(offset, buf)
    }

    fn read_unstable(&self, offset: u32, buf: &mut [u8]) -> Result<(), Error> {
        self.call(false)?;
        self.flash.read_unstable(offset, buf)
    }

    fn looks_erased(&self, offset: u32, len: u32) -> Result<bool, Error> {
        match self.call(false) {
            // This is how the check says that something cannot be read.
            Err(Error::Ecc) => return Ok(false),
            result => result?,
        }
        self.flash.looks_erased(offset, len)
    }

    fn write(&mut self, offset: u32, data: &[u8]) -> Result<(), Error> {
        self.call(true)?;
        self.flash.write(offset, data)
    }

    fn erase(&mut self, offset: u32, len: u32) -> Result<(), Error> {
        self.call(true)?;
        self.flash.erase(offset, len)
    }
}

/// Boot with a fault. The result has how many calls there were.
fn boot_with(system: &System, machine: &mut Machine, fault: Fault) -> (Result<(), Error>, usize) {
    let calls = Cell::new(0);
    let result = machine.run(None, |machine| {
        let start = refusing(machine, |devices| {
            let mut faulty: Vec<_> = devices
                .iter_mut()
                .map(|flash| Faulty {
                    flash: &mut **flash,
                    fault,
                    calls: &calls,
                })
                .collect();
            let mut devices: Vec<_> = faulty
                .iter_mut()
                .map(|flash| flash as &mut dyn Flash)
                .collect();
            system.boot_on(&mut devices)
        })?;
        machine.check_start(&start, &system.accepted).unwrap();
        Ok(())
    });
    (result.unwrap(), calls.get())
}

/// Whichever call fails in an install, there is something to start by the next
/// boot. A request is not given up because of a device that failed, other than in
/// a write that cannot be done again. Bad ECC is different, as that is wrong
/// contents.
fn any_call_to_the_flash_can_fail(code: Code, index: usize) {
    let (mut old, mut new, mut nothing, mut given_up) = (0, 0, 0, 0);
    for config in part(configs(), index) {
        let system = System::new(code, &config, &["ab", "cd"]);
        let snapshots = Snapshots::with_images(code, &config, "ab", "cd");
        let mut machine = Machine::new(&config, 1, Unstable::Varying);
        // Each snapshot is an interruption, and so is the fault.
        machine.set_expendable(config.preparation_space(system.room.trailer));
        for snapshot in snapshots.during(Action::Boot, 0) {
            // The last ones may have been tested already.
            snapshots.restore(&mut machine, snapshot);
            system.run(&mut machine).unwrap();
            if !system.has(&machine, "cd") {
                continue;
            }
            let mut end = usize::MAX;
            for (call, error) in
                (0..).flat_map(|call| [Error::Device, Error::Ecc].map(|error| (call, error)))
            {
                if call >= end {
                    break;
                }
                snapshots.restore(&mut machine, snapshot);
                let fault = Fault::Call(call, error);
                let (result, calls) = boot_with(&system, &mut machine, fault);
                if calls <= call {
                    end = call;
                }
                let what = || format!("{}, call {call}, {error:?}: {config}", snapshot.name);
                match result {
                    Ok(()) if system.has(&machine, "cd") => new += 1,
                    Ok(()) => {
                        old += 1;
                        assert_eq!(system.run(&mut machine), Ok(()), "{}", what());
                        if !system.has(&machine, "cd") {
                            // This can also be a write next to the marks that failed,
                            // as nothing there can be tried again for ever. The
                            // application can then ask again.
                            assert!(error == Error::Ecc || is_sectored(&config), "{}", what());
                            given_up += 1;
                            system.clean_up(&mut machine).unwrap();
                            system.upgrade(&mut machine, "cd").unwrap();
                            assert_eq!(system.run(&mut machine), Ok(()), "{}", what());
                            assert!(system.has(&machine, "cd"), "{}", what());
                        }
                    }
                    Err(_) => {
                        nothing += 1;
                        assert_eq!(system.run(&mut machine), Ok(()), "{}", what());
                    }
                }
            }
        }
    }
    println!("{old} started the old image, {new} the new one, and {nothing} nothing");
    println!("{given_up} requests were given up");
    assert!(old > 0 && new > 0 && nothing > 0);
    assert!(given_up < old / 2);
}

/// A device can refuse to write over a mark that was forged. A good image is
/// still started.
fn a_mark_that_cannot_be_written_does_not_stop_a_good_image(code: Code) {
    let (mut started, mut nothing) = (0, 0);
    for config in configs() {
        let snapshots = Snapshots::with_images(code, &config, "ab", "cd");
        let mut machine = Machine::new(&config, 1, Unstable::Varying);
        for accepted in [&["ab"][..], &["cd"], &["ab", "cd"]] {
            let system = System::new(code, &config, accepted);
            for snapshot in &snapshots.list {
                snapshots.restore(&mut machine, snapshot);
                let is_good = accepted.iter().any(|pages| system.has(&machine, pages));
                let (result, _) = boot_with(&system, &mut machine, Fault::Changes);
                if is_good {
                    assert_eq!(result, Ok(()), "{}: {config}", snapshot.name);
                    started += 1;
                } else {
                    assert_eq!(result, Err(Error::NotAuthenticated));
                    nothing += 1;
                }
            }
        }
    }
    assert!(started > 0 && nothing > 0);
}
