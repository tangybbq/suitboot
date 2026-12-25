// SPDX-License-Identifier: Apache-2.0

//! That both implementations do the same: they make the same calls to the
//! flash, in the same order, whatever is in it and wherever power is lost.
//!
//! The other tests only show that each of them is right.

use std::cell::RefCell;
use std::rc::Rc;

use sim::{CCode, Config, Image, Machine, Rng, RustCode, random_pages};
use simflash::{Params, Unstable};
use suitboot::flash::{Error, Flash};
use suitboot::swap::Direction;

use crate::hash_swap::{Code, Room};
use crate::part;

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

/// A device that records the calls to it.
struct Recorded<'a> {
    flash: &'a mut dyn Flash,
    device: usize,
    log: Log,
}

impl Recorded<'_> {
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
        let result = self.flash.read(offset, buf);
        self.record(Call::Read(self.device, offset, buf.len()), result)
    }

    fn read_unstable(&self, offset: u32, buf: &mut [u8]) -> Result<(), Error> {
        let result = self.flash.read_unstable(offset, buf);
        self.record(Call::ReadUnstable(self.device, offset, buf.len()), result)
    }

    fn write(&mut self, offset: u32, data: &[u8]) -> Result<(), Error> {
        let result = self.flash.write(offset, data);
        self.record(Call::Write(self.device, offset, data.to_vec()), result)
    }

    fn erase(&mut self, offset: u32, len: u32) -> Result<(), Error> {
        let result = self.flash.erase(offset, len);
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
}

impl Machines {
    fn new(config: &Config, seed: u64, unstable: Unstable) -> Self {
        Machines {
            rust: Machine::new(config, seed, unstable),
            c: Machine::new(config, seed, unstable),
            description: format!("{config}, seed {seed}"),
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
        let rust = Boot::new(&RustCode, &mut self.rust, limit, &boot);
        let c = Boot::new(&CCode, &mut self.c, limit, &boot);
        let what = &self.description;
        assert_eq!(rust.result, c.result, "the results differ: {what}");
        for (index, (rust, c)) in rust.calls.iter().zip(&c.calls).enumerate() {
            assert_eq!(rust, c, "call {index} differs: {what}");
        }
        let (rust_len, c_len) = (rust.calls.len(), c.calls.len());
        assert_eq!(rust_len, c_len, "the numbers of calls differ: {what}");
        assert!(rust.contents == c.contents, "the flash differs: {what}");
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
    let count = old.len().max(new.len()) as u32;
    let len = room.buffer as usize + rng.below(page_size as usize + 2);
    let unstable = [Unstable::Varying, Unstable::Held][rng.below(2)];

    let machines = || {
        let mut machines = Machines::new(config, seed, unstable);
        machines.each(|machine| {
            let image = |pages: &str| Image::new(config, seed, pages).truncated(room.image);
            machine.load(slots.primary(), 0, &image(&old));
            machine.load(slots.upgrade(), 1, &image(&new));
        });
        machines
    };
    let write_table = |code: Code, devices: &mut [&mut dyn Flash]| {
        code.write_table(devices, slots, seed as u32, count, &mut vec![0; len])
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
            let offset = rng.below(slot.size() as usize) as u32;
            let bits = 1 << rng.below(8);
            machines.each(|machine| {
                // Flash that has bad ECC is damaged already.
                if machine.inspect(slot, 0, slot.size()).is_ok() {
                    machine.corrupt(slot, offset, bits);
                }
            });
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
}

fn both_do_the_same(index: usize) {
    let mut totals = Totals::default();
    for (number, config) in part(configs().iter().enumerate(), index) {
        let walks = match config.page_size() {
            0..=48 => 300,
            49..=4096 => 50,
            _ => 5,
        };
        for walk_number in 0..walks {
            walk(config, number as u64 * 1000 + walk_number, &mut totals);
        }
    }
    println!("{totals:?}");
    assert!(totals.losses > 0 && totals.completed > 0 && totals.failed > 0);
}
