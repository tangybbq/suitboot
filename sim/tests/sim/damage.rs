// SPDX-License-Identifier: Apache-2.0

//! What is done about a trailer that is damaged, or that was put there by
//! someone else, and about operations that are not allowed.
//!
//! These do not know where each mark is. They stop an upgrade after every
//! operation, and then damage every byte of the trailer, or exchange it with
//! one from another point.

use std::cell::Cell;

use sim::{Config, Image, Machine, Rng};
use simflash::Unstable;
use suitboot::flash::{Error, Flash};

use crate::hash_swap::{Code, Room};
use crate::hash_table::{is_sectored, table_len};
use crate::part;
use crate::swap::tiny;
use crate::upgrades::download;

on_both! {
    nothing_is_done_without_an_upgrade,
    a_request_needs_a_clean_slot,
    marks_only_count_with_their_own_table,
}

on_both_in_parts! {
    a_damaged_byte_is_not_misunderstood,
    a_trailer_from_another_point_does_no_harm,
}

/// What the primary slot may have after a boot.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Expected {
    /// The upgrade was not requested, or was reverted.
    Old,
    /// The new image was confirmed.
    New,
    /// It depends on which marks are left.
    Either,
}

/// Everything in both slots, between two operations of an upgrade.
struct Snapshot {
    /// What was being done, and how many operations of it were.
    name: String,
    primary: Vec<u8>,
    upgrade: Vec<u8>,
    expected: Expected,
}

/// Every snapshot of one upgrade that is confirmed and one that is reverted.
struct Snapshots {
    code: Code,
    config: Config,
    room: Room,
    old: Vec<u8>,
    new: Vec<u8>,
    /// How much of the trailer the table takes. The marks come after it.
    table_len: u32,
    list: Vec<Snapshot>,
}

/// What the application or the bootloader does next.
#[derive(Clone, Copy, Debug)]
enum Action {
    Request,
    Boot,
    Confirm,
    CleanUp,
}

impl Snapshots {
    fn new(code: Code, config: &Config) -> Self {
        let room = Room::new(code, config);
        let image = |page| Image::new(config, 1, page).truncated(room.image);
        let (old, new) = (image("a"), image("b"));
        let mut snapshots = Snapshots {
            code,
            config: config.clone(),
            room,
            old: old.data().to_vec(),
            new: new.data().to_vec(),
            table_len: 0,
            list: Vec::new(),
        };

        // Each action, and what is expected while it is done and after it.
        use Expected::{Either, New, Old};
        let start = [
            (Action::Request, Either, Either),
            (Action::Boot, Either, Either),
        ];
        let confirm = [(Action::Confirm, Either, New), (Action::CleanUp, New, New)];
        let revert = [(Action::Boot, Either, Old), (Action::CleanUp, Old, Old)];
        for end in [confirm, revert] {
            let mut machine = Machine::new(config, 1, Unstable::Varying);
            machine.load(config.slots().primary(), 0, &old);
            snapshots.act(&mut machine, Action::CleanUp).unwrap();
            download(&mut machine, room, &new).unwrap();
            let before = snapshots.trailer(&machine);
            for (action, during, after) in start.into_iter().chain(end) {
                snapshots.follow(&mut machine, action, during, after);
                if matches!(action, Action::Request) {
                    let after = snapshots.trailer(&machine);
                    snapshots.table_len = snapshots.find_table(&before, &after);
                }
            }
        }
        snapshots
    }

    fn act(&self, machine: &mut Machine, action: Action) -> Result<(), Error> {
        let (devices, slots) = (&mut machine.devices(), self.config.slots());
        self.act_on(devices, action, slots)
    }

    fn act_on(
        &self,
        devices: &mut [&mut dyn Flash],
        action: Action,
        slots: &sim::Slots,
    ) -> Result<(), Error> {
        let buffer = &mut vec![0; self.room.buffer as usize];
        match action {
            Action::Request => self.code.request(devices, slots, 1, buffer),
            Action::Boot => self.code.boot(devices, slots, buffer),
            Action::Confirm => self.code.confirm(devices, slots, buffer),
            Action::CleanUp => self.code.clean_up(devices, slots, buffer),
        }
    }

