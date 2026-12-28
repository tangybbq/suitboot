// SPDX-License-Identifier: Apache-2.0

//! That both implementations do the same: they make the same calls to the
//! flash, in the same order, whatever is in it and wherever power is lost.
//!
//! The other tests only show that each of them is right.

use sim::{
    CCode, Call, Calls, Config, CryptoFailure, Fault, Image, Implementation, Machine, Past, Rng,
    RustCode, Slots, Start, TrustAnchor, random_pages, record, with_crypto_failure,
};
use simflash::{Params, Unstable};
use suitboot::flash::{Error, Flash};
use suitboot::layout::Slot;
use suitboot::swap::Direction;

use crate::hash_swap::{Code, Room, copy_in_advance, sizes};
use crate::part;
use crate::unreadable;
use crate::upgrades::{anchors, download, most_losses};

/// Everything that is in both slots.
#[derive(PartialEq, Eq)]
struct Contents {
    /// Each page, or an error if it has bad ECC.
    pages: Vec<Result<Vec<u8>, Error>>,
    /// Whether anything is unstable, and what.
    stable: Result<(), String>,
}

impl Contents {
    fn new(machine: &Machine) -> Self {
        let page_size = machine.config().page_size();
        let slots = machine.config().slots();
        let pages = [slots.primary(), slots.upgrade()]
            .into_iter()
            .flat_map(|slot| (0..slot.size() / page_size).map(move |page| (slot, page)))
            .map(|(slot, page)| machine.inspect(slot, page * page_size, page_size))
            .collect();
        Contents {
            pages,
            stable: machine.check_stable(),
        }
    }
}

/// What a boot gave.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Outcome {
    /// What there was to start, if anything was authenticated.
    start: Option<Start>,
    /// The result of the bootloader, or of what the application did after it.
    result: Result<(), Error>,
}

impl From<Result<(), Error>> for Outcome {
    /// Nothing was to be started.
    fn from(result: Result<(), Error>) -> Self {
        Outcome {
            start: None,
            result,
        }
    }
}

/// Everything about one boot.
struct Boot {
    /// This is an error if there was a violation.
    outcome: Result<Outcome, String>,
    calls: Calls,
    contents: Contents,
}

impl Boot {
    fn new(
        code: Code,
        machine: &mut Machine,
        limit: Option<u64>,
        fault: Fault,
        boot: impl Fn(Code, &mut [&mut dyn Flash]) -> Outcome,
    ) -> Self {
        let mut start = None;
        let mut calls = Calls::new();
        let result = machine.run(limit, |machine| {
            let (outcome, made) = record(machine.devices(), fault, |devices| boot(code, devices));
            start = outcome.start;
            calls = made;
            outcome.result
        });
        Boot {
            outcome: result.map(|result| Outcome { start, result }),
            calls,
            contents: Contents::new(machine),
        }
    }
}

/// A machine for each implementation, which are always in the same state.
struct Machines {
    rust: Machine,
    c: Machine,
    description: String,
    /// Which call fails in each boot.
    fault: Fault,
    /// How many calls the last boot made.
    calls: usize,
    /// Where the trailer is in the upgrade slot.
    trailer: u32,
}

impl Machines {
    fn new(config: &Config, seed: u64, unstable: Unstable) -> Self {
        Machines {
            rust: Machine::new(config, seed, unstable),
            c: Machine::new(config, seed, unstable),
            description: format!("{config}, seed {seed}"),
            fault: None,
            calls: 0,
            trailer: Room::new(&RustCode, config).trailer,
        }
    }

    /// Do the same to both, other than with the code under test.
    fn each(&mut self, change: impl Fn(&mut Machine)) {
        change(&mut self.rust);
        change(&mut self.c);
    }

    /// Run a boot on both, check that everything about it is the same, and
    /// give the result.
    fn run(
        &mut self,
        limit: Option<u64>,
        boot: impl Fn(Code, &mut [&mut dyn Flash]) -> Outcome,
    ) -> Result<(), Error> {
        let rust = Boot::new(&RustCode, &mut self.rust, limit, self.fault, &boot);
        let c = Boot::new(&CCode, &mut self.c, limit, self.fault, &boot);
        let what = &self.description;
        assert_eq!(rust.outcome, c.outcome, "the results differ: {what}");
        for (index, (rust, c)) in rust.calls.iter().zip(&c.calls).enumerate() {
            assert_eq!(rust, c, "call {index} differs: {what}");
        }
        let (rust_len, c_len) = (rust.calls.len(), c.calls.len());
        assert_eq!(rust_len, c_len, "the numbers of calls differ: {what}");
        assert!(rust.contents == c.contents, "the flash differs: {what}");
        self.calls = rust_len;
        rust.outcome
            .unwrap_or_else(|error| panic!("a violation: {error}: {what}"))
            .result
    }

