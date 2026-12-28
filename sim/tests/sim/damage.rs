// SPDX-License-Identifier: Apache-2.0

//! What is done about a trailer that is damaged, or that was put there by
//! someone else, and about operations that are not allowed.
//!
//! These do not know where each mark is. They stop an upgrade after every
//! operation, and then damage every byte of the trailer, or exchange it with
//! one from another point.

use std::cell::{Cell, RefCell};
use std::ops::Range;

use sim::{Config, Image, Machine, Rng, Start, TrustAnchor};
use simflash::Unstable;
use suitboot::flash::{Error, Flash};

use crate::hash_swap::{Code, Room};
use crate::hash_table::{is_sectored, table_len};
use crate::part;
use crate::swap::tiny;
use crate::upgrades::download;

on_both! {
    nothing_is_done_without_an_upgrade,
}

upgrade_on_both! {
    a_request_needs_a_clean_slot,
    marks_with_another_table_do_no_harm,
    marks_without_a_table_are_given_up,
    a_revert_that_has_begun_goes_on,
}

upgrade_on_both_in_parts! {
    a_damaged_byte_is_not_misunderstood,
    a_trailer_from_another_point_does_no_harm,
}

/// What the primary slot may have after a boot.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Expected {
    /// The upgrade was not requested, or was reverted.
    Old,
    /// The new image was confirmed.
    New,
    /// It depends on which marks are left.
    Either,
}

/// Everything in both slots, between two operations of an upgrade.
pub struct Snapshot {
    /// What was being done, and how many operations of it were.
    pub name: String,
    pub primary: Vec<u8>,
    pub upgrade: Vec<u8>,
    pub expected: Expected,
}

/// Every snapshot of one upgrade that is confirmed and one that is reverted.
pub struct Snapshots {
    code: Code,
    config: Config,
    pub room: Room,
    /// The number of pages in each image.
    count: u32,
    old: Vec<u8>,
    new: Vec<u8>,
    /// Both images.
    pub accepted: [Image; 2],
    anchors: [TrustAnchor; 2],
    /// How much of the trailer the table takes. The marks come after it.
    table_len: u32,
    pub list: Vec<Snapshot>,
    /// Which of them are from each time that something was done.
    done: Vec<(Action, Range<usize>)>,
    /// What the last boot gave to start.
    start: RefCell<Option<Start>>,
}

/// What the application or the bootloader does next.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Action {
    Request,
    /// This installs or reverts, whichever is next.
    Boot,
    Confirm,
    CleanUp,
}

impl Snapshots {
    fn new(code: Code, config: &Config) -> Self {
        Self::with_images(code, config, "a", "b")
    }

