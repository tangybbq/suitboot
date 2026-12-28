// SPDX-License-Identifier: Apache-2.0

//! What is installed, and what is refused.

use sim::{Call, Calls, Config, Machine, RustCode, internals};
use simflash::Unstable;
use suitboot::flash::Error;

use crate::setup::{Counter, Setup, configs, listed};
use crate::system::Code;

upgrade_on_both! {
    a_refusal_is_like_that_of_a_bad_signature,
    an_old_image_that_cannot_be_started_is_replaced,
    a_counter_that_is_wrong_refuses_the_install,
    a_counter_that_cannot_be_read_now_changes_nothing,
    forged_marks_can_start_an_older_image,
}

/// The first is that of an image without a counter. The others include some that only
/// differ in the upper half, or where the lower half says the opposite.
const COUNTERS: [u64; 8] = [
    0,
    1,
    2,
    u32::MAX as u64,
    1 << 32,
    (1 << 32) + 1,
    2 << 32,
    u64::MAX,
];

/// Every pair of these, with the same calls to the flash in both languages.
#[test]
fn only_a_higher_counter_is_installed() {
    for config in configs() {
        for old in COUNTERS {
            for new in COUNTERS {
                let what = format!("{old:#x} to {new:#x}: {config}");
                let setup = Setup::new(&RustCode, &config, [Ok(old), Ok(new)]);
                let (machine, start) = setup.system.boot_both(true, || setup.requested());
                let expected = if new > old { &setup.new } else { &setup.old };
                assert!(setup.is_started(&machine, start, expected), "{what}");
            }
        }
    }
}

/// C can be given a check without any numbers, which Rust cannot.
#[test]
fn a_check_without_numbers_is_refused_in_c() {
    let result = internals::check_without_numbers();
    assert_eq!(result, Err(Error::CommandRefused));
}

/// Boot, and give what was started and every change to the flash.
fn changes(setup: &Setup, machine: &mut Machine) -> (Result<u32, Error>, Calls) {
    let mut found = None;
    let result = machine.run(None, |machine| {
        let (system, buffer) = (&setup.system, &mut setup.system.buffer());
        let (start, calls) = machine.record_boot(system.code, &system.anchors, buffer, None);
        found = Some((start.map(|start| system.offset(&start)), calls));
        Ok(())
    });
    assert_eq!(result, Ok(Ok(())));
    let (start, mut calls) = found.unwrap();
    calls.retain(|(call, _)| matches!(call, Call::Write(..) | Call::Erase(..)));
    (start, calls)
}

/// The request is over, neither image changed, and the next request can be for a good
/// image.
fn check_refused(setup: &mut Setup, machine: &mut Machine, what: &str) {
    let config = &setup.system.config;
    let slot = config.slots().upgrade();
    machine.check_image(slot, 0, &setup.new).unwrap();
    let (start, calls) = changes(setup, machine);
    assert!(setup.is_started(machine, start, &setup.old), "{what}");
    assert_eq!(calls, [], "{what}");

    setup.system.anchors = vec![listed(&setup.old, Ok(7)), listed(&setup.new, Ok(8))];
    setup.system.upgrade(machine, setup.new.data()).unwrap();
    let start = setup.system.boot(machine);
    assert!(setup.is_started(machine, start, &setup.new), "{what}");
}

/// Refuse an install, and check that nothing is written that is not also written if the
/// new image has a bad signature. That is only to end the request.
fn check_like_a_bad_signature(code: Code, config: &Config, counters: [Counter; 2]) {
    let what = format!("{counters:?}: {config}");
    let mut setup = Setup::new(code, config, counters);
    let mut machine = setup.requested();
    let early = setup.system.clean_up(&mut machine);
    assert_eq!(early, Err(Error::UpgradeInProgress));
    let (start, calls) = changes(&setup, &mut machine);
    assert!(setup.is_started(&machine, start, &setup.old), "{what}");

    let mut unsigned = Setup::new(code, config, [Ok(1), Ok(2)]);
    unsigned.system.anchors.pop();
    let (start, expected) = changes(&unsigned, &mut unsigned.requested());
    assert_eq!(start, Ok(setup.old.start()));
    assert!(!expected.is_empty());
    assert_eq!(calls, expected, "{what}");
    check_refused(&mut setup, &mut machine, &what);
}

