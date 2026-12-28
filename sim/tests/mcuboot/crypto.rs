// SPDX-License-Identifier: Apache-2.0

//! What the C does if PSA fails, including while it checks a signature. The Rust
//! cannot fail in this way.
//!
//! `sim` also counts the keys that are left after each call, checks that nothing
//! is written once PSA has failed, and that there is nothing to start if a boot
//! fails.

use sim::internals::AnchorInC;
use sim::{CCode, Config, CryptoFailure, Machine, with_crypto_failure};
use simflash::Unstable;
use suitboot::flash::Error;

use crate::image::Key;
use crate::system::configs;
use crate::upgrades::Setup;

/// Making a trust anchor imports the key, and destroys it again.
#[test]
fn a_failure_does_not_give_a_trust_anchor() {
    let spki = Key::new(1).spki();
    let anchor = || AnchorInC::from_spki(&spki).map(|anchor| anchor.is_some());
    assert_eq!(anchor(), Ok(true));
    let mut kinds = [0; 2];
    for kind in CryptoFailure::ALL {
        for number in 0.. {
            let Some(result) = with_crypto_failure(number, kind, anchor) else {
                break;
            };
            // PSA says the same about a point that is not on the curve. That is
            // only so for the first call, which is the import.
            let is_invalid = kind == CryptoFailure::Refused && number == 0;
            let expected = if is_invalid {
                Ok(false)
            } else {
                Err(Error::Crypto)
            };
            assert_eq!(result, expected, "{kind:?}, call {number}");
            kinds[usize::from(is_invalid)] += 1;
        }
    }
    assert_eq!(kinds[1], 1);
    // The import, the destroy, and the hash.
    assert!(kinds[0] >= 3 * 3);
}

/// A machine with only this image. Memory that needs no erase can start with
/// anything in it. If that looks like the start of a mark, PSA is also needed to
/// see that it is not one, so this cleans up.
fn loaded(setup: &Setup, config: &Config, image: &[u8]) -> Machine {
    let mut machine = Machine::new(config, 1, Unstable::Varying);
    setup.system.clean_up(&mut machine).unwrap();
    setup.system.load(&mut machine, image);
    machine
}

/// If a call fails while the only image is checked, it is not started, and that
/// is not taken as something being wrong with it.
#[test]
fn an_image_is_not_started_if_its_check_failed() {
    for config in configs() {
        let setup = Setup::new(&CCode, &config);
        let mut machine = loaded(&setup, &config, setup.old.data());
        for kind in CryptoFailure::ALL {
            let mut calls = 0;
            while let Some(result) = with_crypto_failure(calls, kind, || setup.boot(&mut machine)) {
                assert_eq!(
                    result,
                    Err(Error::Crypto),
                    "{kind:?}, call {calls}: {config}"
                );
                calls += 1;
            }
            // At least the hash of the content, the import, the verification
            // and the destroy.
            assert!(calls >= 3 + 3);
            assert_eq!(setup.boot(&mut machine), Ok(false));
        }
    }
}

/// How many calls to PSA there are in a boot.
fn count_calls(setup: &Setup, machine: impl Fn() -> Machine) -> usize {
    let fails = |number: &usize| {
        let mut machine = machine();
        let boot = || setup.boot(&mut machine);
        with_crypto_failure(*number, CryptoFailure::Once, boot).is_some()
    };
    (0..).take_while(fails).count()
}

/// The same with an upgrade. The request is not given up, and the next boot
/// goes on with it.
fn a_failure_does_not_end_the_request(index: usize) {
    let config = &configs()[index];
    let setup = Setup::new(&CCode, config);
    let requested = || {
        let mut machine = Machine::new(config, 1, Unstable::Varying);
        setup.requested(&mut machine);
        machine
    };
    // The new image is checked at the end in the same way as without an
    // upgrade. By then, it counts as tested.
    let last_check = count_calls(&setup, || loaded(&setup, config, setup.new.data()));
    let total = count_calls(&setup, requested);
    assert!(total > 2 * last_check);
    for kind in CryptoFailure::ALL {
        let (mut started, mut nothing) = (0, 0);
        for number in 0..total {
            let mut machine = requested();
            let boot = || setup.boot(&mut machine);
            let result = with_crypto_failure(number, kind, boot).unwrap();
            let what =
                format!("{kind:?}, call {number} of {total}, {last_check}, {result:?}: {config}");
            let is_last = number + last_check >= total;
            match result {
                // This is whichever image is there and passed all of the
                // checks after the failure.
                Ok(_) => {
                    assert!(!is_last && kind != CryptoFailure::FromThenOn, "{what}");
                    started += 1;
                }
                Err(Error::Crypto) => nothing += 1,
                // A swap did not finish, so there is only part of an image.
                // PSA is not needed to see that.
                Err(Error::NotAuthenticated | Error::ImageBounds) if !is_last => {
                    nothing += 1;
                }
                Err(error) => panic!("{error:?}: {what}"),
            }
            // If the new image was not started, it still is. If it was
            // installed, that may already count as tested.
            let again = setup.boot(&mut machine);
            match result {
                Ok(false) => assert_eq!(again, Ok(true), "{what}"),
                _ if is_last => assert_eq!(again, Ok(false), "{what}"),
                _ => assert!(again.is_ok(), "{again:?}: {what}"),
            }
        }
        assert!(nothing > 0);
        assert_eq!(started > 0, kind != CryptoFailure::FromThenOn);
    }
}

mod each_config {
    #[test]
    fn config_0() {
        super::a_failure_does_not_end_the_request(0);
    }

    #[test]
    fn config_1() {
        super::a_failure_does_not_end_the_request(1);
    }

    #[test]
    fn config_2() {
        super::a_failure_does_not_end_the_request(2);
    }

    #[test]
    fn config_3() {
        super::a_failure_does_not_end_the_request(3);
    }

    #[test]
    fn config_4() {
        super::a_failure_does_not_end_the_request(4);
    }
}
