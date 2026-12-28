// SPDX-License-Identifier: Apache-2.0

//! The image format of MCUboot: a header, the body, and then TLVs.
//!
//! The signature is over the digest of the image, which is in a TLV. This only
//! checks the signature. The executor compares the image with the digest, which
//! covers the header, the body and the protected TLVs. Until then, those are
//! only used to locate things, and to refuse the image. The security counter is a
//! protected TLV, so it is only read after that.
//!
//! Refusing is safe before the digest has matched. If something was changed to
//! hide a reason to refuse, the digest does not match, so the image is refused
//! anyway. If it was changed to give a reason, the image is not the one that was
//! signed.
//!
//! All sizes and offsets are from the image, so nothing is done with one before
//! it was checked.

#[cfg(test)]
mod tests;

use crate::buffer::Buffer;
use crate::command::{Command, Sequence, Synthesized};
use crate::digest::Digest;
use crate::error::Error;
use crate::flash::Flash;
use crate::front_end::Content;
use crate::image::ImageView;
use crate::signature::{self, PublicKey};

/// A signature is read in one piece.
pub(crate) const LONGEST_READ: u32 = signature::LONGEST;

const MAGIC: u32 = 0x96f3_b83d;
const HEADER_SIZE: u32 = 32;

/// What an area of TLVs starts with, before its size.
const PROTECTED_MAGIC: u16 = 0x6908;
const UNPROTECTED_MAGIC: u16 = 0x6907;

/// The size of what is before the TLVs of an area, and of what is before the
/// data of a TLV.
const INFO_SIZE: u32 = 4;
const TLV_SIZE: u32 = 4;

/// The types of TLV that matter here. All others are ignored.
const KEY_HASH: u16 = 0x01;
const SHA256: u16 = 0x10;
const SHA384: u16 = 0x11;
const SHA512: u16 = 0x12;
const ECDSA_SIGNATURE: u16 = 0x22;
const DEPENDENCY: u16 = 0x40;
const COUNTER: u16 = 0x50;

/// The size of the security counter.
const COUNTER_SIZE: u32 = 4;

/// How many signatures are tried. Each one takes a long time, and there is room
/// in the TLVs for more than a thousand that are wrong.
const MOST_TRIES: u32 = 8;

/// A public key that images can be signed with. It is for one algorithm.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TrustAnchor {
    key: PublicKey,
    /// What an image has to say which key it was signed with.
    hash: Digest,
}

impl TrustAnchor {
    /// The key in this SPKI structure, which is in DER and also says which
    /// algorithm it is for.
    ///
    /// The result is `None` if that is not an algorithm that is built in, or if
    /// the key is not valid. For ECDSA with P-256, only an uncompressed point is
    /// accepted, so the structure always has 91 bytes.
    pub fn from_spki(der: &[u8]) -> Option<Self> {
        let key = PublicKey::from_spki(der)?;
        let hash = key.digest(der);
        Some(TrustAnchor { key, hash })
    }
}

/// An image with a good signature.
#[derive(Debug)]
pub(crate) struct FrontEnd {
    digest: Digest,
    content: Content,
    /// The end of the last TLV.
    size: u32,
}

/// The place in a sequence.
pub(crate) type Commands = Synthesized;

impl FrontEnd {
    pub(crate) fn open(
        devices: &[&mut dyn Flash],
        image: &ImageView<'_>,
        anchors: &[TrustAnchor],
        buffer: &mut Buffer<'_>,
    ) -> Result<Self, Error> {
        let header = Header::read(devices, image)?;
        // Where the counter is does not count until the image matches.
        let (content_end, _) = find_content_end(devices, image, &header)?;
        let unprotected = Tlvs::open(devices, image, content_end, UNPROTECTED_MAGIC)?;
        let digest = find_digest(devices, image, unprotected)?;
        check_signature(devices, image, unprotected, &digest, anchors, buffer)?;
        Ok(FrontEnd {
            digest,
            content: Content {
                offset: 0,
                size: content_end,
                start: header.size,
            },
            size: unprotected.end,
        })
    }

    pub(crate) fn content(&self) -> Content {
        self.content
    }

    pub(crate) fn size(&self) -> u32 {
        self.size
    }

    pub(crate) fn commands(&self, sequence: Sequence) -> Commands {
        Synthesized::new(sequence, self.digest, self.content.size)
    }

    pub(crate) fn next(
        &self,
        commands: &mut Commands,
        _devices: &[&mut dyn Flash],
        _image: &ImageView<'_>,
        _matches: bool,
        _buffer: &mut Buffer<'_>,
    ) -> Result<Option<Command>, Error> {
        Ok(commands.next())
    }

