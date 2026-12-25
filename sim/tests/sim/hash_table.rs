// SPDX-License-Identifier: Apache-2.0

//! The hash table, without knowing its format. The tests in `suitboot` cover
//! what depends on that.

use std::cell::{Cell, RefCell};

use sim::{Config, Image, Machine, Scenario, Search, Stats};
use simflash::Unstable;
use suitboot::flash::Error;
use suitboot::hash::{HASH_FUNCTION, Hasher};
use suitboot::swap::Direction;

use crate::hash_swap::{Code, Room, WrongRead};
use crate::swap::tiny;
use crate::{part, seeds};

on_both! {
    every_corrupt_byte_is_rejected,
    a_bad_header_is_rejected_with_a_valid_hash,
    there_is_no_table_at_first,
    tables_of_every_size_can_be_read_back,
    rejects_tables_that_cannot_be_written,
    a_place_with_bad_ecc_is_not_erased,
}

on_both_in_parts! {
    writing_the_table_survives_losses,
}

/// Images for one configuration, and the table that goes with them.
struct Setup {
    code: Code,
    room: Room,
    old: Image,
    new: Image,
    /// What the primary slot had for an earlier table.
    stale: Image,
    count: u32,
}

impl Setup {
    /// Images with `count` pages, or the largest if that is smaller.
    fn new(code: Code, config: &Config, count: usize) -> Self {
        let room = Room::new(code, config);
        let count = count.min(room.pages(config));
        let image = |pages: &str| Image::new(config, 1, &pages[..count]).truncated(room.image);
        Setup {
            code,
            room,
            old: image("abcdefghijkl"),
            new: image("mnopqrstuvwx"),
            stale: image("ybcdefghijkl"),
            count: count as u32,
        }
    }

    fn machine(&self, config: &Config, seed: u64) -> Machine {
        let mut machine = Machine::new(config, seed, Unstable::Varying);
        self.load(&mut machine);
        machine
    }

    fn load(&self, machine: &mut Machine) {
        let slots = *machine.config().slots();
        machine.load(slots.primary(), 0, &self.old);
        machine.load(slots.upgrade(), 1, &self.new);
    }

    /// Erase the trailer, and write the end of the image again if that was in
    /// the same page.
    fn erase(&self, machine: &mut Machine) -> Result<(), Error> {
        let slot = machine.config().slots().upgrade();
        let page_size = machine.config().page_size();
        let first = self.room.trailer / page_size;
        let devices = &mut machine.devices();
        let flash = &mut *devices[slot.device()];
        for page in first..slot.size() / page_size {
            flash.erase(slot.offset() + page * page_size, page_size)?;
        }
        // The image starts at the second page.
        let start = ((first - 1) * page_size) as usize;
        if let Some(end) = self.new.data().get(start..).filter(|end| !end.is_empty()) {
            // The size of the largest image is a multiple of the write size.
            flash.write(slot.offset() + first * page_size, end)?;
        }
        Ok(())
    }

    fn write(&self, machine: &mut Machine) -> Result<(), Error> {
        let slots = *machine.config().slots();
        let mut buffer = vec![0; self.room.buffer as usize];
        self.code
            .write_table(&mut machine.devices(), &slots, self.count, &mut buffer)
    }

    /// Write the table for an earlier upgrade, from another image.
    fn write_stale(&self, machine: &mut Machine) {
        let slot = machine.config().slots().primary();
        machine.load(slot, 0, &self.stale);
        self.write(machine).unwrap();
        machine.load(slot, 0, &self.old);
    }

    fn check(&self, machine: &mut Machine) -> Result<u32, Error> {
        let slots = *machine.config().slots();
        let mut buffer = vec![0; self.room.buffer as usize];
        self.code
            .check_table(&mut machine.devices(), &slots, &mut buffer)
    }

    /// Everything in the space for the trailer.
    fn trailer(&self, machine: &Machine) -> Result<Vec<u8>, Error> {
        let slot = machine.config().slots().upgrade();
        machine.inspect(slot, self.room.trailer, slot.size() - self.room.trailer)
    }
}

/// Whether the table shares its pages with other data.
pub fn is_sectored(config: &Config) -> bool {
    let params = &config.devices()[config.slots().upgrade().device()];
    params.erased_value().is_some() && params.write_size() < params.erase_size()
}

/// How much of `after` has changed, which is where the table is.
pub fn table_len(before: &[u8], after: &[u8]) -> usize {
    let last = before.iter().zip(after).rposition(|(a, b)| a != b);
    last.expect("the table should be written") + 1
}

