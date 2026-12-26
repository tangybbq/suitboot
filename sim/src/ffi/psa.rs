// SPDX-License-Identifier: Apache-2.0

//! What is between the C implementation and the PSA Crypto API.
//!
//! `build.rs` renames the hash calls in the C, so that they come here instead
//! of to PSA. This passes them on. It also checks that every operation is
//! closed, as leaking one can use up a resource of the hardware, and it can
//! make a call fail.
//!
//! All of the state is per thread, as each test has its own.

use std::cell::RefCell;
use std::ffi::c_void;
use std::sync::Once;

/// `psa_status_t`.
type Status = i32;

const SUCCESS: Status = 0;
const ERROR_HARDWARE_FAILURE: Status = -147;

// The operations are only passed on, so there is no need to know their type.
unsafe extern "C" {
    fn psa_crypto_init() -> Status;
    fn psa_hash_setup(operation: *mut c_void, algorithm: u32) -> Status;
    fn psa_hash_update(operation: *mut c_void, data: *const u8, len: usize) -> Status;
    fn psa_hash_finish(
        operation: *mut c_void,
        hash: *mut u8,
        size: usize,
        len: *mut usize,
    ) -> Status;
    fn psa_hash_abort(operation: *mut c_void) -> Status;
}

/// Initialize PSA, which has to come before any use of the C. Only the first
/// call does anything.
pub fn init() {
    static INIT: Once = Once::new();
    INIT.call_once(|| {
        // SAFETY: this has no requirements.
        let status = unsafe { psa_crypto_init() };
        assert_eq!(status, SUCCESS, "psa_crypto_init() failed");
    });
}

/// An operation that has to be closed.
struct Operation {
    address: usize,
    /// Whether a call failed, so that it can only be aborted.
    failed: bool,
}

struct State {
    open: Vec<Operation>,
    /// How many more calls succeed, if one is to fail.
    until_failure: Option<usize>,
    /// Whether that call has failed.
    has_failed: bool,
    /// The first mistake that C made.
    fault: Option<String>,
}

impl State {
    fn fault(&mut self, problem: &str) {
        self.fault.get_or_insert_with(|| problem.to_owned());
    }

    /// Whether this call is the one to fail.
    fn is_failure(&mut self) -> bool {
        match self.until_failure {
            Some(0) => {
                self.until_failure = None;
                self.has_failed = true;
                true
            }
            Some(count) => {
                self.until_failure = Some(count - 1);
                false
            }
            None => false,
        }
    }

    fn find(&mut self, address: usize) -> Option<&mut Operation> {
        self.open.iter_mut().find(|open| open.address == address)
    }

    /// Do a call that uses an operation.
    fn use_open(&mut self, address: usize, call: impl FnOnce() -> Status) -> Status {
        match self.find(address) {
            Some(open) if open.failed => self.fault("used a hash operation after it failed"),
            Some(_) => {}
            None => self.fault("used a hash operation that is not open"),
        }
        let status = if self.is_failure() {
            ERROR_HARDWARE_FAILURE
        } else {
            call()
        };
        if status != SUCCESS
            && let Some(open) = self.find(address)
        {
            open.failed = true;
        }
        status
    }

    fn close(&mut self, address: usize) {
        self.open.retain(|open| open.address != address);
    }
}

thread_local! {
    static STATE: RefCell<State> = const {
        RefCell::new(State { open: Vec::new(), until_failure: None, has_failed: false, fault: None })
    };
}

// What the C calls instead of PSA. None of them panics.
//
// SAFETY: C passes what the function of PSA with the same name needs.

#[unsafe(no_mangle)]
unsafe extern "C" fn sim_psa_hash_setup(operation: *mut c_void, algorithm: u32) -> Status {
    STATE.with_borrow_mut(|state| {
        let address = operation.addr();
        if state.find(address).is_some() {
            state.fault("set up a hash operation that is already open");
        }
        if state.is_failure() {
            return ERROR_HARDWARE_FAILURE;
        }
        let status = unsafe { psa_hash_setup(operation, algorithm) };
        if status == SUCCESS {
            state.open.push(Operation {
                address,
                failed: false,
            });
        }
        status
    })
}

#[unsafe(no_mangle)]
unsafe extern "C" fn sim_psa_hash_update(
    operation: *mut c_void,
    data: *const u8,
    len: usize,
) -> Status {
    STATE.with_borrow_mut(|state| {
        state.use_open(operation.addr(), || unsafe {
            psa_hash_update(operation, data, len)
        })
    })
}

#[unsafe(no_mangle)]
unsafe extern "C" fn sim_psa_hash_finish(
    operation: *mut c_void,
    hash: *mut u8,
    size: usize,
    len: *mut usize,
) -> Status {
    STATE.with_borrow_mut(|state| {
        let status = state.use_open(operation.addr(), || unsafe {
            psa_hash_finish(operation, hash, size, len)
        });
        if status == SUCCESS {
            state.close(operation.addr());
        }
        status
    })
}

/// This never fails when asked to, as nothing could be done about it.
#[unsafe(no_mangle)]
unsafe extern "C" fn sim_psa_hash_abort(operation: *mut c_void) -> Status {
    STATE.with_borrow_mut(|state| state.close(operation.addr()));
    unsafe { psa_hash_abort(operation) }
}

/// Check what C did with hash operations, once it has returned.
///
/// # Panics
///
/// If it left one open, or used one wrongly.
pub fn check_operations() {
    let (open, fault) =
        STATE.with_borrow_mut(|state| (std::mem::take(&mut state.open), state.fault.take()));
    if let Some(fault) = fault {
        panic!("C {fault}");
    }
    assert!(
        open.is_empty(),
        "C left {} hash operations open",
        open.len()
    );
}

