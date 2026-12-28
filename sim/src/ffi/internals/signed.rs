// SPDX-License-Identifier: Apache-2.0

//! What only the image formats with signatures have.

use super::*;
use crate::ffi::psa;
use crate::trust::TrustAnchor;

unsafe extern "C" {
    fn sb_p256_signature_from_der(raw: *mut u8, der: *const u8, len: usize) -> bool;
    fn sb_public_key_verifies(
        key: *const c::sb_public_key,
        digest: *const c::sb_digest,
        signature: *const u8,
        len: usize,
        verified: *mut bool,
    ) -> c::sb_error;
    fn sb_public_key_verifies_raw(
        key: *const c::sb_public_key,
        digest: *const c::sb_digest,
        signature: *const u8,
        len: usize,
        verified: *mut bool,
    ) -> c::sb_error;
}

/// A trust anchor that C made.
pub struct AnchorInC {
    pub(in crate::ffi) anchor: c::sb_trust_anchor,
}

impl AnchorInC {
    /// Have C read the key in this SPKI structure. See [`new`](Self::new).
    #[cfg(feature = "front-end-mcuboot")]
    pub fn from_spki(der: &[u8]) -> Result<Option<Self>, Error> {
        Self::new(&TrustAnchor { spki: der.to_vec() })
    }

    /// Have C make one. It is `None` if C says that it is not valid.
    pub fn new(from: &TrustAnchor) -> Result<Option<Self>, Error> {
        // What was there before must not matter.
        let key = c::sb_public_key {
            algorithm: 1,
            ecdsa_p256: [4; 65],
        };
        let key_id = c::sb_digest {
            function: 1,
            sha256: [0; 32],
        };
        #[cfg(feature = "front-end-mcuboot")]
        let mut anchor = c::sb_trust_anchor { key, hash: key_id };
        #[cfg(not(feature = "front-end-mcuboot"))]
        let mut anchor = c::sb_trust_anchor {
            key,
            key_id,
            header_size: 64,
        };
        let mut valid = true;
        // For a sanitizer, this has just the right size.
        let der = from.spki.clone().into_boxed_slice();
        psa::start_call();
        // SAFETY: the pointer is valid for the length, and the others are to
        // somewhere for the results.
        let result = result_from_c(unsafe {
            c::sb_trust_anchor_from_spki(
                &mut anchor,
                der.as_ptr(),
                der.len(),
                #[cfg(not(feature = "front-end-mcuboot"))]
                from.header_size,
                &mut valid,
            )
        });
        psa::check_call();
        let anchor = AnchorInC { anchor };
        if result.is_err() || !valid {
            assert!(!valid, "it failed, but is valid");
            let is_empty = anchor.anchor.key.algorithm == 0 && anchor.raw_key_id().function == 0;
            assert!(is_empty, "there is something to trust");
        }
        result.map(|()| valid.then_some(anchor))
    }

    fn raw_key_id(&self) -> &c::sb_digest {
        #[cfg(feature = "front-end-mcuboot")]
        return &self.anchor.hash;
        #[cfg(not(feature = "front-end-mcuboot"))]
        return &self.anchor.key_id;
    }

    /// What an image has to have to select it.
    pub fn key_id(&self) -> Digest {
        assert_eq!(self.raw_key_id().function, 1);
        Digest::Sha256(self.raw_key_id().sha256)
    }

    /// Whether the key made this signature, which is in DER, or raw.
    pub fn verifies(&self, digest: &Digest, signature: &[u8], is_raw: bool) -> Result<bool, Error> {
        let Digest::Sha256(sha256) = *digest;
        let digest = c::sb_digest {
            function: 1,
            sha256,
        };
        // For a sanitizer, this has just the right size.
        let signature = signature.to_vec().into_boxed_slice();
        let verify = if is_raw {
            sb_public_key_verifies_raw
        } else {
            sb_public_key_verifies
        };
        let mut verified = true;
        psa::start_call();
        // SAFETY: the key is initialized, and the signature is valid for its
        // length. The others are values with the right types.
        let result = result_from_c(unsafe {
            verify(
                &self.anchor.key,
                &digest,
                signature.as_ptr(),
                signature.len(),
                &mut verified,
            )
        });
        psa::check_call();
        assert!(result.is_ok() || !verified, "it failed, but is verified");
        result.map(|()| verified)
    }
}

impl Drop for AnchorInC {
    fn drop(&mut self) {
        // SAFETY: it is initialized, and not used again. If it is not valid, there is
        // nothing in it.
        unsafe { c::sb_trust_anchor_deinit(&mut self.anchor) };
    }
}

/// Have C convert a signature from DER to r and s. The result is `None` if it
/// refuses it.
pub fn signature_from_der(der: &[u8]) -> Option<[u8; 64]> {
    // This is a separate allocation of just the right size, so that a
    // sanitizer sees a read that is outside of it.
    let der = der.to_vec().into_boxed_slice();
    let mut raw = [0; 64];
    // SAFETY: both pointers are valid for the lengths that C uses.
    unsafe { sb_p256_signature_from_der(raw.as_mut_ptr(), der.as_ptr(), der.len()) }.then_some(raw)
}