    /// Run boots until one is not interrupted, and give its result. Up to
    /// `losses` lose power, each after fewer than `points` points.
    fn run_with_losses(
        &mut self,
        rng: &mut Rng,
        losses: usize,
        points: u64,
        totals: &mut Totals,
        boot: impl Fn(Code, &mut [&mut dyn Flash]) -> Outcome,
    ) -> Result<(), Error> {
        for _ in 0..losses {
            let limit = rng.below(points as usize) as u64;
            let result = self.run(Some(limit), &boot);
            if result != Err(Error::PowerLoss) {
                return result;
            }
            totals.losses += 1;
        }
        self.run(None, boot)
    }

    fn points(&self) -> u64 {
        self.rust.board().points()
    }

    fn is_stable(&self) -> bool {
        self.rust.check_stable().is_ok()
    }

    fn is_table_header(&self, slot: Slot, offset: u32) -> bool {
        let config = self.rust.config();
        if slot != config.slots().upgrade() || offset < self.trailer {
            return false;
        }
        // There can be a gap before the table, which starts with something that is
        // not blank.
        let erased = config.devices()[slot.device()].erased_value();
        let len = slot.size() - self.trailer;
        let trailer = self.rust.inspect(slot, self.trailer, len).unwrap();
        let gap = match erased {
            Some(_) => trailer.iter().position(|&byte| Some(byte) != erased),
            None => Some(0),
        };
        let table = self.trailer + gap.unwrap() as u32;
        (table..table + 16).contains(&offset)
    }

    /// Whether the swap was requested, but "started" was not written, and the space
    /// for the first copy and the table cannot be erased. The bootloader takes
    /// whatever is there for something that it wrote itself, and may write it again.
    /// What it then writes comes from both images, so none of them may change.
    fn is_preparing(&self) -> bool {
        let config = self.rust.config();
        let slot = config.slots().upgrade();
        let space = config.preparation_space(self.trailer);
        if space.is_empty() {
            return false;
        }
        // The marks come after it, with two units for each.
        let marks = space.end - slot.offset();
        let two = (slot.size() - marks) / 7;
        let blank = config.upgrade_blank_value();
        let can_read = config.devices()[slot.device()].can_read_erased();
        let has_begun = |mark: u32| {
            let offset = marks + (mark - 1) * two;
            if !can_read {
                return !self.rust.inspect_erased(slot, offset, two);
            }
            let found = self.rust.inspect(slot, offset, two);
            found.map_or(true, |found| found.iter().any(|&byte| byte != blank))
        };
        has_begun(1) && !has_begun(2)
    }

    /// Change one bit in part of a slot of both.
    fn damage(&mut self, rng: &mut Rng, slot: Slot, len: u32) {
        let offset = rng.below(len as usize) as u32;
        let bits = 1 << rng.below(8);
        // Only the Rust checks the reserved part of the header of the table, so it
        // stops sooner.
        if !cfg!(c_upgrades) && self.is_table_header(slot, offset) {
            return;
        }
        self.each(|machine| {
            // Flash that has bad ECC is damaged already, or is erased.
            let write_size = machine.config().devices()[slot.device()].write_size();
            let start = offset - offset % write_size;
            if machine.inspect(slot, start, write_size).is_ok() {
                machine.corrupt(slot, offset, bits);
                // A page can then look as if it had been moved, and be read as if it had.
                machine.allow_all_reads();
            }
        });
    }
}

/// What the walks did.
#[derive(Clone, Copy, Debug, Default)]
struct Totals {
    losses: u64,
    completed: u64,
    failed: u64,
}

