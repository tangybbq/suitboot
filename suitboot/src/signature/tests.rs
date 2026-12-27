// SPDX-License-Identifier: Apache-2.0

//! What runs the cases on the Rust.

extern crate std;

use std::vec::Vec;

use super::*;

mod cases;

fn read_key(spki: &[u8]) -> PublicKey {
    PublicKey::from_spki(spki).unwrap()
}

fn verifies(key: &PublicKey, digest: &Digest, signature: &[u8], is_raw: bool) -> bool {
    if is_raw {
        key.verifies_raw(digest, signature)
    } else {
        key.verifies(digest, signature)
    }
}
