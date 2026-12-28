// SPDX-License-Identifier: Apache-2.0

//! The unit tests of signatures in Rust, on the C, and what that does if PSA
//! fails. Only the front end for SUIT uses raw signatures, but the C is the same.

use sim::internals::AnchorInC;
use sim::{CryptoFailure, with_crypto_failure};
use suitboot::digest::Digest;
use suitboot::flash::Error;

#[path = "../../../suitboot/src/signature/tests/cases.rs"]
mod cases;

use cases::{DIGEST, hostile_raw, sign, spki};

fn read_key(spki: &[u8]) -> AnchorInC {
    AnchorInC::from_spki(spki).unwrap().unwrap()
}

fn verifies(key: &AnchorInC, digest: &Digest, signature: &[u8], is_raw: bool) -> bool {
    key.verifies(digest, signature, is_raw).unwrap()
}

/// If PSA fails at any point, it is not known whether the signature is good. The
/// result is the same for a bad one.
#[test]
fn a_failure_says_nothing_about_a_signature() {
    let key = read_key(&spki(1));
    let [raw, der] = sign(1);
    let [bad_raw, bad_der] = sign(2);
    for (signature, is_raw) in [(raw, true), (bad_raw, true), (der, false), (bad_der, false)] {
        for kind in CryptoFailure::ALL {
            let verify = || key.verifies(&DIGEST, &signature, is_raw);
            let mut calls = 0;
            while let Some(result) = with_crypto_failure(calls, kind, verify) {
                assert_eq!(result, Err(Error::Crypto), "{kind:?}, call {calls}");
                calls += 1;
            }
            // The import, the verification and the destroy.
            assert_eq!(calls, 3);
        }
    }
}

/// PSA never sees a signature that is refused for what it is. Its error could
/// otherwise look like a failure.
#[test]
fn psa_is_not_given_a_hostile_signature() {
    let key = read_key(&spki(1));
    let [raw, _] = sign(1);
    let hostile = hostile_raw().into_iter().map(|signature| (signature, true));
    for (signature, is_raw) in hostile.chain([(raw, false)]) {
        let verify = || key.verifies(&DIGEST, &signature, is_raw);
        let failed = with_crypto_failure(0, CryptoFailure::Once, verify);
        assert_eq!(failed, None, "PSA was called for {signature:02x?}");
        assert_eq!(verify(), Ok(false));
    }
}
