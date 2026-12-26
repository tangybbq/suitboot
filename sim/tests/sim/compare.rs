// SPDX-License-Identifier: Apache-2.0

//! That both implementations do the same: they make the same calls to the
//! flash, in the same order, whatever is in it and wherever power is lost.
//!
//! The other tests only show that each of them is right.
//!
//! C does not authenticate images yet. So this compares it with the parts of
//! the Rust that it has, which are what the whole bootloader is made of.

use std::cell::RefCell;
use std::rc::Rc;

use sim::{
    CCode, Config, Image, Machine, Rng, Slots, UncheckedRustCode, random_pages, with_hash_failure,
};
use simflash::{Params, Unstable};
use suitboot::flash::{Error, Flash};
use suitboot::layout::Slot;
use suitboot::swap::Direction;

use crate::hash_swap::{Code, Room, save_last_page};
use crate::part;
use crate::upgrades::{download, most_losses};

/// A call that reads or changes flash. The first number is the device.
#[derive(Clone, Debug, PartialEq, Eq)]
enum Call {
    Read(usize, u32, usize),
    ReadUnstable(usize, u32, usize),
    Write(usize, u32, Vec<u8>),
    Erase(usize, u32, u32),
}

/// Calls, each with whether it succeeded.
type Log = Rc<RefCell<Vec<(Call, Result<(), Error>)>>>;

/// Which call fails without reaching the device, counting from zero, and how.
/// If it is not a read, bad ECC does not apply.
type Fault = Option<(usize, Error)>;

/// A device that records the calls to it.
struct Recorded<'a> {
    flash: &'a mut dyn Flash,
    device: usize,
    log: Log,
    fault: Fault,
}

impl Recorded<'_> {
    /// The error for the next call, if it is the one that fails.
    fn fault(&self, is_read: bool) -> Result<(), Error> {
        match self.fault {
            Some((number, error))
                if number == self.log.borrow().len() && (is_read || error != Error::Ecc) =>
            {
                Err(error)
            }
            _ => Ok(()),
        }
    }

    fn record(&self, call: Call, result: Result<(), Error>) -> Result<(), Error> {
        self.log.borrow_mut().push((call, result));
        result
    }
}

impl Flash for Recorded<'_> {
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

    fn read(&self, offset: u32, buf: &mut [u8]) -> Result<(), Error> {
        let result = self.fault(true).and_then(|()| self.flash.read(offset, buf));
        self.record(Call::Read(self.device, offset, buf.len()), result)
    }

    fn read_unstable(&self, offset: u32, buf: &mut [u8]) -> Result<(), Error> {
        let result = self
            .fault(true)
            .and_then(|()| self.flash.read_unstable(offset, buf));
        self.record(Call::ReadUnstable(self.device, offset, buf.len()), result)
    }

    fn write(&mut self, offset: u32, data: &[u8]) -> Result<(), Error> {
        let result = self
            .fault(false)
            .and_then(|()| self.flash.write(offset, data));
        self.record(Call::Write(self.device, offset, data.to_vec()), result)
    }

    fn erase(&mut self, offset: u32, len: u32) -> Result<(), Error> {
        let result = self
            .fault(false)
            .and_then(|()| self.flash.erase(offset, len));
        self.record(Call::Erase(self.device, offset, len), result)
    }
}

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

/// Everything about one boot.
struct Boot {
    result: Result<Result<(), Error>, String>,
    calls: Vec<(Call, Result<(), Error>)>,
    contents: Contents,
}

