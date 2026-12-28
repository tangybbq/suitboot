// SPDX-License-Identifier: Apache-2.0

//! Images with a SUIT envelope and a real signature. Everything in one can be
//! changed before it is signed, or after.

use p256::ecdsa::signature::hazmat::PrehashSigner;
use p256::ecdsa::{DerSignature, Signature, SigningKey};
use sim::TrustAnchor;
use suitboot::digest::{Digest, DigestHasher};

#[allow(dead_code)]
#[path = "../../../suitboot/src/front_end/suit/tests/item.rs"]
mod item;

pub(crate) use item::Item;

/// Where every image here has its body, unless a test says something else.
pub const HEADER: u32 = 64;

pub const MAGIC: u32 = 0x96f3_b83e;
pub const ENVELOPE_MAGIC: u32 = 0x5449_5553;

pub fn sha256(data: &[u8]) -> [u8; 32] {
    let mut hasher = DigestHasher::like(&Digest::Sha256([0; 32]));
    hasher.update(data);
    let Digest::Sha256(digest) = hasher.finish();
    digest
}

/// A body of `len` bytes, which are different for each `seed`.
pub fn body(seed: u8, len: usize) -> Vec<u8> {
    (0u32..)
        .flat_map(|index| sha256(&[&index.to_le_bytes()[..], &[seed]].concat()))
        .take(len)
        .collect()
}

/// A key pair for tests.
pub struct Key(SigningKey);

impl Key {
    /// A key that is always the same for the same number. It is no secret.
    pub fn new(number: u8) -> Self {
        Key(SigningKey::from_slice(&[number; 32]).unwrap())
    }

    /// The SPKI structure of the public key.
    fn spki(&self) -> Vec<u8> {
        let mut spki = vec![
            0x30, 0x59, 0x30, 0x13, 0x06, 0x07, 0x2a, 0x86, 0x48, 0xce, 0x3d, 0x02, 0x01, 0x06,
            0x08, 0x2a, 0x86, 0x48, 0xce, 0x3d, 0x03, 0x01, 0x07, 0x03, 0x42, 0x00,
        ];
        spki.extend(self.0.verifying_key().to_sec1_point(false).as_bytes());
        spki
    }

    pub fn anchor(&self) -> TrustAnchor {
        self.anchor_at(HEADER)
    }

    /// The same key, for images that have their body somewhere else.
    pub fn anchor_at(&self, header_size: u32) -> TrustAnchor {
        TrustAnchor {
            spki: self.spki(),
            header_size,
        }
    }

    pub fn id(&self) -> [u8; 32] {
        sha256(&self.spki())
    }

    /// The two numbers of a signature.
    pub fn sign(&self, data: &[u8]) -> Vec<u8> {
        let signature: Signature = self.0.sign_prehash(&sha256(data)).unwrap();
        signature.to_bytes().to_vec()
    }

    pub fn sign_der(&self, data: &[u8]) -> Vec<u8> {
        let signature: DerSignature = self.0.sign_prehash(&sha256(data)).unwrap();
        signature.as_bytes().to_vec()
    }
}

/// A map with numbers as its keys.
pub fn map(members: Vec<(u64, Item)>) -> Item {
    let pairs = members.into_iter();
    Item::Map(
        pairs
            .flat_map(|(key, value)| [Item::Uint(key), value])
            .collect(),
    )
}

fn wrapped_array(items: Vec<Item>) -> Item {
    Item::Wrap(vec![Item::Array(items)])
}

fn suit_digest(digest: &[u8]) -> Item {
    Item::Array(vec![Item::Negative(15), Item::Bytes(digest.to_vec())])
}

// The commands.

pub fn set_index(index: u64) -> Vec<Item> {
    vec![Item::Uint(12), Item::Uint(index)]
}

pub fn set_all() -> Vec<Item> {
    vec![Item::Uint(12), Item::Simple(21)]
}

pub fn set_content(digest: [u8; 32], size: u32) -> Vec<Item> {
    let digest = Item::Wrap(vec![suit_digest(&digest)]);
    let parameters = vec![(3, digest), (14, Item::Uint(size.into()))];
    vec![Item::Uint(20), map(parameters)]
}

pub fn set_source(source: u64) -> Vec<Item> {
    vec![Item::Uint(20), map(vec![(22, Item::Uint(source))])]
}

pub fn image_match() -> Vec<Item> {
    vec![Item::Uint(3), Item::Uint(15)]
}

pub fn swap() -> Vec<Item> {
    vec![Item::Uint(31), Item::Uint(2)]
}

pub fn invoke() -> Vec<Item> {
    vec![Item::Uint(23), Item::Uint(2)]
}

/// What a manifest says. A sequence that is `None` is left out.
#[derive(Clone)]
pub struct Manifest {
    pub components: u8,
    pub number: u64,
    pub shared: Vec<Item>,
    pub validate: Option<Vec<Item>>,
    pub invoke: Option<Vec<Item>>,
    pub payload_fetch: Option<Vec<Item>>,
    pub install: Option<Vec<Item>>,
}

impl Manifest {
    /// The one that `suitsign` writes by default, as in sample 21.
    pub fn swap(body: &[u8]) -> Self {
        let content = set_content(sha256(body), body.len() as u32);
        let install = [
            set_index(1),
            image_match(),
            set_index(0),
            set_source(1),
            swap(),
            image_match(),
        ];
        Manifest {
            components: 2,
            number: 7,
            shared: [set_all(), content].concat(),
            validate: Some([set_index(0), image_match()].concat()),
            invoke: Some([set_index(0), invoke()].concat()),
            payload_fetch: None,
            install: Some(install.concat()),
        }
    }

