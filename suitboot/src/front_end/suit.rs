// SPDX-License-Identifier: Apache-2.0

//! The image format for SUIT: a header, the body, and then an envelope with a
//! manifest. `docs/suit/design-embedded-suit.md` has the layout.
//!
//! The signature is over the digest of the manifest, and the manifest has the
//! digest of the body. This checks the first two, and the executor compares the
//! body with the last one.
//!
//! The header, the padding after it, and what says how long the envelope is are
//! not signed. They only say where things are. If one of them is wrong, something
//! that is signed is not where it should be, with one exception: a signed image
//! can be moved, along with its envelope. So where the body starts has to be what
//! the caller says. See `docs/security.md`.
//!
//! The digest that is signed is only read once, so that the manifest is compared
//! with that one. But the manifest is not kept, and each command is read again when
//! it is needed, from wherever the image is by then. So flash that gives something
//! else the second time could change one. `docs/commands.md` says why that is
//! accepted.
//!
//! All sizes and offsets are from the image, so nothing is done with one before
//! it was checked.

mod cbor;
#[cfg(test)]
mod image_tests;
mod metadata;
#[cfg(test)]
mod tests;

use crate::buffer::Buffer;
use crate::command::{Command, Sequence};
use crate::digest::{Digest, DigestHasher};
use crate::error::Error;
use crate::flash::Flash;
use crate::front_end::Content;
use crate::image::ImageView;
use crate::signature::PublicKey;

use cbor::{Range, require};
use metadata::{Envelope, KEY_ID_SIZE, Manifest, SHA256_SIZE, SIGNATURE_SIZE};

/// A signature is read in one piece.
pub(crate) const LONGEST_READ: u32 = SIGNATURE_SIZE;

/// What an image starts with, before the size of the header and of the body.
const MAGIC: u32 = 0x96f3_b83e;
const HEADER_SIZE: u32 = 12;

/// What comes after the body, before the size of the envelope: "SUIT".
const ENVELOPE_MAGIC: u32 = 0x5449_5553;
const ENVELOPE_INFO_SIZE: u32 = 8;

/// The `Sig_structure` of RFC 9052, section 4.4, up to the 32 bytes of the
/// manifest's digest, which are all that differs from one image to another. The
/// decoder makes sure that the envelope has the same protected header, and the same
/// start of the `SUIT_Digest`.
///
/// The first line is an array of four that starts with "Signature1". The second is
/// the protected header, which says ESP256, no external data, and then the start of
/// the payload, which is a `SUIT_Digest` with SHA-256.
const SIGNED_PREFIX: [u8; 23] = [
    0x84, 0x6a, 0x53, 0x69, 0x67, 0x6e, 0x61, 0x74, 0x75, 0x72, 0x65, 0x31, //
    0x43, 0xa1, 0x01, 0x28, 0x40, 0x58, 0x24, 0x82, 0x2f, 0x58, 0x20,
];
const SIGNED_SIZE: usize = SIGNED_PREFIX.len() + SHA256_SIZE as usize;

/// A public key that images can be signed with, and where those images have
/// their body.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TrustAnchor {
    key: PublicKey,
    /// What an image has to say which key it was signed with.
    key_id: Digest,
    /// The size of the header with its padding, for every image with this key.
    header_size: u32,
}

impl TrustAnchor {
    /// The key in this SPKI structure, which is in DER and also says which
    /// algorithm it is for.
    ///
    /// `header_size` is where in the slot the body of every image with this key is,
    /// and what those images are linked for. It is normally the same for all keys.
    /// An image that has its body anywhere else is refused, as where that is is not
    /// signed. Someone without the key could have moved it, and it could then run
    /// what they put in front of it.
    ///
    /// The result is `None` if that is not an algorithm that is built in, if the
    /// key is not valid, or if there is no room for the header. For ECDSA with P-256,
    /// only an uncompressed point is accepted, so the structure always has 91
    /// bytes.
    pub fn from_spki(der: &[u8], header_size: u32) -> Option<Self> {
        if header_size < HEADER_SIZE {
            return None;
        }
        let key = PublicKey::from_spki(der)?;
        let key_id = key.digest(der);
        Some(TrustAnchor {
            key,
            key_id,
            header_size,
        })
    }
}

/// An image whose manifest is signed.
#[derive(Debug)]
pub(crate) struct FrontEnd {
    manifest: Manifest,
    content: Content,
    /// The end of the envelope.
    size: u32,
}

/// The place in a sequence.
pub(crate) type Commands = metadata::Commands;