fn a_refusal_is_like_that_of_a_bad_signature(code: Code) {
    for config in configs() {
        for counters in [[5, 4], [5, 5], [0, 0], [1, 0]] {
            check_like_a_bad_signature(code, &config, counters.map(Ok));
        }
    }
}

/// There is nothing to compare with, and a new image may be the only way to repair the
/// device.
fn an_old_image_that_cannot_be_started_is_replaced(code: Code) {
    for config in configs() {
        for is_listed in [false, true] {
            let mut setup = Setup::new(code, &config, [Ok(5), Ok(1)]);
            let mut machine = setup.requested();
            if is_listed {
                machine.corrupt(config.slots().primary(), 3, 1);
            } else {
                setup.system.anchors.remove(0);
            }
            for _ in 0..2 {
                let start = setup.system.boot(&mut machine);
                assert!(setup.is_started(&machine, start, &setup.new), "{config}");
            }
        }
    }
}

/// Flash gave something else than when the image was authenticated. If it is the old one,
/// that could still be started, so it must not be replaced.
fn a_counter_that_is_wrong_refuses_the_install(code: Code) {
    for config in configs() {
        for error in [Error::NotAuthenticated, Error::ImageBounds] {
            for counters in [[Err(error), Ok(9)], [Ok(1), Err(error)]] {
                check_like_a_bad_signature(code, &config, counters);
            }
        }
    }
}

/// The device or the crypto library fails, which says nothing about the images. The old
/// one is started, and the next boot can go on with the request.
fn a_counter_that_cannot_be_read_now_changes_nothing(code: Code) {
    for config in configs() {
        for error in [Error::Device, Error::Crypto, Error::PowerLoss] {
            for counters in [[Err(error), Ok(9)], [Ok(1), Err(error)]] {
                let what = format!("{counters:?}: {config}");
                let mut setup = Setup::new(code, &config, counters);
                let mut machine = setup.requested();
                let (start, calls) = changes(&setup, &mut machine);
                if error == Error::PowerLoss {
                    assert_eq!(start, Err(error), "{what}");
                } else {
                    assert!(setup.is_started(&machine, start, &setup.old), "{what}");
                }
                assert_eq!(calls, [], "{what}");

                setup.system.anchors = Setup::new(code, &config, [Ok(1), Ok(9)]).system.anchors;
                let start = setup.system.boot(&mut machine);
                assert!(setup.is_started(&machine, start, &setup.new), "{what}");
            }
        }
    }
}

/// This is a limit of this level, which `docs/security.md` has. It is here so that a change
/// to it is noticed, and not because it is wanted.
///
/// Someone who can write to the upgrade slot puts back all that it had while the current
/// image was being tested. That is the older image with the marks of an upgrade that was
/// not confirmed, so it is reverted. A revert is not compared.
fn forged_marks_can_start_an_older_image(code: Code) {
    for config in configs() {
        let setup = Setup::new(code, &config, [Ok(1), Ok(2)]);
        let boot = |machine: &mut Machine, expected| {
            let start = setup.system.boot(machine);
            assert!(setup.is_started(machine, start, expected), "{config}");
        };
        let mut machine = setup.requested();
        boot(&mut machine, &setup.new);

        // Keep what is in each unit, unless that is erased.
        let slot = config.slots().upgrade();
        let unit = config.devices()[slot.device()].write_size();
        let kept: Vec<_> = (0..slot.size())
            .step_by(unit as usize)
            .map(|at| (at, machine.inspect(slot, at, unit).ok()))
            .collect();

        setup.system.confirm(&mut machine).unwrap();
        boot(&mut machine, &setup.new);
        setup.system.clean_up(&mut machine).unwrap();
        boot(&mut machine, &setup.new);

        // An ordinary request for the older image is refused.
        let mut honest = Machine::new(&config, 1, Unstable::Varying);
        setup.system.load(&mut honest, setup.new.data());
        setup.system.upgrade(&mut honest, setup.old.data()).unwrap();
        boot(&mut honest, &setup.new);

        for (at, data) in kept {
            match data {
                Some(data) => machine.load_bytes(slot, at, &data),
                None => machine.load_erased(slot, at..at + unit),
            }
        }
        boot(&mut machine, &setup.old);
        boot(&mut machine, &setup.old);
    }
}