    fn trailer(&self, machine: &Machine) -> Vec<u8> {
        let slot = self.config.slots().upgrade();
        let len = slot.size() - self.room.trailer;
        machine.inspect(slot, self.room.trailer, len).unwrap()
    }

    /// Take a snapshot after every operation of an action, and before it.
    fn follow(&mut self, machine: &mut Machine, action: Action, during: Expected, after: Expected) {
        let start = self.list.len();
        let before = self.snapshot(machine, format!("before {action:?}"), during);
        self.list.push(before);
        for operation in 0.. {
            self.restore(machine, &self.list[start]);
            let limit = operation * 4 + 3;
            let result = machine.run(Some(limit), |machine| self.act(machine, action));
            if result == Ok(Ok(())) {
                break;
            }
            assert_eq!(result, Ok(Err(Error::PowerLoss)));
            let name = format!("{action:?}, operation {operation}");
            let snapshot = self.snapshot(machine, name, during);
            self.list.push(snapshot);
        }
        // The last one is after the whole action.
        let end = self.snapshot(machine, format!("after {action:?}"), after);
        self.list.push(end);
    }

    fn snapshot(&self, machine: &Machine, name: String, expected: Expected) -> Snapshot {
        machine.check_stable().unwrap();
        let slots = self.config.slots();
        let all = |slot: suitboot::layout::Slot| machine.inspect(slot, 0, slot.size()).unwrap();
        Snapshot {
            name,
            primary: all(slots.primary()),
            upgrade: all(slots.upgrade()),
            expected,
        }
    }

    /// Put a snapshot back.
    fn restore(&self, machine: &mut Machine, snapshot: &Snapshot) {
        let slots = self.config.slots();
        machine.load_bytes(slots.primary(), 0, &snapshot.primary);
        machine.load_bytes(slots.upgrade(), 0, &snapshot.upgrade);
    }

    /// How much of the trailer the table takes, given what was there before
    /// and after the request.
    fn find_table(&self, before: &[u8], after: &[u8]) -> u32 {
        // Another table has the same size, and there are no marks with it.
        let table = self.table_for(&self.new);
        let len = table_len(before, &table);
        assert_eq!(table[..len], after[..len]);
        // Bad ECC affects a whole unit, including the end of the last one.
        let params = &self.config.devices()[self.config.slots().upgrade().device()];
        if params.has_ecc() {
            (len as u32).next_multiple_of(params.write_size())
        } else {
            len as u32
        }
    }

    /// The trailer with only a table in it, for this new image.
    fn table_for(&self, new: &[u8]) -> Vec<u8> {
        let mut machine = Machine::new(&self.config, 1, Unstable::Varying);
        let slots = self.config.slots();
        self.restore(&mut machine, &self.list[0]);
        machine.load_bytes(slots.upgrade(), self.config.page_size(), new);
        let buffer = &mut vec![0; self.room.buffer as usize];
        self.code
            .write_table(&mut machine.devices(), slots, 1, buffer)
            .unwrap();
        self.trailer(&machine)
    }

    /// Whether the primary slot has the old image, or the new one.
    fn found(&self, machine: &Machine) -> Option<Expected> {
        let slot = self.config.slots().primary();
        let primary = machine
            .inspect(slot, 0, self.old.len() as u32)
            .unwrap_or_default();
        if primary == self.old {
            Some(Expected::Old)
        } else if primary == self.new {
            Some(Expected::New)
        } else {
            None
        }
    }
}

/// Damage to one byte, that lasts until something is written over it.
///
/// This is not a change to the flash itself, as an interrupted write can leave
/// a mark with any contents, and the write can then be repeated.
struct Damage {
    device: usize,
    offset: u32,
    bits: u8,
    present: Cell<bool>,
}