/// Write a table, install, and revert, losing power in each of them.
/// Sometimes the flash is damaged first, so that what they do about it is
/// compared as well.
fn walk(config: &Config, seed: u64, totals: &mut Totals) {
    let mut rng = Rng::new(seed);
    let room = Room::new(&RustCode, config);
    let slots = config.slots();
    let page_size = config.page_size();
    let most = room.pages(config);
    let lens = [1 + rng.below(most), 1 + rng.below(most)];
    let (old, new) = random_pages(&mut rng, lens[0], lens[1]);
    let past = Past::ALL[rng.below(4)];
    let end = |rng: &mut Rng, pages| pages + ["", "/", "."][rng.below(3)];
    let (old, new) = (end(&mut rng, old), end(&mut rng, new));
    let image = |pages: &str| Image::new(config, seed, pages).truncated(room.image);
    let (old, new) = (image(&old), image(&new));
    let count = old.page_count().max(new.page_count());
    let len = room.buffer as usize + rng.below(page_size as usize + 2);
    let unstable = [Unstable::Varying, Unstable::Held][rng.below(2)];

    let machines = || {
        let mut machines = Machines::new(config, seed, unstable);
        machines.each(|machine| {
            machine.load(slots.primary(), 0, &old);
            machine.load(slots.upgrade(), 0, &new);
            past.put_after_both(machine, room.trailer, &old, &new);
            machine.limit_reads(room.trailer, old.size(), new.size());
            copy_in_advance(machine, room, &old, &new);
        });
        machines
    };
    let write_table = |code: Code, devices: &mut [&mut dyn Flash]| {
        code.write_table(devices, slots, sizes(&old, &new), &mut vec![0; len])
            .into()
    };
    let mut complete = machines();
    complete.run(None, write_table).unwrap();

    // An interrupted table cannot always be written again without an erase, so
    // this uses other machines. Whatever is there is read in the same way.
    let mut interrupted = machines();
    let limit = rng.below(complete.points() as usize) as u64;
    let result = interrupted.run(Some(limit), write_table);
    assert_eq!(result, Err(Error::PowerLoss));
    totals.losses += 1;
    // Only the Rust refuses a header that has something in its reserved space, so
    // the C may read more of the table.
    let _ = cfg!(c_upgrades).then(|| {
        interrupted.run(None, |code, devices| {
            let table = code.check_table(devices, slots, &mut vec![0; len]);
            table.map(|_| ()).into()
        })
    });

    // About as many points as a swap has: two copies for each page, each with an
    // erase and as many writes as there are pieces.
    let pieces = (page_size as usize).div_ceil(len);
    let points = u64::from(count) * 2 * (1 + pieces as u64) * 4;
    let mut machines = complete;
    for direction in [Direction::Install, Direction::Revert] {
        if rng.below(4) == 0 {
            let slot = [slots.primary(), slots.upgrade()][rng.below(2)];
            machines.damage(&mut rng, slot, slot.size());
        }
        let losses = rng.below(4);
        let result = machines.run_with_losses(&mut rng, losses, points, totals, |code, devices| {
            code.swap(devices, slots, direction, &mut vec![0; len])
                .into()
        });
        match result {
            Ok(()) => totals.completed += 1,
            Err(_) => {
                totals.failed += 1;
                return;
            }
        }
    }
}

/// Every configuration, with some where the last page is limited, and some
/// where neither write size is a multiple of the other.
fn configs() -> Vec<Config> {
    let mut configs = Config::all();
    for count in [1, 2] {
        configs.extend([Config::tiny_shared(count), Config::tiny_shared_pair(count)]);
    }
    for (page_size, primary, upgrade) in [(48, 16, 12), (48, 12, 16), (768, 256, 384)] {
        let params = |write_size| Params::new(12 * page_size, page_size, write_size).unwrap();
        configs.push(Config::pair(
            "odd write sizes",
            params(primary),
            params(upgrade),
        ));
    }
    configs
}

in_parts! {
    both_do_the_same,
}

c_upgrade_in_parts! {
    both_upgrade_in_the_same_way,
    both_do_the_same_if_erased_flash_cannot_be_read,
    both_write_the_same_copy_if_erased_flash_cannot_be_read,
    both_report_the_same_errors,
    crypto_failures_change_nothing,
    crypto_failures_do_not_end_a_replace,
    crypto_failures_stop_the_application,
}

/// How many walks to do on a configuration.
fn walks(config: &Config) -> u64 {
    match config.page_size() {
        0..=48 => 300,
        49..=4096 => 50,
        _ => 5,
    }
}

fn both_do_the_same(index: usize) {
    let mut totals = Totals::default();
    for (number, config) in part(configs().iter().enumerate(), index) {
        for walk_number in 0..walks(config) {
            walk(config, number as u64 * 1000 + walk_number, &mut totals);
        }
    }
    println!("{totals:?}");
    assert!(totals.losses > 0 && totals.completed > 0 && totals.failed > 0);
}