    /// The images have to have the same number of pages.
    pub fn with_images(code: Code, config: &Config, old: &str, new: &str) -> Self {
        let room = Room::new(code, config);
        let count = old.len() as u32;
        let image = |pages| Image::new(config, 1, pages).truncated(room.image);
        let (old, new) = (image(old), image(new));
        let mut snapshots = Snapshots {
            code,
            config: config.clone(),
            room,
            count,
            old: old.data().to_vec(),
            new: new.data().to_vec(),
            anchors: [&old, &new].map(Image::trust_anchor),
            accepted: [old.clone(), new.clone()],
            table_len: 0,
            list: Vec::new(),
            done: Vec::new(),
            start: RefCell::new(None),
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
                if snapshots.table_len == 0 && action == Action::Boot {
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
            Action::Request => self.code.request(devices, slots, buffer),
            Action::Boot => {
                let start = self.code.boot(devices, slots, &self.anchors, buffer)?;
                self.start.replace(Some(start));
                Ok(())
            }
            Action::Confirm => self.code.confirm(devices, slots, buffer),
            Action::CleanUp => self.code.clean_up(devices, slots, buffer),
        }
    }

    /// Check what the last boot gave to start.
    fn check_start(&self, machine: &Machine) -> Result<(), String> {
        let start = self.start.take().expect("something should have started");
        machine.check_start(&start, &self.accepted)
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
        self.done.push((action, start..self.list.len()));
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

    /// The snapshots from the `nth` time that an action was done.
    pub fn during(&self, action: Action, nth: usize) -> &[Snapshot] {
        let mut done = self.done.iter().filter(|(done, _)| *done == action);
        &self.list[done.nth(nth).unwrap().1.clone()]
    }

    /// Put a snapshot back.
    pub fn restore(&self, machine: &mut Machine, snapshot: &Snapshot) {
        let slots = self.config.slots();
        machine.load_bytes(slots.primary(), 0, &snapshot.primary);
        machine.load_bytes(slots.upgrade(), 0, &snapshot.upgrade);
    }

    /// How much of the trailer the table takes, given what was there before
    /// the request, and after the install.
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
        machine.load_bytes(slots.upgrade(), 0, new);
        let buffer = &mut vec![0; self.room.buffer as usize];
        self.code
            .write_table(&mut machine.devices(), slots, self.count, buffer)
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

    fn can_read_erased(&self) -> bool {
        self.flash.can_read_erased()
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

/// A device that refuses a write over something else, as a real one may do. The
/// simulator would report it instead.
///
/// The bootloader cannot tell a write that was interrupted from something that was
/// forged, so it tries to repeat it. This is only for tests of that. In any other,
/// it would hide a mistake.
struct Refusing<'a>(&'a mut dyn Flash);

impl Flash for Refusing<'_> {
    fn size(&self) -> u32 {
        self.0.size()
    }

    fn erase_size(&self) -> u32 {
        self.0.erase_size()
    }

    fn write_size(&self) -> u32 {
        self.0.write_size()
    }

    fn erased_value(&self) -> Option<u8> {
        self.0.erased_value()
    }

    fn has_ecc(&self) -> bool {
        self.0.has_ecc()
    }

    fn can_read_erased(&self) -> bool {
        self.0.can_read_erased()
    }

    fn read(&self, offset: u32, buf: &mut [u8]) -> Result<(), Error> {
        self.0.read(offset, buf)
    }

    fn read_unstable(&self, offset: u32, buf: &mut [u8]) -> Result<(), Error> {
        self.0.read_unstable(offset, buf)
    }

    fn looks_erased(&self, offset: u32, len: u32) -> Result<bool, Error> {
        self.0.looks_erased(offset, len)
    }

    fn write(&mut self, offset: u32, data: &[u8]) -> Result<(), Error> {
        if let Some(erased) = self.0.erased_value() {
            let mut found = vec![0; data.len()];
            self.0.read_unstable(offset, &mut found)?;
            let unit = self.0.write_size() as usize;
            for (found, data) in found.chunks(unit).zip(data.chunks(unit)) {
                if found != data && found.iter().any(|&byte| byte != erased) {
                    return Err(Error::Device);
                }
            }
        }
        self.0.write(offset, data)
    }

    fn erase(&mut self, offset: u32, len: u32) -> Result<(), Error> {
        self.0.erase(offset, len)
    }
}

/// Run code on devices that refuse to write over something else.
pub fn refusing<R>(machine: &mut Machine, code: impl FnOnce(&mut [&mut dyn Flash]) -> R) -> R {
    let mut refusing: Vec<_> = machine.devices().into_iter().map(Refusing).collect();
    let mut devices: Vec<_> = refusing
        .iter_mut()
        .map(|flash| flash as &mut dyn Flash)
        .collect();
    code(&mut devices)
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
/// Damage to the table means that nothing more can be swapped. That cannot be
/// recovered from during a swap, but at any other time the image stays.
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
                    let is_nothing = result == Ok(Err(Error::NotAuthenticated));
                    if offset < page_size && before.is_none() && is_nothing {
                        break;
                    }
                    assert_eq!(result, Ok(Ok(())), "{}", what());
                    snapshots.check_start(&machine).unwrap();
                    machine.check_stable().unwrap();
                    let found = snapshots.found(&machine);
                    assert!(found.is_some(), "a broken image: {}", what());
                    if in_table && damage.present.get() {
                        // The table cannot be used, or not be written.
                        assert_eq!(found, before, "{}", what());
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
                        let is_whole = snapshots.found(&machine).is_some();
                        let result = machine.run(None, |machine| {
                            refusing(machine, |devices| {
                                snapshots.act_on(devices, Action::Boot, slots)
                            })
                        });
                        let what = || format!("{} on {}: {config}", other.name, snapshot.name);
                        match result {
                            Ok(Ok(())) => {
                                snapshots.check_start(&machine).unwrap();
                                completed += 1;
                            }
                            Ok(Err(Error::NotAuthenticated)) if !is_whole => refused += 1,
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

/// A confirmation that was interrupted can be missed on one boot, which then
/// starts to revert, and be there on the next. The revert has to go on.
fn a_revert_that_has_begun_goes_on(code: Code) {
    let mut count = 0;
    for config in configs() {
        let snapshots = Snapshots::new(code, &config);
        let trailer = snapshots.room.trailer as usize;
        let mut machine = Machine::new(&config, 1, Unstable::Varying);
        let mut boot = |snapshot: &Snapshot| {
            snapshots.restore(&mut machine, snapshot);
            let result = machine.run(None, |machine| snapshots.act(machine, Action::Boot));
            assert_eq!(result, Ok(Ok(())), "{}: {config}", snapshot.name);
            snapshots.check_start(&machine).unwrap();
            snapshots.found(&machine)
        };

        // This writes "confirmed" and then "finished", which is on both pages if the
        // marks have pages of their own. Each takes as long, so the first part of it
        // is only the confirmation.
        let marks = if is_sectored(&config) { 2 } else { 3 };
        let confirm = snapshots.during(Action::Confirm, 0);
        let before = &confirm[0].upgrade;
        let confirmed = &confirm[(confirm.len() - 2) / marks];
        assert_eq!(boot(confirmed), Some(Expected::New));

        // The first two boots are installs, and this is the revert. Once the
        // primary slot has changed, it has been recorded.
        for snapshot in snapshots.during(Action::Boot, 2) {
            if snapshot.primary == confirm[0].primary {
                continue;
            }
            let mut both = snapshot.upgrade.clone();
            for at in trailer..both.len() {
                if confirmed.upgrade[at] != before[at] {
                    both[at] = confirmed.upgrade[at];
                }
            }
            assert_ne!(both, snapshot.upgrade);
            let found = boot(&Snapshot {
                name: format!("confirmed, and {}", snapshot.name),
                primary: snapshot.primary.clone(),
                upgrade: both,
                expected: Expected::Old,
            });
            assert_eq!(found, Some(Expected::Old), "{}: {config}", snapshot.name);
            count += 1;
        }
    }
    assert!(count > 0);
}

/// The marks do not say which table they are for, so if it is replaced by one for
/// another image, they still count. The table is then found to be wrong, unless
/// no swap is needed, or the table can still be made again.
fn marks_with_another_table_do_no_harm(code: Code) {
    let (mut kept, mut installed, mut nothing) = (0, 0, 0);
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
            let before = snapshots.found(&machine);
            let what = || format!("{}: {config}", snapshot.name);
            let result = machine.run(None, |machine| snapshots.act(machine, Action::Boot));
            if before.is_none() {
                assert_eq!(result, Ok(Err(Error::NotAuthenticated)), "{}", what());
                assert_eq!(machine.board().points(), 0, "{}", what());
                nothing += 1;
                continue;
            }
            assert_eq!(result, Ok(Ok(())), "{}", what());
            snapshots.check_start(&machine).unwrap();
            if snapshots.found(&machine) != before {
                // It had only been requested.
                assert_eq!(snapshots.found(&machine), Some(Expected::New), "{}", what());
                assert_eq!(snapshot.expected, Expected::Either, "{}", what());
                assert!(!is_sectored(&config), "{}", what());
                installed += 1;
                continue;
            }
            // It does not stop another upgrade either.
            let result = machine.run(None, |machine| snapshots.act(machine, Action::CleanUp));
            assert_eq!(result, Ok(Ok(())), "{}", what());
            kept += 1;
        }
    }
    println!("{kept} kept, {installed} installed, {nothing} started nothing");
    assert!(kept > 0 && installed > 0 && nothing > 0);
}

/// Losing power never leaves "started" or what comes after it without a table.
/// If someone did that, the image that is there is started, and the upgrade is
/// over. If there is none, nothing is written.
fn marks_without_a_table_are_given_up(code: Code) {
    let (mut given_up, mut nothing) = (0, 0);
    for config in configs() {
        let snapshots = Snapshots::new(code, &config);
        let slots = config.slots();
        let trailer = snapshots.room.trailer;
        let mut machine = Machine::new(&config, 1, Unstable::Varying);
        let write_size = config.devices()[slots.upgrade().device()].write_size();
        let len = snapshots.table_len.next_multiple_of(write_size);
        let blank = vec![config.upgrade_blank_value(); len as usize];
        let actions = [(Action::Boot, 0), (Action::Boot, 1), (Action::Boot, 2)];
        for snapshot in actions
            .into_iter()
            .flat_map(|(action, nth)| snapshots.during(action, nth))
        {
            // Until the table is there, this could be a real request. Its last
            // bytes are not written before the rest.
            let at = trailer as usize..trailer as usize + blank.len();
            let is_valid = code.check_table(
                &mut {
                    snapshots.restore(&mut machine, snapshot);
                    machine.devices()
                },
                slots,
                &mut vec![0; snapshots.room.buffer as usize],
            );
            let before = snapshots.found(&machine);
            // Without "started", the table is just made again.
            let is_marked = before != Some(Expected::Old)
                || snapshot.upgrade[at.end..]
                    != snapshots.during(Action::Boot, 0)[0].upgrade[at.end..];
            if is_valid.is_err() || !is_marked {
                continue;
            }
            machine.load_bytes(slots.upgrade(), trailer, &blank);
            let what = || format!("{}: {config}", snapshot.name);
            let result = machine.run(None, |machine| snapshots.act(machine, Action::Boot));
            if before.is_none() {
                assert_eq!(result, Ok(Err(Error::NotAuthenticated)), "{}", what());
                assert_eq!(machine.board().points(), 0, "{}", what());
                nothing += 1;
                continue;
            }
            assert_eq!(result, Ok(Ok(())), "{}", what());
            snapshots.check_start(&machine).unwrap();
            assert_eq!(snapshots.found(&machine), before, "{}", what());
            let result = machine.run(None, |machine| {
                snapshots.act(machine, Action::Boot)?;
                snapshots.act(machine, Action::CleanUp)
            });
            assert_eq!(result, Ok(Ok(())), "{}", what());
            assert_eq!(snapshots.found(&machine), before, "{}", what());
            given_up += 1;
        }
    }
    println!("{given_up} given up, {nothing} started nothing");
    assert!(given_up > 0 && nothing > 0);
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
            let image = Image::new(&config, 1, "a").truncated(room.image);
            machine.load(config.slots().primary(), 0, &image);
            let anchors = [image.trust_anchor()];
            let before = snapshots(&machine);
            let buffer = &mut vec![0; room.buffer as usize];
            let result = machine.run(None, |machine| {
                let (devices, slots) = (&mut machine.devices(), config.slots());
                for _ in 0..2 {
                    code.boot(devices, slots, &anchors, buffer)?;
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
        let mut machine = Machine::new(&config, 1, Unstable::Varying);
        let old = Image::new(&config, 1, "a").truncated(room.image);
        let new = Image::new(&config, 1, "b").truncated(room.image);
        machine.load(slots.primary(), 0, &old);

        let buffer = &mut vec![0; room.buffer as usize];
        let refused = |machine: &mut Machine, expected, buffer: &mut [u8]| {
            let result = machine.run(None, |machine| {
                code.request(&mut machine.devices(), slots, buffer)
            });
            assert_eq!(result, Ok(Err(expected)), "{config}");
            assert_eq!(machine.board().points(), 0, "{config}");
        };
        let slot = slots.upgrade();
        let write_size = config.devices()[slot.device()].write_size();
        let last = vec![0x5a; write_size as usize];
        machine.load_bytes(slot, slot.size() - write_size, &last);
        refused(&mut machine, Error::NotErased, buffer);

        for keep in [true, false] {
            let devices = &mut machine.devices();
            code.clean_up(devices, slots, buffer).unwrap();
            download(&mut machine, room, &new).unwrap();
            let devices = &mut machine.devices();
            code.request(devices, slots, buffer).unwrap();
            let anchors = [old.trust_anchor(), new.trust_anchor()];
            code.boot(devices, slots, &anchors, buffer).unwrap();
            if keep {
                code.confirm(devices, slots, buffer).unwrap();
            } else {
                code.boot(devices, slots, &anchors, buffer).unwrap();
            }
            refused(&mut machine, Error::NotErased, buffer);
            machine.load(slots.primary(), 0, &old);
        }

        // "Closed" is not enough. Cleaning up can stop once that is written,
        // which takes two operations, and before the trailer is erased.
        if is_sectored(&config) {
            let result = machine.run(Some(2 * 4 - 1), |machine| {
                code.clean_up(&mut machine.devices(), slots, buffer)
            });
            assert_eq!(result, Ok(Err(Error::PowerLoss)));
            refused(&mut machine, Error::NotErased, buffer);
        }
    }
}
