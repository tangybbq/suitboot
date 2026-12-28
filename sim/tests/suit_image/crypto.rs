// SPDX-License-Identifier: Apache-2.0

//! What the C does if PSA fails while it checks an envelope. The Rust cannot fail in
//! this way.
//!
//! `sim` also counts the keys that are left after each call, checks that nothing is
//! written once PSA has failed, and that there is nothing to start if a boot fails.

use sim::internals::AnchorInC;
use sim::{CCode, CryptoFailure, Machine, with_crypto_failure};
use simflash::Unstable;
use suitboot::flash::Error;

use crate::check::system_on;
use crate::image::{HEADER, Key, body, swap_image};
use crate::{configs, sectored};

/// Making a trust anchor imports the key, destroys it again, and hashes it.
#[test]
fn a_failure_does_not_give_a_trust_anchor() {
    let from = Key::new(1).anchor();
    let anchor = || AnchorInC::new(&from).map(|anchor| anchor.is_some());
    assert_eq!(anchor(), Ok(true));
    for kind in CryptoFailure::ALL {
        let mut calls = 0;
        while let Some(result) = with_crypto_failure(calls, kind, anchor) {
            // PSA says the same about a point that is not on the curve. That is only
            // so for the first call, which is the import.
            let expected = if kind == CryptoFailure::Refused && calls == 0 {
                Ok(false)
            } else {
                Err(Error::Crypto)
            };
            assert_eq!(result, expected, "{kind:?}, call {calls}");
            calls += 1;
        }
        assert!(calls >= 2 + 3);
    }
}

/// If a call fails while the only image is checked, it is not started, and that is not
/// taken as something being wrong with it.
#[test]
fn an_image_is_not_started_if_its_check_failed() {
    let image = swap_image(&body(1, 45), &Key::new(1));
    for config in configs() {
        let system = system_on(&CCode, config);
        let mut machine = Machine::new(&system.config, 1, Unstable::Varying);
        // Memory that needs no erase can start with what looks like a mark.
        system.clean_up(&mut machine).unwrap();
        system.load(&mut machine, &image);
        for kind in CryptoFailure::ALL {
            let mut calls = 0;
            while let Some(result) = with_crypto_failure(calls, kind, || system.boot(&mut machine))
            {
                let what = format!("{kind:?}, call {calls}: {}", system.config);
                assert_eq!(result, Err(Error::Crypto), "{what}");
                calls += 1;
            }
            // The import, the verification and the destroy, and then the hashes of what
            // is signed, of the manifest and of the body.
            assert!(calls >= 3 + 3 * 3, "only {calls} calls");
            assert_eq!(system.boot(&mut machine), Ok(HEADER));
        }
    }
}

/// The same with an upgrade. Whatever starts is one of the images, and the request is
/// not given up.
#[test]
fn a_failure_does_not_end_the_request() {
    let key = Key::new(1);
    let (old, new) = (
        swap_image(&body(1, 45), &key),
        swap_image(&body(2, 50), &key),
    );
    let system = system_on(&CCode, sectored());
    for kind in CryptoFailure::ALL {
        for number in 0.. {
            let mut machine = Machine::new(&system.config, 1, Unstable::Varying);
            system.load(&mut machine, &old);
            system.upgrade(&mut machine, &new).unwrap();
            let boot = || system.boot(&mut machine);
            let Some(result) = with_crypto_failure(number, kind, boot) else {
                assert!(number > 0);
                break;
            };
            let what = format!("{kind:?}, call {number}: {result:?}");
            let was_installed = system.has(&machine, &new);
            if result.is_ok() {
                assert!(was_installed || system.has(&machine, &old), "{what}");
            }
            // If the new image is there already, that may count as its test.
            assert_eq!(system.boot(&mut machine), Ok(HEADER), "{what}");
            let is_installed = system.has(&machine, &new);
            assert!(was_installed || is_installed, "{what}");
            assert!(is_installed || system.has(&machine, &old), "{what}");
        }
    }
}