/// What the application does in one boot, after the bootloader.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Action {
    CleanUp,
    Request,
    Confirm,
    Nothing,
}

impl Action {
    const ALL: [Action; 4] = [
        Action::CleanUp,
        Action::Request,
        Action::Confirm,
        Action::Nothing,
    ];

    /// Do what comes next, or sometimes something else, which may be refused.
    fn choose(next: Self, rng: &mut Rng, stable: bool) -> Self {
        let action = if rng.below(5) == 0 {
            Action::ALL[rng.below(4)]
        } else {
            next
        };
        // A request is only allowed if whatever is there is stable.
        if action == Action::Request && !stable {
            Action::CleanUp
        } else {
            action
        }
    }

    /// Run the bootloader, and then this.
    fn boot(
        self,
        code: &dyn Implementation,
        devices: &mut [&mut dyn Flash],
        slots: &Slots,
        accepted: &[TrustAnchor],
        buffer: &mut [u8],
    ) -> Outcome {
        match code.boot(devices, slots, accepted, buffer) {
            Ok(start) => Outcome {
                start: Some(start),
                result: self.run(code, devices, slots, buffer),
            },
            Err(error) => Err(error).into(),
        }
    }

    /// Only do this, without the bootloader.
    fn run(
        self,
        code: &dyn Implementation,
        devices: &mut [&mut dyn Flash],
        slots: &Slots,
        buffer: &mut [u8],
    ) -> Result<(), Error> {
        match self {
            Action::CleanUp => code.clean_up(devices, slots, buffer),
            Action::Request => code.request(devices, slots, buffer),
            Action::Confirm => code.confirm(devices, slots, buffer),
            Action::Nothing => Ok(()),
        }
    }

    /// What to do after this, given its result.
    fn after(self, result: Result<(), Error>, rng: &mut Rng, totals: &mut UpgradeTotals) -> Self {
        match result {
            Ok(()) => totals.completed[self as usize] += 1,
            Err(Error::PowerLoss) => totals.losses += 1,
            Err(Error::UpgradeInProgress | Error::NotErased) => totals.refused += 1,
            Err(Error::NotAuthenticated) => totals.failed += 1,
            Err(error) => panic!("{self:?} failed with {error:?}"),
        }
        let either = |actions: [Self; 2], rng: &mut Rng| actions[rng.below(2)];
        match (result, self) {
            (Ok(()), Action::CleanUp) => Action::Request,
            (Ok(()), Action::Request) => either([Action::Confirm, Action::Nothing], rng),
            (Ok(()), _) => Action::CleanUp,
            (Err(Error::PowerLoss | Error::NotAuthenticated), _) => Action::ALL[rng.below(4)],
            (Err(_), _) => either([Action::CleanUp, Action::Confirm], rng),
        }
    }
}

/// What the walks through whole upgrades did.
#[derive(Clone, Copy, Debug, Default)]
struct UpgradeTotals {
    losses: u64,
    /// How many of each action completed.
    completed: [u64; 4],
    /// How many boots completed where only the bootloader changed something.
    changed: u64,
    /// How many actions were not allowed.
    refused: u64,
    /// How many boots had nothing to start.
    failed: u64,
    /// How many put another image in the primary slot.
    installed: u64,
}