/// An interrupted table is either rejected, or really is complete. Writing it
/// again works. There was already another one before it.
fn writing_the_table_survives_losses(code: Code, index: usize) {
    let mut total = Stats::default();
    let (accepted, rejected) = (Cell::new(0), Cell::new(0));
    let mut configs = tiny();
    configs.extend([Config::tiny_shared(2), Config::tiny_shared_pair(2)]);
    configs.push(Config::single("table in pieces", 512, 8, 16, 18));
    let searches = [Search::single_loss(1), Search::further_losses(2, 1)];
    // Each part has all of the configurations, with some of the searches and
    // seeds.
    let work = configs.iter().flat_map(|config| {
        let seeds = searches
            .iter()
            .flat_map(|search| (0..seeds(code, 3)).map(move |seed| (search, seed)));
        seeds.map(move |(search, seed)| (config, search, seed))
    });
    for (config, search, seed) in part(work, index) {
        let setup = Setup::new(code, config, 12);
        // The bytes of each table.
        let tables = RefCell::new([Vec::new(), Vec::new()]);
        let scenario = Scenario::new(
            format!("a table for {} pages", setup.count),
            config,
            |machine| {
                setup.load(machine);
                let mut tables = tables.borrow_mut();
                for (table, stale) in tables.iter_mut().zip([false, true]) {
                    setup.erase(machine).unwrap();
                    let before = setup.trailer(machine).unwrap();
                    if stale {
                        setup.write_stale(machine);
                    } else {
                        setup.write(machine).unwrap();
                    }
                    *table = setup.trailer(machine).unwrap();
                    let len = table_len(&before, table);
                    table.truncate(len);
                }
            },
            |machine| {
                match setup.check(machine) {
                    Ok(count) => {
                        assert_eq!(count, setup.count);
                        let slot = machine.config().slots().upgrade();
                        let matches = |table: &Vec<u8>| {
                            let found =
                                machine.inspect(slot, setup.room.trailer, table.len() as u32);
                            found.as_ref() == Ok(table)
                        };
                        assert!(
                            tables.borrow().iter().any(matches),
                            "accepted a wrong table"
                        );
                        accepted.set(accepted.get() + 1);
                    }
                    Err(Error::InvalidTable) => rejected.set(rejected.get() + 1),
                    Err(error) => return Err(error),
                }
                setup.erase(machine)?;
                setup.write(machine)?;
                assert_eq!(setup.check(machine), Ok(setup.count));
                Ok(())
            },
            |machine| {
                let slots = machine.config().slots();
                machine.check_image(slots.primary(), 0, &setup.old)?;
                machine.check_image(slots.upgrade(), 1, &setup.new)?;
                let trailer = setup.trailer(machine).unwrap();
                if !trailer.starts_with(&tables.borrow()[0]) {
                    return Err("wrong table".into());
                }
                Ok(())
            },
        );
        match search.exhaustive(&scenario, seed..seed + 1) {
            Ok(stats) => total.add(stats),
            Err(failure) => panic!("{failure}"),
        }
    }
    println!("writing the table: {total:?}, {accepted:?}, {rejected:?}");
    assert!(accepted.get() > 0 && rejected.get() > 0);
    assert_eq!(total.adjusted, 0);
}

/// A change to any byte of a small table makes it invalid, whatever the change
/// is, and nothing is written.
fn every_corrupt_byte_is_rejected(code: Code) {
    for config in [
        Config::tiny_sectored(),
        Config::tiny_paged(),
        Config::tiny_shared_pair(1),
    ] {
        let setup = Setup::new(code, &config, 1);
        let slots = *config.slots();
        let mut machine = setup.machine(&config, 1);
        let before = setup.trailer(&machine).unwrap();
        setup.write(&mut machine).unwrap();
        let len = table_len(&before, &setup.trailer(&machine).unwrap());
        assert!(len >= 32, "{config}");

        let mut buffer = vec![0; setup.room.buffer as usize];
        for offset in setup.room.trailer..setup.room.trailer + len as u32 {
            for bits in 1..=0xff {
                machine.corrupt(slots.upgrade(), offset, bits);
                for direction in [Direction::Install, Direction::Revert] {
                    let result = machine.run(None, |machine| {
                        code.swap(&mut machine.devices(), &slots, direction, &mut buffer)
                    });
                    assert_eq!(result, Ok(Err(Error::InvalidTable)), "{offset}: {config}");
                    assert_eq!(machine.board().points(), 0);
                }
                machine.corrupt(slots.upgrade(), offset, bits);
            }
        }
        assert_eq!(setup.check(&mut machine), Ok(1));
    }
}

/// Replace the table with one that has this header and a matching hash, as an
/// attacker can. The hash covers `entries` of the entries that are there.
fn forge(machine: &mut Machine, start: u32, header: &[u8; 16], entries: u32) {
    let slot = machine.config().slots().upgrade();
    let mut hasher = Hasher::new();
    hasher.update(header);
    hasher.update(&machine.inspect(slot, start + 24, entries * 16).unwrap());
    let forged = [&header[..], &hasher.finish()].concat();
    let found = machine.inspect(slot, start, 24).unwrap();
    for ((offset, new), old) in (start..).zip(forged).zip(found) {
        machine.corrupt(slot, offset, new ^ old);
    }
}