impl Damage {
    /// Whether it affects this range.
    fn is_in(&self, device: usize, offset: u32, len: usize) -> bool {
        self.present.get()
            && self.device == device
            && (offset..offset + len as u32).contains(&self.offset)
    }

    /// Run code on devices that have the damage.
    fn apply<R>(&self, machine: &mut Machine, code: impl FnOnce(&mut [&mut dyn Flash]) -> R) -> R {
        let mut damaged: Vec<_> = machine
            .devices()
            .into_iter()
            .enumerate()
            .map(|(device, flash)| Damaged {
                flash,
                device,
                damage: self,
            })
            .collect();
        let mut devices: Vec<_> = damaged
            .iter_mut()
            .map(|flash| flash as &mut dyn Flash)
            .collect();
        code(&mut devices)
    }
}

struct Damaged<'a> {
    flash: &'a mut dyn Flash,
    device: usize,
    damage: &'a Damage,
}

impl Damaged<'_> {
    fn after_read(&self, offset: u32, buf: &mut [u8]) -> Result<(), Error> {
        let unit = self.flash.write_size();
        let start = offset / unit * unit;
        let end = (offset + buf.len() as u32).next_multiple_of(unit);
        if self.flash.has_ecc()
            && self
                .damage
                .is_in(self.device, start, (end - start) as usize)
        {
            return Err(Error::Ecc);
        }
        if self.damage.is_in(self.device, offset, buf.len()) {
            buf[(self.damage.offset - offset) as usize] ^= self.damage.bits;
        }
        Ok(())
    }

    fn after_change(&self, offset: u32, len: usize) {
        if self.damage.is_in(self.device, offset, len) {
            self.damage.present.set(false);
        }
    }
}

impl Flash for Damaged<'_> {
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
        self.flash.read(offset, buf)?;
        self.after_read(offset, buf)
    }

    fn read_unstable(&self, offset: u32, buf: &mut [u8]) -> Result<(), Error> {
        self.flash.read_unstable(offset, buf)?;
        self.after_read(offset, buf)
    }

    fn write(&mut self, offset: u32, data: &[u8]) -> Result<(), Error> {
        self.flash.write(offset, data)?;
        self.after_change(offset, data.len());
        Ok(())
    }

    fn erase(&mut self, offset: u32, len: u32) -> Result<(), Error> {
        self.flash.erase(offset, len)?;
        if self.flash.erased_value().is_some() {
            self.after_change(offset, len as usize);
        }
        Ok(())
    }
}

fn configs() -> Vec<Config> {
    let mut configs = tiny();
    configs.extend([Config::tiny_shared(1), Config::tiny_shared_pair(1)]);
    configs
}

/// Whichever byte of a mark is damaged, and whenever, the decision is one that
/// the other marks support. There is always a whole image, a confirmed one is
/// not reverted, and a reverted one does not come back.
///
/// Damage to the table means that there is no upgrade. That cannot be
/// recovered from during a swap, but at any other time it changes nothing.
fn a_damaged_byte_is_not_misunderstood(code: Code, index: usize) {
    let (mut marks, mut tables) = (0, 0);
    for (number, config) in part(configs().iter().enumerate(), index) {
        let snapshots = Snapshots::new(code, config);
        let slot = config.slots().upgrade();
        let page_size = config.page_size();
        let trailer = snapshots.room.trailer;
        let table = trailer..trailer + snapshots.table_len;
        let mut machine = Machine::new(config, 1, Unstable::Varying);
        let mut rng = Rng::new(number as u64);
        // The first page can have a mark as well.
        for offset in (0..page_size).chain(trailer..slot.size()) {
            for snapshot in &snapshots.list {
                snapshots.restore(&mut machine, snapshot);
                let before = snapshots.found(&machine);
                let in_table = table.contains(&offset);
                if before.is_none() && (in_table || offset < page_size) {
                    continue;
                }
                let damage = Damage {
                    device: slot.device(),
                    offset: slot.offset() + offset,
                    bits: 1 + rng.below(255) as u8,
                    present: Cell::new(true),
                };
                let what = || format!("{}, byte {offset}: {config}", snapshot.name);
                // The result has to be stable, and to stay the same.
                for boot in 0..2 {
                    let result = machine.run(None, |machine| {
                        damage.apply(machine, |devices| {
                            snapshots.act_on(devices, Action::Boot, config.slots())
                        })
                    });
                    // The only copy of a page may be in the first page.
                    if offset < page_size && result == Ok(Err(Error::PageMismatch)) {
                        break;
                    }
                    assert_eq!(result, Ok(Ok(())), "{}", what());
                    machine.check_stable().unwrap();
                    let found = snapshots.found(&machine);
                    assert!(found.is_some(), "a broken image: {}", what());
                    if in_table && damage.present.get() {
                        assert_eq!(found, before, "{}", what());
                        assert_eq!(machine.board().points(), 0, "{}", what());
                        tables += 1;
                        break;
                    }
                    if snapshot.expected != Expected::Either {
                        assert_eq!(found, Some(snapshot.expected), "{boot}: {}", what());
                    }
                    marks += 1;
                }
            }
        }
    }
    println!("{marks} boots with damaged marks, {tables} with damaged tables");
    assert!(marks > 0 && tables > 0);
}