/// Several upgrades in a row, where the flash is sometimes damaged, and some of
/// the images are sometimes not accepted.
///
/// Losses are limited to what `docs/swap.md` allows. After more of them, either
/// implementation may misuse the flash, which is a violation.
fn upgrade_walk(config: &Config, seed: u64, totals: &mut UpgradeTotals) {
    let mut rng = Rng::new(seed);
    let room = Room::new(&RustCode, config);
    let slots = config.slots();
    let page_size = config.page_size();
    let most = room.pages(config);
    let len = room.buffer as usize + rng.below(page_size as usize + 2);
    let (unstable, mut losses) = [
        (Unstable::Varying, 1),
        (Unstable::Held, most_losses(config)),
    ][rng.below(2)];
    let image = |rng: &mut Rng| {
        let count = 1 + rng.below(most);
        let (pages, _) = random_pages(rng, count, 1);
        let pages = pages + ["", "/", "."][rng.below(3)];
        Image::new(config, seed, &pages).truncated(room.image)
    };
    let mut machines = Machines::new(config, seed, unstable);
    // Two interruptions of the same write there can use up what the device allows.
    // The request is then given up, as `docs/swap.md` says.
    let space = config.preparation_space(room.trailer);
    machines.each(|machine| machine.set_expendable(space.clone()));
    // The last one is what the upgrade slot has, and those before it may be in
    // the primary slot.
    let mut images = vec![image(&mut rng)];
    machines.each(|machine| machine.load(slots.primary(), 0, &images[0]));

    // About as many points as the longest boot has. Most of them are in a
    // swap, so half of the limits are for what is at the start.
    let pieces = (page_size as usize).div_ceil(len);
    let points = [32, (2 * most + 4) * (1 + pieces) * 4];
    let mut next = Action::CleanUp;
    for _ in 0..16 {
        if rng.below(12) == 0 && machines.is_stable() {
            // Not the marks. One that is wrong is written over, which is only
            // allowed if it was interrupted.
            let upgrade = (slots.upgrade(), room.trailer + 24);
            let (slot, len) = [(slots.primary(), room.image), upgrade][rng.below(2)];
            if !machines.is_preparing() {
                machines.damage(&mut rng, slot, len);
            }
        }
        let action = Action::choose(next, &mut rng, machines.is_stable());
        let points = points[rng.below(2)];
        let limit = (losses > 0 && rng.below(3) == 0).then(|| rng.below(points) as u64);
        // If a swap was interrupted and its image is then not accepted, the primary
        // slot can stay unstable, as `docs/security.md` says. This leaves that to
        // the tests of authentication.
        let is_stable = machines.is_stable();
        let accepted: Vec<_> = (images.iter())
            .filter(|_| rng.below(12) != 0 || !is_stable)
            .collect();
        let (accepted, _) = anchors(&accepted);
        let has = |machines: &Machines| {
            let has = |image: &Image| {
                let check = machines.rust.check_image(slots.primary(), 0, image);
                check.is_ok()
            };
            images.iter().position(has)
        };
        let before = has(&machines);
        let result = machines.run(limit, |code, devices| {
            action.boot(code, devices, slots, &accepted, &mut vec![0; len])
        });
        let after = has(&machines);
        if result.is_ok() && before.is_some() && after != before {
            totals.installed += 1;
        }
        losses -= u32::from(result == Err(Error::PowerLoss));
        if (result, action) == (Ok(()), Action::Nothing) && machines.points() > 0 {
            totals.changed += 1;
        }
        if (result, action) == (Ok(()), Action::CleanUp) {
            // The front end for tests only knows an image by its digest. If one is the
            // start of another, which of them is there depends on the list.
            let is_ambiguous = |image: &Image| {
                images.iter().any(|other| {
                    let (a, b) = (image.data(), other.data());
                    a.starts_with(b) || b.starts_with(a)
                })
            };
            let new = (0..100)
                .map(|_| image(&mut rng))
                .find(|new| !is_ambiguous(new));
            let Some(image) = new else {
                return;
            };
            // Any of these may be what the primary slot has.
            let old = &images[rng.below(images.len())];
            let past = [Past::Bad, Past::Erased, Past::Garbage][rng.below(3)];
            machines.each(|machine| {
                let result = machine.run(None, |machine| download(machine, room, &image));
                assert_eq!(result, Ok(Ok(())), "{config}, seed {seed}");
                past.put_after_download(machine, room.trailer, old, &image);
            });
            images.push(image);
            let old = images.len().saturating_sub(3);
            images.drain(..old);
        }
        if after.is_none() && machines.is_stable() && rng.below(2) == 0 {
            // Without this, nothing more would start.
            let image = &images[rng.below(images.len())];
            machines.each(|machine| machine.load(slots.primary(), 0, image));
        }
        next = action.after(result, &mut rng, totals);
    }
}

fn both_upgrade_in_the_same_way(index: usize) {
    let mut totals = UpgradeTotals::default();
    for (number, config) in part(configs().iter().enumerate(), index) {
        for walk_number in 0..walks(config) {
            upgrade_walk(config, number as u64 * 1000 + walk_number, &mut totals);
        }
    }
    println!("{totals:?}");
    assert!(totals.losses > 0 && totals.changed > 0);
    assert!(totals.completed.iter().all(|&count| count > 0));
    assert!(totals.refused > 0 && totals.failed > 0 && totals.installed > 0);
}

