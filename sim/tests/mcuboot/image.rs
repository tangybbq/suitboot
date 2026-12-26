// SPDX-License-Identifier: Apache-2.0

//! Images with a real header and a real signature.

use p256::ecdsa::signature::hazmat::PrehashSigner;
use p256::ecdsa::{DerSignature, SigningKey};
use suitboot::digest::{Digest, DigestHasher};
use suitboot::front_end::TrustAnchor;

pub const KEY_HASH: u16 = 0x01;
pub const SHA256: u16 = 0x10;
pub const ECDSA_SIGNATURE: u16 = 0x22;

/// Types that the front end does not know. The first is the security counter,
/// and the second is for vendors.
pub const COUNTER: u16 = 0x50;
pub const CUSTOM: u16 = 0xa0;

pub fn sha256(data: &[u8]) -> [u8; 32] {
    let mut hasher = DigestHasher::like(&Digest::Sha256([0; 32]));
    hasher.update(data);
    let Digest::Sha256(digest) = hasher.finish();
    digest
}

/// A key pair for tests.
pub struct Key(SigningKey);

impl Key {
    /// A key that is always the same for the same number. It is no secret.
    pub fn new(number: u8) -> Self {
        Key(SigningKey::from_slice(&[number; 32]).unwrap())
    }

    /// The SPKI structure of the public key.
    pub fn spki(&self) -> Vec<u8> {
        let mut spki = vec![
            0x30, 0x59, 0x30, 0x13, 0x06, 0x07, 0x2a, 0x86, 0x48, 0xce, 0x3d, 0x02, 0x01, 0x06,
            0x08, 0x2a, 0x86, 0x48, 0xce, 0x3d, 0x03, 0x01, 0x07, 0x03, 0x42, 0x00,
        ];
        spki.extend(self.0.verifying_key().to_sec1_point(false).as_bytes());
        spki
    }

    pub fn anchor(&self) -> TrustAnchor {
        TrustAnchor::from_spki(&self.spki()).unwrap()
    }

    pub fn hash(&self) -> [u8; 32] {
        sha256(&self.spki())
    }

    pub fn sign(&self, digest: &[u8; 32]) -> Vec<u8> {
        let signature: DerSignature = self.0.sign_prehash(digest).unwrap();
        signature.as_bytes().to_vec()
    }
}

pub fn tlv(kind: u16, data: &[u8]) -> Vec<u8> {
    let mut tlv = kind.to_le_bytes().to_vec();
    tlv.extend((data.len() as u16).to_le_bytes());
    tlv.extend(data);
    tlv
}

pub fn area(magic: u16, tlvs: &[u8]) -> Vec<u8> {
    let mut area = magic.to_le_bytes().to_vec();
    area.extend((tlvs.len() as u16 + 4).to_le_bytes());
    area.extend(tlvs);
    area
}

/// The part of an image that its digest covers.
#[derive(Clone)]
pub struct Content {
    pub header_size: u16,
    pub flags: u32,
    pub body: Vec<u8>,
    pub protected: Vec<u8>,
}

impl Content {
    /// A body of `len` bytes, which are different for each `seed`.
    pub fn new(seed: u8, header_size: u16, len: usize) -> Self {
        let body = (0u32..)
            .flat_map(|index| sha256(&[&index.to_le_bytes()[..], &[seed]].concat()))
            .take(len)
            .collect();
        Content {
            header_size,
            flags: 0,
            body,
            protected: Vec::new(),
        }
    }

    pub fn build(&self) -> Vec<u8> {
        let protected = if self.protected.is_empty() {
            Vec::new()
        } else {
            area(0x6908, &self.protected)
        };
        let mut data = 0x96f3_b83d_u32.to_le_bytes().to_vec();
        data.extend(0u32.to_le_bytes());
        data.extend(self.header_size.to_le_bytes());
        data.extend((protected.len() as u16).to_le_bytes());
        data.extend((self.body.len() as u32).to_le_bytes());
        data.extend(self.flags.to_le_bytes());
        data.extend([1, 2, 3, 0, 4, 0, 0, 0]);
        data.resize(usize::from(self.header_size), 0);
        data.extend(&self.body);
        data.extend(protected);
        data
    }

    /// The whole image, signed with `key`.
    pub fn signed(&self, key: &Key) -> Vec<u8> {
        self.with_tlvs(&signature_tlvs(&sha256(&self.build()), key))
    }

    /// The whole image, with these unprotected TLVs.
    pub fn with_tlvs(&self, tlvs: &[u8]) -> Vec<u8> {
        [self.build(), area(0x6907, tlvs)].concat()
    }
}

/// The digest, the key hash and the signature.
pub fn signature_tlvs(digest: &[u8; 32], key: &Key) -> Vec<u8> {
    [
        tlv(SHA256, digest),
        tlv(KEY_HASH, &key.hash()),
        tlv(ECDSA_SIGNATURE, &key.sign(digest)),
    ]
    .concat()
}