impl Boot {
    fn new(
        code: Code,
        machine: &mut Machine,
        limit: Option<u64>,
        fault: Fault,
        boot: impl Fn(Code, &mut [&mut dyn Flash]) -> Result<(), Error>,
    ) -> Self {
        let log = Log::default();
        let result = machine.run(limit, |machine| {
            let mut recorded: Vec<_> = machine
                .devices()
                .into_iter()
                .enumerate()
                .map(|(device, flash)| Recorded {
                    flash,
                    device,
                    log: log.clone(),
                    fault,
                })
                .collect();
            let mut devices: Vec<_> = recorded
                .iter_mut()
                .map(|flash| flash as &mut dyn Flash)
                .collect();
            boot(code, &mut devices)
        });
        Boot {
            result,
            calls: log.take(),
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
}

impl Machines {
    fn new(config: &Config, seed: u64, unstable: Unstable) -> Self {
        Machines {
            rust: Machine::new(config, seed, unstable),
            c: Machine::new(config, seed, unstable),
            description: format!("{config}, seed {seed}"),
            fault: None,
            calls: 0,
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
        boot: impl Fn(Code, &mut [&mut dyn Flash]) -> Result<(), Error>,
    ) -> Result<(), Error> {
        let rust = Boot::new(&UncheckedRustCode, &mut self.rust, limit, self.fault, &boot);
        let c = Boot::new(&CCode, &mut self.c, limit, self.fault, &boot);
        let what = &self.description;
        assert_eq!(rust.result, c.result, "the results differ: {what}");
        for (index, (rust, c)) in rust.calls.iter().zip(&c.calls).enumerate() {
            assert_eq!(rust, c, "call {index} differs: {what}");
        }
        let (rust_len, c_len) = (rust.calls.len(), c.calls.len());
        assert_eq!(rust_len, c_len, "the numbers of calls differ: {what}");
        assert!(rust.contents == c.contents, "the flash differs: {what}");
        self.calls = rust_len;
        rust.result.expect("there should be no violation")
    }

    /// Run boots until one is not interrupted, and give its result. Up to
    /// `losses` lose power, each after fewer than `points` points.
    fn run_with_losses(
        &mut self,
        rng: &mut Rng,
        losses: usize,
        points: u64,
        totals: &mut Totals,
        boot: impl Fn(Code, &mut [&mut dyn Flash]) -> Result<(), Error>,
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

    /// Change one bit in part of a slot of both.
    fn damage(&mut self, rng: &mut Rng, slot: Slot, len: u32) {
        let offset = rng.below(len as usize) as u32;
        let bits = 1 << rng.below(8);
        self.each(|machine| {
            // Flash that has bad ECC is damaged already.
            if machine.inspect(slot, 0, slot.size()).is_ok() {
                machine.corrupt(slot, offset, bits);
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
    let room = Room::new(&UncheckedRustCode, config);
    let slots = config.slots();
    let page_size = config.page_size();
    let most = room.pages(config);
    let lens = [1 + rng.below(most), 1 + rng.below(most)];
    let (old, new) = random_pages(&mut rng, lens[0], lens[1]);
    let count = old.len().max(new.len()) as u32;
    let len = room.buffer as usize + rng.below(page_size as usize + 2);
    let unstable = [Unstable::Varying, Unstable::Held][rng.below(2)];

    let machines = || {
        let mut machines = Machines::new(config, seed, unstable);
        machines.each(|machine| {
            let image = |pages: &str| Image::new(config, seed, pages).truncated(room.image);
            machine.load(slots.primary(), 0, &image(&old));
            machine.load(slots.upgrade(), 0, &image(&new));
            save_last_page(machine, room, count);
        });
        machines
    };
    let write_table = |code: Code, devices: &mut [&mut dyn Flash]| {
        code.write_table(devices, slots, count, &mut vec![0; len])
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
    let _ = interrupted.run(None, |code, devices| {
        let table = code.check_table(devices, slots, &mut vec![0; len]);
        table.map(|_| ())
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
    both_upgrade_in_the_same_way,
    both_report_the_same_errors,
    crypto_failures_change_nothing,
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

    /// Run the bootloader, and then this. The largest image has `count` pages.
    fn boot(
        self,
        code: Code,
        devices: &mut [&mut dyn Flash],
        slots: &Slots,
        count: u32,
        buffer: &mut [u8],
    ) -> Result<(), Error> {
        code.boot(devices, slots, &[], buffer)?;
        match self {
            Action::CleanUp => code.clean_up(devices, slots, buffer),
            Action::Request => code.request(devices, slots, count, buffer),
            Action::Confirm => code.confirm(devices, slots, buffer),
            Action::Nothing => Ok(()),
        }
    }

    /// What to do after this, given its result, or `None` if the images are
    /// damaged and nothing more can be done.
    fn after(
        self,
        result: Result<(), Error>,
        rng: &mut Rng,
        totals: &mut UpgradeTotals,
    ) -> Option<Self> {
        match result {
            Ok(()) => totals.completed[self as usize] += 1,
            Err(Error::PowerLoss) => totals.losses += 1,
            Err(Error::UpgradeInProgress | Error::NotErased) => totals.refused += 1,
            Err(Error::PageMismatch) => totals.failed += 1,
            Err(error) => panic!("{self:?} failed with {error:?}"),
        }
        let either = |actions: [Self; 2], rng: &mut Rng| actions[rng.below(2)];
        match (result, self) {
            (Ok(()), Action::CleanUp) => Some(Action::Request),
            (Ok(()), Action::Request) => Some(either([Action::Confirm, Action::Nothing], rng)),
            (Ok(()), _) => Some(Action::CleanUp),
            (Err(Error::PowerLoss), _) => Some(Action::ALL[rng.below(4)]),
            (Err(Error::PageMismatch), _) => None,
            (Err(_), _) => Some(either([Action::CleanUp, Action::Confirm], rng)),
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
    /// How many boots found that a page was damaged.
    failed: u64,
}

/// Several upgrades in a row, where the flash is sometimes damaged.
///
/// Losses are limited to what `docs/swap.md` allows. After more of them, either
/// implementation may misuse the flash, which is a violation.
fn upgrade_walk(config: &Config, seed: u64, totals: &mut UpgradeTotals) {
    let mut rng = Rng::new(seed);
    let room = Room::new(&UncheckedRustCode, config);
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
        Image::new(config, seed, &pages).truncated(room.image)
    };
    let mut machines = Machines::new(config, seed, unstable);
    let first = image(&mut rng);
    machines.each(|machine| machine.load(slots.primary(), 0, &first));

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
            machines.damage(&mut rng, slot, len);
        }
        let action = Action::choose(next, &mut rng, machines.is_stable());
        let points = points[rng.below(2)];
        let limit = (losses > 0 && rng.below(3) == 0).then(|| rng.below(points) as u64);
        let count = 1 + rng.below(most) as u32;
        let result = machines.run(limit, |code, devices| {
            action.boot(code, devices, slots, count, &mut vec![0; len])
        });
        losses -= u32::from(result == Err(Error::PowerLoss));
        if (result, action) == (Ok(()), Action::Nothing) && machines.points() > 0 {
            totals.changed += 1;
        }
        if (result, action) == (Ok(()), Action::CleanUp) {
            let image = image(&mut rng);
            machines.each(|machine| {
                let result = machine.run(None, |machine| download(machine, room, &image));
                assert_eq!(result, Ok(Ok(())), "{config}, seed {seed}");
            });
        }
        match action.after(result, &mut rng, totals) {
            Some(action) => next = action,
            None => return,
        }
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
    assert!(totals.refused > 0 && totals.failed > 0);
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

/// Do some of [`STEPS`], all with images of one page. In the last of them, a
/// call to the flash can fail.
fn run_steps(config: &Config, steps: &[Action], fault: Fault) -> (Machines, Result<(), Error>) {
    let room = Room::new(&UncheckedRustCode, config);
    let slots = config.slots();
    let image = |page| Image::new(config, 1, page).truncated(room.image);
    let mut machines = Machines::new(config, 1, Unstable::Varying);
    machines.each(|machine| machine.load(slots.primary(), 0, &image("a")));
    let mut last = Ok(());
    for (index, &action) in steps.iter().enumerate() {
        last.expect("only the last step should fail");
        if index + 1 == steps.len() {
            machines.fault = fault;
        }
        last = machines.run(None, |code, devices| {
            action.boot(code, devices, slots, 1, &mut vec![0; room.buffer as usize])
        });
        if (last, action) == (Ok(()), Action::CleanUp) {
            machines.each(|machine| download(machine, room, &image("b")).unwrap());
        }
    }
    (machines, last)
}

/// Configurations for [`run_steps`], which between them have every kind of
/// table and mark.
fn step_configs() -> [Config; 4] {
    let no_erase = |pages: u32| Params::without_erase(pages * 512, 512, 4).unwrap();
    [
        Config::tiny_shared(1),
        Config::tiny_paged(),
        Config::tiny_shared_pair(1),
        // This takes several pieces to write a mark.
        Config::pair("no erase, in pieces", no_erase(4), no_erase(8)),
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

/// Whichever hash call fails, in any step of an upgrade, C stops there and says
/// so. Up to then, it does what it would have done. The Rust cannot fail in this
/// way, so there is nothing to compare it with.
///
/// It is then the same as a loss of power between two operations, so the next
/// boot resumes from there.
fn crypto_failures_change_nothing(index: usize) {
    let mut failures = 0;
    for config in part(step_configs(), index) {
        let room = Room::new(&UncheckedRustCode, &config);
        for (step, &action) in STEPS.iter().enumerate() {
            let before = || run_steps(&config, &STEPS[..step], None).0.c;
            let boot = |machine: &mut Machine| {
                Boot::new(&CCode, machine, None, None, |code, devices| {
                    let buffer = &mut vec![0; room.buffer as usize];
                    action.boot(code, devices, config.slots(), 1, buffer)
                })
            };
            let complete = boot(&mut before());
            assert_eq!(complete.result, Ok(Ok(())));
            for number in 0.. {
                let what = format!("{config}, step {step}, hash call {number}");
                let mut machine = before();
                let Some(failed) = with_hash_failure(number, || boot(&mut machine)) else {
                    break;
                };
                failures += 1;
                assert_eq!(failed.result, Ok(Err(Error::Crypto)), "{what}");
                assert!(complete.calls.starts_with(&failed.calls), "{what}");

                // A request has to start again from cleaning up.
                if action == Action::Request {
                    continue;
                }
                let again = boot(&mut machine);
                assert_eq!(again.result, Ok(Ok(())), "{what}");
                // The new image is reverted if it was already marked as one to
                // test, so this can be either. It has to be all there.
                let is_whole = |page| {
                    let image = Image::new(&config, 1, page).truncated(room.image);
                    let primary = config.slots().primary();
                    machine.check_image(primary, 0, &image).is_ok()
                };
                assert!(is_whole("a") || is_whole("b"), "{what}");
            }
        }
    }
    println!("{failures} boots failed");
    assert!(failures > 0);
}