/// The same if erased flash cannot be read. Some of the upgrades have to complete.
fn both_do_the_same_if_erased_flash_cannot_be_read(index: usize) {
    let mut totals = UpgradeTotals::default();
    for (number, config) in part(unreadable::configs().iter().enumerate(), index) {
        for walk_number in 0..walks(config) {
            upgrade_walk(config, number as u64 * 1000 + walk_number, &mut totals);
        }
    }
    println!("{totals:?}");
    assert!(totals.losses > 0 && totals.changed > 0);
    assert!(totals.completed.iter().all(|&count| count > 0));
    assert!(totals.refused > 0 && totals.failed > 0 && totals.installed > 0);
}

/// The same for a copy that shares a page with the table, some of it blank. Power is
/// lost at every point of the boot that prepares and installs, and then of the revert.
fn both_write_the_same_copy_if_erased_flash_cannot_be_read(index: usize) {
    let work = (1..=2).flat_map(unreadable::limited).flat_map(|config| {
        [
            ("ab", "cd"),
            ("--", "ab"),
            ("__", "a-"),
            ("a", "bc"),
            ("ab", "c"),
        ]
        .map(|it| (config.clone(), it))
    });
    for (config, (old, new)) in part(work, index) {
        let room = Room::new(&RustCode, &config);
        let (slots, pages) = (config.slots(), room.pages(&config));
        let images = [old, new]
            .map(|it| Image::new(&config, 1, &it[..pages.min(it.len())]).truncated(room.image));
        let accepted = images.each_ref().map(Image::trust_anchor);
        let run = |machines: &mut Machines, action: Action, limit| {
            machines.run(limit, |code, devices| {
                let buffer = &mut vec![0; room.buffer as usize];
                action.boot(code, devices, slots, &accepted, buffer)
            })
        };
        for lost_boot in 0..2 {
            for limit in 0.. {
                let mut machines = Machines::new(&config, limit, Unstable::Varying);
                machines.each(|machine| machine.load(slots.primary(), 0, &images[0]));
                run(&mut machines, Action::CleanUp, None).unwrap();
                machines.each(|machine| download(machine, room, &images[1]).unwrap());
                run(&mut machines, Action::Request, None).unwrap();
                for _ in 0..lost_boot {
                    run(&mut machines, Action::Nothing, None).unwrap();
                }
                let result = run(&mut machines, Action::Nothing, Some(limit));
                if result.is_ok() {
                    let expected = &images[1 - lost_boot];
                    let primary = slots.primary();
                    machines.rust.check_image(primary, 0, expected).unwrap();
                    break;
                }
                assert_eq!(result, Err(Error::PowerLoss));
                run(&mut machines, Action::Nothing, None).unwrap();
            }
        }
    }
}

/// An upgrade that is kept, and then one that is reverted.
const STEPS: [Action; 7] = [
    Action::CleanUp,
    Action::Request,
    Action::Confirm,
    Action::CleanUp,
    Action::Request,
    Action::Nothing,
    Action::Nothing,
];

/// The two images that [`run_steps`] uses, which have one page.
fn step_images(config: &Config) -> [Image; 2] {
    let room = Room::new(&RustCode, config);
    ["a", "b"].map(|page| Image::new(config, 1, page).truncated(room.image))
}

/// Do some of [`STEPS`]. In the last of them, a call to the flash can fail.
fn run_steps(config: &Config, steps: &[Action], fault: Fault) -> (Machines, Result<(), Error>) {
    let room = Room::new(&RustCode, config);
    let slots = config.slots();
    let images = step_images(config);
    let accepted = images.each_ref().map(Image::trust_anchor);
    let mut machines = Machines::new(config, 1, Unstable::Varying);
    machines.each(|machine| machine.load(slots.primary(), 0, &images[0]));
    let mut last = Ok(());
    for (index, &action) in steps.iter().enumerate() {
        last.expect("only the last step should fail");
        if index + 1 == steps.len() {
            machines.fault = fault;
        }
        last = machines.run(None, |code, devices| {
            let buffer = &mut vec![0; room.buffer as usize];
            action.boot(code, devices, slots, &accepted, buffer)
        });
        if (last, action) == (Ok(()), Action::CleanUp) {
            machines.each(|machine| download(machine, room, &images[1]).unwrap());
        }
    }
    (machines, last)
}

