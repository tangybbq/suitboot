// SPDX-License-Identifier: Apache-2.0

//! Whole upgrades on devices where erased flash cannot be read.
//!
//! The swap still reads to the end of the last page of both images. The images here
//! fill their pages and are equally long, as nothing else can be read yet.
//!
//! The copy of the last page of the old image can share a page with the table. That
//! takes a largest image that does not fill its last page, which is refused.
//! [`Padded`] makes the rest of that page readable, so that the copy is tested.

use std::slice;

use sim::{Config, Implementation, Machine, Scenario, Search, Slots, Stats, Trailers};
use sim::{Start, TrustAnchor};
use simflash::{Params, Unstable};
use suitboot::flash::{Error, Flash};
use suitboot::layout::Slot;
use suitboot::swap::Direction;

use crate::hash_swap::{Code, Room};
use crate::lifetimes::{self, Images};
use crate::old_image::check_over;
use crate::part;
use crate::prepare::{ask, boot};
use crate::request::System;
use crate::seeds;
use crate::upgrades::download;

upgrade_on_both! {
    what_is_not_erased_is_not_requested,
    other_sizes_are_refused_for_now,
}

upgrade_on_both_in_parts! {
    one_page_survives_any_single_loss,
    two_pages_survive_any_single_loss,
    one_page_survives_further_losses,
    many_ways_to_be_interrupted,
    a_copy_next_to_the_table_survives_losses,
    a_primary_slot_that_cannot_be_read_is_replaced,
}

/// Every kind of table and mark, both erased values, and devices where only one of
/// the slots cannot be read. The images can have up to two pages.
pub fn configs() -> Vec<Config> {
    let erased = |value| {
        Params::new(13 * 32, 32, 8)
            .unwrap()
            .with_erased_value(value)
    };
    let no_erase = || Params::without_erase(13 * 32, 32, 4).unwrap();
    let pair = |primary, upgrade| Config::pair("tiny pair", primary, upgrade);
    vec![
        Config::tiny_sectored().with_unreadable_erased(),
        Config::tiny_paged().with_unreadable_erased(),
        pair(erased(0), erased(0xff)).with_unreadable_erased(),
        pair(erased(0xff), erased(0xff)).with_unreadable_erased_on(0),
        pair(erased(0xff), erased(0xff)).with_unreadable_erased_on(1),
        pair(erased(0xff), no_erase()).with_unreadable_erased(),
        pair(no_erase(), erased(0xff)).with_unreadable_erased(),
    ]
}

/// The same, where the largest image has `count` pages and the last is limited.
pub fn limited(count: u32) -> [Config; 3] {
    [
        Config::tiny_shared(count).with_unreadable_erased(),
        Config::tiny_shared_pair(count).with_unreadable_erased(),
        Config::tiny_shared_pair(count).with_unreadable_erased_on(1),
    ]
}

/// Images of one page, some of them blank. See `lifetimes`.
const ONE_PAGE: [Images; 3] = [("a", "+b !c +c"), ("a", "!a +- !b"), ("-", "+a !_")];

/// Images of two pages, some of them blank, repeated or moved.
const TWO_PAGES: [Images; 3] = [("ab", "+cd !ef"), ("a-", "!-a +_b"), ("aa", "+ba !--")];

fn one_page_survives_any_single_loss(code: Code, index: usize) {
    let search = Search::single_loss(1);
    lifetimes::exhaustive(code, &configs(), &ONE_PAGE, search, seeds(code, 2), index);
}

fn two_pages_survive_any_single_loss(code: Code, index: usize) {
    let search = Search::single_loss(1);
    lifetimes::exhaustive(code, &configs(), &TWO_PAGES, search, 1, index);
}

fn one_page_survives_further_losses(code: Code, index: usize) {
    let search = Search::further_losses(2, 0);
    lifetimes::exhaustive(code, &configs(), &ONE_PAGE[..2], search, 1, index);
}

