// SPDX-License-Identifier: Apache-2.0

//! The samples in `docs/suit/samples`, which have the same image in both formats.
//!
//! This is also part of the tests for SUIT, so the results have to be the same. The
//! module `format` has what differs.

use sim::{Machine, TrustAnchor};
use simflash::Unstable;
use suitboot::flash::Error;

use crate::format::{BOOT_ONLY, CAN_INSTALL_BOOT_ONLY, SWAP, anchor};
use crate::system::{Code, System, large};

on_both! {
    a_sample_starts_in_the_primary_slot,
    the_swap_sample_can_be_installed,
    the_boot_only_sample_comes_back_if_it_can,
}

/// Where the body of the samples is.
const START: u32 = 0x200;

/// The key that signed them. It is the data of the PUBKEY TLV of sample 03 for
/// MCUboot, which comes after the digest.
fn trusted() -> TrustAnchor {
    let sample =
        include_bytes!("../../../docs/suit/samples/03-ecdsa-p256-pubkey/mcuboot-signed.bin");
    anchor(&sample[START as usize + 4096 + 4 + 36 + 4..][..91])
}

fn machine(system: &System, primary: &[u8]) -> Machine {
    let mut machine = Machine::new(&system.config, 1, Unstable::Varying);
    system.load(&mut machine, primary);
    machine
}

fn a_sample_starts_in_the_primary_slot(code: Code) {
    let mut system = System::new(code, large(), vec![trusted()]);
    for sample in [BOOT_ONLY, SWAP] {
        assert_eq!(system.boot(&mut machine(&system, sample)), Ok(START));
        // This is in the body.
        let mut changed = sample.to_vec();
        changed[START as usize + 1000] ^= 1;
        let result = system.boot(&mut machine(&system, &changed));
        assert_eq!(result, Err(Error::NotAuthenticated));
    }
    system.anchors.clear();
    for sample in [BOOT_ONLY, SWAP] {
        let result = system.boot(&mut machine(&system, sample));
        assert_eq!(result, Err(Error::NotAuthenticated));
    }
}

fn the_swap_sample_can_be_installed(code: Code) {
    let system = System::new(code, large(), vec![trusted()]);
    let mut machine = machine(&system, BOOT_ONLY);
    assert_eq!(system.boot(&mut machine), Ok(START));
    system.upgrade(&mut machine, SWAP).unwrap();
    assert_eq!(system.boot(&mut machine), Ok(START));
    assert!(system.has(&machine, SWAP));
    system.confirm(&mut machine).unwrap();
    assert_eq!(system.boot(&mut machine), Ok(START));
    assert!(system.has(&machine, SWAP));

    // Whether the other one can go back depends on the format.
    system.upgrade(&mut machine, BOOT_ONLY).unwrap();
    assert_eq!(system.boot(&mut machine), Ok(START));
    let installed = if CAN_INSTALL_BOOT_ONLY {
        BOOT_ONLY
    } else {
        SWAP
    };
    assert!(system.has(&machine, installed));
}

fn the_boot_only_sample_comes_back_if_it_can(code: Code) {
    let system = System::new(code, large(), vec![trusted()]);
    let mut machine = machine(&system, BOOT_ONLY);
    system.upgrade(&mut machine, SWAP).unwrap();
    assert_eq!(system.boot(&mut machine), Ok(START));
    assert!(system.has(&machine, SWAP));
    // This was not confirmed. If the old one cannot be put back, this one stays.
    let expected = if CAN_INSTALL_BOOT_ONLY {
        BOOT_ONLY
    } else {
        SWAP
    };
    for _ in 0..2 {
        assert_eq!(system.boot(&mut machine), Ok(START));
        assert!(system.has(&machine, expected));
    }
    system.clean_up(&mut machine).unwrap();
}