    #[cfg_attr(
        not(any(test, feature = "rollback-comparison", feature = "rollback-counter")),
        expect(dead_code, reason = "only some levels of rollback protection need it")
    )]
    pub(crate) fn counter(
        &self,
        devices: &[&mut dyn Flash],
        image: &ImageView<'_>,
        matches: bool,
    ) -> Result<u64, Error> {
        // Only the digest of the image covers the counter.
        if !matches {
            return Err(Error::CommandRefused);
        }
        // What `open` read was not authenticated then. Flash may also give
        // something else now, so all of the checks are done again.
        let header = Header::read(devices, image)?;
        let (content_end, counter) = find_content_end(devices, image, &header)?;
        // The digest covers nothing after this.
        if header.size != self.content.start || content_end != self.content.size {
            return Err(Error::NotAuthenticated);
        }
        let Some(counter) = counter else {
            return Ok(0);
        };
        let mut data = [0; COUNTER_SIZE as usize];
        image.read(devices, counter.offset, &mut data)?;
        Ok(u32::from_le_bytes(data).into())
    }
}

/// What is needed from the header. The version and the load address are not
/// used.
#[derive(Clone, Copy, Debug)]
struct Header {
    /// The size of the header, with what it is padded with. The body starts
    /// after that.
    size: u32,
    protected_size: u32,
    body_size: u32,
}

impl Header {
    fn read(devices: &[&mut dyn Flash], image: &ImageView<'_>) -> Result<Self, Error> {
        let mut data = [0; HEADER_SIZE as usize];
        image.read(devices, 0, &mut data)?;
        let header = Header {
            size: u16_at(&data, 8).into(),
            protected_size: u16_at(&data, 10).into(),
            body_size: u32_at(&data, 12),
        };
        // No flags are supported. Each one that is defined says that the image
        // cannot simply be started where it is.
        let flags = u32_at(&data, 16);
        if u32_at(&data, 0) != MAGIC || flags != 0 {
            return Err(Error::NotAuthenticated);
        }
        // Without a body, the image would start in its TLVs.
        if header.size < HEADER_SIZE || header.body_size == 0 {
            return Err(Error::NotAuthenticated);
        }
        Ok(header)
    }
}

/// One TLV, whose data is within its area.
#[derive(Clone, Copy, Debug)]
struct Tlv {
    kind: u16,
    /// Where the data is in the image.
    offset: u32,
    len: u32,
}

impl Tlv {
    /// Read the data into the start of `buf`. The result is `None` if it does
    /// not fit.
    fn read<'a>(
        &self,
        devices: &[&mut dyn Flash],
        image: &ImageView<'_>,
        buf: &'a mut [u8],
    ) -> Result<Option<&'a [u8]>, Error> {
        let Some(data) = buf.get_mut(..self.len as usize) else {
            return Ok(None);
        };
        image.read(devices, self.offset, data)?;
        Ok(Some(data))
    }
}

/// The TLVs of an area that have not been read yet. A copy goes over the same
/// ones again.
#[derive(Clone, Copy, Debug)]
struct Tlvs {
    /// Where the next one is, which is never after the end.
    at: u32,
    /// Where the area ends, which is within the image.
    end: u32,
}

impl Tlvs {
    /// Find the area that starts at `start`.
    fn open(
        devices: &[&mut dyn Flash],
        image: &ImageView<'_>,
        start: u32,
        magic: u16,
    ) -> Result<Self, Error> {
        let mut info = [0; INFO_SIZE as usize];
        image.read(devices, start, &mut info)?;
        let size = u32::from(u16_at(&info, 2));
        if u16_at(&info, 0) != magic || size < INFO_SIZE {
            return Err(Error::NotAuthenticated);
        }
        // What was read is within the image, so this cannot overflow.
        if size > image.size() - start {
            return Err(Error::ImageBounds);
        }
        Ok(Tlvs {
            at: start + INFO_SIZE,
            end: start + size,
        })
    }

    /// The next TLV, or `None` at the end. This fails if it is not all there.
    fn next(
        &mut self,
        devices: &[&mut dyn Flash],
        image: &ImageView<'_>,
    ) -> Result<Option<Tlv>, Error> {
        let left = self.end - self.at;
        if left == 0 {
            return Ok(None);
        }
        if left < TLV_SIZE {
            return Err(Error::ImageBounds);
        }
        let mut data = [0; TLV_SIZE as usize];
        image.read(devices, self.at, &mut data)?;
        let tlv = Tlv {
            kind: u16_at(&data, 0),
            offset: self.at + TLV_SIZE,
            len: u16_at(&data, 2).into(),
        };
        if tlv.len > left - TLV_SIZE {
            return Err(Error::ImageBounds);
        }
        self.at = tlv.offset + tlv.len;
        Ok(Some(tlv))
    }
}

