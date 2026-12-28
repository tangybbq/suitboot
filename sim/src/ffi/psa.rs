// SPDX-License-Identifier: Apache-2.0

//! What is between the C implementation and the PSA Crypto API.
//!
//! `build.rs` renames the calls in the C, so that they come here instead of to
//! PSA. This passes them on. It also checks that every operation is closed and
//! every key destroyed, as leaking one can use up a resource of the hardware,
//! and it can make a call fail.
//!
//! Checking a signature takes far longer than anything else that a boot does, and most
//! tests boot the same images over and over. So each one is only checked once, and the
//! result is then used again for the same key, digest and signature.
//!
//! All of the state is per thread, as each test has its own.

use std::cell::RefCell;
use std::collections::HashMap;
use std::ffi::c_void;
use std::sync::Once;

/// `psa_status_t`.
type Status = i32;

/// `psa_key_id_t`.
type KeyId = u32;

const SUCCESS: Status = 0;
const ERROR_INVALID_ARGUMENT: Status = -135;
const ERROR_HARDWARE_FAILURE: Status = -147;

// The operations and the attributes are only passed on, so there is no need to
// know their type.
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
    fn psa_import_key(
        attributes: *const c_void,
        data: *const u8,
        len: usize,
        key: *mut KeyId,
    ) -> Status;
    fn psa_verify_hash(
        key: KeyId,
        algorithm: u32,
        hash: *const u8,
        hash_len: usize,
        signature: *const u8,
        signature_len: usize,
    ) -> Status;
    fn psa_destroy_key(key: KeyId) -> Status;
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

/// Which calls to PSA fail, for [`with_crypto_failure`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CryptoFailure {
    /// One call, as if the hardware failed.
    Once,
    /// One call, as if PSA did not accept what it was given. This is also what it
    /// says about a key that is not valid.
    Refused,
    /// That call and all of those after it, as if the hardware failed for good.
    FromThenOn,
}

impl CryptoFailure {
    /// Every kind.
    pub const ALL: [Self; 3] = [Self::Once, Self::Refused, Self::FromThenOn];

    fn status(self) -> Status {
        match self {
            Self::Refused => ERROR_INVALID_ARGUMENT,
            Self::Once | Self::FromThenOn => ERROR_HARDWARE_FAILURE,
        }
    }
}

/// The calls that are to fail.
#[derive(Clone, Copy)]
struct Plan {
    kind: CryptoFailure,
    /// How many more calls succeed first.
    remaining: usize,
}

struct State {
    open: Vec<Operation>,
    /// Each key that is there, and what it was imported from.
    keys: Vec<(KeyId, Vec<u8>)>,
    plan: Option<Plan>,
    /// Whether a call has failed because of it.
    has_failed: bool,
    /// Whether one has since C was last called.
    has_failed_in_call: bool,
    /// The first mistake that C made.
    fault: Option<String>,
}

/// Everything that the result of checking a signature depends on.
#[derive(PartialEq, Eq, Hash)]
struct Verification {
    key: Vec<u8>,
    algorithm: u32,
    hash: Vec<u8>,
    signature: Vec<u8>,
}

impl State {
    fn fault(&mut self, problem: &str) {
        self.fault.get_or_insert_with(|| problem.to_owned());
    }

    /// What this call is to fail with, if it is.
    fn failure(&mut self) -> Option<Status> {
        let plan = self.plan.as_mut()?;
        if plan.remaining > 0 {
            plan.remaining -= 1;
            return None;
        }
        let kind = plan.kind;
        if kind != CryptoFailure::FromThenOn {
            self.plan = None;
        }
        self.has_failed = true;
        self.has_failed_in_call = true;
        Some(kind.status())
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
        let status = self.failure().unwrap_or_else(call);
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
        RefCell::new(State {
            open: Vec::new(),
            keys: Vec::new(),
            plan: None,
            has_failed: false,
            has_failed_in_call: false,
            fault: None,
        })
    };