/// Whether C should have stopped, as a call failed because it was asked to.
pub fn has_failed() -> bool {
    STATE.with_borrow(|state| state.has_failed)
}

/// Run `call`, in which one hash call that C makes fails: the one after
/// `number` others. An abort does not count. The result is `None` if there were
/// not that many.
pub fn with_hash_failure<R>(number: usize, call: impl FnOnce() -> R) -> Option<R> {
    STATE.with_borrow_mut(|state| state.until_failure = Some(number));
    let result = call();
    let failed = STATE.with_borrow_mut(|state| {
        state.until_failure = None;
        std::mem::take(&mut state.has_failed)
    });
    failed.then_some(result)
}

/// The configuration of TF-PSA-Crypto, on its own.
#[cfg(test)]
mod tests {
    use std::thread;

    use super::*;

    const ERROR_INVALID_ARGUMENT: Status = -135;
    const ERROR_INSUFFICIENT_ENTROPY: Status = -148;
    const ERROR_INVALID_SIGNATURE: Status = -149;

    unsafe extern "C" {
        fn psa_generate_random(output: *mut u8, size: usize) -> Status;
        fn sim_verify_p256(
            key: *const u8,
            key_len: usize,
            digest: *const u8,
            digest_len: usize,
            signature: *const u8,
            signature_len: usize,
        ) -> Status;
    }

    /// The metadata of docs/suit/samples/02-ecdsa-p256.
    const DIGEST: &str = "40c6e4179809b2e7c03cd6000c8dbc64a06e3423f1dca318239ab58169a12aea";
    /// In DER, this has a zero byte before each half.
    const SIGNATURE: &str = "77c993fc4f21de76742053767d8076a9a3f55ff81c14b73c69dc0b5321be0afc\
                             8d19a74a83a60e3fb4d5fa56749720b1be13f3b469426a6d14108f93fe96bcab";
    /// The end of the key in docs/suit/samples/03-ecdsa-p256-pubkey, after the
    /// rest of the SPKI structure.
    const KEY: &str = "042acb403ce8feed5ba44995a1a91daee8dbbe1937cd14fb2f245737e5953988d9\
                       94b9d65aebd7cdd5308ad6fe48b24a6a810ee5f07d8b6834cc3a6afc538efac1";

    fn hex(text: &str) -> Vec<u8> {
        let byte = |at| u8::from_str_radix(&text[at..at + 2], 16).unwrap();
        (0..text.len()).step_by(2).map(byte).collect()
    }

    fn verify(key: &[u8], digest: &[u8], signature: &[u8]) -> Status {
        init();
        // SAFETY: each pointer is valid for the length after it.
        unsafe {
            sim_verify_p256(
                key.as_ptr(),
                key.len(),
                digest.as_ptr(),
                digest.len(),
                signature.as_ptr(),
                signature.len(),
            )
        }
    }

    #[test]
    fn verifies_a_sample() {
        let (key, digest, signature) = (hex(KEY), hex(DIGEST), hex(SIGNATURE));
        assert_eq!(verify(&key, &digest, &signature), SUCCESS);

        let flipped = |data: &[u8], bit: usize| {
            let mut data = data.to_vec();
            data[bit / 8] ^= 1 << (bit % 8);
            data
        };
        for bit in 0..8 * digest.len() {
            let status = verify(&key, &flipped(&digest, bit), &signature);
            assert_eq!(status, ERROR_INVALID_SIGNATURE, "digest bit {bit}");
        }
        for bit in 0..8 * signature.len() {
            let status = verify(&key, &digest, &flipped(&signature, bit));
            assert_eq!(status, ERROR_INVALID_SIGNATURE, "signature bit {bit}");
        }
        // One of these is no longer a point on the curve, so it is refused
        // before the signature is looked at.
        for bit in 8..8 * key.len() {
            let status = verify(&flipped(&key, bit), &digest, &signature);
            assert_eq!(status, ERROR_INVALID_ARGUMENT, "key bit {bit}");
        }
        assert_ne!(verify(&key, &digest, &signature[..63]), SUCCESS);
        assert_ne!(verify(&key[..64], &digest, &signature), SUCCESS);
        assert_ne!(verify(&key[1..], &digest, &signature), SUCCESS);
    }

    /// The keys are in a table that all threads share.
    #[test]
    fn verifies_in_many_threads() {
        let (key, digest, signature) = (hex(KEY), hex(DIGEST), hex(SIGNATURE));
        thread::scope(|scope| {
            for thread in 0..32 {
                let (key, signature) = (&key, &signature);
                let mut digest = digest.clone();
                let expected = if thread % 2 == 0 {
                    SUCCESS
                } else {
                    digest[0] ^= 1;
                    ERROR_INVALID_SIGNATURE
                };
                scope.spawn(move || {
                    for _ in 0..100 {
                        assert_eq!(verify(key, &digest, signature), expected);
                    }
                });
            }
        });
    }

    /// There is no source of random numbers, and nothing pretends to be one.
    #[test]
    fn has_no_random_numbers() {
        init();
        let mut output = [0; 32];
        // SAFETY: the pointer is valid for the length.
        let status = unsafe { psa_generate_random(output.as_mut_ptr(), output.len()) };
        assert_eq!(status, ERROR_INSUFFICIENT_ENTROPY);
    }
}
