// SPDX-License-Identifier: Apache-2.0

//! That both stubs are built and called, and that both implementations reject
//! the same slots.

use sim::{CCode, Config, Implementation, Machine, RustCode, Slots};
use simflash::{Params, Unstable};
use suitboot::flash::Error;
use suitboot::layout::Slot;
use suitboot::swap::Direction;

const BOTH: [&dyn Implementation; 2] = [&RustCode, &CCode];

fn machine(config: &Config) -> Machine {
    Machine::new(config, 1, Unstable::Varying)
}

#[test]
fn stubs_are_not_implemented() {
    for config in Config::all() {
        for implementation in BOTH {
            for operation in [
                Implementation::boot,
                Implementation::request,
                Implementation::confirm,
                Implementation::clean_up,
            ] {
                let mut machine = machine(&config);
                let result = machine.run(None, |machine| {
                    operation(implementation, &mut machine.devices(), config.slots())
                });
                let name = implementation.name();
                assert_eq!(result, Ok(Err(Error::NotImplemented)), "{name}: {config}");
                assert_eq!(machine.board().points(), 0);
            }
        }
    }
}

/// The table and the swap are not in C yet.
#[test]
fn c_has_no_swap() {
    let config = Config::tiny_sectored();
    let mut machine = machine(&config);
    let slots = config.slots();
    let buffer = &mut [0; 32];
    let mut devices = machine.devices();
    let error = Error::NotImplemented;
    assert_eq!(CCode.minimum_buffer(&mut devices, slots), Err(error));
    let result = CCode.write_table(&mut devices, slots, 1, 1, buffer);
    assert_eq!(result, Err(error));
    let result = CCode.check_table(&mut devices, slots, buffer);
    assert_eq!(result, Err(error));
    for direction in [Direction::Install, Direction::Revert] {
        let result = CCode.swap(&mut devices, slots, direction, buffer);
        assert_eq!(result, Err(error));
    }
}

/// Check that both implementations reject the slots, for the same reason.
fn assert_rejected(config: &Config, expected: Error) {
    for implementation in BOTH {
        let name = implementation.name();
        let mut machine = machine(config);
        let result = implementation.trailers(&mut machine.devices(), config.slots());
        assert_eq!(result, Err(expected), "{name}: {config}");
        let result = implementation.boot(&mut machine.devices(), config.slots());
        assert_eq!(result, Err(expected), "{name}: {config}");
    }
}

#[test]
fn rejects_bad_slots() {
    let good = Slot::new(0, 0, 128);
    for (slot, expected) in [
        (Slot::new(2, 0, 128), Error::UnknownDevice),
        (Slot::new(usize::MAX, 0, 128), Error::UnknownDevice),
        (Slot::new(1, 0, 0), Error::SlotAlignment),
        (Slot::new(1, 32, 128), Error::SlotAlignment),
        (Slot::new(1, 64, 96), Error::SlotAlignment),
        (Slot::new(1, 192, 128), Error::SlotBounds),
        (Slot::new(1, 256, 64), Error::SlotBounds),
        (Slot::new(1, 320, 64), Error::SlotBounds),
        // The end does not fit in 32 bits.
        (Slot::new(1, 0xffff_ffc0, 128), Error::SlotBounds),
        (Slot::new(1, 64, 0xffff_ffc0), Error::SlotBounds),
        (Slot::new(0, 0, 128), Error::SlotOverlap),
        (Slot::new(0, 64, 128), Error::SlotOverlap),
        (Slot::new(0, 64, 64), Error::SlotOverlap),
    ] {
        let params = Params::new(256, 64, 8).unwrap();
        let devices = vec![params.clone(), params];
        for slots in [Slots::new(good, slot), Slots::new(slot, good)] {
            assert_rejected(&Config::new("bad slots", devices.clone(), slots), expected);
        }
    }
}

#[test]
fn rejects_different_erase_sizes() {
    assert_rejected(&Config::mismatched(), Error::EraseSizeMismatch);
}