/// Configurations for [`run_steps`], which between them have every kind of
/// table and mark.
fn step_configs() -> [Config; 6] {
    let no_erase = |pages: u32| Params::without_erase(pages * 512, 512, 4).unwrap();
    [
        Config::tiny_shared(1),
        Config::tiny_paged(),
        Config::tiny_shared_pair(1),
        // This takes several pieces to write a mark.
        Config::pair("no erase, in pieces", no_erase(4), no_erase(8)),
        Config::tiny_sectored().with_unreadable_erased(),
        Config::tiny_paged().with_unreadable_erased(),
    ]
}

/// Whichever call to the flash fails, in any step of an upgrade, both stop or
/// carry on in the same way. A read can also fail with bad ECC.
fn both_report_the_same_errors(index: usize) {
    let mut failures = 0;
    for config in part(step_configs(), index) {
        for step in 1..=STEPS.len() {
            for error in [Error::Device, Error::Ecc] {
                for number in 0.. {
                    let fault = Some((number, error));
                    let (machines, result) = run_steps(&config, &STEPS[..step], fault);
                    failures += u64::from(result.is_err());
                    if machines.calls <= number {
                        // It finished before the call that fails.
                        break;
                    }
                }
            }
        }
    }
    println!("{failures} boots failed");
    assert!(failures > 0);
}

/// Whichever call to PSA fails in the bootloader, at any step of an upgrade, it
/// is not taken as something being wrong with an image. Nothing is written after
/// it, and an image is only started if all of the calls for its own check
/// worked. The Rust cannot fail in this way, so there is nothing to compare it
/// with.
///
/// It is then the same as a loss of power between two operations, so the next
/// boot resumes from there.
fn crypto_failures_change_nothing(index: usize) {
    let (mut failed, mut partial, mut started) = (0, 0, 0);
    for config in part(step_configs(), index) {
        let room = Room::new(&RustCode, &config);
        let images = step_images(&config);
        let accepted = images.each_ref().map(Image::trust_anchor);
        let boot = |machine: &mut Machine| {
            Boot::new(&CCode, machine, None, None, |code, devices| {
                let buffer = &mut vec![0; room.buffer as usize];
                Action::Nothing.boot(code, devices, config.slots(), &accepted, buffer)
            })
        };
        let before = |step| run_steps(&config, &STEPS[..step], None).0.c;
        // How many calls there are when a boot does as much as it can.
        let calls = |step| {
            let fails = |number: &usize| {
                let machine = &mut before(step);
                with_crypto_failure(*number, CryptoFailure::Once, || boot(machine)).is_some()
            };
            (0..).take_while(fails).count()
        };
        // Without an upgrade, only the image in the primary slot is checked. It
        // is checked in the same way at the end of any other boot.
        let last_check = calls(0);
        assert!(last_check > 0);
        for step in 0..STEPS.len() {
            let complete = boot(&mut before(step));
            assert_eq!(complete.outcome.unwrap().result, Ok(()));
            let total = calls(step);
            for (kind, number) in CryptoFailure::ALL
                .into_iter()
                .flat_map(|kind| (0..total).map(move |n| (kind, n)))
            {
                let what = format!("{config}, step {step}, {kind:?}, call {number}");
                let mut machine = before(step);
                let boot_and_fail = || boot(&mut machine);
                let boot_failed = with_crypto_failure(number, kind, boot_and_fail).expect(&what);
                let outcome = boot_failed.outcome.unwrap();
                match outcome.start {
                    Some(start) => {
                        started += 1;
                        let is_last = number + last_check >= total;
                        assert!(kind != CryptoFailure::FromThenOn && !is_last, "{what}");
                        assert_eq!(outcome.result, Ok(()), "{what}");
                        machine.check_start(&start, &images).unwrap();
                    }
                    None => {
                        failed += 1;
                        // If it failed in the middle of a swap, the primary slot
                        // is then found to have no whole image.
                        let is_partial = kind != CryptoFailure::FromThenOn
                            && number + last_check < total
                            && outcome.result == Err(Error::NotAuthenticated);
                        partial += u32::from(is_partial);
                        let is_crypto = outcome.result == Err(Error::Crypto);
                        assert!(is_partial || is_crypto, "{:?}: {what}", outcome.result);
                    }
                }
                // `ffi` checks that there is no change after the failure.
                let changes = |calls: &Calls| -> Calls {
                    let is_change = |(call, _): &&(Call, _)| call.is_change();
                    calls.iter().filter(is_change).cloned().collect()
                };
                let all = changes(&complete.calls);
                assert!(all.starts_with(&changes(&boot_failed.calls)), "{what}");

                let again = boot(&mut machine).outcome.unwrap();
                assert_eq!(again.result, Ok(()), "{what}");
                machine.check_start(&again.start.unwrap(), &images).unwrap();
            }
        }
    }
    println!("{failed} boots failed, {partial} in a swap, and {started} started something");
    assert!(failed > partial && partial > 0 && started > 0);
}

