// SPDX-License-Identifier: Apache-2.0

//! The hash table, without knowing its format. The tests in `suitboot` cover
//! what depends on that.

use std::cell::{Cell, RefCell};

use sim::{Config, Image, Machine, Past, Scenario, Search, Stats};
use simflash::Unstable;
use suitboot::flash::Error;
use suitboot::hash::{HASH_FUNCTION, Hasher};
use suitboot::swap::Direction;
use suitboot::table::Sizes;

use crate::hash_swap::{Code, Room, WrongRead, sizes};
use crate::swap::tiny;
use crate::{part, seeds};

on_both! {
    every_corrupt_byte_is_rejected,
    a_bad_header_is_rejected_with_a_valid_hash,
    there_is_no_table_at_first,
    tables_of_every_size_can_be_read_back,
    an_entry_for_a_missing_page_is_rejected_with_a_valid_hash,
    the_table_has_both_sizes,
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
    sizes: Sizes,
}

impl Setup {
    /// Images with `count` pages, or the largest if that is smaller.
    fn new(code: Code, config: &Config, count: usize) -> Self {
        let room = Room::new(code, config);
        let count = count.min(room.pages(config));
        let image = |pages: &str| Image::new(config, 1, &pages[..count]).truncated(room.image);
        let (old, new) = (image("abcdefghijkl"), image("mnopqrstuvwx"));
        Setup {
            code,
            room,
            sizes: sizes(&old, &new),
            old,
            new,
            stale: image("ybcdefghijkl"),
        }
    }

    /// Change the sizes of the images.
    fn with_images(mut self, old: Image, new: Image) -> Self {
        self.sizes = sizes(&old, &new);
        (self.old, self.new) = (old, new);
        self
    }

    fn machine(&self, config: &Config, seed: u64) -> Machine {
        let mut machine = Machine::new(config, seed, Unstable::Varying);
        self.load(&mut machine);
        machine
    }

    fn load(&self, machine: &mut Machine) {
        let slots = *machine.config().slots();
        machine.load(slots.primary(), 0, &self.old);
        machine.load(slots.upgrade(), 0, &self.new);
        machine.limit_reads(self.room.trailer, self.old.size(), self.new.size());
    }

    /// Erase the trailer. The new image is never in the same page.
    fn erase(&self, machine: &mut Machine) -> Result<(), Error> {
        let slot = machine.config().slots().upgrade();
        let page_size = machine.config().page_size();
        let first = self.room.trailer / page_size;
        let devices = &mut machine.devices();
        let flash = &mut *devices[slot.device()];
        for page in first..slot.size() / page_size {
            flash.erase(slot.offset() + page * page_size, page_size)?;
        }
        Ok(())
    }

    fn write(&self, machine: &mut Machine) -> Result<(), Error> {
        let slots = *machine.config().slots();
        let mut buffer = vec![0; self.room.buffer as usize];
        self.code
            .write_table(&mut machine.devices(), &slots, self.sizes, &mut buffer)
    }

    /// Write the table for an earlier upgrade, from another image.
    fn write_stale(&self, machine: &mut Machine) {
        let slot = machine.config().slots().primary();
        machine.load(slot, 0, &self.stale);
        self.write(machine).unwrap();
        machine.load(slot, 0, &self.old);
    }

