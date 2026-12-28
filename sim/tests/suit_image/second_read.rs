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

use sim::Machine;
use simflash::Unstable;
use suitboot::layout::Slot;

use crate::check::system_on;
use crate::configs;
use crate::image::{Envelope, HEADER, Key, Manifest, body, swap_image, with_envelope};
use crate::liar::{Liar, Lie};
use crate::system::{Code, System};

on_both! {
    an_upgrade_slot_that_changes_does_not_get_anything_started,
    one_wrong_read_of_the_primary_slot_starts_nothing_else,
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
            started = liar
                .on(machine.devices(), |devices| {
                    system.boot_on(system.code, devices)
                })
                .ok();
            Ok(())
        });
        assert_eq!(run, Ok(Ok(())), "{:?}", liar.lie());
        self.check(system, machine, started, &liar.lie());
        // Whatever is left, the next boot also only starts what is signed.
        let next = system.boot(machine).ok();
        self.check(system, machine, next, &liar.lie());
        (started.is_some(), liar.reads())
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