/// Marks and tables that are valid, but do not belong with the images. They
/// may cause damage, but only to the slots, and no more than a table allows.
fn a_trailer_from_another_point_does_no_harm(code: Code, index: usize) {
    let (mut completed, mut refused) = (0, 0);
    for config in part(configs(), index) {
        let snapshots = Snapshots::new(code, &config);
        let slots = config.slots();
        let trailer = snapshots.room.trailer;
        let mut machine = Machine::new(&config, 1, Unstable::Varying);
        for snapshot in &snapshots.list {
            for other in &snapshots.list {
                for first_page in [false, true] {
                    snapshots.restore(&mut machine, snapshot);
                    let end = &other.upgrade[trailer as usize..];
                    machine.load_bytes(slots.upgrade(), trailer, end);
                    if first_page {
                        let page = &other.upgrade[..config.page_size() as usize];
                        machine.load_bytes(slots.upgrade(), 0, page);
                    }
                    for _ in 0..2 {
                        let result =
                            machine.run(None, |machine| snapshots.act(machine, Action::Boot));
                        let what = || format!("{} on {}: {config}", other.name, snapshot.name);
                        match result {
                            Ok(Ok(())) => completed += 1,
                            Ok(Err(Error::PageMismatch)) => refused += 1,
                            _ => panic!("{result:?}: {}", what()),
                        }
                    }
                }
            }
        }
    }
    println!("{completed} boots completed, {refused} were refused");
    assert!(completed > 0 && refused > 0);
}

/// If the table is replaced by one for another image, the marks that are left
/// mean nothing, whatever they are. There is then an upgrade that was not
/// requested.
fn marks_only_count_with_their_own_table(code: Code) {
    for config in configs() {
        let snapshots = Snapshots::new(code, &config);
        let slot = config.slots().upgrade();
        let trailer = snapshots.room.trailer;
        let other = Image::new(&config, 1, "c").truncated(snapshots.room.image);
        let write_size = config.devices()[slot.device()].write_size();
        let len = snapshots.table_len.next_multiple_of(write_size) as usize;
        let table = &snapshots.table_for(other.data())[..len];
        let mut machine = Machine::new(&config, 1, Unstable::Varying);
        for snapshot in &snapshots.list {
            snapshots.restore(&mut machine, snapshot);
            machine.load_bytes(slot, trailer, table);
            let result = machine.run(None, |machine| {
                snapshots.act(machine, Action::Boot)?;
                snapshots.act(machine, Action::Confirm)
            });
            assert_eq!(result, Ok(Ok(())), "{}: {config}", snapshot.name);
            assert_eq!(machine.board().points(), 0, "{}: {config}", snapshot.name);
            // It does not stop another upgrade either.
            let result = machine.run(None, |machine| snapshots.act(machine, Action::CleanUp));
            assert_eq!(result, Ok(Ok(())), "{}: {config}", snapshot.name);
        }
    }
}

