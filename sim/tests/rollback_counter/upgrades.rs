// SPDX-License-Identifier: Apache-2.0

//! When the counter of the device is raised.

use sim::{Call, Machine};
use simflash::Unstable;
use suitboot::counter::SecurityCounter;
use suitboot::flash::Error;

use crate::checks::boot;
use crate::setup::{Setup, configs, image, listed};
use crate::system::Code;

upgrade_on_both! {
    each_upgrade_raises_the_counter_once,
    a_raise_that_fails_is_tried_again,
    a_raise_can_fail_after_it_was_stored,
    a_counter_that_is_too_high_is_never_stored,
    a_device_that_fails_does_not_raise_the_counter,
    forged_marks_cannot_start_an_older_image,
    until_the_next_boot_an_older_image_is_allowed,
}

/// The number of raises matters, as a counter that is made of fuses only allows a few.
fn each_upgrade_raises_the_counter_once(code: Code) {
    for config in configs() {
        let mut setup = Setup::new(code, &config, [Ok(5), Ok(7)]);
        // The next ones are too old, reverted, the same, and confirmed.
        let images = [("ef", 6), ("gh", 9), ("ij", 7), ("kl", 8)];
        let images = images.map(|(pages, counter)| {
            let image = image(&setup.system, pages, counter as u32);
            setup.system.anchors.push(listed(&image, Ok(counter)));
            image
        });
        let [too_old, reverted, equal, last] = &images;
        let mut machine = setup.requested();
        let counter = machine.counter().sim().clone();
        counter.load(5);
        let expect = |machine: &mut Machine, image: &sim::Image, value, raises| {
            let (start, _) = boot(&setup, machine);
            let start = start.map(|start| setup.system.offset(&start));
            assert!(setup.is_started(machine, start, image), "{config}");
            let found = (counter.inspect(), counter.raises());
            assert_eq!(found, (value, raises), "{config}");
        };

        expect(&mut machine, &setup.new, 5, 0);
        setup.system.confirm(&mut machine).unwrap();
        assert_eq!(counter.raises(), 0);
        for _ in 0..3 {
            expect(&mut machine, &setup.new, 7, 1);
        }
        setup.system.upgrade(&mut machine, too_old.data()).unwrap();
        for _ in 0..3 {
            expect(&mut machine, &setup.new, 7, 1);
        }
        setup.system.upgrade(&mut machine, reverted.data()).unwrap();
        expect(&mut machine, reverted, 7, 1);
        for _ in 0..3 {
            expect(&mut machine, &setup.new, 7, 1);
        }
        for (image, value, raises) in [(equal, 7, 1), (last, 8, 2)] {
            setup.system.upgrade(&mut machine, image.data()).unwrap();
            expect(&mut machine, image, 7, 1);
            setup.system.confirm(&mut machine).unwrap();
            for _ in 0..3 {
                expect(&mut machine, image, value, raises);
            }
            setup.system.clean_up(&mut machine).unwrap();
            expect(&mut machine, image, value, raises);
        }
    }
}

/// The image is started, and the caller is told. A power loss is passed up instead.
fn a_raise_that_fails_is_tried_again(code: Code) {
    for config in configs() {
        for error in [Error::Device, Error::Crypto, Error::PowerLoss] {
            let setup = Setup::new(code, &config, [Ok(5), Ok(7)]);
            let mut machine = Machine::new(&config, 1, Unstable::Varying);
            setup.system.load(&mut machine, setup.old.data());
            let counter = machine.counter().sim().clone();
            counter.fail_raises(Some(error));
            for _ in 0..2 {
                let (start, calls) = boot(&setup, &mut machine);
                if error == Error::PowerLoss {
                    assert_eq!(start, Err(error));
                } else {
                    let start = start.unwrap();
                    assert_eq!(start.counter_error(), Some(error));
                    assert_eq!(setup.system.offset(&start), setup.old.start());
                }
                // It is the last thing that is done.
                assert_eq!(calls.last(), Some(&(Call::RaiseCounter(5), Err(error))));
                assert_eq!(counter.inspect(), 0);
            }
            counter.fail_raises(None);
            let (start, _) = boot(&setup, &mut machine);
            assert_eq!(start.unwrap().counter_error(), None);
            assert_eq!(counter.inspect(), 5);
        }
    }
}

/// A counter that stores the value, and then says that it failed.
struct Unsure(sim::Counter);

impl SecurityCounter for Unsure {
    fn read(&mut self) -> Result<u64, Error> {
        self.0.read()
    }

    fn raise(&mut self, value: u64) -> Result<(), Error> {
        self.0.raise(value)?;
        Err(Error::Device)
    }

    fn highest(&self) -> u64 {
        self.0.highest()
    }
}

/// The caller is told, and the next boot finds that there is nothing left to do.
fn a_raise_can_fail_after_it_was_stored(code: Code) {
    for config in configs() {
        let setup = Setup::new(code, &config, [Ok(5), Ok(7)]);
        let system = &setup.system;
        let mut machine = Machine::new(&config, 1, Unstable::Varying);
        system.load(&mut machine, setup.old.data());
        for error in [Some(Error::Device), None, None] {
            let mut counter = Unsure(machine.counter().clone());
            let (devices, buffer) = (&mut machine.devices(), &mut system.buffer());
            let start = code
                .boot_with_counter(
                    devices,
                    config.slots(),
                    &system.anchors,
                    &mut counter,
                    buffer,
                )
                .unwrap();
            assert_eq!(system.offset(&start), setup.old.start());
            assert_eq!(start.counter_error(), error);
            let counter = machine.counter().sim();
            assert_eq!((counter.inspect(), counter.raises()), (5, 1));
        }
    }
}

