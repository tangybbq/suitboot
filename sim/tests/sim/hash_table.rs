// SPDX-License-Identifier: Apache-2.0

//! The hash table, without knowing its format. The tests in `suitboot` cover
//! what depends on that.

use std::cell::{Cell, RefCell};

use sim::{Config, Image, Implementation, Machine, RustCode, Scenario, Search, Stats, UpgradeId};
use simflash::Unstable;
use suitboot::flash::Error;
use suitboot::swap::Direction;

use crate::hash_swap::Room;
use crate::swap::tiny;

const STALE: UpgradeId = 7;
const FRESH: UpgradeId = 8;

/// Images for one configuration, and the table that goes with them.
struct Setup {
    room: Room,
    old: Image,
    new: Image,
    count: u32,
}

impl Setup {
    /// Images with `count` pages, or the largest if that is smaller.
    fn new(config: &Config, count: usize) -> Self {
        let room = Room::new(config);
        let count = count.min(room.pages(config));
        let image = |pages: &str| Image::new(config, 1, &pages[..count]).truncated(room.image);
        Setup {
            room,
            old: image("abcdefghijkl"),
            new: image("mnopqrstuvwx"),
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

    fn write(&self, machine: &mut Machine, id: UpgradeId) -> Result<(), Error> {
        let slots = *machine.config().slots();
        let mut buffer = vec![0; self.room.buffer as usize];
        RustCode.write_table(&mut machine.devices(), &slots, id, self.count, &mut buffer)
    }

    fn check(&self, machine: &mut Machine) -> Result<(UpgradeId, u32), Error> {
        let slots = *machine.config().slots();
        let mut buffer = vec![0; self.room.buffer as usize];
        RustCode.check_table(&mut machine.devices(), &slots, &mut buffer)
    }

    /// Everything in the space for the trailer.
    fn trailer(&self, machine: &Machine) -> Result<Vec<u8>, Error> {
        let slot = machine.config().slots().upgrade();
        machine.inspect(slot, self.room.trailer, slot.size() - self.room.trailer)
    }
}

/// How much of `after` has changed, which is where the table is.
fn table_len(before: &[u8], after: &[u8]) -> usize {
    let last = before.iter().zip(after).rposition(|(a, b)| a != b);
    last.expect("the table should be written") + 1
}

/// An interrupted table is either rejected, or really is complete. Writing it
/// again works. There was already another one before it.
#[test]
fn writing_the_table_survives_losses() {
    let mut total = Stats::default();
    let (accepted, rejected) = (Cell::new(0), Cell::new(0));
    let mut configs = tiny();
    configs.extend([Config::tiny_shared(2), Config::tiny_shared_pair(2)]);
    configs.push(Config::single("table in pieces", 512, 8, 16, 18));
    for config in configs {
        let setup = Setup::new(&config, 12);
        // The bytes of each table.
        let tables = RefCell::new([Vec::new(), Vec::new()]);
        let scenario = Scenario::new(
            format!("a table for {} pages", setup.count),
            &config,
            |machine| {
                setup.load(machine);
                let mut tables = tables.borrow_mut();
                for (table, id) in tables.iter_mut().zip([FRESH, STALE]) {
                    setup.erase(machine).unwrap();
                    let before = setup.trailer(machine).unwrap();
                    setup.write(machine, id).unwrap();
                    *table = setup.trailer(machine).unwrap();
                    let len = table_len(&before, table);
                    table.truncate(len);
                }
            },
            |machine| {
                match setup.check(machine) {
                    Ok((id, count)) => {
                        assert_eq!(count, setup.count);
                        let table = &tables.borrow()[usize::from(id != FRESH)];
                        let slot = machine.config().slots().upgrade();
                        let found = machine.inspect(slot, setup.room.trailer, table.len() as u32);
                        assert_eq!(found.as_ref(), Ok(table), "accepted a wrong table");
                        accepted.set(accepted.get() + 1);
                    }
                    Err(Error::InvalidTable) => rejected.set(rejected.get() + 1),
                    Err(error) => return Err(error),
                }
                setup.erase(machine)?;
                setup.write(machine, FRESH)?;
                assert_eq!(setup.check(machine), Ok((FRESH, setup.count)));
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
        for search in [Search::single_loss(1), Search::further_losses(2, 1)] {
            match search.exhaustive(&scenario, 0..3) {
                Ok(stats) => total.add(stats),
                Err(failure) => panic!("{failure}"),
            }
        }
    }
    println!("writing the table: {total:?}, {accepted:?}, {rejected:?}");
    assert!(accepted.get() > 0 && rejected.get() > 0);
    assert_eq!(total.adjusted, 0);
}

/// A change to any byte of a small table makes it invalid, whatever the change
/// is, and nothing is written.
#[test]
fn every_corrupt_byte_is_rejected() {
    for config in [
        Config::tiny_sectored(),
        Config::tiny_paged(),
        Config::tiny_shared_pair(1),
    ] {
        let setup = Setup::new(&config, 1);
        let slots = *config.slots();
        let mut machine = setup.machine(&config, 1);
        let before = setup.trailer(&machine).unwrap();
        setup.write(&mut machine, FRESH).unwrap();
        let len = table_len(&before, &setup.trailer(&machine).unwrap());
        assert!(len >= 32, "{config}");

        let mut buffer = vec![0; setup.room.buffer as usize];
        for offset in setup.room.trailer..setup.room.trailer + len as u32 {
            for bits in 1..=0xff {
                machine.corrupt(slots.upgrade(), offset, bits);
                for direction in [Direction::Install, Direction::Revert] {
                    let result = machine.run(None, |machine| {
                        RustCode.swap(&mut machine.devices(), &slots, direction, &mut buffer)
                    });
                    assert_eq!(result, Ok(Err(Error::InvalidTable)), "{offset}: {config}");
                    assert_eq!(machine.board().points(), 0);
                }
                machine.corrupt(slots.upgrade(), offset, bits);
            }
        }
        assert_eq!(setup.check(&mut machine), Ok((FRESH, 1)));
    }
}

#[test]
fn there_is_no_table_at_first() {
    for config in Config::all() {
        for seed in 0..5 {
            let setup = Setup::new(&config, 2);
            let mut machine = setup.machine(&config, seed);
            assert_eq!(setup.check(&mut machine), Err(Error::InvalidTable));
        }
    }
}

#[test]
fn tables_of_every_size_can_be_read_back() {
    for config in Config::all() {
        for count in 1..=Room::new(&config).pages(&config) {
            let setup = Setup::new(&config, count);
            let mut machine = setup.machine(&config, 1);
            setup.write(&mut machine, FRESH).unwrap();
            assert_eq!(setup.check(&mut machine), Ok((FRESH, count as u32)));
            machine.check_stable().unwrap();
        }
    }
}

#[test]
fn rejects_tables_that_cannot_be_written() {
    for config in Config::all() {
        let mut setup = Setup::new(&config, 1);
        let mut machine = setup.machine(&config, 1);
        let most = setup.room.pages(&config) as u32;
        for count in [0, most + 1, u32::MAX] {
            setup.count = count;
            let result = machine.run(None, |machine| setup.write(machine, FRESH));
            assert_eq!(result, Ok(Err(Error::PageCount)), "{config}");
            assert_eq!(machine.board().points(), 0);
        }

        // A second one replaces the first only if it has pages of its own. If
        // not, the upgrade slot is sectored.
        setup.count = 1;
        setup.write(&mut machine, STALE).unwrap();
        let params = &config.devices()[config.slots().upgrade().device()];
        let sectored = params.erased_value().is_some() && params.write_size() < params.erase_size();
        let result = machine.run(None, |machine| setup.write(machine, FRESH));
        if sectored {
            assert_eq!(result, Ok(Err(Error::NotErased)), "{config}");
            assert_eq!(machine.board().points(), 0);
            assert_eq!(setup.check(&mut machine), Ok((STALE, 1)));
            setup.erase(&mut machine).unwrap();
            setup.write(&mut machine, FRESH).unwrap();
        } else {
            assert_eq!(result, Ok(Ok(())), "{config}");
        }
        assert_eq!(setup.check(&mut machine), Ok((FRESH, 1)));
    }
}