/// The check and the read of the same flash can disagree in many ways.
///
/// There are fewer seeds than for other devices, as seed 561 goes further than
/// `docs/swap.md` promises, and also fails if erased flash can be read. The erase of
/// the marks is interrupted, and then a reset comes between the erase and the write of
/// "closed". The marks then change, as every boot that finds the upgrade over ends the
/// assumption, though cleaning up is not done.
fn many_ways_to_be_interrupted(code: Code, index: usize) {
    let configs = configs();
    lifetimes::sample_images(code, &configs, &[("a", "!b +-")], seeds(code, 500), index);
}

/// An implementation that is given devices where the erased part of the last page
/// after the largest image can be read, in each place that an image can start.
///
/// Nothing else that is erased can be read, and none of it is said to be readable.
pub struct Padded {
    code: Code,
    ranges: Vec<Slot>,
}

impl Padded {
    /// This is for a configuration where the largest image ends within a page.
    pub fn new(code: Code, config: &Config) -> Self {
        let image = Room::new(code, config).image;
        let len = image.next_multiple_of(config.page_size()) - image;
        assert_ne!(len, 0, "{config}");
        let slots = config.slots();
        let ranges = [slots.primary(), slots.upgrade()]
            .map(|slot| Slot::new(slot.device(), slot.offset() + image, len))
            .to_vec();
        Padded { code, ranges }
    }

    fn with<R>(
        &self,
        devices: &mut [&mut dyn Flash],
        call: impl FnOnce(&mut [&mut dyn Flash]) -> R,
    ) -> R {
        let mut devices: Vec<_> = devices
            .iter_mut()
            .enumerate()
            .map(|(index, flash)| PaddedFlash {
                flash: &mut **flash,
                ranges: (self.ranges.iter().copied())
                    .filter(|range| range.device() == index)
                    .collect(),
            })
            .collect();
        let mut devices: Vec<_> = devices.iter_mut().map(|it| it as &mut dyn Flash).collect();
        call(&mut devices)
    }
}

impl Implementation for Padded {
    fn name(&self) -> &'static str {
        self.code.name()
    }

    fn trailers(&self, devices: &mut [&mut dyn Flash], slots: &Slots) -> Result<Trailers, Error> {
        self.code.trailers(devices, slots)
    }

    fn minimum_buffer(&self, devices: &mut [&mut dyn Flash], slots: &Slots) -> Result<u32, Error> {
        self.code.minimum_buffer(devices, slots)
    }

    fn write_table(
        &self,
        devices: &mut [&mut dyn Flash],
        slots: &Slots,
        count: u32,
        buffer: &mut [u8],
    ) -> Result<(), Error> {
        self.with(devices, |devices| {
            self.code.write_table(devices, slots, count, buffer)
        })
    }

    fn check_table(
        &self,
        devices: &mut [&mut dyn Flash],
        slots: &Slots,
        buffer: &mut [u8],
    ) -> Result<u32, Error> {
        self.with(devices, |devices| {
            self.code.check_table(devices, slots, buffer)
        })
    }

    fn swap(
        &self,
        devices: &mut [&mut dyn Flash],
        slots: &Slots,
        direction: Direction,
        buffer: &mut [u8],
    ) -> Result<(), Error> {
        self.with(devices, |devices| {
            self.code.swap(devices, slots, direction, buffer)
        })
    }

    fn boot(
        &self,
        devices: &mut [&mut dyn Flash],
        slots: &Slots,
        accepted: &[TrustAnchor],
        buffer: &mut [u8],
    ) -> Result<Start, Error> {
        self.with(devices, |devices| {
            self.code.boot(devices, slots, accepted, buffer)
        })
    }

    fn request(
        &self,
        devices: &mut [&mut dyn Flash],
        slots: &Slots,
        buffer: &mut [u8],
    ) -> Result<(), Error> {
        self.with(devices, |devices| self.code.request(devices, slots, buffer))
    }

    fn confirm(
        &self,
        devices: &mut [&mut dyn Flash],
        slots: &Slots,
        buffer: &mut [u8],
    ) -> Result<(), Error> {
        self.with(devices, |devices| self.code.confirm(devices, slots, buffer))
    }

    fn clean_up(
        &self,
        devices: &mut [&mut dyn Flash],
        slots: &Slots,
        buffer: &mut [u8],
    ) -> Result<(), Error> {
        self.with(devices, |devices| {
            self.code.clean_up(devices, slots, buffer)
        })
    }
}

