// SPDX-License-Identifier: Apache-2.0

//! That both implementations do the same if a read fails.

use sim::{CCode, Machine, RustCode, record};
use simflash::Unstable;
use suitboot::flash::Error;

use crate::check::system;
use crate::image::{Key, body, swap_image};
use crate::sectored;
use crate::system::Code;

/// Boot with a fault in each of the calls to the flash, and compare the results, the
/// calls, and what is in the slot after it.
fn compare(has_upgrade: bool, step: usize) {
    let key = Key::new(1);
    let (old, new) = (
        swap_image(&body(1, 45), &key),
        swap_image(&body(2, 50), &key),
    );
    let system = system(sectored());
    let boot = |code: Code, fault| {
        let mut machine = Machine::new(&system.config, 1, Unstable::Varying);
        system.load(&mut machine, &old);
        if has_upgrade {
            system.upgrade(&mut machine, &new).unwrap();
        }
        let (result, calls) = record(machine.devices(), fault, |devices| {
            system.boot_on(code, devices)
        });
        (result, calls, system.has(&machine, &new))
    };
    for error in [Error::Ecc, Error::Device, Error::PowerLoss] {
        let mut refused = 0;
        for number in (0..).step_by(step) {
            let fault = Some((number, error));
            let in_rust = boot(&RustCode, fault);
            let in_c = boot(&CCode, fault);
            assert_eq!(in_rust.0, in_c.0, "{error:?} in call {number}");
            assert!(
                in_rust == in_c,
                "{error:?} in call {number}: the calls differ"
            );
            if in_rust.1.len() <= number {
                break;
            }
            refused += usize::from(in_rust.0.is_err());
        }
        assert!(refused > 0);
    }
}

#[test]
fn a_fault_in_a_check_is_handled_in_the_same_way() {
    compare(false, 1);
}

#[test]
fn a_fault_in_an_upgrade_is_handled_in_the_same_way() {
    // There are many more calls in these, and each boot checks several signatures.
    compare(true, 3);
}