impl FrontEnd {
    pub(crate) fn open(
        devices: &[&mut dyn Flash],
        image: &ImageView<'_>,
        anchors: &[TrustAnchor],
        buffer: &mut Buffer<'_>,
    ) -> Result<Self, Error> {
        let header = Header::read(devices, image)?;
        let body_end = header
            .size
            .checked_add(header.body_size)
            .ok_or(Error::ImageBounds)?;
        let range = find_envelope(devices, image, body_end)?;
        let envelope = Envelope::open(devices, image, range)?;
        let anchor = find_anchor(devices, image, &envelope, anchors)?;
        // Otherwise a signed image could have been moved.
        require(header.size == anchor.header_size)?;
        let digest = check_signature(devices, image, &envelope, anchor, buffer)?;

        // This reads up to the end of the envelope, so that is within the image.
        let mut hasher = DigestHasher::like(&digest);
        let hashed = envelope.hashed;
        image.hash(devices, hashed.offset(), hashed.len(), &mut hasher, buffer)?;
        require(hasher.finish() == digest)?;

        Ok(FrontEnd {
            manifest: Manifest::open(devices, image, envelope.manifest)?,
            content: Content {
                offset: header.size,
                size: header.body_size,
                start: header.size,
            },
            // `Range` makes sure that this cannot overflow.
            size: range.offset() + range.len(),
        })
    }

    pub(crate) fn content(&self) -> Content {
        self.content
    }

    pub(crate) fn size(&self) -> u32 {
        self.size
    }

    pub(crate) fn commands(&self, sequence: Sequence) -> Commands {
        self.manifest.commands(sequence)
    }

    pub(crate) fn next(
        &self,
        commands: &mut Commands,
        devices: &[&mut dyn Flash],
        image: &ImageView<'_>,
        _matches: bool,
        _buffer: &mut Buffer<'_>,
    ) -> Result<Option<Command>, Error> {
        // The manifest is signed, so it does not matter whether the body matches.
        commands.next(devices, image)
    }

    #[cfg_attr(
        not(any(test, feature = "rollback-comparison", feature = "rollback-counter")),
        expect(dead_code, reason = "only some levels of rollback protection need it")
    )]
    pub(crate) fn counter(
        &self,
        _devices: &[&mut dyn Flash],
        _image: &ImageView<'_>,
        matches: bool,
    ) -> Result<u64, Error> {
        // The manifest is signed, so this is only for the other formats.
        if !matches {
            return Err(Error::CommandRefused);
        }
        Ok(self.manifest.sequence_number())
    }
}

/// What an image starts with.
#[derive(Clone, Copy, Debug)]
struct Header {
    /// The size of the header, with what it is padded with. The body starts
    /// after that.
    size: u32,
    body_size: u32,
}

impl Header {
    fn read(devices: &[&mut dyn Flash], image: &ImageView<'_>) -> Result<Self, Error> {
        let mut data = [0; HEADER_SIZE as usize];
        image.read(devices, 0, &mut data)?;
        let header = Header {
            size: u32_at(&data, 4),
            body_size: u32_at(&data, 8),
        };
        // Without a body, there is nothing to start.
        require(u32_at(&data, 0) == MAGIC && header.body_size != 0)?;
        Ok(header)
    }
}

/// Find the envelope, which comes after what is at `offset`. This does not check
/// that it is within the image.
fn find_envelope(
    devices: &[&mut dyn Flash],
    image: &ImageView<'_>,
    offset: u32,
) -> Result<Range, Error> {
    let mut info = [0; ENVELOPE_INFO_SIZE as usize];
    image.read(devices, offset, &mut info)?;
    require(u32_at(&info, 0) == ENVELOPE_MAGIC)?;
    // What was read is within the image, so the sum cannot overflow.
    Range::new(offset + ENVELOPE_INFO_SIZE, u32_at(&info, 4))
}

/// Find the key that the envelope says it is signed with. That is not signed, so
/// it says nothing about whether it is.
fn find_anchor<'a>(
    devices: &[&mut dyn Flash],
    image: &ImageView<'_>,
    envelope: &Envelope,
    anchors: &'a [TrustAnchor],
) -> Result<&'a TrustAnchor, Error> {
    let mut key_id = [0; KEY_ID_SIZE as usize];
    image.read(devices, envelope.key_id.offset(), &mut key_id)?;
    anchors
        .iter()
        .find(|anchor| anchor.key_id.as_bytes() == key_id)
        .ok_or(Error::NotAuthenticated)
}

/// Check that this key signed the envelope, and give the digest of the manifest
/// that it signed.
fn check_signature(
    devices: &[&mut dyn Flash],
    image: &ImageView<'_>,
    envelope: &Envelope,
    anchor: &TrustAnchor,
    buffer: &mut Buffer<'_>,
) -> Result<Digest, Error> {
    let mut digest = [0; SHA256_SIZE as usize];
    image.read(devices, envelope.digest_bytes.offset(), &mut digest)?;
    let mut signed = [0; SIGNED_SIZE];
    let (prefix, rest) = signed.split_at_mut(SIGNED_PREFIX.len());
    prefix.copy_from_slice(&SIGNED_PREFIX);
    rest.copy_from_slice(&digest);

    let signature = &mut buffer.whole()[..SIGNATURE_SIZE as usize];
    image.read(devices, envelope.signature.offset(), signature)?;
    let signed = anchor.key.digest(&signed);
    require(anchor.key.verifies_raw(&signed, signature))?;
    Ok(Digest::Sha256(digest))
}

/// A number at a fixed place in one of the structures above.
fn u32_at(data: &[u8], at: usize) -> u32 {
    u32::from_le_bytes([data[at], data[at + 1], data[at + 2], data[at + 3]])
}
