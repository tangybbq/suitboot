// SPDX-License-Identifier: Apache-2.0

//! Flash that gives different data when it is read again.
//!
//! The upgrade slot can do whatever it likes. Nothing that comes from it is started
//! without a check of the primary slot.
//!
//! The primary slot is not supposed to change while it is checked, as
//! `docs/security.md` says. If it did, it could give another manifest once the
//! signature was checked, and these tests do not cover that. They only have one read
//! of it go wrong, while what it has is signed.

use std::cell::{Cell, RefCell};

use sim::Machine;
use simflash::Unstable;
use suitboot::flash::{Error, Flash};
use suitboot::layout::Slot;

use crate::check::system_on;
use crate::configs;
use crate::image::{Envelope, HEADER, Key, Manifest, body, swap_image, with_envelope};
use crate::system::{Code, System};

on_both! {
    an_upgrade_slot_that_changes_does_not_get_anything_started,
    one_wrong_read_of_the_primary_slot_starts_nothing_else,
}

/// How the flash behaves.
#[derive(Clone, Copy, Debug)]
enum Lie {
    /// The read with this number has these bits inverted, everywhere.
    Once(usize, u8),
    /// All of the reads from this one on give other data.
    From(usize),
    /// Each byte is what it should be this many times, and is different after that.
    Times(u32),
    /// The same, but only until something else is written there.
    TimesUntilWritten(u32),
}

/// What a slot can give instead of what it has. All devices share this.
struct Liar {
    slot: Slot,
    lie: Lie,
    other: Vec<u8>,
    /// How many reads there were of the part of the slot that `other` is for.
    count: Cell<usize>,
    /// How often each byte was read, or `None` if it was written since.
    times: RefCell<Vec<Option<u32>>>,
}

impl Liar {
    fn new(slot: Slot, lie: Lie, other: &[u8]) -> Self {
        Liar {
            slot,
            lie,
            other: other.to_vec(),
            count: Cell::new(0),
            times: RefCell::new(vec![Some(0); other.len()]),
        }
    }

    /// Which of the bytes in a range of a device this can change.
    fn places(
        &self,
        device: usize,
        offset: u32,
        len: usize,
    ) -> impl Iterator<Item = (usize, usize)> {
        let is_here = device == self.slot.device();
        let (slot, size) = (self.slot.offset(), self.other.len());
        (0..len).filter(move |_| is_here).filter_map(move |index| {
            let at = (offset as usize + index).checked_sub(slot as usize)?;
            (at < size).then_some((index, at))
        })
    }

    fn read(&self, device: usize, offset: u32, buf: &mut [u8]) {
        let places: Vec<_> = self.places(device, offset, buf.len()).collect();
        if places.is_empty() {
            return;
        }
        let number = self.count.replace(self.count.get() + 1);
        let mut times = self.times.borrow_mut();
        for (index, at) in places {
            let written = times[at].is_none();
            let count = times[at].unwrap_or(0);
            if let Some(times) = &mut times[at] {
                *times += 1;
            }
            match self.lie {
                Lie::Once(which, bits) if number == which => buf[index] ^= bits,
                Lie::From(first) if number >= first => buf[index] = self.other[at],
                Lie::Times(most) if count >= most => buf[index] = self.other[at],
                Lie::TimesUntilWritten(most) if count >= most && !written => {
                    buf[index] = self.other[at];
                }
                _ => {}
            }
        }
    }

    fn change(&self, device: usize, offset: u32, len: usize) {
        if matches!(self.lie, Lie::TimesUntilWritten(_)) {
            for (_, at) in self.places(device, offset, len) {
                self.times.borrow_mut()[at] = None;
            }
        }
    }
}

struct Lying<'a> {
    flash: &'a mut dyn Flash,
    device: usize,
    liar: &'a Liar,
}

impl Flash for Lying<'_> {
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
        self.liar.read(self.device, offset, buf);
        Ok(())
    }

    fn read_unstable(&self, offset: u32, buf: &mut [u8]) -> Result<(), Error> {
        self.flash.read_unstable(offset, buf)?;
        self.liar.read(self.device, offset, buf);
        Ok(())
    }

    fn looks_erased(&self, offset: u32, len: u32) -> Result<bool, Error> {
        self.flash.looks_erased(offset, len)
    }

    fn write(&mut self, offset: u32, data: &[u8]) -> Result<(), Error> {
        self.liar.change(self.device, offset, data.len());
        self.flash.write(offset, data)
    }

    fn erase(&mut self, offset: u32, len: u32) -> Result<(), Error> {
        self.liar.change(self.device, offset, len as usize);
        self.flash.erase(offset, len)
    }
}

/// Two good images, and one that is not signed. It is otherwise right, and all of
/// them have the same size.
struct Images {
    old: Vec<u8>,
    new: Vec<u8>,
    forged: Vec<u8>,
}