    /// What PSA said about each signature.
    static VERIFIED: RefCell<HashMap<Verification, Status>> = RefCell::default();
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
        if let Some(status) = state.failure() {
            return status;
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

#[unsafe(no_mangle)]
unsafe extern "C" fn sim_psa_import_key(
    attributes: *const c_void,
    data: *const u8,
    len: usize,
    key: *mut KeyId,
) -> Status {
    STATE.with_borrow_mut(|state| {
        if let Some(status) = state.failure() {
            return status;
        }
        let status = unsafe { psa_import_key(attributes, data, len, key) };
        if status == SUCCESS {
            let data = unsafe { std::slice::from_raw_parts(data, len) };
            state.keys.push((unsafe { key.read() }, data.to_vec()));
        }
        status
    })
}

#[unsafe(no_mangle)]
unsafe extern "C" fn sim_psa_verify_hash(
    key: KeyId,
    algorithm: u32,
    hash: *const u8,
    hash_len: usize,
    signature: *const u8,
    signature_len: usize,
) -> Status {
    STATE.with_borrow_mut(|state| {
        if let Some(status) = state.failure() {
            return status;
        }
        let Some((_, data)) = state.keys.iter().find(|(id, _)| *id == key) else {
            state.fault("used a key that it did not import");
            return ERROR_INVALID_ARGUMENT;
        };
        let verification = Verification {
            key: data.clone(),
            algorithm,
            hash: unsafe { std::slice::from_raw_parts(hash, hash_len) }.to_vec(),
            signature: unsafe { std::slice::from_raw_parts(signature, signature_len) }.to_vec(),
        };
        VERIFIED.with_borrow_mut(|verified| {
            *verified.entry(verification).or_insert_with(|| unsafe {
                psa_verify_hash(key, algorithm, hash, hash_len, signature, signature_len)
            })
        })
    })
}

/// If this is to fail, the key is still destroyed, as the real one says that it
/// tries to.
#[unsafe(no_mangle)]
unsafe extern "C" fn sim_psa_destroy_key(key: KeyId) -> Status {
    STATE.with_borrow_mut(|state| {
        if !state.keys.iter().any(|(id, _)| *id == key) {
            state.fault("destroyed a key that it did not import");
            return ERROR_INVALID_ARGUMENT;
        }
        state.keys.retain(|(id, _)| *id != key);
        let status = unsafe { psa_destroy_key(key) };
        state.failure().unwrap_or(status)
    })
}

/// Do this before each call to C.
pub fn start_call() {
    init();
    STATE.with_borrow_mut(|state| state.has_failed_in_call = false);
}

/// Check what C did with PSA, once it has returned.
///
/// # Panics
///
/// If it left a hash operation or a key open, or used one wrongly.
pub fn check_call() {
    let (open, keys, fault) = STATE.with_borrow_mut(|state| {
        (
            std::mem::take(&mut state.open),
            std::mem::take(&mut state.keys),
            state.fault.take(),
        )
    });
    if let Some(fault) = fault {
        panic!("C {fault}");
    }
    assert!(
        open.is_empty(),
        "C left {} hash operations open",
        open.len()
    );
    assert!(keys.is_empty(), "C left {} keys", keys.len());
}

/// Whether a call to PSA has failed since C was called, because it was asked to.
pub fn has_failed_in_call() -> bool {
    STATE.with_borrow(|state| state.has_failed_in_call)
}

/// Whether a call to PSA has failed in this [`with_crypto_failure`].
pub fn crypto_has_failed() -> bool {
    STATE.with_borrow(|state| state.has_failed)
}

/// Run `call`, in which a call that C makes to PSA fails: the one after `number`
/// others. Aborting a hash does not count. The result is `None` if there were
/// not that many.
pub fn with_crypto_failure<R>(
    number: usize,
    kind: CryptoFailure,
    call: impl FnOnce() -> R,
) -> Option<R> {
    let plan = Plan {
        kind,
        remaining: number,
    };
    STATE.with_borrow_mut(|state| state.plan = Some(plan));
    let result = call();
    let failed = STATE.with_borrow_mut(|state| {
        state.plan = None;
        std::mem::take(&mut state.has_failed)
    });
    failed.then_some(result)
}

/// Run `call` without any failure, and without counting its calls to PSA.
#[cfg(all(
    any(feature = "front-end-mcuboot", feature = "front-end-suit"),
    not(feature = "front-end-test")
))]
pub fn without_failure<R>(call: impl FnOnce() -> R) -> R {
    let plan = STATE.with_borrow_mut(|state| state.plan.take());
    let result = call();
    STATE.with_borrow_mut(|state| state.plan = plan);
    result
}

/// The configuration of TF-PSA-Crypto, on its own.
#[cfg(test)]
mod tests {
    use std::thread;

    use super::*;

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