/// An image that was there from the factory runs, and can be replaced by one that the
/// counter can store.
fn a_counter_that_is_too_high_is_never_stored(code: Code) {
    for config in configs() {
        let setup = Setup::new(code, &config, [Ok(9), Ok(8)]);
        let mut machine = Machine::new(&config, 1, Unstable::Varying);
        setup.system.load(&mut machine, setup.old.data());
        let counter = machine.counter().sim().clone();
        counter.load(2);
        counter.set_highest(8);
        for _ in 0..2 {
            let start = boot(&setup, &mut machine).0.unwrap();
            assert_eq!(start.counter_error(), Some(Error::Device));
            assert_eq!((counter.inspect(), counter.raises()), (2, 0));
        }
        setup.request(&mut machine);
        assert_eq!(setup.system.boot(&mut machine), Ok(setup.new.start()));
        setup.system.confirm(&mut machine).unwrap();
        let start = boot(&setup, &mut machine).0.unwrap();
        assert_eq!(start.counter_error(), None);
        assert_eq!((counter.inspect(), counter.raises()), (8, 1));
    }
}

/// Any one call to the flash fails, in a boot that would raise the counter. It is then not
/// known whether the marks are settled, or what is in the primary slot.
fn a_device_that_fails_does_not_raise_the_counter(code: Code) {
    for config in configs() {
        let mut setup = Setup::new(code, &config, [Ok(5), Ok(7)]);
        let confirmed = || {
            let mut machine = setup.requested();
            machine.counter().sim().load(5);
            setup.system.boot(&mut machine).unwrap();
            setup.system.confirm(&mut machine).unwrap();
            machine
        };
        let count = boot(&setup, &mut confirmed()).1.len();
        assert_eq!(confirmed().counter().sim().inspect(), 5);
        let mut failures = 0;
        for index in 0..count {
            let mut machine = confirmed();
            let (system, buffer) = (&setup.system, &mut setup.system.buffer());
            let fault = Some((index, Error::Device));
            let (start, calls) = machine.record_boot(code, &system.anchors, buffer, fault);
            let has_failed = (calls.iter()).any(|(_, result)| *result == Err(Error::Device));
            failures += u32::from(has_failed);
            let value = machine.counter().sim().inspect();
            assert_eq!(
                value,
                if has_failed { 5 } else { 7 },
                "call {index}: {config}"
            );
            assert!(start.is_ok() || has_failed);
            // The next boot makes up for it.
            boot(&setup, &mut machine).0.unwrap();
            assert_eq!(
                machine.counter().sim().inspect(),
                7,
                "call {index}: {config}"
            );
        }
        // The rest are those to the counter.
        assert_eq!(failures as usize, count - 3, "{config}");
        setup.system.anchors.clear();
    }
}

/// The attack that works with only a comparison. Someone who can write to the upgrade slot
/// puts back all that it had while the current image was being tested.
fn forged_marks_cannot_start_an_older_image(code: Code) {
    for config in configs() {
        let setup = Setup::new(code, &config, [Ok(1), Ok(2)]);
        let boot = |machine: &mut Machine| {
            let start = setup.system.boot(machine);
            assert!(setup.is_started(machine, start, &setup.new), "{config}");
        };
        let mut machine = setup.requested();
        boot(&mut machine);

        // Keep what is in each unit, unless that is erased.
        let slot = config.slots().upgrade();
        let unit = config.devices()[slot.device()].write_size();
        let kept: Vec<_> = (0..slot.size())
            .step_by(unit as usize)
            .map(|at| (at, machine.inspect(slot, at, unit).ok()))
            .collect();

        setup.system.confirm(&mut machine).unwrap();
        boot(&mut machine);
        assert_eq!(machine.counter().sim().inspect(), 2);
        setup.system.clean_up(&mut machine).unwrap();
        boot(&mut machine);

        // The marks ask for a revert without a counter, or this would test nothing.
        for is_allowed in [false, true] {
            for (at, data) in &kept {
                match data {
                    Some(data) => machine.load_bytes(slot, *at, data),
                    None => machine.load_erased(slot, *at..at + unit),
                }
            }
            if is_allowed {
                machine.counter().sim().load(1);
                let start = setup.system.boot(&mut machine);
                assert!(setup.is_started(&machine, start, &setup.old), "{config}");
            } else {
                boot(&mut machine);
                boot(&mut machine);
            }
        }
    }
}

/// This is a limit of this level, which `docs/security.md` has. The counter is only raised
/// by the boot after an image was confirmed.
fn until_the_next_boot_an_older_image_is_allowed(code: Code) {
    for config in configs() {
        for has_booted in [false, true] {
            let setup = Setup::new(code, &config, [Ok(1), Ok(2)]);
            let mut machine = setup.requested();
            machine.counter().sim().load(1);
            setup.system.boot(&mut machine).unwrap();
            setup.system.confirm(&mut machine).unwrap();
            if has_booted {
                setup.system.boot(&mut machine).unwrap();
            }
            setup
                .system
                .upgrade(&mut machine, setup.old.data())
                .unwrap();
            let start = setup.system.boot(&mut machine);
            let expected = if has_booted { &setup.new } else { &setup.old };
            assert!(setup.is_started(&machine, start, expected), "{config}");
        }
    }
}
