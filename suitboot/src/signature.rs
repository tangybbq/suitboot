// SPDX-License-Identifier: Apache-2.0

//! Public keys, and the signatures that they verify.
//!
//! Each algorithm has a feature, so a build only has those that its keys are
//! for. To add one, add its feature to the check below, a variant to
//! [`PublicKey`], and the length of its signatures to [`LONGEST`].

#[cfg(feature = "sig-ecdsa-p256")]
use p256::ecdsa::{VerifyingKey, signature::hazmat::PrehashVerifier};

use crate::digest::{Digest, DigestHasher};

#[cfg(not(any(feature = "sig-ecdsa-p256")))]
compile_error!("no signature algorithm is selected: enable at least one, such as `sig-ecdsa-p256`");

/// The size in bytes of the longest signature that there can be, for
/// [`PublicKey::verifies`]. For ECDSA with P-256 that is DER with two numbers of
/// 32 bytes, that each need a zero in front.
#[cfg(feature = "front-end-mcuboot")]
pub(crate) const LONGEST: u32 = 72;

/// What an SPKI structure has before the point, for an uncompressed point on
/// P-256.
const P256_SPKI_PREFIX: [u8; 26] = [
    0x30, 0x59, 0x30, 0x13, 0x06, 0x07, 0x2a, 0x86, 0x48, 0xce, 0x3d, 0x02, 0x01, 0x06, 0x08, 0x2a,
    0x86, 0x48, 0xce, 0x3d, 0x03, 0x01, 0x07, 0x03, 0x42, 0x00,
];

/// The size in bytes of an uncompressed point on P-256: a tag, and then both
/// coordinates.
const P256_POINT_SIZE: usize = 65;

/// The tag of an uncompressed point.
const UNCOMPRESSED: u8 = 0x04;

/// A public key, which is for exactly one algorithm.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum PublicKey {
    /// ECDSA with P-256, over a SHA-256 digest.
    #[cfg(feature = "sig-ecdsa-p256")]
    EcdsaP256(VerifyingKey),
}

impl PublicKey {
    /// Read a key from the DER of its SPKI structure, which also says which
    /// algorithm it is for. The result is `None` if it is anything else, or not
    /// a point on the curve.
    ///
    /// There is only one way to encode a key, so this compares all but the point
    /// with what it has to be, and does not have to parse DER.
    pub(crate) fn from_spki(der: &[u8]) -> Option<Self> {
        let point = der.strip_prefix(&P256_SPKI_PREFIX)?;
        // The curve also has shorter encodings, which the length rules out, and
        // one of this length that is not standard.
        if point.len() != P256_POINT_SIZE || point[0] != UNCOMPRESSED {
            return None;
        }
        let key = VerifyingKey::from_sec1_bytes(point).ok()?;
        Some(PublicKey::EcdsaP256(key))
    }

    /// A digest with the function that goes with the algorithm. It is used both
    /// for what is signed, and to identify the key.
    pub(crate) fn digest(&self, data: &[u8]) -> Digest {
        let mut hasher = match self {
            #[cfg(feature = "sig-ecdsa-p256")]
            PublicKey::EcdsaP256(_) => DigestHasher::like(&Digest::Sha256([0; 32])),
        };
        hasher.update(data);
        hasher.finish()
    }

    /// Whether `signature` is one that this key made for `digest`. For ECDSA, it
    /// is in DER. It is not, if the digest is not from the function that goes with
    /// the algorithm.
    #[cfg(any(test, feature = "front-end-mcuboot"))]
    pub(crate) fn verifies(&self, digest: &Digest, signature: &[u8]) -> bool {
        match (self, digest) {
            #[cfg(feature = "sig-ecdsa-p256")]
            (PublicKey::EcdsaP256(key), Digest::Sha256(digest)) => {
                p256::ecdsa::DerSignature::from_bytes(signature)
                    .is_ok_and(|signature| key.verify_prehash(digest, &signature).is_ok())
            }
        }
    }

    /// The same, for a signature as COSE has it. For ECDSA, that is r and then s,
    /// each with the size of the order.
    #[cfg(any(test, feature = "front-end-suit"))]
    pub(crate) fn verifies_raw(&self, digest: &Digest, signature: &[u8]) -> bool {
        match (self, digest) {
            #[cfg(feature = "sig-ecdsa-p256")]
            (PublicKey::EcdsaP256(key), Digest::Sha256(digest)) => {
                // This also refuses any other length, and numbers out of range.
                p256::ecdsa::Signature::from_slice(signature)
                    .is_ok_and(|signature| key.verify_prehash(digest, &signature).is_ok())
            }
        }
    }
}

#[cfg(all(test, feature = "sig-ecdsa-p256"))]
mod tests;