    fn check(&self, machine: &mut Machine) -> Result<Sizes, Error> {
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
            format!("a table for {:?}", setup.sizes),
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
                    Ok(sizes) => {
                        assert_eq!(sizes, setup.sizes);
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
                assert_eq!(setup.check(machine), Ok(setup.sizes));
                Ok(())
            },
            |machine| {
                let slots = machine.config().slots();
                machine.check_image(slots.primary(), 0, &setup.old)?;
                machine.check_image(slots.upgrade(), 0, &setup.new)?;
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
        assert_eq!(setup.check(&mut machine), Ok(setup.sizes));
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

/// The header of a table for images of these sizes.
fn header(sizes: Sizes) -> [u8; 16] {
    let mut header = [0; 16];
    header[0] = 2;
    header[1] = HASH_FUNCTION;
    header[8..12].copy_from_slice(&sizes.old_image().to_le_bytes());
    header[12..].copy_from_slice(&sizes.new_image().to_le_bytes());
    header
}

/// Unlike the other tests, this has to know the format. The sizes are what would let a
/// hostile table reach outside the slots.
fn a_bad_header_is_rejected_with_a_valid_hash(code: Code) {
    let config = Config::tiny_shared(2);
    let setup = Setup::new(code, &config, 2);
    let most = setup.room.image;
    let mut machine = setup.machine(&config, 1);
    setup.write(&mut machine).unwrap();
    // The table is at the start of the trailer in this configuration.
    let start = setup.room.trailer;
    // Entries of zero, for a page that an image does not have.
    let table = config.slots().upgrade();
    let entries = machine.inspect(table, start + 24, 32).unwrap();
    let keep = |machine: &mut Machine, old: bool, new: bool| {
        for (at, has_page) in [(16, old), (24, new)] {
            for (offset, &byte) in entries.iter().enumerate().skip(at).take(8) {
                let found = machine
                    .inspect(table, start + 24 + offset as u32, 1)
                    .unwrap();
                let wanted = if has_page { byte } else { 0 };
                machine.corrupt(table, start + 24 + offset as u32, found[0] ^ wanted);
            }
        }
    };
    let page = config.page_size();
    let good = [
        (1, 1),
        (page, 1),
        (1, page),
        (page, page + 1),
        (page + 1, page),
        (most, 1),
        (1, most),
        (most, most),
    ];
    for (old, new) in good {
        let sizes = Sizes::new(old, new);
        keep(&mut machine, old > page, new > page);
        forge(
            &mut machine,
            start,
            &header(sizes),
            old.max(new).div_ceil(page),
        );
        assert_eq!(setup.check(&mut machine), Ok(sizes));
    }

    let mut bad = Vec::new();
    // One of them has more than the largest image, or nothing. The size of the table, or
    // the end of a page, overflows for some of these.
    let sizes = [
        0,
        most + 1,
        2 * page,
        3 * page,
        1 << 27,
        (1 << 28) + 1,
        1 << 31,
        (1 << 31) + 1,
        u32::MAX - page,
        u32::MAX - page + 2,
        u32::MAX - 1,
        u32::MAX,
    ];
    for size in sizes {
        for (old, new) in [
            (size, 1),
            (1, size),
            (size, most),
            (most, size),
            (size, size),
        ] {
            bad.push(header(Sizes::new(old, new)));
        }
    }
    let one = header(Sizes::new(page, page));
    for (at, value) in [(0, 0), (0, 1), (0, 3), (0, 0xff), (1, 0), (1, 2), (1, 0xff)] {
        let mut header = one;
        header[at] = value;
        bad.push(header);
    }
    // What is reserved, in any bit.
    for at in 2..8 {
        for bit in 0..8 {
            let mut header = one;
            header[at] = 1 << bit;
            bad.push(header);
        }
    }
    for header in bad {
        for entries in 0..=2 {
            forge(&mut machine, start, &header, entries);
            let result = machine.run(None, |machine| setup.check(machine).map(|_| ()));
            assert_eq!(result, Ok(Err(Error::InvalidTable)), "{header:?}");
        }
    }
}

/// If an image does not have a page, its entry has to be zero.
fn an_entry_for_a_missing_page_is_rejected_with_a_valid_hash(code: Code) {
    let config = Config::tiny_shared(2);
    let setup = Setup::new(code, &config, 2);
    let (page, start) = (config.page_size(), setup.room.trailer);
    let slot = config.slots().upgrade();
    let mut machine = setup.machine(&config, 1);
    setup.write(&mut machine).unwrap();
    // The second page is missing from the old image, or from the new one.
    for (sizes, missing) in [
        (Sizes::new(page, page + 1), 16),
        (Sizes::new(page + 1, page), 24),
    ] {
        for at in start + 24 + missing..start + 24 + missing + 8 {
            let found = machine.inspect(slot, at, 1).unwrap()[0];
            machine.corrupt(slot, at, found);
        }
        forge(&mut machine, start, &header(sizes), 2);
        assert_eq!(setup.check(&mut machine), Ok(sizes));
        for at in 0..8 {
            for bit in [1, 0x80] {
                let at = start + 24 + missing + at;
                machine.corrupt(slot, at, bit);
                forge(&mut machine, start, &header(sizes), 2);
                assert_eq!(setup.check(&mut machine), Err(Error::InvalidTable));
                machine.corrupt(slot, at, bit);
            }
        }
    }
}

/// The table has the size of each image, to the byte, and no hash of a page that one of
/// them does not have.
fn the_table_has_both_sizes(code: Code) {
    let mut configs = tiny();
    configs.extend(crate::unreadable::configs());
    for config in configs {
        let image = |pages: &str| Image::new(&config, 1, pages);
        let pairs = [
            ("a", "b."),
            ("a/", "b"),
            ("ab", "c"),
            ("a.", "bc/"),
            ("abc/", "d."),
        ];
        for (old, new) in pairs {
            let setup = Setup::new(code, &config, 1).with_images(image(old), image(new));
            if setup.old.size().max(setup.new.size()) > setup.room.image {
                continue;
            }
            let mut machine = setup.machine(&config, 1);
            for (slot, size) in [
                (config.slots().primary(), setup.old.size()),
                (config.slots().upgrade(), setup.new.size()),
            ] {
                let end = config.page_size() * 3;
                Past::Bad.put(&mut machine, slot, size..end.min(setup.room.image), &[]);
            }
            let result = machine.run(None, |machine| setup.write(machine));
            assert_eq!(result, Ok(Ok(())), "{old} and {new}: {config}");
            assert_eq!(setup.check(&mut machine), Ok(setup.sizes));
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
            assert_eq!(setup.check(&mut machine), Ok(setup.sizes));
            machine.check_stable().unwrap();
        }
    }
}

fn rejects_tables_that_cannot_be_written(code: Code) {
    for config in Config::all() {
        let mut setup = Setup::new(code, &config, 1);
        let mut machine = setup.machine(&config, 1);
        let good = setup.sizes;
        for size in [0, setup.room.image + 1, u32::MAX] {
            for sizes in [
                Sizes::new(size, good.new_image()),
                Sizes::new(good.old_image(), size),
            ] {
                setup.sizes = sizes;
                let result = machine.run(None, |machine| setup.write(machine));
                assert_eq!(result, Ok(Err(Error::ImageSize)), "{sizes:?}: {config}");
                assert_eq!(machine.board().points(), 0);
            }
        }
        setup.sizes = good;

        // A second one replaces the first only if it has pages of its own. If
        // not, the upgrade slot is sectored.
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
        assert_eq!(setup.check(&mut machine), Ok(setup.sizes));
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
            code.write_table(devices, config.slots(), setup.sizes, &mut buffer)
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