impl Images {
    fn new() -> Self {
        let key = Key::new(1);
        let bad = body(3, 50);
        let mut envelope = Envelope::new(Manifest::swap(&bad).encode(), &Key::new(2));
        // It says that the key is the good one.
        envelope.unprotected = Envelope::key_id(&key.id());
        let images = Images {
            old: swap_image(&body(1, 50), &key),
            new: swap_image(&body(2, 50), &key),
            forged: with_envelope(&bad, &envelope),
        };
        assert_eq!(images.old.len(), images.forged.len());
        assert_eq!(images.new.len(), images.forged.len());
        images
    }

    /// Boot, and check that whatever it starts is signed. The result is whether it
    /// started something, and how many reads the liar could change.
    fn boot(&self, system: &System, machine: &mut Machine, liar: &Liar) -> (bool, usize) {
        let mut started = None;
        let run = machine.run(None, |machine| {
            let mut devices = machine.devices();
            let mut lying: Vec<_> = (devices.iter_mut().enumerate())
                .map(|(device, flash)| Lying {
                    flash: &mut **flash,
                    device,
                    liar,
                })
                .collect();
            let mut devices: Vec<_> = lying.iter_mut().map(|it| it as &mut dyn Flash).collect();
            started = system.boot_on(system.code, &mut devices).ok();
            Ok(())
        });
        assert_eq!(run, Ok(Ok(())), "{:?}", liar.lie);
        self.check(system, machine, started, &liar.lie);
        // Whatever is left, the next boot also only starts what is signed.
        let next = system.boot(machine).ok();
        self.check(system, machine, next, &liar.lie);
        (started.is_some(), liar.count.get())
    }

    fn check(&self, system: &System, machine: &Machine, started: Option<u32>, lie: &Lie) {
        let Some(start) = started else {
            return;
        };
        assert_eq!(start, HEADER);
        let is_signed = system.has(machine, &self.old) || system.has(machine, &self.new);
        assert!(is_signed, "{lie:?} on {}", system.config);
    }
}

/// A state of the flash to boot from: with an upgrade requested, or with the new image
/// being tested. The next boot goes on with the revert.
fn machine(system: &System, images: &Images, is_testing: bool) -> Machine {
    let mut machine = Machine::new(&system.config, 1, Unstable::Varying);
    system.load(&mut machine, &images.old);
    system.upgrade(&mut machine, &images.new).unwrap();
    if is_testing {
        assert_eq!(system.boot(&mut machine), Ok(HEADER));
        assert!(system.has(&machine, &images.new));
    }
    machine
}

/// Every read of the image that is to be installed, or put back, can be wrong, or be
/// the first one that gives the forged image.
fn an_upgrade_slot_that_changes_does_not_get_anything_started(code: Code) {
    let images = Images::new();
    for config in configs() {
        let system = system_on(code, config);
        let slot = system.config.slots().upgrade();
        let page_size = system.config.page_size();
        for is_testing in [false, true] {
            // After the swap, the old image is there, from the second page.
            let start = if is_testing { page_size } else { 0 };
            let size = slot.size() - start;
            let slot = Slot::new(slot.device(), slot.offset() + start, size);
            let mut started = 0;
            let mut runs = 0;
            let mut run = |lie| {
                let mut machine = machine(&system, &images, is_testing);
                let liar = Liar::new(slot, lie, &images.forged);
                let (is_started, reads) = images.boot(&system, &mut machine, &liar);
                started += usize::from(is_started);
                runs += 1;
                reads
            };
            for times in 0..12 {
                run(Lie::Times(times));
                run(Lie::TimesUntilWritten(times));
            }
            // The number of reads depends on what was changed.
            for number in 0.. {
                let reads = [
                    Lie::From(number),
                    Lie::Once(number, 1),
                    Lie::Once(number, 0xff),
                ]
                .map(&mut run);
                if reads.iter().all(|&reads| reads <= number) {
                    break;
                }
            }
            println!("{started} of {runs} started: {}", system.config);
            assert!(runs > 150, "only {runs} runs");
            assert!(started > runs / 4, "only {started} of {runs} started");
        }
    }
}

/// A read of the primary slot goes wrong. That can stop it from starting, or be in
/// something that does not matter.
fn one_wrong_read_of_the_primary_slot_starts_nothing_else(code: Code) {
    let images = Images::new();
    for config in configs() {
        let system = system_on(code, config);
        let slot = system.config.slots().primary();
        for has_request in [false, true] {
            let mut started = 0;
            for number in 0.. {
                let mut reads = 0;
                for bits in [1, 0x10, 0x80, 0xff] {
                    let mut machine = Machine::new(&system.config, 1, Unstable::Varying);
                    if has_request {
                        machine = self::machine(&system, &images, false);
                    } else {
                        system.load(&mut machine, &images.old);
                    }
                    let liar = Liar::new(slot, Lie::Once(number, bits), &images.new);
                    let (is_started, count) = images.boot(&system, &mut machine, &liar);
                    started += usize::from(is_started);
                    reads = reads.max(count);
                }
                if reads <= number {
                    break;
                }
            }
            assert!(started > 0);
        }
    }
}