/// A device for [`Padded`].
struct PaddedFlash<'a> {
    flash: &'a mut dyn Flash,
    ranges: Vec<Slot>,
}

impl PaddedFlash<'_> {
    /// Read one piece at a time, so that only what is erased is replaced.
    fn read_with(
        &self,
        offset: u32,
        buf: &mut [u8],
        read: impl Fn(u32, &mut [u8]) -> Result<(), Error>,
    ) -> Result<(), Error> {
        let result = read(offset, buf);
        let end = offset + buf.len() as u32;
        let is_padded = |at: u32| {
            let mut ranges = self.ranges.iter();
            ranges.any(|range| (range.offset()..range.offset() + range.size()).contains(&at))
        };
        if result != Err(Error::Ecc) || !(offset..end).any(is_padded) {
            return result;
        }
        let write_size = self.write_size();
        let mut at = offset;
        while at < end {
            let unit = at - at % write_size;
            let next = end.min(unit + write_size);
            let piece = &mut buf[(at - offset) as usize..(next - offset) as usize];
            let result = read(at, piece);
            if result == Err(Error::Ecc)
                && is_padded(at)
                && self.flash.looks_erased(unit, write_size)?
            {
                piece.fill(self.erased_value().unwrap());
            } else {
                result?;
            }
            at = next;
        }
        Ok(())
    }
}

impl Flash for PaddedFlash<'_> {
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
        self.read_with(offset, buf, |offset, buf| self.flash.read(offset, buf))
    }

    fn read_unstable(&self, offset: u32, buf: &mut [u8]) -> Result<(), Error> {
        self.read_with(offset, buf, |offset, buf| {
            self.flash.read_unstable(offset, buf)
        })
    }

    fn looks_erased(&self, offset: u32, len: u32) -> Result<bool, Error> {
        self.flash.looks_erased(offset, len)
    }

    fn write(&mut self, offset: u32, data: &[u8]) -> Result<(), Error> {
        self.flash.write(offset, data)
    }

    fn erase(&mut self, offset: u32, len: u32) -> Result<(), Error> {
        self.flash.erase(offset, len)
    }
}

/// Where the copy shares a page with the table, some of it can be blank. That is
/// written as well, as the copy is read when the swap is reverted, and after a loss.
fn a_copy_next_to_the_table_survives_losses(code: Code, index: usize) {
    const ONE: [Images; 3] = [("a", "!b"), ("-", "!a"), ("_", "+-")];
    const TWO: [Images; 2] = [("a-", "!bc"), ("a_", "+_c")];
    for (config, images) in [(1, &ONE[..]), (2, &TWO)]
        .into_iter()
        .flat_map(|(count, images)| limited(count).map(|config| (config, images)))
    {
        // This is never freed, as a `Code` lasts forever.
        let code: Code = Box::leak(Box::new(Padded::new(code, &config)));
        for search in [Search::single_loss(1), Search::further_losses(2, 0)] {
            let count = seeds(code, 2);
            lifetimes::exhaustive(code, slice::from_ref(&config), images, search, count, index);
        }
    }
}

/// The swap reads something erased if an image does not fill its last page, or is
/// shorter than the other one. The request then ends before anything is changed. The
/// old image starts, and the application can go on.
fn other_sizes_are_refused_for_now(code: Code) {
    let mut cases = Vec::new();
    for config in limited(1) {
        cases.push(System::new(code, &config, "a", "b"));
    }
    for config in limited(2) {
        cases.push(System::new(code, &config, "ab", "cd"));
    }
    for config in configs() {
        let params = |slot: Slot| &config.devices()[slot.device()];
        let slots = config.slots();
        if !params(slots.primary()).can_read_erased() {
            cases.push(System::new(code, &config, "a", "bc"));
        }
        let upgrade = params(slots.upgrade());
        if !upgrade.can_read_erased() && upgrade.write_size() < config.page_size() {
            let mut system = System::new(code, &config, "a", "b");
            system.new = system.new.truncated(upgrade.write_size());
            cases.push(system);
        }
    }
    for system in cases {
        let config = &system.config;
        let mut machine = Machine::new(config, 1, Unstable::Varying);
        machine.load(config.slots().primary(), 0, &system.old);
        for _ in 0..2 {
            ask(&system, &mut machine);
            boot(&system, &mut machine);
            assert!(machine.board().points() > 0, "{config}");
            assert!(system.has(&machine, &system.old), "{config}");
            let upgrade = config.slots().upgrade();
            machine.check_image(upgrade, 0, &system.new).unwrap();
            boot(&system, &mut machine);
            assert_eq!(machine.board().points(), 0, "{config}");
        }
    }
}