/// The same while an old image that is damaged is replaced. Nothing is written
/// after the failure, and the next boot still installs the new image.
fn crypto_failures_do_not_end_a_replace(index: usize) {
    let mut failures = 0;
    for config in part(step_configs(), index) {
        let room = Room::new(&RustCode, &config);
        let images = step_images(&config);
        let accepted = images.each_ref().map(Image::trust_anchor);
        let slots = config.slots();
        let boot = |machine: &mut Machine| {
            Boot::new(&CCode, machine, None, None, |code, devices| {
                let buffer = &mut vec![0; room.buffer as usize];
                Action::Nothing.boot(code, devices, slots, &accepted, buffer)
            })
        };
        let before = || {
            // This is after the request.
            let mut machine = run_steps(&config, &STEPS[..2], None).0.c;
            machine.corrupt(slots.primary(), 0, 1);
            machine
        };
        let has_new = |machine: &Machine| machine.check_image(slots.primary(), 0, &images[1]);
        let changes = |calls: &Calls| -> Calls {
            let is_change = |(call, _): &&(Call, _)| call.is_change();
            calls.iter().filter(is_change).cloned().collect()
        };
        let mut machine = before();
        let complete = boot(&mut machine);
        assert_eq!(complete.outcome.unwrap().result, Ok(()));
        has_new(&machine).unwrap();
        for kind in CryptoFailure::ALL {
            for number in 0.. {
                let what = format!("{config}, {kind:?}, call {number}");
                let mut machine = before();
                let failed = with_crypto_failure(number, kind, || boot(&mut machine));
                let Some(failed) = failed else {
                    break;
                };
                failures += 1;
                if failed.outcome.unwrap().start.is_some() {
                    has_new(&machine).expect(&what);
                }
                // `ffi` checks that there is no change after the failure.
                let all = changes(&complete.calls);
                assert!(all.starts_with(&changes(&failed.calls)), "{what}");
                let again = boot(&mut machine).outcome.unwrap();
                assert_eq!(again.result, Ok(()), "{what}");
                has_new(&machine).expect(&what);
            }
        }
    }
    println!("{failures} boots failed");
    assert!(failures > 0);
}

/// The same for what the application does. It has nothing else to try, so it
/// stops there.
fn crypto_failures_stop_the_application(index: usize) {
    let mut failures = 0;
    for config in part(step_configs(), index) {
        let room = Room::new(&RustCode, &config);
        let images = step_images(&config);
        let accepted = images.each_ref().map(Image::trust_anchor);
        let slots = config.slots();
        let boot = |machine: &mut Machine| {
            let buffer = &mut vec![0; room.buffer as usize];
            let start = CCode.boot(&mut machine.devices(), slots, &accepted, buffer);
            machine.check_start(&start.unwrap(), &images).unwrap();
        };
        for (step, &action) in STEPS.iter().enumerate() {
            let before = || {
                let mut machine = run_steps(&config, &STEPS[..step], None).0.c;
                boot(&mut machine);
                machine
            };
            let act = |machine: &mut Machine| {
                Boot::new(&CCode, machine, None, None, |code, devices| {
                    let buffer = &mut vec![0; room.buffer as usize];
                    action.run(code, devices, slots, buffer).into()
                })
            };
            let complete = act(&mut before());
            assert_eq!(complete.outcome.unwrap().result, Ok(()));
            for kind in CryptoFailure::ALL {
                for number in 0.. {
                    let what = format!("{config}, step {step}, {kind:?}, call {number}");
                    let mut machine = before();
                    let failed = with_crypto_failure(number, kind, || act(&mut machine));
                    let Some(failed) = failed else {
                        break;
                    };
                    failures += 1;
                    let result = failed.outcome.unwrap().result;
                    assert_eq!(result, Err(Error::Crypto), "{what}");
                    assert!(complete.calls.starts_with(&failed.calls), "{what}");
                    boot(&mut machine);
                }
            }
        }
    }
    println!("{failures} actions failed");
    assert!(failures > 0);
}