/// Find where the part that the digest covers ends, and the security counter in
/// it, if there is one. This checks the protected TLVs.
fn find_content_end(
    devices: &[&mut dyn Flash],
    image: &ImageView<'_>,
    header: &Header,
) -> Result<(u32, Option<Tlv>), Error> {
    let body_end = header
        .size
        .checked_add(header.body_size)
        .ok_or(Error::ImageBounds)?;
    if header.protected_size == 0 {
        return Ok((body_end, None));
    }
    let protected = Tlvs::open(devices, image, body_end, PROTECTED_MAGIC)?;
    if protected.end - body_end != header.protected_size {
        return Err(Error::NotAuthenticated);
    }
    let counter = check_protected(devices, image, protected)?;
    Ok((protected.end, counter))
}

/// Check that the protected TLVs are well formed, and have nothing that is
/// refused. The result is the security counter, if there is one, which has the
/// right size. Its value is not read.
///
/// What belongs in the other area is refused here, instead of being ignored. No
/// proper image has it. Something else that reads the image could find the wrong
/// one, and disagree on what was signed.
fn check_protected(
    devices: &[&mut dyn Flash],
    image: &ImageView<'_>,
    mut tlvs: Tlvs,
) -> Result<Option<Tlv>, Error> {
    let mut counter = None;
    while let Some(tlv) = tlvs.next(devices, image)? {
        match tlv.kind {
            COUNTER => {
                if counter.is_some() || tlv.len != COUNTER_SIZE {
                    return Err(Error::NotAuthenticated);
                }
                counter = Some(tlv);
            }
            KEY_HASH | SHA256 | SHA384 | SHA512 | ECDSA_SIGNATURE | DEPENDENCY => {
                return Err(Error::NotAuthenticated);
            }
            _ => (),
        }
    }
    Ok(counter)
}

/// Check that the unprotected TLVs are well formed, and find the only digest. A
/// security counter is refused here, as nothing covers it.
fn find_digest(
    devices: &[&mut dyn Flash],
    image: &ImageView<'_>,
    mut tlvs: Tlvs,
) -> Result<Digest, Error> {
    let mut digest = None;
    while let Some(tlv) = tlvs.next(devices, image)? {
        match tlv.kind {
            #[cfg(feature = "digest-sha256")]
            SHA256 if digest.is_none() => {
                let mut bytes = [0; 32];
                if tlv.len != bytes.len() as u32 {
                    return Err(Error::NotAuthenticated);
                }
                image.read(devices, tlv.offset, &mut bytes)?;
                digest = Some(Digest::Sha256(bytes));
            }
            // This is a second one, or not one that is supported, or it does not
            // belong here.
            SHA256 | SHA384 | SHA512 | DEPENDENCY | COUNTER => return Err(Error::NotAuthenticated),
            _ => (),
        }
    }
    digest.ok_or(Error::NotAuthenticated)
}

/// Check that one of the keys signed the digest. This fails if not.
///
/// A key hash selects the key for the next signature only. A signature without
/// one is not used, as only the image could say which key it is for.
fn check_signature(
    devices: &[&mut dyn Flash],
    image: &ImageView<'_>,
    mut tlvs: Tlvs,
    digest: &Digest,
    anchors: &[TrustAnchor],
    buffer: &mut Buffer<'_>,
) -> Result<(), Error> {
    let buf = &mut buffer.whole()[..LONGEST_READ as usize];
    let mut selected: Option<&TrustAnchor> = None;
    let mut tries = 0;
    while let Some(tlv) = tlvs.next(devices, image)? {
        match tlv.kind {
            KEY_HASH => {
                let hash = tlv.read(devices, image, buf)?;
                selected = anchors
                    .iter()
                    .find(|anchor| hash == Some(anchor.hash.as_bytes()));
            }
            ECDSA_SIGNATURE => {
                let Some(anchor) = selected.take() else {
                    continue;
                };
                if tries == MOST_TRIES {
                    break;
                }
                tries += 1;
                let signature = tlv.read(devices, image, buf)?;
                if signature.is_some_and(|signature| anchor.key.verifies(digest, signature)) {
                    return Ok(());
                }
            }
            _ => (),
        }
    }
    Err(Error::NotAuthenticated)
}

/// A number at a fixed place in one of the structures above.
fn u16_at(data: &[u8], at: usize) -> u16 {
    u16::from_le_bytes([data[at], data[at + 1]])
}

/// The same, for a larger one.
fn u32_at(data: &[u8], at: usize) -> u32 {
    u32::from_le_bytes([data[at], data[at + 1], data[at + 2], data[at + 3]])
}