/// Unlike the other tests, this has to know the format. The number of pages is
/// what would let a hostile table reach outside the slots.
fn a_bad_header_is_rejected_with_a_valid_hash(code: Code) {
    let config = Config::tiny_shared(2);
    let setup = Setup::new(code, &config, 2);
    let mut machine = setup.machine(&config, 1);
    setup.write(&mut machine).unwrap();
    // The table is at the start of the trailer in this configuration.
    let start = setup.room.trailer;
    let header = |count: u32| {
        let mut header = [0; 16];
        header[0] = 1;
        header[1] = HASH_FUNCTION;
        header[8..12].copy_from_slice(&count.to_le_bytes());
        header
    };
    for count in [1, 2] {
        forge(&mut machine, start, &header(count), count);
        assert_eq!(setup.check(&mut machine), Ok(count));
    }

    // The size of a table overflows for some of these, to that of one with
    // few or no entries.
    let mut bad: Vec<_> = [0, 3, 4, 1000, 1 << 28, (1 << 28) + 1, 1 << 31, u32::MAX]
        .map(header)
        .into();
    for (at, value) in [(0, 0), (0, 2), (0, 0xff), (1, 0), (1, 2), (1, 0xff)] {
        let mut header = header(1);
        header[at] = value;
        bad.push(header);
    }
    for header in bad {
        for entries in 0..=2 {
            forge(&mut machine, start, &header, entries);
            let result = machine.run(None, |machine| setup.check(machine).map(|_| ()));
            assert_eq!(result, Ok(Err(Error::InvalidTable)), "{header:?}");
        }
    }
}

fn there_is_no_table_at_first(code: Code) {
    for config in Config::all() {
        for seed in 0..5 {
            let setup = Setup::new(code, &config, 2);
            let mut machine = setup.machine(&config, seed);
            assert_eq!(setup.check(&mut machine), Err(Error::InvalidTable));
        }
    }
}

fn tables_of_every_size_can_be_read_back(code: Code) {
    for config in Config::all() {
        for count in 1..=Room::new(code, &config).pages(&config) {
            let setup = Setup::new(code, &config, count);
            let mut machine = setup.machine(&config, 1);
            setup.write(&mut machine).unwrap();
            assert_eq!(setup.check(&mut machine), Ok(count as u32));
            machine.check_stable().unwrap();
        }
    }
}

fn rejects_tables_that_cannot_be_written(code: Code) {
    for config in Config::all() {
        let mut setup = Setup::new(code, &config, 1);
        let mut machine = setup.machine(&config, 1);
        let most = setup.room.pages(&config) as u32;
        for count in [0, most + 1, u32::MAX] {
            setup.count = count;
            let result = machine.run(None, |machine| setup.write(machine));
            assert_eq!(result, Ok(Err(Error::PageCount)), "{config}");
            assert_eq!(machine.board().points(), 0);
        }

        // A second one replaces the first only if it has pages of its own. If
        // not, the upgrade slot is sectored.
        setup.count = 1;
        setup.write_stale(&mut machine);
        let stale = setup.trailer(&machine).unwrap();
        let result = machine.run(None, |machine| setup.write(machine));
        if is_sectored(&config) {
            assert_eq!(result, Ok(Err(Error::NotErased)), "{config}");
            assert_eq!(machine.board().points(), 0);
            assert_eq!(setup.trailer(&machine).unwrap(), stale);
            setup.erase(&mut machine).unwrap();
            setup.write(&mut machine).unwrap();
        } else {
            assert_eq!(result, Ok(Ok(())), "{config}");
        }
        assert_ne!(setup.trailer(&machine).unwrap(), stale);
        assert_eq!(setup.check(&mut machine), Ok(1));
    }
}

/// The first read is of the place for the table, if that has to be erased
/// already. It may be unstable, so an ECC error only says what is there. If not,
/// it is of an image, which is stable, and the error is passed up.
fn a_place_with_bad_ecc_is_not_erased(code: Code) {
    let mut results = [0; 2];
    for config in Config::all() {
        let setup = Setup::new(code, &config, 1);
        let mut machine = setup.machine(&config, 1);
        let result = WrongRead::new(0, true).run(&mut machine, |devices| {
            let mut buffer = vec![0; setup.room.buffer as usize];
            code.write_table(devices, config.slots(), 1, &mut buffer)
        });
        let expected = if is_sectored(&config) {
            Error::NotErased
        } else {
            Error::Ecc
        };
        assert_eq!(result, Err(expected), "{config}");
        assert_eq!(machine.board().points(), 0);
        results[usize::from(is_sectored(&config))] += 1;
    }
    assert!(results.iter().all(|&count| count > 0));
}