/// Everything that a request needs to be blank has to look erased. One unit that
/// does not is enough, even if it reads as the erased value.
fn what_is_not_erased_is_not_requested(code: Code) {
    for config in limited(1).into_iter().chain(limited(2)) {
        let pages = config.slots().primary().size() / config.page_size();
        let system = System::new(code, &config, &"ab"[..pages as usize], "c");
        let slot = config.slots().upgrade();
        let write_size = config.devices()[slot.device()].write_size();
        let erased = config.upgrade_blank_value();
        for offset in (system.room.image..system.room.trailer).step_by(write_size as usize) {
            for is_bad in [false, true] {
                let mut machine = Machine::new(&config, 1, Unstable::Varying);
                system.load(&mut machine);
                system.clean_up(&mut machine).unwrap();
                download(&mut machine, system.room, &system.new).unwrap();
                machine.load_bytes(slot, offset, &vec![erased; write_size as usize]);
                if is_bad {
                    machine.damage(slot, offset);
                }
                let result = machine.run(None, |machine| system.request(machine));
                assert_eq!(result, Ok(Err(Error::NotErased)), "{offset}: {config}");
                assert_eq!(machine.board().points(), 0);
            }
        }
    }
}

/// What the primary slot has instead of an image.
#[derive(Clone, Copy, Debug)]
enum Problem {
    /// It is all erased.
    Erased,
    /// The last page of the old image is erased, and so is what follows it.
    PartlyErased,
    /// A range from the middle of the first page has bad ECC.
    Unreadable,
}

/// There may be nothing to read in the primary slot. The new image is copied there,
/// wherever power is lost.
fn a_primary_slot_that_cannot_be_read_is_replaced(code: Code, index: usize) {
    let mut total = Stats::default();
    let work = configs().into_iter().flat_map(|config| {
        [("a", "b"), ("ab", "cd"), ("ab", "-b")].map(move |images| (config.clone(), images))
    });
    for (config, (old, new)) in part(work, index) {
        let slot = config.slots().primary();
        let params = &config.devices()[slot.device()];
        if params.can_read_erased() {
            continue;
        }
        let system = System::new(code, &config, old, new);
        let page_size = config.page_size();
        for problem in [Problem::Erased, Problem::PartlyErased, Problem::Unreadable] {
            let set_up = |machine: &mut Machine| {
                system.load(machine);
                let half = (page_size / 2).next_multiple_of(params.write_size());
                match problem {
                    Problem::Erased => machine.load_erased(slot, 0..slot.size()),
                    Problem::PartlyErased => {
                        machine.load_erased(slot, (system.count - 1) * page_size..slot.size());
                    }
                    Problem::Unreadable => {
                        machine.damage_range(slot, half % page_size..slot.size());
                    }
                }
                ask(&system, machine);
            };
            let what = format!("{problem:?}, {old} to {new}: {config}");
            let mut machine = Machine::new(&config, 1, Unstable::Varying);
            set_up(&mut machine);
            boot(&system, &mut machine);
            check_over(&system, &mut machine, &what);

            let is_replaced = |machine: &Machine| {
                machine.check_stable_in(slot, 0..slot.size())?;
                machine.check_image(slot, 0, &system.new)?;
                machine.check_image(config.slots().upgrade(), 0, &system.new)
            };
            let run = |machine: &mut Machine| system.boot(machine);
            let scenario = Scenario::new(what, &config, set_up, run, is_replaced)
                .with_unstable_trailer(system.room.trailer);
            for search in [Search::single_loss(1), Search::further_losses(2, 0)] {
                match search.exhaustive(&scenario, 0..seeds(code, 4)) {
                    Ok(stats) => total.add(stats),
                    Err(failure) => panic!("{failure}"),
                }
            }
        }
    }
    println!("{total:?}");
}