    /// The one for an image that is there already, as in sample 02.
    pub fn boot_only(body: &[u8]) -> Self {
        Manifest {
            components: 1,
            number: 7,
            shared: set_content(sha256(body), body.len() as u32),
            validate: Some(image_match()),
            invoke: Some(invoke()),
            payload_fetch: None,
            install: None,
        }
    }

    pub fn encode(&self) -> Vec<u8> {
        let name = |slot| Item::Array(vec![Item::Bytes(vec![0]), Item::Bytes(vec![slot])]);
        let common = map(vec![
            (2, Item::Array((0..self.components).map(name).collect())),
            (4, wrapped_array(self.shared.clone())),
        ]);
        let mut members = vec![
            (1, Item::Uint(1)),
            (2, Item::Uint(self.number)),
            (3, Item::Wrap(vec![common])),
            (6, wrapped_array([1, 2, 3, 0].map(Item::Uint).to_vec())),
        ];
        for (key, sequence) in [
            (7, &self.validate),
            (9, &self.invoke),
            (16, &self.payload_fetch),
            (20, &self.install),
        ] {
            if let Some(commands) = sequence {
                members.push((key, wrapped_array(commands.clone())));
            }
        }
        map(members).encode()
    }
}

/// What the signature covers, for this encoded `SUIT_Digest`.
pub fn to_be_signed(context: &str, protected: &[u8], external: &[u8], digest: &[u8]) -> Vec<u8> {
    let mut data = vec![0x84, 0x60 | context.len() as u8];
    data.extend(context.as_bytes());
    for part in [protected, external, digest] {
        data.extend(Item::Bytes(part.to_vec()).encode());
    }
    data
}

/// The protected header, which says ESP256.
pub const PROTECTED: [u8; 3] = [0xa1, 0x01, 0x28];

/// The parts of an envelope.
#[derive(Clone)]
pub struct Envelope {
    pub manifest: Vec<u8>,
    /// The digest that it says the manifest has.
    pub digest: [u8; 32],
    pub unprotected: Item,
    pub signature: Vec<u8>,
}

impl Envelope {
    /// What the digest has to be.
    pub fn digest_of(manifest: &[u8]) -> [u8; 32] {
        sha256(&Item::Bytes(manifest.to_vec()).encode())
    }

    /// What has to be signed for a digest.
    pub fn signed_part(digest: &[u8; 32]) -> Vec<u8> {
        let digest = suit_digest(digest).encode();
        to_be_signed("Signature1", &PROTECTED, &[], &digest)
    }

    pub fn new(manifest: Vec<u8>, key: &Key) -> Self {
        let digest = Self::digest_of(&manifest);
        Envelope {
            manifest,
            digest,
            unprotected: Self::key_id(&key.id()),
            signature: key.sign(&Self::signed_part(&digest)),
        }
    }

    /// The unprotected header with this key ID.
    pub fn key_id(id: &[u8]) -> Item {
        map(vec![(4, Item::Bytes(id.to_vec()))])
    }

    pub fn encode(&self) -> Vec<u8> {
        let sign1 = Item::Array(vec![
            Item::Bytes(PROTECTED.to_vec()),
            self.unprotected.clone(),
            Item::Simple(22),
            Item::Bytes(self.signature.clone()),
        ]);
        let authentication = vec![
            Item::Wrap(vec![suit_digest(&self.digest)]),
            Item::Wrap(vec![Item::Tag(18, vec![sign1])]),
        ];
        let members = map(vec![
            (2, wrapped_array(authentication)),
            (3, Item::Bytes(self.manifest.clone())),
        ]);
        Item::Tag(107, vec![members]).encode()
    }
}

/// Lay out an image as suitsign does. What is in front of the body comes from
/// `padding`, over and over.
pub fn lay_out(header_size: u32, padding: &[u8], body: &[u8], envelope: &[u8]) -> Vec<u8> {
    let mut data = Vec::new();
    for field in [MAGIC, header_size, body.len() as u32] {
        data.extend(field.to_le_bytes());
    }
    let padding = padding.iter().copied().cycle();
    data.extend(padding.take(header_size as usize - data.len()));
    data.extend(body);
    for field in [ENVELOPE_MAGIC, envelope.len() as u32] {
        data.extend(field.to_le_bytes());
    }
    data.extend(envelope);
    data
}

/// The whole image, with a body and an envelope that need not go together.
pub fn with_envelope(body: &[u8], envelope: &Envelope) -> Vec<u8> {
    lay_out(HEADER, &[0xff], body, &envelope.encode())
}

/// The whole image, with a manifest that this key signed.
pub fn signed(body: &[u8], manifest: &Manifest, key: &Key) -> Vec<u8> {
    with_envelope(body, &Envelope::new(manifest.encode(), key))
}

/// The same, with the body somewhere else.
pub fn signed_at(header_size: u32, body: &[u8], manifest: &Manifest, key: &Key) -> Vec<u8> {
    let envelope = Envelope::new(manifest.encode(), key).encode();
    lay_out(header_size, &[0xff], body, &envelope)
}

/// One that can be installed, and that a revert can put back.
pub fn swap_image(body: &[u8], key: &Key) -> Vec<u8> {
    signed(body, &Manifest::swap(body), key)
}