/// Neither the bootloader nor a confirmation changes anything in slots that
/// have no upgrade, whatever is in them.
fn nothing_is_done_without_an_upgrade(code: Code) {
    for config in Config::all() {
        let snapshots = |machine: &Machine| {
            let slot = config.slots().upgrade();
            machine.inspect(slot, 0, slot.size()).unwrap()
        };
        let room = Room::new(code, &config);
        for seed in 0..6 {
            let mut machine = Machine::new(&config, seed, Unstable::Varying);
            if seed % 2 == 0 {
                // Something else was in the slot, including the trailer.
                let mut rng = Rng::new(seed);
                let slot = config.slots().upgrade();
                let data: Vec<u8> = (0..slot.size()).map(|_| rng.next_u64() as u8).collect();
                machine.load_bytes(slot, 0, &data);
            }
            let before = snapshots(&machine);
            let buffer = &mut vec![0; room.buffer as usize];
            let result = machine.run(None, |machine| {
                let (devices, slots) = (&mut machine.devices(), config.slots());
                for _ in 0..2 {
                    code.boot(devices, slots, buffer)?;
                    code.confirm(devices, slots, buffer)?;
                }
                Ok(())
            });
            assert_eq!(result, Ok(Ok(())), "{config}");
            assert_eq!(machine.board().points(), 0, "{config}");
            assert_eq!(snapshots(&machine), before);
        }
    }
}

/// A request is only accepted after cleaning up, and changes nothing if it is
/// not. This includes an upgrade that has finished, and a slot that was used
/// for something else.
fn a_request_needs_a_clean_slot(code: Code) {
    for config in Config::all() {
        let room = Room::new(code, &config);
        let slots = config.slots();
        let most = room.pages(&config) as u32;
        let mut machine = Machine::new(&config, 1, Unstable::Varying);
        let old = Image::new(&config, 1, "a").truncated(room.image);
        let new = Image::new(&config, 1, "b").truncated(room.image);
        machine.load(slots.primary(), 0, &old);

        let buffer = &mut vec![0; room.buffer as usize];
        let refused = |machine: &mut Machine, count, expected, buffer: &mut [u8]| {
            let result = machine.run(None, |machine| {
                code.request(&mut machine.devices(), slots, count, buffer)
            });
            assert_eq!(result, Ok(Err(expected)), "{config}");
            assert_eq!(machine.board().points(), 0, "{config}");
        };
        let slot = slots.upgrade();
        let write_size = config.devices()[slot.device()].write_size();
        let last = vec![0x5a; write_size as usize];
        machine.load_bytes(slot, slot.size() - write_size, &last);
        refused(&mut machine, 1, Error::NotErased, buffer);

        for keep in [true, false] {
            let devices = &mut machine.devices();
            code.clean_up(devices, slots, buffer).unwrap();
            download(&mut machine, room, &new).unwrap();
            for count in [0, most + 1, u32::MAX] {
                refused(&mut machine, count, Error::PageCount, buffer);
            }
            let devices = &mut machine.devices();
            code.request(devices, slots, 1, buffer).unwrap();
            code.boot(devices, slots, buffer).unwrap();
            if keep {
                code.confirm(devices, slots, buffer).unwrap();
            } else {
                code.boot(devices, slots, buffer).unwrap();
            }
            refused(&mut machine, 1, Error::NotErased, buffer);
            machine.load(slots.primary(), 0, &old);
        }

        // "Closed" is the last thing to be erased, if there is one. Cleaning up
        // can stop with only that left, which is not enough. That is after
        // three operations: two to write it, and one to erase the trailer.
        if is_sectored(&config) {
            let result = machine.run(Some(3 * 4 - 1), |machine| {
                code.clean_up(&mut machine.devices(), slots, buffer)
            });
            assert_eq!(result, Ok(Err(Error::PowerLoss)));
            refused(&mut machine, 1, Error::NotErased, buffer);
        }
    }
}
